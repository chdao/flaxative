//! The self-test against real H.264 streams and scripted encoders (#888).

use super::*;

/// Writes the self-test's frames at `FLUXER_SELFTEST_DUMP=<path>:<w>x<h>@<fps>` as raw I420
/// (the research note's calibration of [`SOFTWARE_PSNR`] and the fixtures come from it).
#[test]
#[ignore = "a tool: dumps the pattern for calibration"]
fn dump_pattern() {
    let Ok(spec) = std::env::var("FLUXER_SELFTEST_DUMP") else {
        return;
    };
    let (path, size) = spec.rsplit_once(':').expect("<path>:<w>x<h>@<fps>");
    let (wh, fps) = size.split_once('@').expect("@fps");
    let (w, h) = wh.split_once('x').expect("wxh");
    let (w, h, fps): (u32, u32, u32) =
        (w.parse().unwrap(), h.parse().unwrap(), fps.parse().unwrap());
    let pattern = DetailPattern::new(w, h);
    let mut out = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    for (n, (timestamp, ..)) in plan(fps).iter().enumerate() {
        let frame = pattern.frame(n, *timestamp);
        let flaxative_video::FrameData::I420 { y, u, v, .. } = &frame.data else {
            unreachable!()
        };
        use std::io::Write;
        out.write_all(y).unwrap();
        out.write_all(u).unwrap();
        out.write_all(v).unwrap();
    }
}

use std::sync::{Arc, Mutex};

use crate::h264_check::tests::fixture_units;
use crate::rtc::pre_encoded::UnitEncoder;

/// The detailed fixtures' plan: 256x144 at 30 fps and 300 kbit/s
/// (`tools/h264-fixtures/make-selftest.sh`: x264 encoding [`DetailPattern`] frame by frame
/// as the self-test's [`plan`] lays them out).
const CONFIG: EncoderConfig = EncoderConfig {
    width: 256,
    height: 144,
    fps: 30,
    bitrate_bps: 300_000,
};

/// At the target bitrate in both phases (the half-rate phase given the bits a frame-rate
/// aware rate control gives it).
const GOOD: &[u8] = include_bytes!("../../tests/fixtures/h264/selftest-good.h264");
/// The #888 defect: the encoder budgets per configured frame, so at half the frame rate it
/// produces half the bitrate.
const FRAME_RATE_BLIND: &[u8] = include_bytes!("../../tests/fixtures/h264/selftest-cfr.h264");
/// Far under the target all along: blocky.
const STARVED: &[u8] = include_bytes!("../../tests/fixtures/h264/selftest-starved.h264");

fn ffmpeg() -> Decoder {
    Arc::new(|units: &[&[u8]]| {
        flaxative_media_playback::h264::decode_annex_b(units).map_err(|error| error.to_string())
    })
}

/// How a replaying encoder departs from its stream.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Twist {
    None,
    /// Holds the first two frames back, then gives them (a hardware pipeline).
    Delay,
    /// Every unit comes as late as a slow encoder's: 60 ms per frame.
    Slow,
    OpenError,
    Hang,
    Panic,
    /// Gives nothing at all.
    Silent,
}

/// An encoder replaying a real stream of the plan, one access unit per frame, each with the
/// timestamp of the frame it encodes.
fn replaying(
    stream: &'static [u8],
    twist: Twist,
    rates: Arc<Mutex<Vec<(u32, u32)>>>,
) -> EncoderFactory {
    struct Replay {
        units: Vec<(Vec<u8>, bool)>,
        next: usize,
        held: Vec<EncodedUnit>,
        twist: Twist,
        rates: Arc<Mutex<Vec<(u32, u32)>>>,
    }
    impl UnitEncoder for Replay {
        fn encode(
            &mut self,
            frame: &VideoFrame,
            _keyframe: bool,
        ) -> Result<Vec<EncodedUnit>, String> {
            match self.twist {
                Twist::Hang => std::thread::sleep(Duration::from_secs(60)),
                Twist::Panic => panic!("driver crash"),
                Twist::Slow => std::thread::sleep(Duration::from_millis(60)),
                Twist::Silent => return Ok(Vec::new()),
                _ => {}
            }
            let n = self.next;
            self.next += 1;
            let Some((data, keyframe)) = self.units.get(n).cloned() else {
                return Ok(Vec::new());
            };
            let unit = EncodedUnit {
                data,
                keyframe,
                timestamp_us: frame.timestamp_us,
                width: frame.width,
                height: frame.height,
            };
            if self.twist == Twist::Delay {
                self.held.push(unit);
                if self.held.len() > 2 {
                    return Ok(vec![self.held.remove(0)]);
                }
                return Ok(Vec::new());
            }
            Ok(vec![unit])
        }
        fn set_rate(&mut self, bitrate_bps: u32, fps: u32) -> Result<(), String> {
            self.rates.lock().unwrap().push((bitrate_bps, fps));
            Ok(())
        }
        fn drain(&mut self) -> Result<Vec<EncodedUnit>, String> {
            Ok(std::mem::take(&mut self.held))
        }
    }
    Arc::new(move |_config| {
        if twist == Twist::OpenError {
            return Err("MF_E_TRANSFORM_TYPE_NOT_SET".to_owned());
        }
        Ok(Box::new(Replay {
            units: fixture_units(stream),
            next: 0,
            held: Vec::new(),
            twist,
            rates: rates.clone(),
        }) as Box<dyn UnitEncoder>)
    })
}

