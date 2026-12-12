//! Short sounds played from memory: soundboard sounds, entrance sounds and chimes (Voice
//! spec §6 "Clips").
//!
//! [`decode`] turns an audio file (mp3, ogg/vorbis, m4a/aac or wav: the formats the server
//! accepts for sounds) into a [`Clip`]: 48 kHz interleaved stereo, ready for the mixer.
//! [`ClipCache`] keeps the most recently used decoded clips, so a sound that is played again
//! is neither fetched nor decoded again. [`decode_stream`] decodes a file while it arrives,
//! handing its audio out as it goes, so that a sound plays while it downloads.
//!
//! Ogg Opus (which the server may store sounds as) is not decoded here: [`is_ogg_opus`] tells
//! such a file by its first bytes, and the application decodes it with the bundled FFmpeg
//! (`flaxative_media_playback::decode_clip`).

use std::collections::VecDeque;
use std::io::{Cursor, Read};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::time::Duration;

use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, ReadOnlySource};
use symphonia::core::meta::MetadataOptions;

use crate::frame::SAMPLE_RATE;
use crate::resample::Resampler;

/// Largest file [`decode`] accepts: 20 MiB.
pub const MAX_CLIP_BYTES: usize = 20 * 1024 * 1024;

/// Longest sound [`decode`] accepts: 30 seconds.
pub const MAX_CLIP_DURATION: Duration = Duration::from_secs(30);

/// Lowest sample rate [`decode`] accepts, in Hz.
pub const MIN_CLIP_RATE: u32 = 8_000;

/// Highest sample rate [`decode`] accepts, in Hz.
pub const MAX_CLIP_RATE: u32 = 192_000;

/// How many decoded clips the engine keeps (Voice spec §6): at most 32 × 30 s of audio.
pub const CLIP_CACHE_CAPACITY: usize = 32;

/// How many bytes of decoded audio the engine keeps at most (#119): 64 MiB, about 5.8
/// minutes of 48 kHz stereo, so 32 sounds of 30 s (184 MB) do not all stay. The clip just
/// stored always stays, whatever its size.
pub const CLIP_CACHE_BYTES: usize = 64 * 1024 * 1024;

/// Why a sound could not be played.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClipError {
    /// The file is larger than [`MAX_CLIP_BYTES`].
    #[error("the sound file is too large ({bytes} bytes; the limit is 20 MiB)")]
    TooLarge {
        /// Size of the refused file.
        bytes: usize,
    },
    /// The sound is longer than [`MAX_CLIP_DURATION`].
    #[error("the sound is longer than 30 seconds")]
    TooLong,
    /// Not a format or codec this crate decodes (mp3, ogg/vorbis, m4a/aac, wav).
    #[error("unsupported sound file: {0}")]
    Unsupported(String),
    /// The file is recognised but broken.
    #[error("the sound file is damaged: {0}")]
    Malformed(String),
    /// The file holds no audio.
    #[error("the sound file holds no audio")]
    Empty,
    /// [`AudioEngine::play_clip`](crate::AudioEngine::play_clip) was called without bytes
    /// for a key that is not in the cache: fetch the sound and call again with its bytes.
    #[error("the sound {0:?} is not cached and no data was given")]
    NotCached(String),
}

/// A decoded sound: 48 kHz interleaved stereo, held in memory. Cloning is cheap (the samples
/// are shared).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clip {
    /// Held as the `Vec` it was made from: a long clip (a voice message's preview, up to
    /// twenty minutes) is not copied into another allocation.
    samples: Arc<Vec<i16>>,
    /// Mono: one sample per frame, played on both channels ([`Clip::from_mono`]).
    mono: bool,
}

impl Clip {
    /// A clip of 48 kHz interleaved (left, right) samples. An incomplete trailing sample
    /// frame is dropped.
    pub fn from_stereo(mut samples: Vec<i16>) -> Self {
        samples.truncate(samples.len() / 2 * 2);
        Self {
            samples: Arc::new(samples),
            mono: false,
        }
    }

