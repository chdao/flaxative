//! The V4L2 back end on a real camera (Camera 10, spec §14 "Real device, opt-in"). **Run by
//! Charles only**, with a camera plugged in:
//!
//! ```text
//! FLUXER_CAMERA_TESTS=1 cargo test -p flaxative-capture --test camera_real -- --ignored --nocapture
//! ```
//!
//! It is `#[ignore]`d, needs `FLUXER_CAMERA_TESTS=1`, and is refused by the back end itself
//! under `FLUXER_CAMERA_FORBID` (which `cargo xtask ci` sets): no agent and no CI run reaches
//! a camera through it. It prints names, sizes, rates, counts and timings, never picture data,
//! and writes no file.
#![cfg(target_os = "linux")]

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use flaxative_capture::camera::v4l2::V4l2Camera;
use flaxative_capture::camera::{CameraCapturer, CameraChoice, CameraOutput, CameraTarget};
use flaxative_video::FrameData;

fn enabled() -> bool {
    std::env::var_os("FLUXER_CAMERA_TESTS").is_some_and(|v| v == "1")
}

#[test]
#[ignore = "opens a real camera: FLUXER_CAMERA_TESTS=1, run by Charles only"]
fn real_camera_delivers_non_black_frames_and_releases() {
    if !enabled() {
        eprintln!("skipped: set FLUXER_CAMERA_TESTS=1");
        return;
    }
    let mut camera = V4l2Camera::new();
    let devices = camera.list().expect("list");
    eprintln!(
        "cameras: {:?}",
        devices.iter().map(|d| &d.name).collect::<Vec<_>>()
    );
    assert!(!devices.is_empty(), "no camera listed");
    let modes = camera.modes(&CameraChoice::Default).expect("modes");
    eprintln!("{} modes", modes.len());

    let (tx, rx) = channel();
    let target = CameraTarget {
        width: 1280,
        height: 720,
        fps: 30,
    };
    let asked = Instant::now();
    camera
        .start(
            &CameraChoice::Default,
            target,
            Box::new(move |out| {
                let _ = tx.send(out);
            }),
        )
        .expect("start");
    let mut first = None;
    let mut frames = 0u32;
    let mut brightness = 0.0;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(CameraOutput::Started { width, height, fps }) => {
                eprintln!("started: {width}x{height} at {fps} fps");
            }
            Ok(CameraOutput::Frame(frame)) => {
                first.get_or_insert_with(|| asked.elapsed());
                frames += 1;
                if let FrameData::I420 { y, .. } = &frame.data {
                    let sum: u64 = y.iter().step_by(16).map(|&s| u64::from(s)).sum();
                    brightness = sum as f64 / (y.len() / 16).max(1) as f64;
                }
            }
            Ok(other) => eprintln!("{other:?}"),
            Err(_) => {}
        }
    }
    let stopping = Instant::now();
    camera.stop();
    eprintln!(
        "first frame after {:?}, {frames} frames in 5 s, mean brightness {brightness:.1}, \
         stop took {:?}, {} frames dropped",
        first,
        stopping.elapsed(),
        camera.dropped_frames()
    );
    let first = first.expect("no frame within 5 s");
    assert!(first < Duration::from_secs(5));
    assert!(frames >= 20, "{frames} frames in 5 s");
    assert!(
        brightness > 16.0,
        "black frames (mean luma {brightness:.1})"
    );
    // Released: a second capturer can open it at once.
    let mut again = V4l2Camera::new();
    let (tx, rx) = channel();
    again
        .start(
            &CameraChoice::Default,
            target,
            Box::new(move |out| {
                let _ = tx.send(out);
            }),
        )
        .expect("the camera was not released by stop");
    let _ = rx.recv_timeout(Duration::from_secs(2));
    again.stop();
}
