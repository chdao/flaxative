//! The MediaFoundation path on real Windows (#888), on every Windows CI run: COM and
//! `MFStartup` on the encoder's own thread, enumeration, the codec properties, the types, a
//! synchronous transform driven frame by frame, keyframes on request, rate changes, teardown;
//! then the same under stress (sizes, a keyframe on every frame, a drop mid-stream, two
//! encoders at once, opening and closing in a loop).
//!
//! It needs an H.264 encoder transform. The CI runner has no GPU; Microsoft's software
//! encoder (`H264 Encoder MFT`, Mfh264enc.dll) is used when it is there, and the tests say so
//! and pass when there is none.
//!
//! Diagnostics (#888: this binary once ended with exit code 255 and no output): every encoder
//! step is printed to stdout, flushed, as it happens (`flaxative_mf::diag`), and a crash reporter
//! prints the exception and the step in progress to stderr, so the CI log shows how far it got
//! whatever ends the process.
#![cfg(windows)]

use std::sync::Once;
use std::time::{Duration, Instant};

use flaxative_mf::{
    Encoder, EncoderSpec, MfError, Output, Settings, TransformInfo, adapters, diag, transforms,
    windows_build,
};

/// The friendly name of Microsoft's software H.264 encoder transform.
const MICROSOFT: &str = "H264 Encoder MFT";
const WIDTH: u32 = 320;
const HEIGHT: u32 = 240;
const FPS: u32 = 30;

fn diagnostics() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        diag::install_crash_reporter();
        diag::set_trace(true);
    });
}

/// Frame `n` at `width` × `height`: a moving gradient with some grain, NV12.
fn frame_of(n: u32, width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut data = vec![0u8; w * h * 3 / 2];
    for y in 0..h {
        for x in 0..w {
            let grain = ((x * 7 + y * 13 + n as usize * 31) % 17) as u8;
            data[y * w + x] = ((x + y + n as usize * 4) % 200) as u8 + 16 + grain / 2;
        }
    }
    for i in 0..w * h / 2 {
        data[w * h + i] = 128;
    }
    data
}

fn frame(n: u32) -> Vec<u8> {
    frame_of(n, WIDTH, HEIGHT)
}

/// The software transform to use, or why there is none.
fn software() -> Option<TransformInfo> {
    let found = transforms(&[], true)
        .into_iter()
        .find(|transform| !transform.hardware);
    if found.is_none() {
        println!(
            "skipped: no software H.264 encoder transform on this machine (Windows Server \
             may have none: Microsoft documents its encoder as unsupported there)"
        );
    }
    found
}

fn spec_of(transform: &TransformInfo) -> EncoderSpec {
    EncoderSpec {
        luid: None,
        name: transform.name.clone(),
        hardware: false,
    }
}

fn settings(width: u32, height: u32) -> Settings {
    Settings {
        width,
        height,
        fps: FPS,
        bitrate_bps: 500_000,
    }
}

/// Opens `transform`; `None` (said) when it is not Microsoft's and refuses what a share needs.
fn open(transform: &TransformInfo, settings: Settings) -> Option<Encoder> {
    match Encoder::open(&spec_of(transform), settings) {
        Ok(encoder) => Some(encoder),
        // Only Microsoft's must take every setting a share needs (CBR and its bitrate);
        // another transform refusing them is what the self-test would reject too.
        Err(MfError::Refused(setting)) if transform.name != MICROSOFT => {
            println!("skipped: {} refuses the {setting}", transform.name);
            None
        }
        Err(error) => panic!("the software transform does not open: {error}"),
    }
}

/// `frames` frames through `encoder` at `width` × `height`, a keyframe where `keyframe` says.
fn run(
    encoder: &mut Encoder,
    frames: u32,
    width: u32,
    height: u32,
    keyframe: impl Fn(u32) -> bool,
) -> Vec<Output> {
    let mut outputs = Vec::new();
    for n in 0..frames {
        let time = i64::from(n) * 10_000_000 / i64::from(FPS);
        outputs.extend(
            encoder
                .encode(
                    frame_of(n, width, height),
                    time,
                    keyframe(n),
                    Duration::from_millis(500),
                )
                .expect("encodes"),
        );
    }
    outputs.extend(encoder.collect(Duration::from_millis(500)).expect("drains"));
    outputs
}

#[test]
fn the_system_is_described() {
    diagnostics();
    // None of these may fail or hang on a machine without a GPU.
    let started = Instant::now();
    let build = windows_build();
    println!("windows: {build:?}");
    assert!(build.is_some_and(|build| build.starts_with("10.0.")));
    for adapter in adapters() {
        println!(
            "adapter: {} [{:04x}:{:04x}] software={} driver={:?}",
            adapter.name, adapter.vendor, adapter.device, adapter.software, adapter.driver_version
        );
    }
    let luids: Vec<u64> = adapters().iter().map(|adapter| adapter.luid).collect();
    for transform in transforms(&luids, true) {
        println!("transform: {transform:?}");
    }
    assert!(started.elapsed() < Duration::from_secs(60));
}

