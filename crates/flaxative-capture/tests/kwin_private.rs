//! KDE Plasma's window list and screencast as a capture back end (`desktop::kwin`), against
//! a nested KWin of `tools/overlay-private-display.sh` and a PipeWire with WirePlumber that
//! the test starts in that display's private runtime directory.
//!
//! What it checks, as an unsandboxed client without any desktop file: KWin grants both
//! protocols ([`kwin::probe`]); the window list has a window the test started, with that
//! process's id; the capturer lists it for the in-app picker, starts a stream of it, gets
//! `Started` and frames of the window's size; and when the window's process ends the
//! session ends with `SourceClosed`. Then the same for the output.
//!
//! It runs only when opted in with `FLUXER_KWIN_TESTS=1` **and** inside the script's `kwin`
//! display; anywhere else it is skipped, or refused before any connection when opted in
//! outside the script. The PipeWire it starts has no device monitors (no ALSA, Bluetooth,
//! V4L2 or libcamera), so it never opens a sound card or camera; it lives in the private
//! runtime directory and is stopped by its process id. The window is `foot` (a terminal)
//! with a private configuration.
//!
//! ```text
//! FLUXER_KWIN_TESTS=1 tools/overlay-private-display.sh kwin -- \
//!     cargo test -p flaxative-capture --test kwin_private -- --nocapture --test-threads=1
//! ```
#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use flaxative_capture::desktop::kwin;
use flaxative_capture::{
    CaptureOutput, CaptureTarget, DesktopScreenCapturer, EndReason, ScreenCapturer, SourceChoice,
    SourceKind,
};

const OPT_IN_ENV: &str = "FLUXER_KWIN_TESTS";

/// The private runtime directory, or `None` when skipped.
fn require() -> Option<PathBuf> {
    let get = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    if get(OPT_IN_ENV).as_deref() != Some("1") {
        eprintln!(
            "skipped: set {OPT_IN_ENV}=1 and run through tools/overlay-private-display.sh kwin"
        );
        return None;
    }
    assert_eq!(
        get("OVERLAY_INHERITED_SET").as_deref(),
        Some("1"),
        "refused: not inside tools/overlay-private-display.sh"
    );
    assert_eq!(
        get("PRIVATE_DISPLAY_KIND").as_deref(),
        Some("kwin"),
        "refused: needs the script's kwin display"
    );
    let runtime = PathBuf::from(get("XDG_RUNTIME_DIR").expect("refused: no XDG_RUNTIME_DIR"));
    assert_ne!(
        get("OVERLAY_INHERITED_RUNTIME").map(PathBuf::from),
        Some(runtime.clone()),
        "refused: the runtime directory is the inherited one"
    );
    let wayland = runtime.join(get("WAYLAND_DISPLAY").expect("refused: no WAYLAND_DISPLAY"));
    assert_ne!(
        get("OVERLAY_INHERITED_WAYLAND").map(PathBuf::from),
        Some(wayland),
        "refused: the Wayland display is the inherited one"
    );
    for name in ["PIPEWIRE_REMOTE", "PIPEWIRE_RUNTIME_DIR"] {
        assert!(get(name).is_none(), "refused: {name} is set");
    }
    // The back end's log, shown with `--nocapture` (`RUST_LOG` overrides the level).
    let _ = tracing_subscriber::fmt()
        .with_test_writer()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("flaxative_capture=debug")),
        )
        .try_init();
    Some(runtime)
}

/// Children killed (by pid) when dropped, last started first.
#[derive(Default)]
struct Children(Vec<Child>);

