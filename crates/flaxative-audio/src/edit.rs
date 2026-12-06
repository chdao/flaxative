//! Preparing a sound file for upload: its outline for the trimmer's waveform and the chosen
//! range as a WAV file (the fork's `voice/components/EntranceSoundTrimmerModal.tsx`,
//! `AudioWaveform.tsx`'s `computePeaks` and `utils/AudioWavEncode.ts`'s
//! `encodeAudioBufferSliceToWav`).
//!
//! Both decode the file as [`clip::decode`](crate::clip::decode) does, up to
//! [`MAX_CLIP_BYTES`](crate::clip::MAX_CLIP_BYTES), but without its 30 s cap: a long file is
//! what the trimmer cuts down, so it is not refused. Only its first [`MAX_EDIT_DURATION`]
//! is decoded, though (#410; the original has no cap): a low-rate file of a few MiB can
//! hold hours, which would decode to gigabytes of 48 kHz stereo. The rest of a longer file
//! is left out, and [`SoundOutline::truncated`] says so. The file is the user's own pick,
//! not server data, but the same rules hold: nothing here panics on it.

use std::ops::Range;
use std::time::Duration;

use crate::clip::{self, ClipError, Decoded, LengthCap};
use crate::frame::SAMPLE_RATE;

/// How much of a sound file [`outline`] and [`trim_to_wav`] decode: its first 10 minutes
/// (at most 110 MiB of 48 kHz stereo).
pub const MAX_EDIT_DURATION: Duration = Duration::from_secs(10 * 60);

/// Size of the RIFF/WAVE header [`trim_to_wav`] writes.
const WAV_HEADER_BYTES: usize = 44;

/// What the trimmer draws of a sound.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundOutline {
    /// How long the sound plays.
    pub duration: Duration,
    /// The source file's channel count.
    pub channels: u16,
    /// The loudest absolute sample of each bucket, 0..=1, with the channels averaged (as
    /// `computePeaks`, which keeps the lowest and highest of the average; the waveform is
    /// drawn symmetric, so one value is enough).
    pub peaks: Vec<f32>,
    /// The file is longer than [`MAX_EDIT_DURATION`]: `duration` and `peaks` are those of
    /// its first [`MAX_EDIT_DURATION`], the only part [`trim_to_wav`] can cut from.
    pub truncated: bool,
}

/// The outline of a sound file in `buckets` parts of its duration (at least one), as
/// `computePeaks`: each of `floor(frames / buckets)` frames, the last one also holding what
/// is left over. A sound shorter than `buckets` frames fills one bucket per frame and leaves
/// the rest silent. The channels are averaged, all of them.
///
/// Only the first [`MAX_EDIT_DURATION`] of a longer file is outlined.
///
/// `content_type` is only a hint, as for [`clip::decode`](crate::clip::decode).
pub fn outline(
    bytes: &[u8],
    content_type: Option<&str>,
    buckets: usize,
) -> Result<SoundOutline, ClipError> {
    let Decoded {
        clip,
        channels,
        truncated,
    } = clip::decode_capped(
        bytes,
        content_type,
        LengthCap::Truncate(MAX_EDIT_DURATION),
        true,
    )?;
    let buckets = buckets.max(1);
    let frames = clip.samples().as_chunks::<2>().0;
    let mut peaks = vec![0.0f32; buckets];
    // `computePeaks`: `floor(len / buckets)` frames per bucket (at least one), the last
    // bucket also taking the remainder.
    let per_bucket = (frames.len() / buckets).max(1);
    for (index, frame) in frames.iter().enumerate() {
        let bucket = (index / per_bucket).min(buckets - 1);
        let average = (i32::from(frame[0]) + i32::from(frame[1])) as f32 / 2.0;
        let peak = (average.abs() / 32_768.0).min(1.0);
        if let Some(slot) = peaks.get_mut(bucket)
            && peak > *slot
        {
            *slot = peak;
        }
    }
    Ok(SoundOutline {
        duration: clip.duration(),
        channels,
        peaks,
        truncated,
    })
}

