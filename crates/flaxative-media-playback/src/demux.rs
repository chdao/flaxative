//! The container: opening it through the custom I/O, choosing the streams, reading packets
//! and seeking.

use std::ffi::CStr;
use std::sync::Arc;
use std::time::Duration;

use rsmpeg::avcodec::{AVCodecParameters, AVPacket};
use rsmpeg::avformat::{AVFormatContextInput, AVIOContextContainer};
use rsmpeg::ffi;

use crate::avio::{IoState, io_context};
use crate::error::{PlaybackError, av_error};
use crate::source::ByteSource;

/// One stream the player decodes.
pub(crate) struct Stream {
    pub(crate) index: i32,
    pub(crate) time_base: ffi::AVRational,
    pub(crate) params: AVCodecParameters,
}

/// An open container.
pub(crate) struct Demuxer {
    input: AVFormatContextInput,
    pub(crate) video: Option<Stream>,
    pub(crate) audio: Option<Stream>,
    pub(crate) duration: Option<Duration>,
    /// The container's start time, in microseconds (`AV_TIME_BASE`).
    start_us: i64,
    /// The byte source's length, when it knows it.
    len: Option<u64>,
}

/// What a failed read means.
pub(crate) enum ReadError {
    /// The player is stopping.
    Stopped,
    /// The byte source failed (its error kind).
    Io(String),
    /// The container is corrupt.
    Corrupt(String),
}

/// The name FFmpeg gives a codec (`"h264"`, `"vp9"`, …).
pub(crate) fn codec_name(id: ffi::AVCodecID) -> String {
    // SAFETY: `avcodec_get_name` returns a static string for any id.
    unsafe { CStr::from_ptr(ffi::avcodec_get_name(id)) }
        .to_string_lossy()
        .into_owned()
}

fn copy_params(par: *const ffi::AVCodecParameters) -> AVCodecParameters {
    let mut params = AVCodecParameters::new();
    // SAFETY: `par` belongs to an open stream; the copy is owned by `params`.
    unsafe { ffi::avcodec_parameters_copy(params.as_mut_ptr(), par) };
    params
}

/// The latest media time the player represents: `i64::MAX` microseconds (about 292,000
/// years). Timestamps and time bases come from the file, so a crafted one can name any time;
/// clamping here keeps every later addition, `as_micros` conversion and clock step in range.
pub(crate) const MAX_MEDIA_TIME: Duration = Duration::from_micros(i64::MAX as u64);

/// Converts a timestamp to a duration, `None` when it is unset.
pub(crate) fn to_duration(ts: i64, time_base: ffi::AVRational) -> Option<Duration> {
    if ts == ffi::AV_NOPTS_VALUE || time_base.den == 0 {
        return None;
    }
    let seconds = ts as f64 * f64::from(time_base.num) / f64::from(time_base.den);
    seconds.is_finite().then(|| {
        Duration::try_from_secs_f64(seconds.max(0.0))
            .map_or(MAX_MEDIA_TIME, |d| d.min(MAX_MEDIA_TIME))
    })
}

impl Demuxer {
    /// Opens the container and picks the best video and audio streams.
    pub(crate) fn open(
        source: Arc<dyn ByteSource>,
        io: Arc<IoState>,
    ) -> Result<Demuxer, PlaybackError> {
        let len = source.len();
        let custom = io_context(source, io.clone());
        let input =
            match AVFormatContextInput::from_io_context(AVIOContextContainer::Custom(custom)) {
                Ok(input) => input,
                Err(e) => {
                    if let Some(kind) = io.take_error() {
                        return Err(PlaybackError::Io(kind));
                    }
                    let code = e.raw_error().unwrap_or(ffi::AVERROR_INVALIDDATA);
                    return Err(PlaybackError::Open(av_error(code)));
                }
            };
        let ctx = input.as_ptr();
        let pick = |kind: ffi::AVMediaType| -> Option<Stream> {
            // SAFETY: `ctx` is open; a negative answer means no such stream.
            let index = unsafe {
                ffi::av_find_best_stream(ctx as *mut _, kind, -1, -1, std::ptr::null_mut(), 0)
            };
            if index < 0 {
                return None;
            }
            // SAFETY: `index` is a valid stream index of `ctx`.
            let stream = unsafe { &**(*ctx).streams.add(index as usize) };
            if stream.disposition & ffi::AV_DISPOSITION_ATTACHED_PIC as i32 != 0 {
                return None;
            }
            Some(Stream {
                index,
                time_base: stream.time_base,
                params: copy_params(stream.codecpar),
            })
        };
        let video = pick(ffi::AVMEDIA_TYPE_VIDEO);
        let audio = pick(ffi::AVMEDIA_TYPE_AUDIO);
        // SAFETY: `ctx` is open.
        let (duration, start) = unsafe { ((*ctx).duration, (*ctx).start_time) };
        let micro = ffi::AVRational {
            num: 1,
            den: ffi::AV_TIME_BASE as i32,
        };
        Ok(Demuxer {
            duration: to_duration(duration, micro).filter(|d| !d.is_zero()),
            start_us: if start == ffi::AV_NOPTS_VALUE {
                0
            } else {
                start
            },
            input,
            video,
            audio,
            len,
        })
    }