    /// A clip of 48 kHz mono samples, played on both channels: half the memory of the same
    /// sound in stereo (a voice message's preview, review finding 4 of sub-project 15).
    pub fn from_mono(samples: Vec<i16>) -> Self {
        Self {
            samples: Arc::new(samples),
            mono: true,
        }
    }

    /// The samples at 48 kHz: interleaved (left, right), or one per frame for a clip
    /// [`is_mono`](Self::is_mono).
    pub fn samples(&self) -> &[i16] {
        &self.samples
    }

    /// Whether the clip holds one sample per frame ([`Clip::from_mono`]).
    pub fn is_mono(&self) -> bool {
        self.mono
    }

    /// Number of sample frames (samples per channel).
    pub fn frames(&self) -> usize {
        if self.mono {
            self.samples.len()
        } else {
            self.samples.len() / 2
        }
    }

    /// Whether the clip holds no audio.
    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// The memory its samples take, in bytes.
    pub fn byte_len(&self) -> usize {
        std::mem::size_of_val(self.samples.as_slice())
    }

    /// How long the clip plays.
    pub fn duration(&self) -> Duration {
        Duration::from_nanos(self.frames() as u64 * 1_000_000_000 / u64::from(SAMPLE_RATE))
    }
}

/// Decode an audio file into a [`Clip`].
///
/// `content_type` (the HTTP `Content-Type` of the download, parameters allowed) only helps
/// to pick the format faster: the file is recognised by its content, so a missing or wrong
/// type does no harm. Mono is played on both channels; of more than two channels the first
/// two are used; sample rates from [`MIN_CLIP_RATE`] to [`MAX_CLIP_RATE`] are converted to
/// 48 kHz.
///
/// Files over [`MAX_CLIP_BYTES`] are refused before decoding, and decoding stops as soon as
/// the sound exceeds [`MAX_CLIP_DURATION`]. The data comes from the server (any member can
/// upload a sound, and the server checks only its size and duration), so nothing here
/// panics on it, and a sample rate outside the range is refused: the rate is whatever the
/// file's header says, and converting from an absurd one would cost time and memory in
/// proportion to it.
pub fn decode(bytes: &[u8], content_type: Option<&str>) -> Result<Clip, ClipError> {
    decode_capped(
        bytes,
        content_type,
        LengthCap::Refuse(MAX_CLIP_DURATION),
        false,
    )
    .map(|decoded| decoded.clip)
}

/// How many bytes of a file's start [`is_ogg_opus`] needs to answer for any Ogg file: the
/// first page's header, its largest segment table and the first packet's 8-byte magic.
pub const SNIFF_BYTES: usize = 27 + 255 + 8;

/// Whether `head`, the start of a file, is Ogg Opus: an Ogg stream (`OggS`) whose first
/// packet is Opus's identification header (`OpusHead`). Told by the bytes, never by the URL's
/// extension or the content type. `false` for anything shorter than the first page's header
/// and magic (see [`SNIFF_BYTES`]), and for Ogg Vorbis, which [`decode`] decodes.
pub fn is_ogg_opus(head: &[u8]) -> bool {
    if head.len() < 27 || &head[..4] != b"OggS" {
        return false;
    }
    let first_packet = 27 + usize::from(head[26]);
    head.get(first_packet..first_packet + 8) == Some(&b"OpusHead"[..])
}

/// Decode a file that may still be arriving: `reader` blocks until the bytes it is asked for
/// are there (a download), and each part of the sound goes to `out` as soon as it is decoded,
/// as 48 kHz interleaved stereo (as [`Clip`] holds it). Returns once the file is decoded.
///
/// The formats, channels, rates and limits are [`decode`]'s, except that the file's size is
/// not known first: a sound longer than [`MAX_CLIP_DURATION`] is [`ClipError::TooLong`] once
/// its first 30 s have gone out. Damaged packets are skipped as [`decode`] skips them; but a
/// read that fails once audio has gone out (a download cut short) is an error, so that the
/// caller does not keep the sound as if it were whole. Nothing here reads from the end of
/// the file or seeks.
pub fn decode_stream<R>(reader: R, out: &mut dyn FnMut(&[i16])) -> Result<(), ClipError>
where
    R: Read + Send + Sync + 'static,
{
    // As in `decode_capped`: a sound must never take the client down.
    catch_unwind(AssertUnwindSafe(|| decode_stream_inner(reader, out)))
        .unwrap_or_else(|_| Err(ClipError::Malformed("the decoder gave up".to_owned())))
}