/// `range` of a sound file as a WAV file: RIFF/WAVE, PCM 16-bit, 48 kHz, as the original's
/// `encodeAudioBufferSliceToWav`. Stereo (the first two channels), or one channel when
/// `mono` is set (the entrance trimmer's `downmixToMono`: the average of all the channels)
/// or the source has one channel.
///
/// The range is clamped to the sound (as the original's `clamp`): a start past the end, or
/// an end at or before the start, leaves nothing, which is [`ClipError::Empty`]. Only the
/// first [`MAX_EDIT_DURATION`] of a longer file is decoded, so a range beyond it is clamped
/// the same way.
pub fn trim_to_wav(
    bytes: &[u8],
    content_type: Option<&str>,
    range: Range<Duration>,
    mono: bool,
) -> Result<Vec<u8>, ClipError> {
    let Decoded { clip, channels, .. } = clip::decode_capped(
        bytes,
        content_type,
        LengthCap::Truncate(MAX_EDIT_DURATION),
        mono,
    )?;
    let frames = clip.samples().as_chunks::<2>().0;
    let start = frame_at(range.start).min(frames.len());
    let end = frame_at(range.end).clamp(start, frames.len());
    if start == end {
        return Err(ClipError::Empty);
    }
    let slice = &frames[start..end];
    let out_channels: u16 = if mono || channels == 1 { 1 } else { 2 };

    let data_bytes = slice.len() * usize::from(out_channels) * 2;
    let mut file = Vec::with_capacity(WAV_HEADER_BYTES + data_bytes);
    write_header(&mut file, out_channels, data_bytes);
    if out_channels == 1 {
        for frame in slice {
            // The average of two i16 fits an i16.
            let sample = ((i32::from(frame[0]) + i32::from(frame[1])) / 2) as i16;
            file.extend_from_slice(&sample.to_le_bytes());
        }
    } else {
        for frame in slice {
            file.extend_from_slice(&frame[0].to_le_bytes());
            file.extend_from_slice(&frame[1].to_le_bytes());
        }
    }
    Ok(file)
}

/// The 48 kHz frame `at` falls in (the original's `Math.floor(seconds * sampleRate)`).
fn frame_at(at: Duration) -> usize {
    let frame = at.as_nanos() * u128::from(SAMPLE_RATE) / 1_000_000_000;
    usize::try_from(frame).unwrap_or(usize::MAX)
}