    /// Whether the index of a played stream names data past the end of the source: a file
    /// cut short whose index is whole (a faststart MP4's `moov`, Matroska's cues), which
    /// reads as a clean end otherwise.
    fn index_past_the_end(&self) -> bool {
        let Some(len) = self.len.and_then(|len| i64::try_from(len).ok()) else {
            return false;
        };
        let ctx = self.input.as_ptr();
        [&self.video, &self.audio]
            .into_iter()
            .flatten()
            .any(|stream| {
                // SAFETY: `stream.index` is a stream of the open `ctx`; the entries are read
                // before any other call on it.
                unsafe {
                    let st = *(*ctx).streams.add(stream.index as usize);
                    let count = ffi::avformat_index_get_entries_count(st);
                    (0..count).any(|i| {
                        let entry = ffi::avformat_index_get_entry(st, i);
                        !entry.is_null()
                            && (*entry).pos.saturating_add(i64::from((*entry).size())) > len
                    })
                }
            })
    }

    /// The media time of a timestamp in `time_base`: relative to the container's start.
    pub(crate) fn media_time(&self, ts: i64, time_base: ffi::AVRational) -> Option<Duration> {
        Some(to_duration(ts, time_base)?.saturating_sub(self.start()))
    }

    /// The container's start: media time zero.
    pub(crate) fn start(&self) -> Duration {
        Duration::from_micros(self.start_us.max(0) as u64)
    }

    /// The next packet, `Ok(None)` at the end.
    pub(crate) fn read(&mut self, io: &IoState) -> Result<Option<AVPacket>, ReadError> {
        match self.input.read_packet() {
            Ok(None) if self.index_past_the_end() => {
                Err(ReadError::Corrupt("the file is cut short".into()))
            }
            Ok(packet) => Ok(packet),
            Err(e) => {
                if io.stop.load(std::sync::atomic::Ordering::SeqCst) {
                    return Err(ReadError::Stopped);
                }
                if let Some(kind) = io.take_error() {
                    return Err(ReadError::Io(kind));
                }
                let code = e.raw_error().unwrap_or(ffi::AVERROR_INVALIDDATA);
                if code == ffi::AVERROR_EXIT {
                    Err(ReadError::Stopped)
                } else {
                    Err(ReadError::Corrupt(av_error(code)))
                }
            }
        }
    }

    /// Seeks to the keyframe at or before `to`.
    pub(crate) fn seek(&mut self, to: Duration) -> Result<(), String> {
        let ts = i64::try_from(to.as_micros())
            .unwrap_or(i64::MAX / 2)
            .saturating_add(self.start_us);
        self.input
            .seek(-1, ts, ffi::AVSEEK_FLAG_BACKWARD as i32)
            .map_err(|e| e.raw_error().map_or_else(|| e.to_string(), av_error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rational(num: i32, den: i32) -> ffi::AVRational {
        ffi::AVRational { num, den }
    }

    #[test]
    fn to_duration_never_panics_and_stays_in_range() {
        // (timestamp, time base, expected)
        let cases = [
            (ffi::AV_NOPTS_VALUE, rational(1, 1000), None),
            (1_000, rational(1, 0), None),
            (0, rational(1, 1000), Some(Duration::ZERO)),
            (1_500, rational(1, 1000), Some(Duration::from_millis(1_500))),
            (-5, rational(1, 1000), Some(Duration::ZERO)),
            // A crafted Matroska file: 64-bit cluster timecodes with a TimestampScale
            // truncated to a numerator above the denominator.
            (i64::MAX, rational(4, 1), Some(MAX_MEDIA_TIME)),
            (i64::MAX, rational(i32::MAX, 1), Some(MAX_MEDIA_TIME)),
            (i64::MIN + 1, rational(i32::MAX, 1), Some(Duration::ZERO)),
            (i64::MAX, rational(1, 1), Some(MAX_MEDIA_TIME)),
        ];
        for (ts, tb, expected) in cases {
            assert_eq!(
                to_duration(ts, tb),
                expected,
                "ts {ts}, tb {}/{}",
                tb.num,
                tb.den
            );
        }
    }

    #[test]
    fn the_largest_media_time_survives_the_arithmetic_downstream() {
        let max = MAX_MEDIA_TIME;
        assert!(i64::try_from(max.as_micros()).is_ok());
        let _ = max + Duration::from_secs(3600);
        let _ = max + Duration::from_secs(3600).mul_f64(4.0);
    }
}
