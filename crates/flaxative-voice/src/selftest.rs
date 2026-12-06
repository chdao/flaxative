//! The self-test of a hardware encoder (#229, rebuilt for #888): run in the background before
//! the encoder is used at a resolution class, and by `--check-hardware-encoder`.
//!
//! The previous test encoded six frames of flat colour bars and accepted a stream that
//! decoded to them "within a mean difference of 12" and whose total size was within a wide
//! margin of the bitrate: a stream at a fraction of its rate, blocky, passed (#888). This one
//! measures what a viewer sees, at the share's real size, frame rate and bitrate:
//!
//! 1. **Warm-up**, half a second of frames at the full rate, the first an IDR.
//! 2. **Phase A**, one second at the full rate; a keyframe is asked for half-way.
//! 3. **Phase B**, one second at half the frame rate, announced to the encoder as WebRTC's
//!    rate request would be (`set_rate`): the encoder's rate control must keep the bitrate
//!    (`flaxative_mf::rate::encoder_bitrate`).
//!
//! The frames are [`pattern::DetailPattern`]'s (scrolling text and a moving picture, hard to
//! encode), fed as fast as the encoder takes them. Measured ([`Measurement`]): the time to
//! open, to the first output, the sustained frame rate, the bitrate produced in each phase
//! against the target, the luma PSNR of the decoded stream from the requested keyframe, and
//! how long that keyframe took. [`judge`] turns them into failures ([`Failure`]); any failure
//! means the encoder is not used. The stream must also pass `h264_check::check_stream`
//! (parameter sets, Baseline, level, an IDR exactly where asked).
//!
//! The PSNR floor ([`psnr_floor`]) is derived from the software encoder at the same bitrate:
//! x264 (Baseline, zerolatency, CBR) on this pattern, measured at the bits per pixel of the
//! share sizes (`docs/superpowers/research/2026-11-21-windows-hardware-encoder.md`), minus a
//! margin. OpenH264, what Windows users get from WebRTC today, does no better than x264 at
//! these settings, so an encoder under the floor is worse than what it would replace.
#![cfg_attr(not(all(windows, feature = "mf-encoder")), allow(dead_code))]

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use flaxative_video::VideoFrame;

use crate::h264_check::{self, CheckFailure, Expected, StreamReport, Unit};
use crate::rtc::pre_encoded::{EncodedUnit, EncoderConfig, EncoderFactory};

pub mod pattern;

use pattern::{DetailPattern, luma_psnr};

/// The bound of one self-test: opening, encoding about two seconds of frames, decoding.
pub const TIMEOUT: Duration = Duration::from_secs(20);

/// Decoded pictures the PSNR is measured on, from the requested keyframe.
pub const PSNR_FRAMES: usize = 20;

/// The produced bitrate must be within these fractions of the target, in each phase.
pub const BITRATE_BAND: (f64, f64) = (0.80, 1.20);

/// The sustained frame rate must reach this fraction of the share's.
pub const MIN_FPS_RATIO: f64 = 0.95;

/// The first output may take this long.
pub const MAX_FIRST_OUTPUT_MS: u64 = 1000;

/// The requested keyframe must come out within this long of the frame it was asked on.
pub const MAX_KEYFRAME_MS: u64 = 200;

/// Decodes Annex B access units in software (FFmpeg's H.264 decoder in the application).
pub type Decoder = Arc<dyn Fn(&[&[u8]]) -> Result<Vec<VideoFrame>, String> + Send + Sync>;

/// What a self-test measured; `None` where it did not get that far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Measurement {
    pub config: Option<EncoderConfig>,
    pub open_ms: Option<u64>,
    pub first_output_ms: Option<u64>,
    /// Frames per second the encoder took at the full rate (warm-up and phase A).
    pub fps: Option<f64>,
    /// Bitrate produced in phase A and phase B, bit/s.
    pub bitrate_a: Option<u64>,
    pub bitrate_b: Option<u64>,
    /// Mean luma PSNR of [`PSNR_FRAMES`] decoded pictures from the requested keyframe, dB.
    pub psnr_db: Option<f64>,
    /// From the encode call of the frame the keyframe was asked on to the keyframe's output.
    pub keyframe_ms: Option<u64>,
    pub frames_in: usize,
    pub units_out: usize,
    pub stream: Option<StreamReport>,
    /// How the encoder runs (`UnitEncoder::describe`).
    pub encoder: String,
    pub total_ms: u64,
}

