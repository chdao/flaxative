//! Sound files decoded whole, for `flaxative-audio`'s clips: the soundboard and entrance
//! sounds in Ogg Opus, which its own decoder (symphonia) does not decode. The bytes come
//! through a [`ByteSource`], which may still be downloading: [`decode_clip`] hands the audio
//! out as it decodes it, so that a sound plays while its file arrives.

use std::sync::{Arc, mpsc};
use std::time::Duration;

use crate::audio::{AudioPipeline, values_in};
use crate::avio::IoState;
use crate::demux::{Demuxer, ReadError};
use crate::error::PlaybackError;
use crate::source::ByteSource;

/// Decodes the sound of `source` into 48 kHz interleaved stereo `i16`, handing each part to
/// `out` as soon as it is decoded. Returns once the whole file is decoded.
///
/// A sound longer than `max` is refused with [`PlaybackError::Unsupported`] once its first
/// `max` have gone out. A file cut short (the source failing midway, or a container that
/// ends early) is an error once part of it has gone out, so that the caller knows not to keep
/// what it got; a damaged packet is skipped, as the player does. For a `source` that does not
/// know its length yet, nothing is read from its end (a growing download is read in order).
pub fn decode_clip(
    source: Arc<dyn ByteSource>,
    max: Duration,
    out: &mut dyn FnMut(&[i16]),
) -> Result<(), PlaybackError> {
    crate::ffmpeg_ready()
        .map_err(|what| PlaybackError::Unsupported(format!("bad or missing {what}")))?;
    // Nobody listens to the player's buffering events here.
    let (events, _) = mpsc::channel();
    let io = Arc::new(IoState::new(events));
    let mut demuxer = Demuxer::open(source, Arc::clone(&io))?;
    let (index, mut pipeline) = match demuxer.audio.as_ref() {
        Some(stream) => (stream.index, AudioPipeline::open(&stream.params, 1.0)?),
        None => return Err(PlaybackError::Unsupported("no audio stream".to_owned())),
    };
    let no_time = |_| None;
    let mut trim = None;
    let limit = values_in(max);
    let mut total = 0usize;
    let mut decoded = Vec::new();
    let mut hand_out = |decoded: &[i16], total: &mut usize| -> Result<(), PlaybackError> {
        let room = limit - *total;
        let part = &decoded[..decoded.len().min(room)];
        if !part.is_empty() {
            out(part);
        }
        *total += part.len();
        if decoded.len() > room {
            return Err(PlaybackError::Unsupported(format!(
                "a sound longer than {} s",
                max.as_secs()
            )));
        }
        Ok(())
    };
    loop {
        let packet = match demuxer.read(&io) {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(ReadError::Io(kind)) => return Err(PlaybackError::Io(kind)),
            Err(ReadError::Corrupt(reason)) => return Err(PlaybackError::Decode(reason)),
            Err(ReadError::Stopped) => return Err(PlaybackError::Io("stopped".to_owned())),
        };
        if packet.stream_index != index {
            continue;
        }
        decoded.clear();
        pipeline.decode(Some(&packet), &no_time, &mut trim, &mut decoded)?;
        hand_out(&decoded, &mut total)?;
    }
    decoded.clear();
    pipeline.decode(None, &no_time, &mut trim, &mut decoded)?;
    hand_out(&decoded, &mut total)?;
    if total == 0 {
        return Err(PlaybackError::Decode("the file holds no audio".to_owned()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::{Condvar, Mutex};

    use super::*;
    use crate::source::MemorySource;

    /// A 2 s 440 Hz tone in Ogg Opus, 16 kbit/s mono (`tools/ffmpeg/make-fixtures.sh`).
    const OPUS: &[u8] = include_bytes!("../../../fixtures/media/two_seconds_opus.ogg");

    fn decode_all(source: Arc<dyn ByteSource>) -> Result<Vec<i16>, PlaybackError> {
        let mut samples = Vec::new();
        decode_clip(source, Duration::from_secs(30), &mut |part| {
            samples.extend_from_slice(part);
        })?;
        Ok(samples)
    }

    #[test]
    fn an_ogg_opus_file_decodes_to_48_khz_stereo() {
        let samples = decode_all(Arc::new(MemorySource(Arc::from(OPUS)))).expect("decoded");
        let frames = samples.len() / 2;
        // 2 s, give or take the encoder's padding.
        assert!(
            (95_000..=97_000).contains(&frames),
            "{frames} frames of 48 kHz audio"
        );
        let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        // `sine` plays at an eighth of full scale (4096).
        assert!(peak > 2_000, "the tone is there (peak {peak})");
        // Mono on both channels.
        let middle = &samples[frames..frames + 200];
        assert!(
            middle
                .as_chunks::<2>()
                .0
                .iter()
                .all(|frame| frame[0] == frame[1])
        );
    }

    #[test]
    fn a_sound_over_the_limit_is_refused_after_its_first_part() {
        let mut values = 0;
        let refused = decode_clip(
            Arc::new(MemorySource(Arc::from(OPUS))),
            Duration::from_secs(1),
            &mut |part| values += part.len(),
        );
        assert!(matches!(refused, Err(PlaybackError::Unsupported(_))));
        assert_eq!(values, 96_000);
    }

    #[test]
    fn a_file_that_is_not_media_is_refused() {
        let junk = Arc::new(MemorySource(Arc::from(&[7u8; 4096][..])));
        assert!(decode_all(junk).is_err());
    }

    /// A file whose bytes arrive bit by bit, its length unknown until the end, as a
    /// download does; and one whose download fails midway.
    struct Arriving {
        bytes: &'static [u8],
        state: Mutex<(usize, bool)>,
        grew: Condvar,
        fail_at: Option<usize>,
    }

    impl ByteSource for Arriving {
        fn len(&self) -> Option<u64> {
            let (arrived, _) = *self.state.lock().unwrap();
            (arrived == self.bytes.len()).then_some(arrived as u64)
        }

        fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
            let offset = offset as usize;
            let mut state = self.state.lock().unwrap();
            loop {
                let (arrived, failed) = *state;
                if offset < arrived {
                    let n = buf.len().min(arrived - offset);
                    buf[..n].copy_from_slice(&self.bytes[offset..offset + n]);
                    return Ok(n);
                }
                if failed {
                    return Err(io::ErrorKind::ConnectionAborted.into());
                }
                if arrived == self.bytes.len() {
                    return Ok(0);
                }
                state = self.grew.wait(state).unwrap();
            }
        }
    }

    fn arriving(fail_at: Option<usize>) -> Arc<Arriving> {
        let source = Arc::new(Arriving {
            bytes: OPUS,
            state: Mutex::new((0, false)),
            grew: Condvar::new(),
            fail_at,
        });
        let feeder = Arc::clone(&source);
        std::thread::spawn(move || {
            for end in (0..=OPUS.len()).step_by(500).chain([OPUS.len()]) {
                std::thread::sleep(Duration::from_millis(5));
                let mut state = feeder.state.lock().unwrap();
                if feeder.fail_at.is_some_and(|at| end >= at) {
                    state.1 = true;
                    feeder.grew.notify_all();
                    return;
                }
                state.0 = end;
                feeder.grew.notify_all();
            }
        });
        source
    }

    #[test]
    fn a_file_decodes_while_it_arrives() {
        let whole = decode_all(Arc::new(MemorySource(Arc::from(OPUS)))).expect("decoded");
        let streamed = decode_all(arriving(None)).expect("decoded while arriving");
        assert_eq!(streamed, whole);
    }

    #[test]
    fn a_download_that_fails_midway_is_an_error_after_its_first_part() {
        let mut values = 0;
        let failed = decode_clip(
            arriving(Some(3_000)),
            Duration::from_secs(30),
            &mut |part| values += part.len(),
        );
        assert!(failed.is_err(), "{failed:?}");
        assert!(values > 0, "what arrived was decoded first");
    }
}