fn run_twist(stream: &'static [u8], twist: Twist) -> Verdict {
    run(
        replaying(stream, twist, Arc::new(Mutex::new(Vec::new()))),
        CONFIG,
        ffmpeg(),
        TIMEOUT,
    )
}

fn checks(verdict: &Verdict) -> Vec<&str> {
    verdict.failures.iter().map(Failure::check).collect()
}

/// Prints what the self-test measures on a stream (`FLUXER_SELFTEST_STREAM=<file>`): the
/// research note's numbers.
#[test]
#[ignore = "a tool: measures a stream"]
fn measure_stream() {
    let Ok(path) = std::env::var("FLUXER_SELFTEST_STREAM") else {
        return;
    };
    let stream: &'static [u8] = Box::leak(std::fs::read(path).unwrap().into_boxed_slice());
    let verdict = run_twist(stream, Twist::None);
    println!("{}", crate::hwenc::report::verdict_line(&verdict));
}

#[test]
fn a_good_stream_passes_with_its_numbers() {
    for twist in [Twist::None, Twist::Delay] {
        let verdict = run_twist(GOOD, twist);
        assert!(verdict.passed(), "{twist:?}: {}", verdict.summary());
        let m = &verdict.measurement;
        assert!(m.psnr_db.unwrap() > psnr_floor(CONFIG), "{m:?}");
        assert!(m.fps.unwrap() > 30.0, "{m:?}");
        assert!(
            m.keyframe_ms.is_some() && m.first_output_ms.is_some(),
            "{m:?}"
        );
        assert_eq!(m.frames_in, plan(30).len());
        assert_eq!(m.units_out, plan(30).len());
    }
}

/// #888's regression test: a stream that undershoots its bitrate (blocky) fails, whatever
/// else it gets right.
#[test]
fn a_blocky_stream_under_its_bitrate_fails() {
    let verdict = run_twist(FRAME_RATE_BLIND, Twist::None);
    assert!(!verdict.passed());
    assert!(
        verdict.failures.iter().any(|failure| matches!(
            failure,
            Failure::Bitrate {
                phase: "half frame rate",
                ..
            }
        )),
        "{}",
        verdict.summary()
    );
    let starved = run_twist(STARVED, Twist::None);
    let failed = checks(&starved);
    assert!(failed.contains(&"bitrate"), "{failed:?}");
    assert!(failed.contains(&"quality"), "{}", starved.summary());
}

#[test]
fn the_half_rate_phase_is_announced_to_the_encoder() {
    let rates = Arc::new(Mutex::new(Vec::new()));
    let _ = run(
        replaying(GOOD, Twist::None, rates.clone()),
        CONFIG,
        ffmpeg(),
        TIMEOUT,
    );
    assert_eq!(*rates.lock().unwrap(), [(300_000, 15)]);
}

