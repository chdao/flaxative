//! The Windows screen capture backend (Screen share 5) against the real OS.
//!
//! `server_core_reports_unsupported_or_lists_nothing_without_panicking` runs everywhere
//! Windows CI runs (Server Core: no WGC, no desktop). The others need an interactive Windows
//! 10/11 desktop session: they run only with `FLUXER_CAPTURE_TESTS=1` and `--ignored`:
//!
//! ```text
//! $env:FLUXER_CAPTURE_TESTS=1; cargo test -p flaxative-capture --test windows_real -- --ignored
//! ```
#![cfg(windows)]

use std::process::{Child, Command};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use flaxative_capture::{
    CaptureError, CaptureOutput, CaptureTarget, DesktopScreenCapturer, EndReason, ScreenCapturer,
    SourceChoice, SourceKind, default_backends,
};
use flaxative_video::frame::FrameData;

fn real_tests_enabled() -> bool {
    std::env::var_os("FLUXER_CAPTURE_TESTS").is_some_and(|v| v == "1")
}

fn target(max_width: u32, max_height: u32, fps: u32) -> CaptureTarget {
    CaptureTarget {
        max_width,
        max_height,
        fps,
    }
}

fn start(
    capturer: &mut DesktopScreenCapturer,
    id: &str,
    target: CaptureTarget,
) -> Receiver<CaptureOutput> {
    let (tx, rx) = channel();
    capturer
        .start(
            &SourceChoice::Source(id.into()),
            target,
            Box::new(move |out| {
                let _ = tx.send(out);
            }),
        )
        .expect("capture starts");
    rx
}

/// Whether an I420 frame has something brighter than black in it.
fn non_black(frame: &flaxative_video::VideoFrame) -> bool {
    match &frame.data {
        FrameData::I420 { y, .. } => y.iter().any(|&v| v > 40),
        _ => false,
    }
}

#[test]
fn server_core_reports_unsupported_or_lists_nothing_without_panicking() {
    match DesktopScreenCapturer::new() {
        Err(e) => assert!(matches!(e, CaptureError::Unsupported(_)), "{e:?}"),
        Ok(mut capturer) => {
            assert!(capturer.capabilities().in_app_picker);
            // Without a desktop the list may be empty or an error; either way no panic,
            // and no source of this process.
            if let Ok(sources) = capturer.list_sources(true) {
                assert!(sources.iter().all(|s| s.pid != Some(std::process::id())));
            }
            assert!(matches!(
                capturer.start(
                    &SourceChoice::SystemPicker,
                    target(1280, 720, 30),
                    Box::new(|_| {})
                ),
                Err(CaptureError::Unsupported(_))
            ));
            // Server Core may have a screen capturer but no window capturer: then the
            // window id cannot even be looked up.
            let unknown = capturer.start(
                &SourceChoice::Source("window:0".into()),
                target(1280, 720, 30),
                Box::new(|_| {}),
            );
            assert!(
                matches!(
                    unknown,
                    Err(CaptureError::SourceNotFound(_)
                        | CaptureError::Backend(_)
                        | CaptureError::Unsupported(_))
                ),
                "{unknown:?}"
            );
            capturer.stop();
        }
    }
    // The default backends never panic either.
    let (mut screen, _audio) = default_backends();
    let _ = screen.list_sources(false);
    screen.stop();
}

#[test]
#[ignore = "needs a Windows desktop session; FLUXER_CAPTURE_TESTS=1 and --ignored"]
fn screen_capture_delivers_frames() {
    if !real_tests_enabled() {
        return;
    }
    let mut capturer = DesktopScreenCapturer::new().expect("a capturer");
    let sources = capturer.list_sources(true).expect("sources");
    let screen = sources
        .iter()
        .find(|s| s.kind == SourceKind::Screen)
        .expect("a screen");
    assert_eq!(screen.title, "Screen 1");
    let thumb = screen.thumbnail.as_ref().expect("a screen thumbnail");
    assert!(thumb.width <= 480 && thumb.height <= 270);

    let rx = start(&mut capturer, &screen.id, target(1280, 720, 30));
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut started = None;
    let mut frames = 0;
    let mut bright = false;
    while Instant::now() < deadline {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(CaptureOutput::Started { width, height }) => {
                // First, or again only with a new size (the crate's contract).
                assert!(
                    frames == 0 || started != Some((width, height)),
                    "Started comes first, and again only for a new size"
                );
                started = Some((width, height));
            }
            Ok(CaptureOutput::Frame(f)) => {
                let (w, h) = started.expect("Started before frames");
                assert_eq!((f.width, f.height), (w, h));
                assert!(f.width <= 1280 && f.height <= 720);
                bright |= non_black(&f);
                frames += 1;
            }
            Ok(other) => panic!("unexpected {other:?}"),
            Err(_) => {}
        }
    }
    capturer.stop();
    assert!(frames >= 30, "{frames} frames in 5 s");
    assert!(bright, "every frame was black");
}