/// The 44-byte RIFF/WAVE header of 48 kHz 16-bit PCM with `data_bytes` of samples.
fn write_header(file: &mut Vec<u8>, channels: u16, data_bytes: usize) {
    const BYTES_PER_SAMPLE: u16 = 2;
    // Decoding stops at 10 minutes, far below what a WAV can say (about 6 hours of 48 kHz
    // stereo); the sizes would saturate rather than wrap.
    let data = u32::try_from(data_bytes).unwrap_or(u32::MAX);
    let block_align = channels * BYTES_PER_SAMPLE;
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&data.saturating_add(36).to_le_bytes());
    file.extend_from_slice(b"WAVE");
    file.extend_from_slice(b"fmt ");
    file.extend_from_slice(&16u32.to_le_bytes());
    file.extend_from_slice(&1u16.to_le_bytes()); // PCM
    file.extend_from_slice(&channels.to_le_bytes());
    file.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    file.extend_from_slice(&(SAMPLE_RATE * u32::from(block_align)).to_le_bytes());
    file.extend_from_slice(&block_align.to_le_bytes());
    file.extend_from_slice(&(BYTES_PER_SAMPLE * 8).to_le_bytes());
    file.extend_from_slice(b"data");
    file.extend_from_slice(&data.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    /// A 16-bit PCM WAV file around `frames` (one `Vec` of samples per frame).
    fn wav(rate: u32, frames: &[Vec<i16>]) -> Vec<u8> {
        let channels = frames.first().map_or(1, Vec::len) as u16;
        let pcm: Vec<u8> = frames
            .iter()
            .flatten()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        let block = channels * 2;
        let mut file = Vec::new();
        file.extend_from_slice(b"RIFF");
        file.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
        file.extend_from_slice(b"WAVEfmt ");
        file.extend_from_slice(&16u32.to_le_bytes());
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&channels.to_le_bytes());
        file.extend_from_slice(&rate.to_le_bytes());
        file.extend_from_slice(&(rate * u32::from(block)).to_le_bytes());
        file.extend_from_slice(&block.to_le_bytes());
        file.extend_from_slice(&16u16.to_le_bytes());
        file.extend_from_slice(b"data");
        file.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
        file.extend_from_slice(&pcm);
        file
    }

    /// One second of 48 kHz stereo whose left sample is the frame index modulo 10 000 and
    /// whose right sample is its negative: every frame can be told where it came from.
    fn ramp() -> Vec<u8> {
        let frames: Vec<Vec<i16>> = (0..48_000)
            .map(|n| {
                let value = (n % 10_000) as i16;
                vec![value, -value]
            })
            .collect();
        wav(48_000, &frames)
    }

    fn u16_at(file: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([file[at], file[at + 1]])
    }

    fn u32_at(file: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([file[at], file[at + 1], file[at + 2], file[at + 3]])
    }

    /// The samples of a WAV file this module wrote.
    fn pcm(file: &[u8]) -> Vec<i16> {
        file[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i16::from_le_bytes(*pair))
            .collect()
    }

    #[test]
    fn wav_header_is_pcm16_48k() {
        let file = trim_to_wav(&ramp(), Some("audio/wav"), MS(0)..MS(100), false).unwrap();
        assert_eq!(&file[0..4], b"RIFF");
        assert_eq!(u32_at(&file, 4) as usize, file.len() - 8);
        assert_eq!(&file[8..16], b"WAVEfmt ");
        assert_eq!(u32_at(&file, 16), 16, "fmt chunk size");
        assert_eq!(u16_at(&file, 20), 1, "PCM");
        assert_eq!(u16_at(&file, 22), 2, "channels");
        assert_eq!(u32_at(&file, 24), 48_000, "sample rate");
        assert_eq!(u32_at(&file, 28), 48_000 * 4, "byte rate");
        assert_eq!(u16_at(&file, 32), 4, "block align");
        assert_eq!(u16_at(&file, 34), 16, "bits per sample");
        assert_eq!(&file[36..40], b"data");
        assert_eq!(u32_at(&file, 40) as usize, file.len() - 44);
        assert_eq!(file.len(), 44 + 4_800 * 4);
    }

    #[test]
    fn trim_keeps_only_the_range() {
        let file = trim_to_wav(&ramp(), None, MS(250)..MS(500), false).unwrap();
        let samples = pcm(&file);
        assert_eq!(samples.len(), 12_000 * 2);
        // Frame 12 000 is the first: 12 000 % 10 000 = 2 000.
        assert_eq!(&samples[..4], &[2_000, -2_000, 2_001, -2_001]);
        // Frame 23 999 is the last.
        assert_eq!(&samples[samples.len() - 2..], &[3_999, -3_999]);
    }

    #[test]
    fn mono_downmix_averages_the_channels() {
        let frames = vec![vec![1_000i16, 3_000]; 4_800];
        let file = trim_to_wav(&wav(48_000, &frames), None, MS(0)..MS(100), true).unwrap();
        assert_eq!(u16_at(&file, 22), 1, "one channel");
        assert_eq!(u32_at(&file, 28), 48_000 * 2, "byte rate");
        assert_eq!(u16_at(&file, 32), 2, "block align");
        let samples = pcm(&file);
        assert_eq!(samples.len(), 4_800);
        assert!(samples.iter().all(|&sample| sample == 2_000));
    }

    #[test]
    fn stereo_is_kept_without_mono() {
        let file = trim_to_wav(&ramp(), None, MS(0)..MS(10), false).unwrap();
        assert_eq!(u16_at(&file, 22), 2);
        let samples = pcm(&file);
        assert_eq!(samples.len(), 480 * 2);
        assert_eq!(&samples[2..6], &[1, -1, 2, -2]);

        // A mono source stays mono, as the original (`sourceChannels === 1`).
        let mono: Vec<Vec<i16>> = (0..4_800).map(|n| vec![n as i16]).collect();
        let file = trim_to_wav(&wav(48_000, &mono), None, MS(0)..MS(100), false).unwrap();
        assert_eq!(u16_at(&file, 22), 1);
        assert_eq!(pcm(&file)[..3], [0, 1, 2]);
    }

    #[test]
    fn range_is_clamped_to_the_sound() {
        let file = trim_to_wav(&ramp(), None, MS(500)..Duration::from_secs(10), false).unwrap();
        let samples = pcm(&file);
        assert_eq!(samples.len(), 24_000 * 2);
        assert_eq!(&samples[..2], &[4_000, -4_000]);
    }

    #[test]
    fn empty_range_is_an_error() {
        let sound = ramp();
        assert_eq!(
            trim_to_wav(&sound, None, MS(300)..MS(300), false),
            Err(ClipError::Empty)
        );
        assert_eq!(
            trim_to_wav(&sound, None, MS(400)..MS(300), false),
            Err(ClipError::Empty),
            "an end before the start is an empty range"
        );
        assert_eq!(
            trim_to_wav(&sound, None, MS(2_000)..MS(3_000), false),
            Err(ClipError::Empty),
            "past the end of the sound"
        );
    }

    #[test]
    fn long_source_is_trimmed_not_refused() {
        // 40 s of 8 kHz mono: longer than `clip::decode` accepts.
        let frames: Vec<Vec<i16>> = (0..8_000 * 40).map(|n| vec![(n % 100) as i16]).collect();
        let source = wav(8_000, &frames);
        assert_eq!(clip::decode(&source, None), Err(ClipError::TooLong));

        let file = trim_to_wav(&source, None, MS(30_000)..MS(35_000), true).unwrap();
        assert_eq!(pcm(&file).len(), 48_000 * 5);
        let shape = outline(&source, None, 40).unwrap();
        assert_eq!(shape.duration, Duration::from_secs(40));
        assert!(!shape.truncated);
    }

    #[test]
    fn only_the_first_ten_minutes_are_decoded() {
        // 10 minutes and 5 seconds of 8 kHz mono (9.7 MB, under the 20 MiB limit): the
        // sample is 1 000 up to 10:00, then 30 000, so anything past the cap would show.
        let cap_frames = 8_000 * 600;
        let frames: Vec<Vec<i16>> = (0..8_000 * 605)
            .map(|n| vec![if n < cap_frames { 1_000 } else { 30_000 }])
            .collect();
        let source = wav(8_000, &frames);
        assert!(source.len() < clip::MAX_CLIP_BYTES);

        let shape = outline(&source, None, 60).unwrap();
        assert!(shape.truncated);
        assert_eq!(shape.duration, MAX_EDIT_DURATION);
        assert!(
            shape.peaks.iter().all(|&peak| peak < 0.05),
            "nothing past 10:00 is outlined: {:?}",
            &shape.peaks[55..]
        );

        // A range past the cap is clamped to it, as one past the end of a shorter sound.
        let file = trim_to_wav(
            &source,
            None,
            Duration::from_secs(599)..Duration::from_secs(603),
            true,
        )
        .unwrap();
        let samples = pcm(&file);
        assert_eq!(samples.len(), 48_000);
        assert!(samples.iter().all(|&sample| sample < 2_000));
        assert_eq!(
            trim_to_wav(
                &source,
                None,
                Duration::from_secs(601)..Duration::from_secs(603),
                true
            ),
            Err(ClipError::Empty)
        );
    }

    #[test]
    fn entrance_length_mono_wav_fits_one_mib() {
        // 10 s of 44.1 kHz stereo, trimmed to the entrance limit of 5.2 s.
        let frames: Vec<Vec<i16>> = (0..44_100 * 10)
            .map(|n| vec![(n % 3_000) as i16, -((n % 3_000) as i16)])
            .collect();
        let file = trim_to_wav(&wav(44_100, &frames), None, MS(1_000)..MS(6_200), true).unwrap();
        assert_eq!(file.len(), 44 + 48_000 * 52 / 10 * 2);
        assert!(file.len() < 1_048_576);
    }

    #[test]
    fn outline_has_the_requested_buckets_and_duration() {
        // Half a second of silence, then half a second at half scale.
        let frames: Vec<Vec<i16>> = (0..48_000)
            .map(|n| {
                let sample = if n < 24_000 {
                    0
                } else if n % 2 == 0 {
                    16_384
                } else {
                    -16_384
                };
                vec![sample, sample]
            })
            .collect();
        let shape = outline(&wav(48_000, &frames), Some("audio/wav"), 300).unwrap();
        assert_eq!(shape.duration, Duration::from_secs(1));
        assert_eq!(shape.channels, 2);
        assert_eq!(shape.peaks.len(), 300);
        assert!(shape.peaks[..150].iter().all(|&peak| peak == 0.0));
        assert!(
            shape.peaks[150..]
                .iter()
                .all(|&peak| (peak - 0.5).abs() < 0.001),
            "{:?}",
            &shape.peaks[150..155]
        );
        assert!(shape.peaks.iter().all(|peak| (0.0..=1.0).contains(peak)));

        // More buckets than frames: each frame is one bucket at most, the rest are silent.
        let short = wav(48_000, &[vec![32_767, 32_767], vec![-32_768, -32_768]]);
        let shape = outline(&short, None, 4).unwrap();
        assert_eq!(shape.peaks.len(), 4);
        assert!(shape.peaks.iter().all(|peak| (0.0..=1.0).contains(peak)));
        assert_eq!(shape.peaks.iter().filter(|&&peak| peak > 0.99).count(), 2);
    }

    #[test]
    fn mono_and_outline_average_every_channel() {
        // 5.1: the original averages all six channels, not the first two (#410).
        let frames = vec![vec![600i16, 600, 0, 0, 0, 0]; 4_800];
        let source = wav(48_000, &frames);
        let file = trim_to_wav(&source, None, MS(0)..MS(100), true).unwrap();
        assert_eq!(u16_at(&file, 22), 1);
        assert!(
            pcm(&file).iter().all(|&sample| sample == 200),
            "{:?}",
            &pcm(&file)[..4]
        );
        // Without mono the first two channels are kept, as `encodeAudioBufferSliceToWav`.
        let file = trim_to_wav(&source, None, MS(0)..MS(100), false).unwrap();
        assert_eq!(u16_at(&file, 22), 2);
        assert!(pcm(&file).iter().all(|&sample| sample == 600));

        let loud = vec![vec![32_767i16; 6]; 4_800];
        let shape = outline(&wav(48_000, &loud), None, 4).unwrap();
        assert_eq!(shape.channels, 6);
        assert!(
            shape.peaks.iter().all(|&peak| peak > 0.99),
            "{:?}",
            shape.peaks
        );
        let shape = outline(&source, None, 4).unwrap();
        let expected = 200.0 / 32_768.0;
        assert!(
            shape
                .peaks
                .iter()
                .all(|&peak| (peak - expected).abs() < 1e-6),
            "{:?}",
            shape.peaks
        );
    }

    #[test]
    fn outline_buckets_as_compute_peaks() {
        // 10 frames in 4 buckets: `floor(10 / 4)` = 2 frames each, the last one taking the
        // rest (frames 6 to 9). Loud frame 6 is in the last bucket (even buckets,
        // `index × 4 / 10`, would put it in bucket 2).
        let mut frames = vec![vec![0i16, 0]; 10];
        frames[6] = vec![16_384, 16_384];
        let shape = outline(&wav(48_000, &frames), None, 4).unwrap();
        assert_eq!(shape.peaks.len(), 4);
        assert_eq!(&shape.peaks[..3], &[0.0, 0.0, 0.0]);
        assert!((shape.peaks[3] - 0.5).abs() < 1e-6, "{:?}", shape.peaks);
    }

    #[test]
    fn outline_of_garbage_is_an_error() {
        assert!(outline(b"definitely not audio", None, 10).is_err());
        assert!(outline(&[], Some("audio/mpeg"), 10).is_err());
        assert!(trim_to_wav(b"definitely not audio", None, MS(0)..MS(10), false).is_err());
    }

    #[test]
    fn trimmed_wav_decodes_back_to_the_range() {
        let file = trim_to_wav(&ramp(), None, MS(250)..MS(500), false).unwrap();
        let clip = clip::decode(&file, Some("audio/wav")).unwrap();
        assert_eq!(clip.duration(), MS(250));
        assert_eq!(clip.samples(), pcm(&file).as_slice());

        let mono = trim_to_wav(&ramp(), None, MS(250)..MS(500), true).unwrap();
        let clip = clip::decode(&mono, None).unwrap();
        assert_eq!(clip.duration(), MS(250));
        // (2 000 + -2 000) / 2 on both channels.
        assert!(clip.samples().iter().all(|&sample| sample == 0));
    }
}
