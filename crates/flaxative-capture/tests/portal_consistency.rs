//! Capture-side consistency (#589): the Wayland path of the `desktop` backend (libwebrtc's
//! portal capturer, its PipeWire stream and frame queue, and this crate's BGRA → I420
//! conversion) fed by a synthetic PipeWire source whose frame `n` is one solid colour
//! (`flaxative_video::check::SolidSequence`). Every frame the capturer delivers is checked: all
//! of its bands must show the same colour, and its top strip must never be black.
//!
//! It needs the stand-in portal and the private PipeWire daemon of
//! `tools/capture-consistency/run.sh`, which runs it; nothing here touches a real screen.
//! Without `FLUXER_PORTAL_CONSISTENCY=1` it does nothing.
//!
//! ```text
//! tools/capture-consistency/run.sh 3840 2160 144 --target 1920x1080@60 --seconds 20
//! ```
//!
//! Environment (set by the script): `FLUXER_PORTAL_TARGET` (`1920x1080@60`),
//! `FLUXER_PORTAL_SECONDS`, `FLUXER_PORTAL_EXPECT_CLEAN=1` to fail on any mixed frame.
//!
//! `FLUXER_PORTAL_ROWS=1` (set by `run.sh --dmabuf` without `--chain`): the source is a
//! `RowCounter` (every row names its frame) and every row of every frame is read
//! ([`read_rows`]). A frame counts as mixed when its rows do not all carry one counter, and
//! as banded when any of its rows is black: rows the source never finished drawing, the black
//! band of #589.
#![cfg(target_os = "linux")]

use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

use flaxative_capture::{
    CaptureOutput, CaptureTarget, DesktopScreenCapturer, ScreenCapturer, SourceChoice,
};
use flaxative_video::check::{Band, RowRead, check_sequence_frame, read_rows};

fn target() -> CaptureTarget {
    let spec = std::env::var("FLUXER_PORTAL_TARGET").unwrap_or_else(|_| "1920x1080@60".into());
    let (size, fps) = spec.split_once('@').expect("WxH@fps");
    let (w, h) = size.split_once('x').expect("WxH@fps");
    CaptureTarget {
        max_width: w.parse().expect("width"),
        max_height: h.parse().expect("height"),
        fps: fps.parse().expect("fps"),
    }
}