fn decode_stream_inner<R>(reader: R, out: &mut dyn FnMut(&[i16])) -> Result<(), ClipError>
where
    R: Read + Send + Sync + 'static,
{
    let source = MediaSourceStream::new(Box::new(ReadOnlySource::new(reader)), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(
            &Hint::new(),
            source,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(open_error)?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| ClipError::Unsupported("no audio track".to_owned()))?;
    let track_id = track.id;
    let parameters = track
        .codec_params
        .as_ref()
        .and_then(|parameters| parameters.audio())
        .ok_or_else(|| ClipError::Unsupported("no audio codec".to_owned()))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(parameters, &AudioDecoderOptions::default())
        .map_err(open_error)?;

    let mut packet_samples: Vec<i16> = Vec::new();
    // One packet as interleaved stereo at the file's rate, then at 48 kHz.
    let mut stereo: Vec<i16> = Vec::new();
    let mut converted: Vec<i16> = Vec::new();
    let mut layout: Option<(u32, usize)> = None;
    let mut resampler: Option<Resampler> = None;
    let mut max_frames = 0usize;
    let mut frames = 0usize;
    // A cut-off read is an error only once something went out.
    let started = |frames: usize| frames > 0;

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(error) if !started(frames) => return Err(read_error(error)),
            Err(SymphoniaError::IoError(error))
                if error.kind() != std::io::ErrorKind::UnexpectedEof =>
            {
                return Err(ClipError::Malformed(format!(
                    "the file stopped arriving: {error}"
                )));
            }
            Err(_) => break,
        };
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(error) if !started(frames) => return Err(read_error(error)),
            Err(_) => break,
        };
        let rate = decoded.spec().rate();
        let channels = decoded.spec().channels().count();
        if rate == 0 || channels == 0 {
            return Err(ClipError::Malformed(
                "no sample rate or channels".to_owned(),
            ));
        }
        match layout {
            None => {
                if !(MIN_CLIP_RATE..=MAX_CLIP_RATE).contains(&rate) {
                    return Err(ClipError::Unsupported(format!(
                        "a sample rate of {rate} Hz (supported: {MIN_CLIP_RATE} to \
                         {MAX_CLIP_RATE} Hz)"
                    )));
                }
                layout = Some((rate, channels));
                let limit = u128::from(rate) * MAX_CLIP_DURATION.as_nanos() / 1_000_000_000;
                max_frames = usize::try_from(limit).unwrap_or(usize::MAX);
                if rate != SAMPLE_RATE {
                    resampler = Some(
                        Resampler::new(rate, SAMPLE_RATE, 2)
                            .map_err(|error| ClipError::Unsupported(error.to_string()))?,
                    );
                }
            }
            Some(first) if first != (rate, channels) => {
                return Err(ClipError::Unsupported(
                    "the sample rate or channel count changes mid-file".to_owned(),
                ));
            }
            Some(_) => {}
        }

        packet_samples.clear();
        decoded.copy_to_vec_interleaved(&mut packet_samples);
        stereo.clear();
        if channels == 1 {
            stereo.extend(packet_samples.iter().flat_map(|&sample| [sample, sample]));
        } else {
            stereo.extend(
                packet_samples
                    .chunks_exact(channels)
                    .flat_map(|frame| [frame[0], frame[1]]),
            );
        }
        let too_long = frames + stereo.len() / 2 > max_frames;
        stereo.truncate(max_frames.saturating_sub(frames) * 2);
        frames += stereo.len() / 2;
        match resampler.as_mut() {
            Some(resampler) => {
                converted.clear();
                resampler.process(&stereo, &mut converted);
                if too_long {
                    resampler.flush(&mut converted);
                }
                if !converted.is_empty() {
                    out(&converted);
                }
            }
            None if !stereo.is_empty() => out(&stereo),
            None => {}
        }
        if too_long {
            return Err(ClipError::TooLong);
        }
    }

    if layout.is_none() || frames == 0 {
        return Err(ClipError::Empty);
    }
    if let Some(resampler) = resampler.as_mut() {
        converted.clear();
        resampler.flush(&mut converted);
        if !converted.is_empty() {
            out(&converted);
        }
    }
    Ok(())
}

