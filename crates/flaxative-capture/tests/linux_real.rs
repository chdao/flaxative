//! The Linux `desktop` backend (Screen share 4) against the real display session.
//!
//! `new_without_session_is_an_error_not_a_panic` runs everywhere (CI has no display session).
//! The others need a desktop and a person: they are `#[ignore]`d and do nothing unless
//! `FLUXER_CAPTURE_TESTS=1`. Findings from running them are in *spikes §2*
//! (`docs/superpowers/research/2026-11-11-screenshare-spikes.md`).
//!
//! ```text
//! # Wayland (the portal asks which screen or window to share):
//! FLUXER_CAPTURE_TESTS=1 cargo test -p flaxative-capture --test linux_real -- --ignored --nocapture wayland portal
//! # X11 (an X11 session, or XWayland with the Wayland variables removed):
//! env -u WAYLAND_DISPLAY XDG_SESSION_TYPE=x11 FLUXER_CAPTURE_TESTS=1 \
//!     cargo test -p flaxative-capture --test linux_real -- --ignored --nocapture x11
//! ```
#![cfg(target_os = "linux")]

use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use flaxative_capture::{
    CaptureError, CaptureOutput, CaptureTarget, DesktopScreenCapturer, DisplaySession, EndReason,
    ScreenCapturer, SourceChoice, SourceKind, THUMBNAIL_HEIGHT, THUMBNAIL_WIDTH, default_backends,
};
use flaxative_video::{FrameData, VideoFrame};

const ENABLE_ENV: &str = "FLUXER_CAPTURE_TESTS";
/// How long a person has to answer the portal's picker.
const PICKER_TIMEOUT: Duration = Duration::from_secs(120);

fn enabled(session: DisplaySession) -> bool {
    if std::env::var(ENABLE_ENV).as_deref() != Ok("1") {
        eprintln!("skipped: {ENABLE_ENV} is not 1");
        return false;
    }
    let here = DisplaySession::detect(|name| std::env::var(name).ok());
    if here != Some(session) {
        eprintln!("skipped: needs a {session:?} session, this is {here:?}");
        return false;
    }
    true
}

fn target(max_width: u32, max_height: u32, fps: u32) -> CaptureTarget {
    CaptureTarget {
        max_width,
        max_height,
        fps,
    }
}

/// Starts a session whose outputs arrive on the returned channel, stamped on arrival.
fn start(
    capturer: &mut DesktopScreenCapturer,
    choice: SourceChoice,
    target: CaptureTarget,
) -> Receiver<(Instant, CaptureOutput)> {
    let (tx, rx) = channel();
    capturer
        .start(
            &choice,
            target,
            Box::new(move |out| {
                let _ = tx.send((Instant::now(), out));
            }),
        )
        .expect("capture starts");
    rx
}

/// The mean and the spread (max − min) of a frame's luma.
fn luma_stats(frame: &VideoFrame) -> (f64, u8) {
    let FrameData::I420 { y, strides, .. } = &frame.data else {
        panic!("capture delivers I420, got {:?}", frame.format());
    };
    let (w, h, stride) = (
        frame.width as usize,
        frame.height as usize,
        strides[0] as usize,
    );
    let (mut sum, mut min, mut max) = (0u64, u8::MAX, 0u8);
    for row in y.chunks(stride).take(h) {
        for &v in &row[..w] {
            sum += u64::from(v);
            min = min.min(v);
            max = max.max(v);
        }
    }
    (sum as f64 / (w * h) as f64, max.saturating_sub(min))
}

/// This process's CPU time (user + system), from `/proc/self/stat` at 100 ticks per second.
fn cpu_time() -> Duration {
    let stat = std::fs::read_to_string("/proc/self/stat").expect("procfs");
    let fields: Vec<&str> = stat[stat.rfind(')').unwrap() + 2..].split(' ').collect();
    // Fields 14 and 15 of proc(5), counted from the state field (3).
    let ticks: u64 = fields[11].parse::<u64>().unwrap() + fields[12].parse::<u64>().unwrap();
    Duration::from_millis(ticks * 10)
}

/// Waits for `Started`, skipping nothing else (nothing else may come first).
fn wait_started(rx: &Receiver<(Instant, CaptureOutput)>, timeout: Duration) -> (u32, u32) {
    match rx.recv_timeout(timeout) {
        Ok((_, CaptureOutput::Started { width, height })) => (width, height),
        Ok((_, other)) => panic!("expected Started first, got {other:?}"),
        Err(e) => panic!("no Started within {timeout:?}: {e:?}"),
    }
}