/// Why an encoder failed its self-test; [`Failure::check`] names the check.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    /// Did not open, errored or panicked.
    Encoder(String),
    /// Did not finish within [`TIMEOUT`] (stuck in the driver): left behind.
    Timeout {
        after_ms: u64,
    },
    /// The stream is malformed or not what the share announces.
    Stream(CheckFailure),
    /// The software decoder refused it.
    Decode(String),
    /// Produced bitrate outside [`BITRATE_BAND`] of the target.
    Bitrate {
        phase: &'static str,
        produced: u64,
        target: u32,
    },
    /// The picture is worse than the software encoder's at the same bitrate.
    Quality {
        psnr_db: f64,
        floor_db: f64,
    },
    /// Cannot keep up with the share's frame rate.
    Throughput {
        fps: f64,
        needed: f64,
    },
    FirstOutput {
        ms: u64,
    },
    KeyframeLatency {
        ms: u64,
    },
    /// A failure the self-test reported from its child process (`hwenc`'s isolation): its
    /// check's name and its text.
    Isolated {
        check: String,
        text: String,
    },
    /// The child process running the self-test died (#888): its exit status and the last
    /// lines it wrote (the encoder step it was at, an exception).
    Crashed {
        status: String,
        last: String,
    },
}

impl Failure {
    /// A short name for the logs and the diagnostic.
    #[must_use]
    pub fn check(&self) -> &str {
        match self {
            Self::Encoder(_) => "encoder-error",
            Self::Timeout { .. } => "stuck",
            Self::Stream(failure) => failure.check(),
            Self::Decode(_) => "decode",
            Self::Bitrate { .. } => "bitrate",
            Self::Quality { .. } => "quality",
            Self::Throughput { .. } => "throughput",
            Self::FirstOutput { .. } => "first-output",
            Self::KeyframeLatency { .. } => "keyframe-latency",
            Self::Isolated { check, .. } => check,
            Self::Crashed { .. } => "crashed",
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Encoder(error) => write!(f, "encoder error: {error}"),
            Self::Timeout { after_ms } => write!(f, "stuck: no answer after {after_ms} ms"),
            Self::Isolated { text, .. } => f.write_str(text),
            Self::Crashed { status, last } => {
                write!(f, "crashed: the self-test's process ended ({status})")?;
                if !last.is_empty() {
                    write!(f, "; last: {last}")?;
                }
                Ok(())
            }
            Self::Stream(failure) => write!(f, "{}: {failure}", failure.check()),
            Self::Decode(error) => write!(f, "decode: {error}"),
            Self::Bitrate {
                phase,
                produced,
                target,
            } => write!(
                f,
                "bitrate: {phase} produced {} kbit/s for a target of {} kbit/s ({:.0} %)",
                (produced + 500) / 1000,
                (target + 500) / 1000,
                *produced as f64 * 100.0 / f64::from((*target).max(1))
            ),
            Self::Quality { psnr_db, floor_db } => write!(
                f,
                "quality: PSNR {psnr_db:.1} dB, the software encoder's floor is {floor_db:.1} dB"
            ),
            Self::Throughput { fps, needed } => {
                write!(f, "throughput: {fps:.1} fps sustained, {needed:.1} needed")
            }
            Self::FirstOutput { ms } => {
                write!(f, "first-output: {ms} ms (at most {MAX_FIRST_OUTPUT_MS})")
            }
            Self::KeyframeLatency { ms } => {
                write!(f, "keyframe-latency: {ms} ms (at most {MAX_KEYFRAME_MS})")
            }
        }
    }
}

/// The outcome: passed when there is no failure.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Verdict {
    pub measurement: Measurement,
    pub failures: Vec<Failure>,
}

impl Verdict {
    #[must_use]
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }

    fn failed(measurement: Measurement, failure: Failure) -> Self {
        Self {
            measurement,
            failures: vec![failure],
        }
    }

    /// One line for the log: the failures, or "passed".
    #[must_use]
    pub fn summary(&self) -> String {
        if self.passed() {
            "passed".to_owned()
        } else {
            self.failures
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        }
    }
}