/// What [`decode_capped`] does with a sound longer than its cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LengthCap {
    /// Refuse it: [`ClipError::TooLong`] ([`decode`]).
    Refuse(Duration),
    /// Keep its first part of that length and stop decoding there ([`crate::edit`]: the
    /// trimmer cuts a long file down instead of refusing it, but a low-rate file of a few
    /// MiB can hold hours that would decode to gigabytes, #410).
    Truncate(Duration),
}

impl LengthCap {
    fn duration(self) -> Duration {
        match self {
            Self::Refuse(cap) | Self::Truncate(cap) => cap,
        }
    }
}

/// A decoded file and what [`Clip`] does not keep of its source.
#[derive(Debug)]
pub(crate) struct Decoded {
    /// The sound as 48 kHz stereo.
    pub(crate) clip: Clip,
    /// The source's channel count (the clip keeps the first two, or doubles a mono one, or
    /// holds the average of all of them on both channels when decoded with `downmix`).
    pub(crate) channels: u16,
    /// The sound went on past a [`LengthCap::Truncate`] cap: `clip` is its first part.
    pub(crate) truncated: bool,
}

/// [`decode`] with the duration cap as a parameter: [`LengthCap::Truncate`] keeps the first
/// part of a longer sound instead of refusing it (the trimmer, [`crate::edit`]). Files over
/// [`MAX_CLIP_BYTES`] are refused either way. With `downmix`, a source of more than two
/// channels becomes the average of all of them on both channels (the original's
/// `downmixToMono` and `computePeaks`) instead of its first two.
pub(crate) fn decode_capped(
    bytes: &[u8],
    content_type: Option<&str>,
    cap: LengthCap,
    downmix: bool,
) -> Result<Decoded, ClipError> {
    if bytes.len() > MAX_CLIP_BYTES {
        return Err(ClipError::TooLarge { bytes: bytes.len() });
    }
    // The decoders are third-party code reading untrusted data. They are written not to
    // panic, but a sound must never take the client down (CLAUDE.md), so a panic becomes an
    // error. Nothing is shared with the closure, so unwinding leaves no broken state behind.
    catch_unwind(AssertUnwindSafe(|| {
        decode_inner(bytes, content_type, cap, downmix)
    }))
    .unwrap_or_else(|_| Err(ClipError::Malformed("the decoder gave up".to_owned())))
}

/// The file extension the server uses for a sound's content type (the fork's
/// `EntranceSoundConstants.ts`).
fn extension_for(mime: &str) -> Option<&'static str> {
    match mime {
        "audio/mpeg" | "audio/mp3" => Some("mp3"),
        "audio/ogg" => Some("ogg"),
        "audio/mp4" | "audio/x-m4a" => Some("m4a"),
        "audio/wav" | "audio/wave" | "audio/x-wav" => Some("wav"),
        _ => None,
    }
}