#[test]
fn new_without_session_is_an_error_not_a_panic() {
    assert!(matches!(
        DesktopScreenCapturer::with_env(|_| None),
        Err(CaptureError::Unsupported(_))
    ));
    // Where the process itself has no display session (CI), the default backend says so.
    if DisplaySession::detect(|name| std::env::var(name).ok()).is_none() {
        assert!(matches!(
            DesktopScreenCapturer::new(),
            Err(CaptureError::Unsupported(_))
        ));
        let (mut screen, _) = default_backends();
        assert!(matches!(
            screen.list_sources(true),
            Err(CaptureError::Unsupported(_))
        ));
    }
}

#[test]
#[ignore = "needs a Wayland desktop and a person to answer the portal; FLUXER_CAPTURE_TESTS=1"]
fn wayland_portal_capture_delivers_non_black_frames() {
    if !enabled(DisplaySession::Wayland) {
        return;
    }
    let mut capturer = DesktopScreenCapturer::new().unwrap();
    assert!(!capturer.capabilities().in_app_picker);
    assert!(capturer.list_sources(true).unwrap().is_empty());

    eprintln!("choose a screen (with something on it) in the portal dialog");
    let asked = Instant::now();
    let rx = start(
        &mut capturer,
        SourceChoice::SystemPicker,
        target(1920, 1080, 30),
    );
    let (width, height) = wait_started(&rx, PICKER_TIMEOUT);
    eprintln!(
        "Started {width}×{height} after {:?} (picker)",
        asked.elapsed()
    );
    assert!(width <= 1920 && height <= 1080 && width % 2 == 0 && height % 2 == 0);

    let (cpu0, t0) = (cpu_time(), Instant::now());
    let mut frames = Vec::new();
    let mut others = Vec::new();
    while t0.elapsed() < Duration::from_secs(5) {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok((at, CaptureOutput::Frame(frame))) => frames.push((at, frame)),
            Ok((_, other)) => others.push(other),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => panic!("session ended: {others:?}"),
        }
    }
    let (cpu, wall) = (cpu_time() - cpu0, t0.elapsed());
    capturer.stop();

    let gaps: Vec<f64> = frames
        .windows(2)
        .map(|w| w[1].0.duration_since(w[0].0).as_secs_f64() * 1000.0)
        .collect();
    let max_gap = gaps.iter().cloned().fold(0.0, f64::max);
    let (mean, spread) = luma_stats(&frames.last().expect("frames arrived").1);
    eprintln!(
        "{} frames in {wall:?} ({:.1} fps), max gap {max_gap:.1} ms, other outputs {others:?}",
        frames.len(),
        frames.len() as f64 / wall.as_secs_f64()
    );
    eprintln!(
        "CPU {:.0} % of one core ({cpu:?} in {wall:?}); last frame luma mean {mean:.1}, spread {spread}",
        cpu.as_secs_f64() / wall.as_secs_f64() * 100.0
    );
    assert!(
        frames.len() >= 100,
        "about 30 fps for 5 s, got {}",
        frames.len()
    );
    assert!(
        frames
            .iter()
            .all(|(_, f)| (f.width, f.height) == (width, height))
    );
    assert!(
        spread > 32,
        "the frame is flat (black?): mean {mean}, spread {spread}"
    );
}

#[test]
#[ignore = "needs a Wayland desktop and a person to answer the portal and stop the share; FLUXER_CAPTURE_TESTS=1"]
fn portal_close_reports_ended() {
    if !enabled(DisplaySession::Wayland) {
        return;
    }
    let mut capturer = DesktopScreenCapturer::new().unwrap();
    eprintln!("choose a screen in the portal dialog");
    let rx = start(
        &mut capturer,
        SourceChoice::SystemPicker,
        target(1280, 720, 15),
    );
    wait_started(&rx, PICKER_TIMEOUT);
    eprintln!("now stop the share from the system tray (the screen-share indicator)");
    let asked = Instant::now();
    let ended = loop {
        match rx.recv_timeout(PICKER_TIMEOUT.saturating_sub(asked.elapsed())) {
            Ok((_, CaptureOutput::Ended(reason))) => break reason,
            Ok(_) => {}
            Err(e) => panic!("no Ended: {e:?}"),
        }
    };
    assert_eq!(ended, EndReason::SessionEnded);
    // Nothing after Ended; the sink is gone once the thread exits.
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(1)),
        Err(RecvTimeoutError::Disconnected)
    ));
    // A new session can start after one that ended by itself.
    let rx = start(
        &mut capturer,
        SourceChoice::SystemPicker,
        target(1280, 720, 15),
    );
    eprintln!("cancel the portal dialog this time");
    match rx.recv_timeout(PICKER_TIMEOUT) {
        Ok((_, CaptureOutput::Ended(EndReason::Cancelled))) => {}
        other => panic!("expected Ended(Cancelled), got {other:?}"),
    }
}

