//! The system idle probe (`idle::system_idle`). Without the OS service it answers `None`
//! (the runtime then falls back to input in the client's own windows), never an error or a
//! panic.
//!
//! `idle_probe_reports_a_duration` asks the real desktop; it runs only with
//! `FLUXER_DESKTOP_TESTS=1` (not part of `cargo xtask ci`):
//!
//! ```text
//! FLUXER_DESKTOP_TESTS=1 cargo test -p flaxative-platform --test idle -- --nocapture
//! ```

use std::time::Duration;

use flaxative_platform::idle;

#[test]
fn idle_none_without_bus_is_ok() {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let started = std::time::Instant::now();
        assert_eq!(
            idle::system_idle_on_bus("unix:path=/nonexistent/flaxative-test/bus"),
            None
        );
        assert_eq!(idle::system_idle_on_bus("not a bus address"), None);
        // A hang bound, generous for a loaded or parallel CI runner.
        assert!(started.elapsed() < Duration::from_secs(60));
    }
    // `system_idle` itself asks the session's bus and compositor: only on Windows here, and
    // on the desktop in `idle_probe_reports_a_duration`.
    #[cfg(windows)]
    let _ = idle::system_idle();
}

#[test]
fn idle_probe_reports_a_duration() {
    if std::env::var_os("FLUXER_DESKTOP_TESTS").is_none_or(|value| value != "1") {
        eprintln!("skipped: set FLUXER_DESKTOP_TESTS=1 to ask the desktop's idle time");
        return;
    }
    eprintln!("idle source: {}", idle::source().describe());
    let Some(first) = idle::system_idle() else {
        // KDE Plasma on Wayland answers GetSessionIdleTime with "not supported" and has no
        // Mutter monitor: the runtime falls back to window input there (spec §13).
        eprintln!("this session offers no idle time; the runtime uses window input");
        return;
    };
    eprintln!("idle for {first:?}; keep still for 3 s");
    std::thread::sleep(Duration::from_secs(3));
    let second = idle::system_idle().expect("the probe answered once");
    eprintln!("idle for {second:?}");
    assert!(
        second >= Duration::from_secs(2) || second < first,
        "idle time did not grow while still: {first:?} then {second:?}"
    );
}

/// The compositor's `ext-idle-notify-v1` on a real Wayland session (#1008): keep still for
/// the first 12 s (the idle time grows past the notification's 5 s timeout), then move the
/// mouse or type in any application (it drops back to zero). Only with
/// `FLUXER_DESKTOP_TESTS=1`:
///
/// ```text
/// FLUXER_DESKTOP_TESTS=1 cargo test -p flaxative-platform --test idle idle_notify -- --nocapture
/// ```
#[cfg(target_os = "linux")]
#[test]
fn idle_notify_follows_the_compositor() {
    if std::env::var_os("FLUXER_DESKTOP_TESTS").is_none_or(|value| value != "1") {
        eprintln!("skipped: set FLUXER_DESKTOP_TESTS=1 to watch the compositor's idle time");
        return;
    }
    let Some(status) = idle::notify::status(Duration::from_secs(2)) else {
        eprintln!("no WAYLAND_DISPLAY: nothing to watch");
        return;
    };
    eprintln!("watcher: {status:?}");
    if !matches!(status, idle::notify::Status::Watching(_)) {
        eprintln!("this compositor offers no ext-idle-notify-v1");
        return;
    }
    eprintln!("keep still for 12 s");
    std::thread::sleep(Duration::from_secs(12));
    let still = idle::notify::idle_for().expect("watching");
    eprintln!("idle for {still:?}; now move the mouse or type in another application");
    assert!(
        still >= Duration::from_secs(10),
        "idle time while still: {still:?}"
    );
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(30) {
        if idle::notify::idle_for().expect("watching") < Duration::from_secs(1) {
            eprintln!("input seen: back to zero");
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("no input seen within 30 s");
}
