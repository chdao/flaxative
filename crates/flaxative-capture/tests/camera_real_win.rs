//! The Media Foundation camera back end on a real camera (Camera 11, spec §14): Windows only,
//! `#[ignore]`d, and skipped unless `FLUXER_CAMERA_TESTS=1`. **Run by Charles only**, never by
//! an agent or CI (the camera plan's Global Constraints):
//!
//! ```text
//! set FLUXER_CAMERA_TESTS=1
//! cargo test -p flaxative-capture --test camera_real_win -- --ignored --nocapture
//! ```
//!
//! It lists the cameras (the light must stay off), captures the default one for up to 5 s,
//! checks that a non-black frame of the size `Started` announced arrives, stops, and checks
//! that the camera can be opened again at once and delivers, three times, at alternating
//! sizes (it was released each time, #1262). Only numbers are printed: no frame is written
//! anywhere.
//!
//! (Linux's real-device test is Camera 10's `tests/camera_real.rs`; this one is separate so
//! the two tasks, built side by side, do not edit one file.)

#![cfg(windows)]

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use flaxative_capture::camera::media_foundation::{MfCamera, WindowsIo};
use flaxative_capture::camera::{CameraCapturer, CameraChoice, CameraOutput, CameraTarget};
use flaxative_video::FrameData;

fn enabled() -> bool {
    std::env::var_os("FLUXER_CAMERA_TESTS").is_some_and(|v| v == "1")
}

/// The mean of a frame's luma plane, the only thing computed from its pixels.
fn mean_luma(frame: &flaxative_video::VideoFrame) -> f64 {
    let FrameData::I420 { y, strides, .. } = &frame.data else {
        return 0.0;
    };
    let (w, h) = (frame.width as usize, frame.height as usize);
    let mut sum = 0u64;
    for row in 0..h {
        let start = row * strides[0] as usize;
        sum += y[start..start + w]
            .iter()
            .map(|&b| u64::from(b))
            .sum::<u64>();
    }
    sum as f64 / (w * h).max(1) as f64
}

#[test]
#[ignore = "needs a real camera: FLUXER_CAMERA_TESTS=1, run by Charles only"]
fn real_camera_delivers_non_black_frames_and_releases() {
    if !enabled() {
        eprintln!("skipped: FLUXER_CAMERA_TESTS=1 is not set");
        return;
    }
    let mut camera = MfCamera::<WindowsIo>::new();
    let devices = camera.list().expect("list");
    println!("{} camera(s): {:?}", devices.len(), devices);
    assert!(!devices.is_empty(), "no camera listed");

    let target = CameraTarget {
        width: 1280,
        height: 720,
        fps: 30,
    };
    let (tx, rx) = channel();
    let began = Instant::now();
    camera
        .start(
            &CameraChoice::Default,
            target,
            Box::new(move |out| {
                let _ = tx.send(out);
            }),
        )
        .expect("start");
    let mut size = None;
    let mut bright = None;
    let deadline = began + Duration::from_secs(5);
    while bright.is_none() {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left).expect("a frame within 5 s") {
            CameraOutput::Started { width, height, fps } => {
                println!("started: {width}x{height} @ {fps} fps");
                size = Some((width, height));
            }
            CameraOutput::Frame(frame) => {
                assert_eq!(Some((frame.width, frame.height)), size, "frame size");
                let mean = mean_luma(&frame);
                println!(
                    "frame after {} ms: mean luma {mean:.1}",
                    began.elapsed().as_millis()
                );
                if mean > 8.0 {
                    bright = Some(mean);
                }
            }
            other => println!("{other:?}"),
        }
    }
    let stopping = Instant::now();
    camera.stop();
    println!(
        "stopped in {} ms (the light must be off now)",
        stopping.elapsed().as_millis()
    );

    // Released: a new session opens the camera at once and delivers, each time (#1262: the
    // camera worked once, then not until the app restarted).
    for cycle in 0..3 {
        let target = if cycle % 2 == 0 {
            CameraTarget {
                width: 640,
                height: 360,
                fps: 30,
            }
        } else {
            target
        };
        let (tx, rx) = channel();
        let starting = Instant::now();
        camera
            .start(
                &CameraChoice::Default,
                target,
                Box::new(move |out| {
                    let _ = tx.send(out);
                }),
            )
            .unwrap_or_else(|e| panic!("restart {cycle} after stop: {e}"));
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(CameraOutput::Frame(_)) => break,
                Ok(_) => {}
                Err(e) => panic!("restart {cycle}: no frame within 5 s: {e:?}"),
            }
        }
        println!(
            "restart {cycle}: a frame {} ms after the start",
            starting.elapsed().as_millis()
        );
        let stopping = Instant::now();
        camera.stop();
        println!(
            "restart {cycle}: stopped in {} ms",
            stopping.elapsed().as_millis()
        );
    }
}