#[test]
fn errors_hangs_slowness_and_silence_fail() {
    assert_eq!(
        checks(&run_twist(GOOD, Twist::OpenError)),
        ["encoder-error"]
    );
    assert_eq!(checks(&run_twist(GOOD, Twist::Panic)), ["encoder-error"]);
    assert_eq!(checks(&run_twist(GOOD, Twist::Silent)), ["frame-count"]);
    let slow = run_twist(GOOD, Twist::Slow);
    assert!(checks(&slow).contains(&"throughput"), "{}", slow.summary());
    let started = Instant::now();
    let hung = run(
        replaying(GOOD, Twist::Hang, Arc::new(Mutex::new(Vec::new()))),
        CONFIG,
        ffmpeg(),
        Duration::from_millis(200),
    );
    assert_eq!(checks(&hung), ["stuck"]);
    // Bounded: well under the 60 s the encoder sleeps.
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_stream_for_another_size_fails() {
    let verdict = run(
        replaying(GOOD, Twist::None, Arc::new(Mutex::new(Vec::new()))),
        EncoderConfig {
            width: 320,
            height: 180,
            ..CONFIG
        },
        ffmpeg(),
        TIMEOUT,
    );
    assert_eq!(checks(&verdict), ["resolution"]);
}

fn measurement() -> Measurement {
    Measurement {
        config: Some(CONFIG),
        open_ms: Some(50),
        first_output_ms: Some(20),
        fps: Some(200.0),
        bitrate_a: Some(300_000),
        bitrate_b: Some(290_000),
        psnr_db: Some(40.0),
        keyframe_ms: Some(10),
        ..Measurement::default()
    }
}

#[test]
fn judge_names_every_failed_measure() {
    assert!(judge(&measurement(), CONFIG).is_empty());
    let failed = |change: &dyn Fn(&mut Measurement)| {
        let mut m = measurement();
        change(&mut m);
        judge(&m, CONFIG)
            .iter()
            .map(|failure| failure.check().to_owned())
            .collect::<Vec<_>>()
    };
    // The band: 80 % and 120 % pass, beyond fails; both phases.
    assert!(failed(&|m| m.bitrate_a = Some(240_000)).is_empty());
    assert!(failed(&|m| m.bitrate_a = Some(360_000)).is_empty());
    assert_eq!(failed(&|m| m.bitrate_a = Some(230_000)), ["bitrate"]);
    assert_eq!(failed(&|m| m.bitrate_b = Some(370_000)), ["bitrate"]);
    assert_eq!(failed(&|m| m.bitrate_b = None), ["bitrate"]);
    assert_eq!(failed(&|m| m.psnr_db = Some(10.0)), ["quality"]);
    assert_eq!(failed(&|m| m.psnr_db = None), ["quality"]);
    assert_eq!(failed(&|m| m.fps = Some(28.0)), ["throughput"]);
    assert_eq!(
        failed(&|m| m.first_output_ms = Some(1500)),
        ["first-output"]
    );
    assert_eq!(failed(&|m| m.keyframe_ms = None), ["keyframe-latency"]);
    assert_eq!(failed(&|m| m.keyframe_ms = Some(400)), ["keyframe-latency"]);
}

#[test]
fn the_psnr_floor_rises_with_bits_per_pixel_and_size() {
    let at = |width, height, fps, bitrate_bps| {
        psnr_floor(EncoderConfig {
            width,
            height,
            fps,
            bitrate_bps,
        })
    };
    let hd = at(1920, 1080, 60, 6_000_000);
    assert!(at(1920, 1080, 60, 12_000_000) > hd + 5.0);
    assert!(at(1920, 1080, 60, 3_000_000) < hd - 5.0);
    // The x264 calibration at these points, minus the margin (research note).
    assert!((hd - (22.45 - PSNR_MARGIN_DB)).abs() < 1.0, "{hd}");
    let qhd = at(2560, 1440, 60, 6_000_000);
    assert!((qhd - (18.05 - PSNR_MARGIN_DB)).abs() < 1.0, "{qhd}");
}

#[test]
fn the_plan_is_warm_up_a_full_second_and_a_half_rate_second() {
    let frames = plan(60);
    assert_eq!(frames.len(), 30 + 60 + 30);
    assert_eq!(
        frames.iter().filter(|f| f.1).count(),
        2,
        "first frame and one request"
    );
    assert_eq!(frames.iter().position(|f| f.1 && f.2 == 1), Some(60));
    let phase = |p| frames.iter().filter(|f| f.2 == p).count();
    assert_eq!((phase(0), phase(1), phase(2)), (30, 60, 30));
    // Phase A lasts a second, phase B too, at half the rate.
    let a: Vec<i64> = frames.iter().filter(|f| f.2 == 1).map(|f| f.0).collect();
    let b: Vec<i64> = frames.iter().filter(|f| f.2 == 2).map(|f| f.0).collect();
    assert_eq!(a[1] - a[0], 16_666);
    assert_eq!(b[1] - b[0], 33_332);
    assert_eq!(b[0] - a[0], 999_960);
}