#[test]
#[ignore = "needs an X11 session; FLUXER_CAPTURE_TESTS=1"]
fn x11_lists_screens_and_windows_with_thumbnails() {
    if !enabled(DisplaySession::X11) {
        return;
    }
    let mut capturer = DesktopScreenCapturer::new().unwrap();
    assert!(capturer.capabilities().in_app_picker);
    let listed = Instant::now();
    let sources = capturer.list_sources(true).unwrap();
    eprintln!("{} sources in {:?}", sources.len(), listed.elapsed());
    for s in &sources {
        eprintln!(
            "  {:?} {} {:?} thumbnail {:?}",
            s.kind,
            s.id,
            s.title,
            s.thumbnail.as_ref().map(|t| (t.width, t.height))
        );
    }
    let screens: Vec<_> = sources
        .iter()
        .filter(|s| s.kind == SourceKind::Screen)
        .collect();
    assert!(!screens.is_empty(), "at least one screen");
    assert!(
        sources.iter().any(|s| s.kind == SourceKind::Window),
        "at least one window (open one)"
    );
    for s in &sources {
        if let Some(t) = &s.thumbnail {
            assert!(t.width <= THUMBNAIL_WIDTH && t.height <= THUMBNAIL_HEIGHT);
            t.validate().unwrap();
        }
    }
    assert!(screens.iter().all(|s| s.thumbnail.is_some()));

    // Capture the first screen at 1080p30 for 3 s, then switch to a window without Ended.
    let rx = start(
        &mut capturer,
        SourceChoice::Source(screens[0].id.clone()),
        target(1920, 1080, 30),
    );
    let (w, h) = wait_started(&rx, Duration::from_secs(5));
    eprintln!("screen Started {w}×{h}");
    let (cpu0, t0) = (cpu_time(), Instant::now());
    std::thread::sleep(Duration::from_secs(3));
    let (cpu, wall) = (cpu_time() - cpu0, t0.elapsed());
    let outputs: Vec<_> = rx.try_iter().map(|(_, o)| o).collect();
    let frames: Vec<_> = outputs
        .iter()
        .filter_map(|o| match o {
            CaptureOutput::Frame(f) => Some(f),
            _ => None,
        })
        .collect();
    let (mean, spread) = luma_stats(frames.last().expect("frames"));
    eprintln!(
        "{} frames in {wall:?}, CPU {:.0} % of one core, last frame luma mean {mean:.1} spread {spread}",
        frames.len(),
        cpu.as_secs_f64() / wall.as_secs_f64() * 100.0
    );
    assert!(frames.len() >= 80, "about 30 fps for 3 s");
    let window = sources
        .iter()
        .find(|s| s.kind == SourceKind::Window)
        .unwrap();
    capturer.switch(&SourceChoice::Source(window.id.clone()));
    std::thread::sleep(Duration::from_secs(1));
    capturer.stop();
    let outputs: Vec<_> = rx.try_iter().map(|(_, o)| o).collect();
    let frames: Vec<_> = outputs
        .iter()
        .filter_map(|o| match o {
            CaptureOutput::Frame(f) => Some(f),
            _ => None,
        })
        .collect();
    let others: Vec<_> = outputs
        .iter()
        .filter(|o| !matches!(o, CaptureOutput::Frame(_)))
        .collect();
    let (mean, spread) = luma_stats(frames.last().expect("window frames"));
    eprintln!(
        "{} window frames, other outputs {others:?}, last luma mean {mean:.1} spread {spread}",
        frames.len()
    );
    assert!(frames.len() >= 20);
    assert!(!outputs.iter().any(|o| matches!(o, CaptureOutput::Ended(_))));
}