/// The resolution class of `config`: the lowest level of Table A-1 for its size and frame
/// rate (0 beyond the table).
#[must_use]
pub fn class(config: EncoderConfig) -> u8 {
    h264_check::minimum_level_idc(config.width, config.height, f64::from(config.fps), 0, false)
}

/// Bits per pixel per frame of `config`.
#[must_use]
pub fn bits_per_pixel(config: EncoderConfig) -> f64 {
    f64::from(config.bitrate_bps)
        / (f64::from(config.width) * f64::from(config.height) * f64::from(config.fps.max(1)))
}

/// Software x264 (Baseline, `-preset veryfast -tune zerolatency`, VBV-capped at the target
/// with half a second of buffer) on [`DetailPattern`], luma PSNR, fitted over nine sizes and
/// bitrates from 256x144 to 2560x1440 (research note, residuals under 1.6 dB):
/// `PSNR ≈ A + B·log2(bits per pixel per frame) + C·log2(pixels)`.
pub const SOFTWARE_PSNR: (f64, f64, f64) = (28.63, 6.77, 1.10);

/// How far under the software encoder's PSNR a hardware encoder may be: hardware encoders are
/// tuned for speed, x264 is a little better than OpenH264, and the fit is within 1.6 dB.
pub const PSNR_MARGIN_DB: f64 = 3.0;

/// What software reaches at `config` on the pattern ([`SOFTWARE_PSNR`]), dB.
#[must_use]
pub fn software_psnr(config: EncoderConfig) -> f64 {
    let (a, b, c) = SOFTWARE_PSNR;
    let bpp = bits_per_pixel(config).max(1e-6);
    let pixels = (f64::from(config.width) * f64::from(config.height)).max(1.0);
    a + b * bpp.log2() + c * pixels.log2()
}

/// The lowest acceptable luma PSNR at `config`: [`software_psnr`] minus [`PSNR_MARGIN_DB`].
#[must_use]
pub fn psnr_floor(config: EncoderConfig) -> f64 {
    software_psnr(config) - PSNR_MARGIN_DB
}

/// The failures of a measurement (pure: the #888 regression tests call it directly).
#[must_use]
pub fn judge(measurement: &Measurement, config: EncoderConfig) -> Vec<Failure> {
    let mut failures = Vec::new();
    let target = config.bitrate_bps;
    let band = |produced: u64| {
        let ratio = produced as f64 / f64::from(target.max(1));
        (BITRATE_BAND.0..=BITRATE_BAND.1).contains(&ratio)
    };
    for (phase, produced) in [
        ("full frame rate", measurement.bitrate_a),
        ("half frame rate", measurement.bitrate_b),
    ] {
        match produced {
            Some(produced) if band(produced) => {}
            Some(produced) => failures.push(Failure::Bitrate {
                phase,
                produced,
                target,
            }),
            None => failures.push(Failure::Bitrate {
                phase,
                produced: 0,
                target,
            }),
        }
    }
    let floor = psnr_floor(config);
    match measurement.psnr_db {
        Some(psnr) if psnr >= floor => {}
        Some(psnr) => failures.push(Failure::Quality {
            psnr_db: psnr,
            floor_db: floor,
        }),
        None => failures.push(Failure::Quality {
            psnr_db: 0.0,
            floor_db: floor,
        }),
    }
    let needed = f64::from(config.fps) * MIN_FPS_RATIO;
    match measurement.fps {
        Some(fps) if fps >= needed => {}
        fps => failures.push(Failure::Throughput {
            fps: fps.unwrap_or(0.0),
            needed,
        }),
    }
    match measurement.first_output_ms {
        Some(ms) if ms <= MAX_FIRST_OUTPUT_MS => {}
        ms => failures.push(Failure::FirstOutput {
            ms: ms.unwrap_or(u64::MAX),
        }),
    }
    match measurement.keyframe_ms {
        Some(ms) if ms <= MAX_KEYFRAME_MS => {}
        ms => failures.push(Failure::KeyframeLatency {
            ms: ms.unwrap_or(u64::MAX),
        }),
    }
    failures
}