#[test]
#[ignore = "needs tools/capture-consistency/run.sh (a stand-in portal and PipeWire source)"]
fn every_captured_frame_is_one_picture() {
    if std::env::var("FLUXER_PORTAL_CONSISTENCY").as_deref() != Ok("1") {
        eprintln!("skipped: FLUXER_PORTAL_CONSISTENCY is not 1");
        return;
    }
    let seconds: u64 = std::env::var("FLUXER_PORTAL_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(10);
    let target = target();
    let mut capturer = DesktopScreenCapturer::new().expect("a Wayland session (run.sh sets one)");
    let (tx, rx) = channel();
    capturer
        .start(
            &SourceChoice::SystemPicker,
            target,
            Box::new(move |out| {
                let _ = tx.send(out);
            }),
        )
        .expect("capture starts");

    let rows_mode = std::env::var("FLUXER_PORTAL_ROWS").as_deref() == Ok("1");
    let (mut frames, mut unreadable, mut mixed, mut black_top) = (0u64, 0u64, 0u64, 0u64);
    let mut banded = 0u64;
    let mut row_examples = Vec::new();
    let mut sizes = std::collections::BTreeSet::new();
    let mut deadline = Instant::now() + Duration::from_secs(30);
    let mut started = false;
    let mut examples = Vec::new();
    while let Ok(out) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        let frame = match out {
            CaptureOutput::Frame(frame) => frame,
            CaptureOutput::Ended(reason) => panic!("capture ended: {reason:?}"),
            other => {
                eprintln!("capture: {other:?}");
                continue;
            }
        };
        if !started {
            started = true;
            deadline = Instant::now() + Duration::from_secs(seconds);
        }
        frames += 1;
        sizes.insert((frame.width, frame.height));
        if rows_mode {
            let Some(rows) = read_rows(&frame) else {
                unreadable += 1;
                continue;
            };
            let has_black = rows.rows.contains(&RowRead::Black);
            if has_black {
                banded += 1;
            }
            if rows.black_top() {
                black_top += 1;
            }
            if rows.whole().is_none() {
                mixed += 1;
                if row_examples.len() < 8 {
                    row_examples.push(rows.describe());
                }
            }
            continue;
        }
        let Some(verdict) = check_sequence_frame(&frame) else {
            unreadable += 1;
            continue;
        };
        if verdict.black_top() {
            black_top += 1;
        }
        if !verdict.consistent() {
            mixed += 1;
            if examples.len() < 8 {
                examples.push(verdict.bands.clone());
                if std::env::var("FLUXER_PORTAL_DUMP").is_ok() {
                    dump(&frame);
                }
            }
        }
    }
    capturer.stop();
    let rows = |bands: &Vec<Band>| {
        bands
            .iter()
            .map(|b| match b {
                Band::Colour(c) => char::from(b'0' + *c as u8),
                Band::Black => 'K',
                Band::Other => '?',
            })
            .collect::<String>()
    };
    for rows in &row_examples {
        eprintln!("mixed frame, rows: {rows}");
    }
    for bands in &examples {
        eprintln!("mixed frame, bands top to bottom: {}", rows(bands));
    }
    eprintln!(
        "CAPTURE_CONSISTENCY target={}x{}@{} frames={frames} unreadable={unreadable} \
         inconsistent={mixed} black_top={black_top} banded={banded} sizes={sizes:?}",
        target.max_width, target.max_height, target.fps
    );
    assert!(frames > 0, "no frame was captured");
    if std::env::var("FLUXER_PORTAL_EXPECT_CLEAN").as_deref() == Ok("1") {
        assert_eq!(
            (mixed, black_top, banded),
            (0, 0, 0),
            "frames mixed from two pictures, or with black rows"
        );
    }
}

/// Debug: the mean Y, U, V of each tenth of the frame, and of each tenth of its columns in
/// the first band that is not uniform.
fn dump(frame: &flaxative_video::VideoFrame) {
    let flaxative_video::FrameData::I420 { y, u, v, strides } = &frame.data else {
        return;
    };
    let (w, h) = (frame.width as usize, frame.height as usize);
    let mut line = String::new();
    for band in 0..10 {
        let (top, bottom) = (band * h / 10, (band + 1) * h / 10);
        let mut s = [0u64; 3];
        let mut n = 0u64;
        for row in (top..bottom).step_by(4) {
            for col in (0..w).step_by(8) {
                s[0] += u64::from(y[row * strides[0] as usize + col]);
                s[1] += u64::from(u[row / 2 * strides[1] as usize + col / 2]);
                s[2] += u64::from(v[row / 2 * strides[2] as usize + col / 2]);
                n += 1;
            }
        }
        line += &format!(" [{} {} {}]", s[0] / n, s[1] / n, s[2] / n);
    }
    eprintln!("  band yuv:{line}");
    // Row-by-row luma down column w/2, run-length encoded.
    let mut runs: Vec<(u8, usize)> = Vec::new();
    for row in 0..h {
        let l = y[row * strides[0] as usize + w / 2];
        match runs.last_mut() {
            Some((value, count)) if value.abs_diff(l) <= 3 => *count += 1,
            _ => runs.push((l, 1)),
        }
    }
    eprintln!("  centre column runs (luma x rows): {runs:?}");
    let row = h / 20;
    let mut runs: Vec<(u8, usize)> = Vec::new();
    for col in 0..w {
        let l = y[row * strides[0] as usize + col];
        match runs.last_mut() {
            Some((value, count)) if value.abs_diff(l) <= 3 => *count += 1,
            _ => runs.push((l, 1)),
        }
    }
    eprintln!("  row {row} runs (luma x cols): {runs:?}");
}