fn decode_inner(
    bytes: &[u8],
    content_type: Option<&str>,
    cap: LengthCap,
    downmix: bool,
) -> Result<Decoded, ClipError> {
    let mut hint = Hint::new();
    if let Some(content_type) = content_type {
        let mime = content_type
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if let Some(extension) = extension_for(&mime) {
            hint.with_extension(extension);
        }
        if !mime.is_empty() {
            hint.mime_type(&mime);
        }
    }

    let source = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            source,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(open_error)?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| ClipError::Unsupported("no audio track".to_owned()))?;
    let track_id = track.id;
    let parameters = track
        .codec_params
        .as_ref()
        .and_then(|parameters| parameters.audio())
        .ok_or_else(|| ClipError::Unsupported("no audio codec".to_owned()))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(parameters, &AudioDecoderOptions::default())
        .map_err(open_error)?;

    // Interleaved stereo at the file's own rate.
    let mut stereo: Vec<i16> = Vec::new();
    let mut packet_samples: Vec<i16> = Vec::new();
    // Rate and channel count of the first decoded packet; the rest must match.
    let mut layout: Option<(u32, usize)> = None;
    let mut max_frames = 0usize;
    let mut truncated = false;

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            // A file cut short: play what was there, or report it below if that is nothing.
            Err(error) if stereo.is_empty() => return Err(read_error(error)),
            Err(_) => break,
        };
        if packet.track_id != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            // One damaged packet is a click, not a reason to refuse the sound.
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(error) if stereo.is_empty() => return Err(read_error(error)),
            Err(_) => break,
        };
        let rate = decoded.spec().rate();
        let channels = decoded.spec().channels().count();
        if rate == 0 || channels == 0 {
            return Err(ClipError::Malformed(
                "no sample rate or channels".to_owned(),
            ));
        }
        match layout {
            None => {
                // Before anything is sized by the rate: it is the file's claim.
                if !(MIN_CLIP_RATE..=MAX_CLIP_RATE).contains(&rate) {
                    return Err(ClipError::Unsupported(format!(
                        "a sample rate of {rate} Hz (supported: {MIN_CLIP_RATE} to \
                         {MAX_CLIP_RATE} Hz)"
                    )));
                }
                layout = Some((rate, channels));
                let limit = u128::from(rate) * cap.duration().as_nanos() / 1_000_000_000;
                max_frames = usize::try_from(limit).unwrap_or(usize::MAX);
            }
            Some(first) if first != (rate, channels) => {
                return Err(ClipError::Unsupported(
                    "the sample rate or channel count changes mid-file".to_owned(),
                ));
            }
            Some(_) => {}
        }

        packet_samples.clear();
        decoded.copy_to_vec_interleaved(&mut packet_samples);
        if channels == 1 {
            stereo.extend(packet_samples.iter().flat_map(|&sample| [sample, sample]));
        } else if downmix && channels > 2 {
            stereo.extend(packet_samples.chunks_exact(channels).flat_map(|frame| {
                let sum: i32 = frame.iter().map(|&sample| i32::from(sample)).sum();
                // The average of i16 samples fits an i16.
                let average = (sum / channels as i32) as i16;
                [average, average]
            }));
        } else {
            stereo.extend(
                packet_samples
                    .chunks_exact(channels)
                    .flat_map(|frame| [frame[0], frame[1]]),
            );
        }
        if stereo.len() / 2 > max_frames {
            match cap {
                LengthCap::Refuse(_) => return Err(ClipError::TooLong),
                LengthCap::Truncate(_) => {
                    stereo.truncate(max_frames.saturating_mul(2));
                    truncated = true;
                    break;
                }
            }
        }
    }

    let Some((rate, channels)) = layout else {
        return Err(ClipError::Empty);
    };
    let channels = u16::try_from(channels).unwrap_or(u16::MAX);
    if stereo.is_empty() {
        return Err(ClipError::Empty);
    }
    if rate == SAMPLE_RATE {
        return Ok(Decoded {
            clip: Clip::from_stereo(stereo),
            channels,
            truncated,
        });
    }
    let mut resampler = Resampler::new(rate, SAMPLE_RATE, 2)
        .map_err(|error| ClipError::Unsupported(error.to_string()))?;
    let frames_out = stereo.len() as u64 / 2 * u64::from(SAMPLE_RATE) / u64::from(rate);
    let mut out = Vec::with_capacity(usize::try_from(frames_out).unwrap_or(0) * 2 + 2);
    resampler.process(&stereo, &mut out);
    resampler.flush(&mut out);
    let clip = Clip::from_stereo(out);
    if clip.is_empty() {
        // Never `Ok` with nothing to play: the caller would wait for a clip of no length.
        return Err(ClipError::Empty);
    }
    Ok(Decoded {
        clip,
        channels,
        truncated,
    })
}