fn ms(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// The frame plan of a self-test at `fps`: per frame, its timestamp (µs), whether a keyframe
/// is asked for, its phase (0 warm-up, 1 A, 2 B); and where phase B starts.
#[must_use]
pub fn plan(fps: u32) -> Vec<(i64, bool, u8)> {
    let fps = fps.max(2) as usize;
    let interval = 1_000_000 / fps as i64;
    let mut frames = Vec::new();
    let warm_up = fps / 2;
    for n in 0..warm_up {
        frames.push((n as i64 * interval, n == 0, 0));
    }
    let a_start = warm_up as i64 * interval;
    for n in 0..fps {
        frames.push((a_start + n as i64 * interval, n == fps / 2, 1));
    }
    let b_start = a_start + fps as i64 * interval;
    for n in 0..fps / 2 {
        frames.push((b_start + n as i64 * 2 * interval, false, 2));
    }
    frames
}

/// The test itself, on the calling thread.
fn test(factory: &EncoderFactory, config: EncoderConfig, decode: &Decoder) -> Verdict {
    let started = Instant::now();
    let mut m = Measurement {
        config: Some(config),
        ..Measurement::default()
    };
    let finish = |mut m: Measurement, failure: Failure| {
        m.total_ms = ms(started.elapsed());
        Verdict::failed(m, failure)
    };
    let pattern = DetailPattern::new(config.width, config.height);
    let frames = plan(config.fps);
    // Frames are made one at a time (at 1440p the whole plan would take 660 MB) and the
    // clock only counts the encoder's calls.
    let picture = |n: usize| pattern.frame(n, frames[n].0);
    let opening = Instant::now();
    let mut encoder = match factory(config) {
        Ok(encoder) => encoder,
        Err(error) => return finish(m, Failure::Encoder(format!("did not open: {error}"))),
    };
    m.open_ms = Some(ms(opening.elapsed()));
    m.encoder = encoder.describe();
    let mut units: Vec<(EncodedUnit, Instant)> = Vec::new();
    let encoding = Instant::now();
    // Time spent in the encoder's calls, and frames, at the full rate.
    let mut busy = Duration::ZERO;
    let mut full_rate_frames = 0usize;
    let mut keyframe_asked: Option<(i64, Instant)> = None;
    for (n, (timestamp, keyframe, phase)) in frames.iter().enumerate() {
        let frame = picture(n);
        // Phase B starts: announced as WebRTC's rate request would.
        if *phase == 2
            && n > 0
            && frames[n - 1].2 != 2
            && let Err(error) = encoder.set_rate(config.bitrate_bps, (config.fps / 2).max(1))
        {
            return finish(m, Failure::Encoder(format!("rate change: {error}")));
        }
        let asked = Instant::now();
        if *keyframe && *phase == 1 {
            keyframe_asked = Some((*timestamp, asked));
        }
        match encoder.encode(&frame, *keyframe) {
            Ok(out) => {
                let now = Instant::now();
                if *phase != 2 {
                    busy += now - asked;
                    full_rate_frames += 1;
                }
                if m.first_output_ms.is_none() && !out.is_empty() {
                    m.first_output_ms = Some(ms(now - encoding));
                }
                units.extend(out.into_iter().map(|unit| (unit, now)));
            }
            Err(error) => return finish(m, Failure::Encoder(error)),
        }
        m.frames_in += 1;
    }
    match encoder.drain() {
        Ok(out) => {
            let now = Instant::now();
            units.extend(out.into_iter().map(|unit| (unit, now)));
        }
        Err(error) => return finish(m, Failure::Encoder(error)),
    }
    drop(encoder);
    m.units_out = units.len();
    if full_rate_frames > 0 {
        // A replayed or instant encoder takes no measurable time: as fast as can be.
        let seconds = busy.as_secs_f64().max(1e-6);
        m.fps = Some(full_rate_frames as f64 / seconds);
    }
    // Bytes per phase, by the timestamp each unit carries.
    let phase_of = |timestamp: i64| {
        frames
            .iter()
            .find(|(t, ..)| *t == timestamp)
            .map(|(.., phase)| *phase)
    };
    let mut bytes = [0u64; 3];
    for (unit, _) in &units {
        if let Some(phase) = phase_of(unit.timestamp_us) {
            bytes[usize::from(phase)] += unit.data.len() as u64;
        }
    }
    m.bitrate_a = Some(bytes[1] * 8);
    m.bitrate_b = Some(bytes[2] * 8);
    if let Some((timestamp, asked)) = keyframe_asked {
        m.keyframe_ms = units
            .iter()
            .find(|(unit, _)| unit.keyframe && unit.timestamp_us >= timestamp)
            .map(|(_, at)| ms(at.saturating_duration_since(asked)));
    }
    if m.first_output_ms.is_none() && !units.is_empty() {
        m.first_output_ms = Some(ms(units[0].1 - encoding));
    }

    // The stream's syntax, profile, level and keyframes.
    let keyframe_index = frames.iter().position(|(_, k, phase)| *k && *phase == 1);
    let expected = Expected {
        width: config.width,
        height: config.height,
        fps: config.fps,
        bitrate_bps: config.bitrate_bps,
        frames: frames.len(),
        keyframes: keyframe_index.into_iter().collect(),
    };
    let views: Vec<Unit<'_>> = units
        .iter()
        .map(|(unit, _)| Unit {
            data: &unit.data,
            keyframe: unit.keyframe,
        })
        .collect();
    match h264_check::check_stream(&views, &expected) {
        Ok(report) => m.stream = Some(report),
        Err(failure) => return finish(m, Failure::Stream(failure)),
    }

    // The picture, from the requested keyframe (where it came: up to two frames late).
    let keyframe_unit = keyframe_index.and_then(|asked| {
        units
            .iter()
            .enumerate()
            .skip(asked)
            .find(|(_, (unit, _))| unit.keyframe)
            .map(|(index, _)| index)
    });
    if let Some(start) = keyframe_unit {
        let window: Vec<&[u8]> = units
            .iter()
            .skip(start)
            .take(PSNR_FRAMES)
            .map(|(unit, _)| unit.data.as_slice())
            .collect();
        let decoded = match decode(&window) {
            Ok(decoded) => decoded,
            Err(error) => return finish(m, Failure::Decode(error)),
        };
        let scores: Vec<f64> = decoded
            .iter()
            .zip(units.iter().skip(start))
            .filter_map(|(picture, (unit, _))| {
                let n = frames.iter().position(|(t, ..)| *t == unit.timestamp_us)?;
                luma_psnr(picture, &self_picture(&pattern, &frames, n))
            })
            .collect();
        if scores.len() + 2 < window.len().min(PSNR_FRAMES) {
            return finish(
                m,
                Failure::Decode(format!(
                    "{} of {} pictures decoded",
                    scores.len(),
                    window.len()
                )),
            );
        }
        if !scores.is_empty() {
            m.psnr_db = Some(scores.iter().sum::<f64>() / scores.len() as f64);
        }
    }
    m.total_ms = ms(started.elapsed());
    let failures = judge(&m, config);
    Verdict {
        measurement: m,
        failures,
    }
}

/// Pattern frame `n` of the plan `frames`.
fn self_picture(pattern: &DetailPattern, frames: &[(i64, bool, u8)], n: usize) -> VideoFrame {
    pattern.frame(n, frames[n].0)
}

/// Runs the self-test of `factory` at `config` on its own thread, waiting at most `timeout`.
/// A test still running then is left to finish on its own (its encoder may be hung in the
/// driver) and counts as stuck.
#[must_use]
pub fn run(
    factory: EncoderFactory,
    config: EncoderConfig,
    decode: Decoder,
    timeout: Duration,
) -> Verdict {
    let started = Instant::now();
    let (done, result) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("fluxer-encoder-selftest".to_owned())
        .spawn(move || {
            let _ = done.send(test(&factory, config, &decode));
        });
    let measurement = Measurement {
        config: Some(config),
        ..Measurement::default()
    };
    if let Err(error) = spawned {
        return Verdict::failed(
            measurement,
            Failure::Encoder(format!("no thread for the self-test: {error}")),
        );
    }
    match result.recv_timeout(timeout) {
        Ok(verdict) => verdict,
        Err(mpsc::RecvTimeoutError::Disconnected) => Verdict::failed(
            Measurement {
                total_ms: ms(started.elapsed()),
                ..measurement
            },
            Failure::Encoder("the self-test panicked".to_owned()),
        ),
        Err(mpsc::RecvTimeoutError::Timeout) => Verdict::failed(
            Measurement {
                total_ms: ms(started.elapsed()),
                ..measurement
            },
            Failure::Timeout {
                after_ms: ms(timeout),
            },
        ),
    }
}

#[cfg(test)]
mod tests;