#[test]
fn a_software_transform_encodes_frames_keyframes_and_rate_changes() {
    diagnostics();
    let Some(software) = software() else {
        return;
    };
    println!("using {software:?}");
    let started = Instant::now();
    let Some(mut encoder) = open(&software, settings(WIDTH, HEIGHT)) else {
        return;
    };
    let info = encoder.info().clone();
    println!("opened in {:?}: {info:?}", started.elapsed());
    assert!(
        !info.asynchronous,
        "Microsoft's software encoder is synchronous"
    );
    assert!(!info.d3d11, "no device for a software transform");

    let mut outputs = Vec::new();
    for n in 0..FPS * 2 {
        if n == FPS {
            // Half the frame rate from here: the rate arithmetic doubles the bitrate.
            encoder
                .set_rates(500_000, f64::from(FPS) / 2.0)
                .expect("rates");
        }
        let time = i64::from(n) * 10_000_000 / i64::from(FPS);
        let keyframe = n == 0 || n == FPS / 2;
        outputs.extend(
            encoder
                .encode(frame(n), time, keyframe, Duration::from_millis(500))
                .expect("encodes"),
        );
    }
    outputs.extend(encoder.collect(Duration::from_millis(500)).expect("drains"));
    drop(encoder);
    assert!(
        outputs.len() >= (FPS * 2 - 4) as usize,
        "{} outputs for {} frames",
        outputs.len(),
        FPS * 2
    );
    let times: Vec<(i64, bool)> = outputs
        .iter()
        .map(|output| (output.time_hns, output.clean_point))
        .collect();
    println!("outputs (time, clean point): {times:?}");
    assert!(outputs[0].clean_point, "the first output is a keyframe");
    if software.name != MICROSOFT {
        // Another software transform (Wine's, when this runs there): it ran, which is what
        // this test is for off Microsoft's; its keyframes are its own business.
        println!("not Microsoft's encoder: keyframe on request not checked");
        return;
    }
    // The keyframe asked for half-way comes out promptly: at its own frame or within the two
    // after it. Microsoft's software encoder makes it one frame late (seen on the Windows CI
    // runner: asked at frame 15, made at 16), which a viewer waiting for a keyframe cannot
    // tell from on time.
    let frame_hns = 10_000_000 / i64::from(FPS);
    // Computed as the loop computes a frame's time (333 333 × 15 is not 5 000 000).
    let half = i64::from(FPS / 2) * 10_000_000 / i64::from(FPS);
    assert!(
        outputs.iter().any(|output| output.time_hns == half),
        "the requested frame came out"
    );
    assert!(
        outputs
            .iter()
            .any(|output| output.clean_point
                && (half..=half + 2 * frame_hns).contains(&output.time_hns)),
        "keyframe on request"
    );
    let bytes: usize = outputs.iter().map(|output| output.data.len()).sum();
    println!("{} outputs, {bytes} bytes", outputs.len());
    assert!(bytes > 0);
    // Teardown is bounded: the drop above returned.
    assert!(started.elapsed() < Duration::from_secs(60));
}

/// Other sizes (1080p, sizes that are not whole macroblocks, QCIF); a keyframe asked on
/// every frame; rate changes in a row.
#[test]
fn sizes_keyframes_and_rate_changes_under_stress() {
    diagnostics();
    let Some(software) = software() else {
        return;
    };
    for (width, height) in [(1920, 1080), (1366, 768), (642, 362), (176, 144)] {
        println!("size {width}x{height}");
        let Some(mut encoder) = open(&software, settings(width, height)) else {
            return;
        };
        let outputs = run(&mut encoder, 12, width, height, |_| true);
        for n in 0..6 {
            encoder
                .set_rates(250_000 + n * 100_000, f64::from(FPS - n * 4))
                .expect("rates");
        }
        let more = run(&mut encoder, 6, width, height, |n| n % 2 == 0);
        drop(encoder);
        println!("{width}x{height}: {} outputs", outputs.len() + more.len());
        assert!(!outputs.is_empty(), "{width}x{height}");
    }
}

/// Dropped mid-stream with frames inside, two at once, and opened and closed in a loop: no
/// crash, no hang, every close within its bound.
#[test]
fn drops_mid_stream_two_at_once_and_open_close_loops() {
    diagnostics();
    let Some(software) = software() else {
        return;
    };
    let started = Instant::now();
    for round in 0..10 {
        let Some(mut encoder) = open(&software, settings(WIDTH, HEIGHT)) else {
            return;
        };
        for n in 0..round {
            let _ = encoder
                .encode(frame(n), i64::from(n) * 333_333, n == 0, Duration::ZERO)
                .expect("encodes");
        }
        drop(encoder);
    }
    let both: Vec<_> = (0..2)
        .map(|which| {
            let software = software.clone();
            std::thread::spawn(move || {
                let width = WIDTH + which * 16;
                let Some(mut encoder) = open(&software, settings(width, HEIGHT)) else {
                    return 0;
                };
                run(&mut encoder, 20, width, HEIGHT, |n| n % 7 == 0).len()
            })
        })
        .collect();
    for thread in both {
        let _ = thread.join().expect("no panic");
    }
    assert!(started.elapsed() < Duration::from_secs(120));
}

#[test]
fn a_missing_transform_is_reported_not_hung() {
    diagnostics();
    let started = Instant::now();
    let error = Encoder::open(
        &EncoderSpec {
            luid: None,
            name: "no such encoder".to_owned(),
            hardware: false,
        },
        settings(WIDTH, HEIGHT),
    )
    .unwrap_err();
    println!("{error}");
    assert!(started.elapsed() < flaxative_mf::bounds::OPEN + Duration::from_secs(1));
}