/// A window owned by a child PowerShell process, closed when dropped.
struct ChildWindow {
    child: Child,
    title: String,
}

impl ChildWindow {
    fn open(title: &str) -> Self {
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; \
             $f = New-Object System.Windows.Forms.Form; $f.Text = '{title}'; \
             $f.Width = 640; $f.Height = 480; $f.BackColor = 'Orange'; [void]$f.ShowDialog()"
        );
        let child = Command::new("powershell")
            .args(["-NoProfile", "-Command", &script])
            .spawn()
            .expect("powershell starts");
        ChildWindow {
            child,
            title: title.to_string(),
        }
    }

    fn find(&self, capturer: &mut DesktopScreenCapturer) -> flaxative_capture::CaptureSource {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let sources = capturer.list_sources(false).expect("sources");
            if let Some(s) = sources.into_iter().find(|s| s.title == self.title) {
                return s;
            }
            assert!(
                Instant::now() < deadline,
                "window {:?} not listed",
                self.title
            );
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    fn close(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for ChildWindow {
    fn drop(&mut self) {
        self.close();
    }
}

#[test]
#[ignore = "needs a Windows desktop session; FLUXER_CAPTURE_TESTS=1 and --ignored"]
fn window_list_has_titles_and_pids_and_excludes_self() {
    if !real_tests_enabled() {
        return;
    }
    let other = ChildWindow::open("flaxative-capture-list-test");
    let mut capturer = DesktopScreenCapturer::new().expect("a capturer");
    let listed = other.find(&mut capturer);
    assert_eq!(listed.kind, SourceKind::Window);
    assert_eq!(listed.pid, Some(other.child.id()));
    assert_eq!(listed.app_name.as_deref(), Some("powershell"));

    let sources = capturer.list_sources(true).expect("sources");
    let own = std::process::id();
    for s in sources.iter().filter(|s| s.kind == SourceKind::Window) {
        assert!(!s.title.trim().is_empty(), "{s:?}");
        assert!(s.pid.is_some_and(|p| p != own), "{s:?}");
    }
    let thumb = sources
        .iter()
        .find(|s| s.id == listed.id)
        .and_then(|s| s.thumbnail.as_ref())
        .expect("a thumbnail of the test window");
    assert!(thumb.width <= 480 && thumb.height <= 270);
}

#[test]
#[ignore = "needs a Windows desktop session; FLUXER_CAPTURE_TESTS=1 and --ignored"]
fn closing_captured_window_reports_ended() {
    if !real_tests_enabled() {
        return;
    }
    let mut other = ChildWindow::open("flaxative-capture-close-test");
    let mut capturer = DesktopScreenCapturer::new().expect("a capturer");
    let listed = other.find(&mut capturer);
    let rx = start(&mut capturer, &listed.id, target(1280, 720, 30));
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut frames = 0;
    while frames < 5 {
        assert!(Instant::now() < deadline, "no frames of the window");
        if let Ok(CaptureOutput::Frame(f)) = rx.recv_timeout(Duration::from_millis(200)) {
            assert!(non_black(&f));
            frames += 1;
        }
    }
    other.close();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(
            Instant::now() < deadline,
            "no Ended after the window closed"
        );
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(CaptureOutput::Ended(reason)) => {
                assert_eq!(reason, EndReason::SourceClosed);
                break;
            }
            Ok(CaptureOutput::Started { .. }) => panic!("Started twice"),
            Ok(_) | Err(_) => {}
        }
    }
    // Nothing after Ended; the sink is dropped.
    assert!(rx.recv_timeout(Duration::from_secs(1)).is_err());
}
