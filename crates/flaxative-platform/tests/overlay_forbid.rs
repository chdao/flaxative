//! No agent-run code reaches the live desktop (Overlay spec §5.2, §13; plan Review Focus 5):
//! with `FLUXER_OVERLAY_FORBID` set, `system_overlay` and the probe refuse before any display
//! connection, and the private-display harness of the opt-in tests refuses the display the
//! shell was started with.
//!
//! The switch is read from the process environment, so each case runs in a child process
//! (this test binary again, running only [`child_side`]) with the environment it needs. Its
//! `WAYLAND_DISPLAY` and `DISPLAY` point at sockets this test listens on: a connection
//! attempt would show there (on Unix; on Windows only the connection counter is checked).
//! Nothing listens on the real desktop's sockets.

use std::collections::HashMap;
#[cfg(unix)]
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::Command;

use flaxative_core::overlay::Unavailable;
use flaxative_platform::overlay::{
    FORBID_ENV, OverlayOptions, display_connections, forbidden, forbidden_by, system_overlay,
};

#[allow(dead_code, reason = "`require` is for the opt-in back-end tests")]
#[path = "common/private_display.rs"]
mod private_display;

#[allow(
    dead_code,
    reason = "the probe's `main` is not called here; its `run` is"
)]
#[path = "../examples/overlay_probe.rs"]
mod probe;

use private_display::{Guard, guard_from};

/// Set in the child process to what it checks: `system_overlay` or `probe`.
const CHILD: &str = "FLUXER_OVERLAY_FORBID_CHILD";