/// An error from recognising the file or setting up its decoder.
fn open_error(error: SymphoniaError) -> ClipError {
    match error {
        SymphoniaError::DecodeError(reason) | SymphoniaError::LimitError(reason) => {
            ClipError::Malformed(reason.to_owned())
        }
        other => ClipError::Unsupported(other.to_string()),
    }
}

/// An error from reading or decoding before any audio came out.
fn read_error(error: SymphoniaError) -> ClipError {
    match error {
        SymphoniaError::Unsupported(feature) => ClipError::Unsupported(feature.to_owned()),
        // The file ends before its first audio packet.
        SymphoniaError::IoError(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
            ClipError::Empty
        }
        other => ClipError::Malformed(other.to_string()),
    }
}

/// The most recently used decoded clips, by a caller-chosen key (the engine's callers use
/// the sound's id). Inserting beyond the capacity, or beyond the byte budget, drops the clips
/// that were used longest ago.
#[derive(Debug)]
pub struct ClipCache {
    capacity: usize,
    /// The most bytes of audio kept ([`Clip::byte_len`]); the newest clip always stays.
    max_bytes: usize,
    /// The bytes of audio the entries hold.
    bytes: usize,
    /// Most recently used first.
    entries: VecDeque<(String, Clip)>,
}

impl ClipCache {
    /// A cache of at most `capacity` clips (at least one), with no byte budget.
    pub fn new(capacity: usize) -> Self {
        Self::with_budget(capacity, usize::MAX)
    }

    /// A cache of at most `capacity` clips (at least one) holding at most `max_bytes` of
    /// audio, except that the clip stored last always stays.
    pub fn with_budget(capacity: usize, max_bytes: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            max_bytes,
            bytes: 0,
            entries: VecDeque::with_capacity(capacity),
        }
    }

    /// The clip stored under `key`, which this marks as just used.
    pub fn get(&mut self, key: &str) -> Option<Clip> {
        let index = self.entries.iter().position(|(stored, _)| stored == key)?;
        let entry = self.entries.remove(index)?;
        let clip = entry.1.clone();
        self.entries.push_front(entry);
        Some(clip)
    }

    /// Whether a clip is stored under `key`. Not a use: the entry keeps its age.
    pub fn contains(&self, key: &str) -> bool {
        self.entries.iter().any(|(stored, _)| stored == key)
    }

    /// Store `clip` under `key` as the most recently used entry, replacing what was there.
    /// Then, while over the capacity or the byte budget, the least recently used clip is
    /// dropped (never the one just stored).
    pub fn insert(&mut self, key: impl Into<String>, clip: Clip) {
        let key = key.into();
        self.remove(&key);
        self.bytes = self.bytes.saturating_add(clip.byte_len());
        self.entries.push_front((key, clip));
        while self.entries.len() > 1
            && (self.entries.len() > self.capacity || self.bytes > self.max_bytes)
        {
            if let Some((_, dropped)) = self.entries.pop_back() {
                self.bytes = self.bytes.saturating_sub(dropped.byte_len());
            }
        }
    }

    /// Drop the clip stored under `key`, if any; whether there was one.
    pub fn remove(&mut self, key: &str) -> bool {
        let Some(index) = self.entries.iter().position(|(stored, _)| stored == key) else {
            return false;
        };
        if let Some((_, clip)) = self.entries.remove(index) {
            self.bytes = self.bytes.saturating_sub(clip.byte_len());
        }
        true
    }

    /// The bytes of audio stored.
    pub fn byte_len(&self) -> usize {
        self.bytes
    }

    /// Number of clips stored.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the cache is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The most clips the cache holds.
    pub fn capacity(&self) -> usize {
        self.capacity
    }
}