impl Drop for Children {
    fn drop(&mut self) {
        while let Some(mut child) = self.0.pop() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

const PIPEWIRE_CONF: &str = r#"
context.properties = {
    core.daemon = true
    core.name = pipewire-0
    support.dbus = false
    mem.allow-mlock = false
}
context.spa-libs = {
    audio.convert.* = audioconvert/libspa-audioconvert
    video.convert.* = videoconvert/libspa-videoconvert
    support.*       = support/libspa-support
}
context.modules = [
    { name = libpipewire-module-protocol-native }
    { name = libpipewire-module-access }
    { name = libpipewire-module-metadata }
    { name = libpipewire-module-spa-node-factory }
    { name = libpipewire-module-client-node }
    { name = libpipewire-module-client-device }
    { name = libpipewire-module-adapter }
    { name = libpipewire-module-link-factory }
    { name = libpipewire-module-session-manager }
]
"#;

const WIREPLUMBER_CONF: &str = r"
wireplumber.profiles = {
    main = {
        monitor.alsa = disabled
        monitor.alsa-midi = disabled
        monitor.bluez = disabled
        monitor.bluez-midi = disabled
        monitor.v4l2 = disabled
        monitor.libcamera = disabled
        support.logind = disabled
        support.reserve-device = disabled
    }
}
";

/// Starts PipeWire and WirePlumber in the private runtime directory.
fn start_pipewire(runtime: &Path, children: &mut Children) {
    let dir = runtime.join("kwin-test-pipewire");
    std::fs::create_dir_all(&dir).unwrap();
    let conf = dir.join("pipewire.conf");
    std::fs::write(&conf, PIPEWIRE_CONF).unwrap();
    let config_home = PathBuf::from(std::env::var("XDG_CONFIG_HOME").unwrap());
    let wp = config_home.join("wireplumber/wireplumber.conf.d");
    std::fs::create_dir_all(&wp).unwrap();
    std::fs::write(wp.join("90-private-test.conf"), WIREPLUMBER_CONF).unwrap();
    let log = |name: &str| std::fs::File::create(dir.join(name)).unwrap();
    children.0.push(
        Command::new("pipewire")
            .arg("-c")
            .arg(&conf)
            .stdout(log("pipewire.log"))
            .stderr(log("pipewire.err"))
            .spawn()
            .expect("pipewire"),
    );
    let socket = runtime.join("pipewire-0");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !socket.exists() {
        assert!(
            Instant::now() < deadline,
            "the private PipeWire did not come up"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    children.0.push(
        Command::new("wireplumber")
            // GLib's GVfs would be D-Bus-activated on the private bus and reach for the
            // session's FUSE mount: local files only.
            .env("GIO_USE_VFS", "local")
            .env("GVFS_DISABLE_FUSE", "1")
            .stdout(log("wireplumber.log"))
            .stderr(log("wireplumber.err"))
            .spawn()
            .expect("wireplumber"),
    );
    std::thread::sleep(Duration::from_secs(1));
}

/// Starts a `foot` window and returns its process id.
fn start_window(children: &mut Children) -> u32 {
    let child = Command::new("foot")
        .args([
            "--title",
            "Private test window",
            "--app-id",
            "flaxative.test.window",
        ])
        .args(["sh", "-c", "echo private test window; sleep 600"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("foot");
    let pid = child.id();
    children.0.push(child);
    pid
}

fn target() -> CaptureTarget {
    CaptureTarget {
        max_width: 1920,
        max_height: 1080,
        fps: 30,
    }
}

/// Starts `choice`; waits for `Started` and one frame. Returns the outputs channel.
fn start_and_see_frames(
    capturer: &mut DesktopScreenCapturer,
    choice: &SourceChoice,
) -> (std::sync::mpsc::Receiver<CaptureOutput>, (u32, u32)) {
    let (tx, rx) = channel();
    capturer
        .start(
            choice,
            target(),
            Box::new(move |out| {
                let _ = tx.send(out);
            }),
        )
        .expect("the KWin stream starts");
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut started = None;
    let mut frames = 0;
    while frames < 3 {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(CaptureOutput::Started { width, height }) => started = Some((width, height)),
            Ok(CaptureOutput::Frame(frame)) => {
                assert!(started.is_some(), "a frame before Started");
                assert!(frame.validate().is_ok());
                frames += 1;
            }
            Ok(CaptureOutput::Error(e)) => panic!("capture error: {e}"),
            Ok(CaptureOutput::Ended(reason)) => panic!("ended early: {reason:?}"),
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => panic!("no frames within 15 s ({frames} so far)"),
            Err(e) => panic!("{e:?}"),
        }
    }
    (rx, started.unwrap())
}

#[test]
fn kwin_lists_streams_and_ends_a_window() {
    let Some(runtime) = require() else { return };
    let mut children = Children::default();
    start_pipewire(&runtime, &mut children);
    let pid = start_window(&mut children);

    assert!(
        kwin::probe(),
        "KWin grants the window list and the screencast"
    );

    // The window appears in KWin's list with its process id.
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut capturer = DesktopScreenCapturer::new().expect("a Wayland capturer");
    assert!(capturer.capabilities().in_app_picker);
    let window = loop {
        let sources = capturer.list_sources(false).expect("listed");
        if let Some(window) = sources
            .iter()
            .find(|s| s.kind == SourceKind::Window && s.pid == Some(pid))
        {
            eprintln!(
                "listed: {} screen(s), {} window(s); ours: {:?} app {:?} hints {:?}",
                sources
                    .iter()
                    .filter(|s| s.kind == SourceKind::Screen)
                    .count(),
                sources
                    .iter()
                    .filter(|s| s.kind == SourceKind::Window)
                    .count(),
                window.title,
                window.app_name,
                window.hints
            );
            assert!(
                sources.iter().any(|s| s.kind == SourceKind::Screen),
                "the output is listed"
            );
            break window.clone();
        }
        assert!(
            Instant::now() < deadline,
            "the window was not listed: {sources:?}"
        );
        std::thread::sleep(Duration::from_millis(200));
    };
    assert_eq!(window.app_name.as_deref(), Some("flaxative.test.window"));

    // A thumbnail list works too.
    let with_thumbnails = capturer.list_sources(true).expect("listed");
    let thumb = with_thumbnails
        .iter()
        .find(|s| s.id == window.id)
        .and_then(|s| s.thumbnail.as_ref());
    eprintln!("thumbnail: {:?}", thumb.map(|f| (f.width, f.height)));

    let choice = SourceChoice::Source(window.id.clone());
    let (rx, size) = start_and_see_frames(&mut capturer, &choice);
    eprintln!("window stream: started at {size:?}");
    let hinted = window.hints.size.expect("KWin gives the window's size");
    assert!(size.0 > 0 && size.1 > 0 && size.0 <= hinted.0.max(1) * 2);

    // The window's process ends: the session ends with SourceClosed.
    let mut foot = children.0.pop().expect("foot");
    foot.kill().unwrap();
    foot.wait().unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(CaptureOutput::Ended(reason)) => {
                assert_eq!(reason, EndReason::SourceClosed);
                break;
            }
            Ok(_) => {}
            Err(e) => panic!("the session did not end after the window closed: {e:?}"),
        }
    }
    capturer.stop();

    // The output.
    let screen = capturer
        .list_sources(false)
        .unwrap()
        .into_iter()
        .find(|s| s.kind == SourceKind::Screen)
        .expect("a screen");
    let (_rx, size) = start_and_see_frames(&mut capturer, &SourceChoice::Source(screen.id));
    eprintln!("screen stream: started at {size:?}");
    capturer.stop();
}