/// Listens on two sockets in a fresh directory and runs [`child_side`] with the switch set,
/// `WAYLAND_DISPLAY` and `DISPLAY` pointing at them. Returns whether the child passed, its
/// output, and whether anything connected.
fn run_child(check: &str) -> (bool, String, bool) {
    let dir = tempfile::tempdir().expect("temp dir");
    let wayland = dir.path().join("wayland-bogus");
    let x11 = dir.path().join("x11-bogus");
    #[cfg(unix)]
    let listeners = {
        let listeners = [
            UnixListener::bind(&wayland).expect("bind the Wayland socket"),
            UnixListener::bind(&x11).expect("bind the X11 socket"),
        ];
        for listener in &listeners {
            listener.set_nonblocking(true).expect("non-blocking");
        }
        listeners
    };

    let output = Command::new(std::env::current_exe().expect("this test binary"))
        .args(["child_side", "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, check)
        .env(FORBID_ENV, "1")
        // An absolute path is a Wayland socket (libwayland) and an X11 socket ("launchd
        // mode" of x11rb's display parser).
        .env("WAYLAND_DISPLAY", &wayland)
        .env("DISPLAY", &x11)
        .env("XDG_RUNTIME_DIR", dir.path())
        .env_remove("WAYLAND_SOCKET")
        // Nothing of the user's session bus.
        .env(
            "DBUS_SESSION_BUS_ADDRESS",
            "unix:path=/nonexistent/fluxer-overlay-forbid",
        )
        .output()
        .expect("run the child side");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    #[cfg(unix)]
    let connected = listeners.iter().any(|listener| listener.accept().is_ok());
    #[cfg(not(unix))]
    let connected = false;
    (output.status.success(), text, connected)
}

#[test]
fn forbidden_env_connects_to_nothing() {
    let (passed, output, connected) = run_child("system_overlay");
    assert!(passed && output.contains("1 passed"), "{output}");
    assert!(!connected, "something connected to a display socket");
}

#[test]
fn probe_refuses_when_forbidden() {
    let (passed, output, connected) = run_child("probe");
    assert!(passed && output.contains("1 passed"), "{output}");
    assert!(!connected, "the probe connected to a display socket");
}

#[test]
fn probe_reads_its_flags() {
    let args = |text: &str| {
        text.split_whitespace()
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let parsed = probe::parse(&args(
        "--corner bottom-right --seconds 5 --exclude-capture --output DP-2",
    ))
    .expect("valid");
    assert_eq!(
        parsed,
        probe::Args {
            corner: flaxative_core::overlay::OverlayCorner::BottomRight,
            seconds: 5,
            exclude_capture: true,
            output: Some("DP-2".into()),
        }
    );
    for bad in ["--corner middle", "--seconds", "--seconds soon", "--grab"] {
        assert!(
            matches!(probe::parse(&args(bad)), Err(probe::ProbeError::Usage(_))),
            "{bad}"
        );
    }
}

/// The probe's picture is what the renderer hands over: premultiplied, transparent around
/// the rounded panel, opaque everywhere when asked, and twice the size at scale 2.
#[test]
fn probe_picture_is_premultiplied_and_scaled() {
    let picture = probe::test_picture(1.0, false).expect("picture");
    assert_eq!((picture.width, picture.height), (240, 152));
    assert_eq!(&picture.pixels[..4], &[0, 0, 0, 0], "the rounded corner");
    assert!(
        picture
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| pixel[..3].iter().all(|channel| *channel <= pixel[3]))
    );
    let opaque = probe::test_picture(1.0, true).expect("picture");
    assert!(
        opaque
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| pixel[3] == 255)
    );
    let double = probe::test_picture(2.0, false).expect("picture");
    assert_eq!((double.width, double.height), (480, 304));
}

#[test]
fn the_switch_reads_like_the_camera_switch() {
    assert_eq!(FORBID_ENV, "FLUXER_OVERLAY_FORBID");
    assert!(!forbidden_by(None));
    assert!(!forbidden_by(Some("".as_ref())));
    assert!(!forbidden_by(Some("0".as_ref())));
    assert!(forbidden_by(Some("1".as_ref())));
    assert!(forbidden_by(Some("yes".as_ref())));
}

/// The child side, in the child process [`run_child`] starts. Does nothing in a plain test
/// run.
#[test]
fn child_side() {
    let Some(check) = std::env::var_os(CHILD) else {
        return;
    };
    assert!(forbidden(), "the parent sets {FORBID_ENV}");
    if check == "system_overlay" {
        for no_overlay in [false, true] {
            let result = system_overlay(&OverlayOptions { no_overlay });
            assert!(
                matches!(result, Err(Unavailable::Forbidden)),
                "no_overlay {no_overlay}: {:?}",
                result.err()
            );
        }
    } else if check == "probe" {
        let args = [
            "--seconds",
            "1",
            "--corner",
            "top-right",
            "--exclude-capture",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(probe::run(&args), Err(probe::ProbeError::Forbidden));
    } else {
        panic!("unknown check {check:?}");
    }
    assert_eq!(display_connections(), 0, "a back end connected");
}

/// The environment `tools/overlay-private-display.sh` hands a command: a private Wayland
/// socket and X display, and the inherited ones it recorded before unsetting them.
fn inside_the_script() -> HashMap<&'static str, String> {
    HashMap::from([
        ("FLUXER_OVERLAY_TESTS", "1".to_owned()),
        ("OVERLAY_INHERITED_SET", "1".to_owned()),
        ("PRIVATE_DISPLAY_KIND", "sway".to_owned()),
        (
            "OVERLAY_INHERITED_WAYLAND",
            "/run/user/1000/wayland-0".to_owned(),
        ),
        ("OVERLAY_INHERITED_DISPLAY", ":0".to_owned()),
        ("OVERLAY_INHERITED_RUNTIME", "/run/user/1000".to_owned()),
        ("XDG_RUNTIME_DIR", "/tmp/overlay-private.abc/run".to_owned()),
        ("WAYLAND_DISPLAY", "wayland-1".to_owned()),
        ("DISPLAY", ":7".to_owned()),
    ])
}

fn guard(env: &HashMap<&'static str, String>) -> Guard {
    guard_from(|name| env.get(name).cloned())
}

#[test]
fn private_display_guard_refuses_inherited_display() {
    // Inside the script, on its own display: the tests run.
    match guard(&inside_the_script()) {
        Guard::Run(display) => {
            assert_eq!(display.kind, "sway");
            assert_eq!(
                display.wayland.as_deref(),
                Some(Path::new("/tmp/overlay-private.abc/run/wayland-1"))
            );
            assert_eq!(display.x11.as_deref(), Some(":7"));
        }
        other => panic!("expected Run, got {other:?}"),
    }

    // Without the opt-in: skipped, whatever the display.
    let mut env = inside_the_script();
    env.remove("FLUXER_OVERLAY_TESTS");
    assert!(matches!(guard(&env), Guard::Skip(_)));
    env.insert("FLUXER_OVERLAY_TESTS", "0".to_owned());
    assert!(matches!(guard(&env), Guard::Skip(_)));

    // Opted in on the desktop itself (not through the script): refused.
    let desktop = HashMap::from([
        ("FLUXER_OVERLAY_TESTS", "1".to_owned()),
        ("XDG_RUNTIME_DIR", "/run/user/1000".to_owned()),
        ("WAYLAND_DISPLAY", "wayland-0".to_owned()),
        ("DISPLAY", ":0".to_owned()),
    ]);
    assert!(matches!(guard(&desktop), Guard::Refuse(_)));

    let refused = |change: &dyn Fn(&mut HashMap<&'static str, String>)| {
        let mut env = inside_the_script();
        change(&mut env);
        matches!(guard(&env), Guard::Refuse(_))
    };
    // The inherited Wayland socket, by name in the inherited runtime directory or by path.
    assert!(refused(&|env| {
        env.insert("XDG_RUNTIME_DIR", "/run/user/1000".to_owned());
        env.insert("WAYLAND_DISPLAY", "wayland-9".to_owned());
    }));
    assert!(refused(&|env| {
        env.insert("WAYLAND_DISPLAY", "/run/user/1000/wayland-0".to_owned());
    }));
    // The inherited X display, however it is spelt.
    for display in [":0", ":0.0", "unix:0", "unix:0.1"] {
        assert!(
            refused(&|env| {
                env.insert("DISPLAY", display.to_owned());
            }),
            "{display}"
        );
    }
    // No display at all, or no kind: not the script's environment.
    assert!(refused(&|env| {
        env.remove("WAYLAND_DISPLAY");
        env.remove("DISPLAY");
    }));
    assert!(refused(&|env| {
        env.remove("PRIVATE_DISPLAY_KIND");
    }));
    assert!(refused(&|env| {
        env.remove("OVERLAY_INHERITED_SET");
    }));
    // The forbid switch inside the private display: every back end would refuse, so the
    // tests are skipped, not failed.
    let mut env = inside_the_script();
    env.insert(FORBID_ENV, "1".to_owned());
    assert!(matches!(guard(&env), Guard::Skip(_)));

    // An X-only private display (Xvfb) is fine.
    let mut env = inside_the_script();
    env.remove("WAYLAND_DISPLAY");
    env.insert("PRIVATE_DISPLAY_KIND", "xvfb".to_owned());
    assert!(matches!(guard(&env), Guard::Run(_)));
}
