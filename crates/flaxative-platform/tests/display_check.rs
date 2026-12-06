//! `display_check::problem` (#98): the client asks whether there is a display, as winit
//! chooses its back end, before the window opens, instead of letting iced panic.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use flaxative_platform::display_check::problem;

fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |name| {
        vars.iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| (*value).to_owned())
    }
}

#[test]
fn nothing_set_is_no_display() {
    let reason = problem(env(&[]), |_| true, || true).expect("no display");
    assert!(
        reason.contains("neither WAYLAND_DISPLAY nor DISPLAY"),
        "{reason}"
    );
    // Empty values are not set (winit's rule).
    assert!(
        problem(
            env(&[("WAYLAND_DISPLAY", ""), ("DISPLAY", "")]),
            |_| true,
            || true
        )
        .is_some()
    );
}

#[test]
fn wayland_socket_is_connected_to() {
    let tried = Mutex::new(Vec::<PathBuf>::new());
    let reachable = |path: &Path| {
        tried.lock().expect("lock").push(path.to_path_buf());
        true
    };
    let vars = [
        ("WAYLAND_DISPLAY", "wayland-1"),
        ("XDG_RUNTIME_DIR", "/run/user/1000"),
    ];
    assert_eq!(problem(env(&vars), reachable, || false), None);
    assert_eq!(
        *tried.lock().expect("lock"),
        [PathBuf::from("/run/user/1000/wayland-1")]
    );

    // An absolute name is the socket's path. Unix only: on Windows "/tmp/compositor" has no
    // drive, so it is not absolute (and Wayland never applies there).
    #[cfg(unix)]
    {
        let vars = [("WAYLAND_DISPLAY", "/tmp/compositor")];
        assert_eq!(
            problem(
                env(&vars),
                |path| path == Path::new("/tmp/compositor"),
                || false
            ),
            None
        );
    }
}

#[test]
fn unreachable_wayland_is_refused_even_with_x11() {
    // winit takes Wayland when WAYLAND_DISPLAY is set and does not fall back to X11.
    let vars = [
        ("WAYLAND_DISPLAY", "wayland-9"),
        ("XDG_RUNTIME_DIR", "/run/user/1000"),
        ("DISPLAY", ":0"),
    ];
    let reason = problem(env(&vars), |_| false, || true).expect("refused");
    assert!(reason.contains("Wayland"), "{reason}");
    assert!(reason.contains("wayland-9"), "{reason}");

    // A relative name without XDG_RUNTIME_DIR cannot be found.
    let reason =
        problem(env(&[("WAYLAND_DISPLAY", "wayland-0")]), |_| true, || true).expect("refused");
    assert!(reason.contains("XDG_RUNTIME_DIR"), "{reason}");
}

#[test]
fn x11_display_is_opened() {
    assert_eq!(problem(env(&[("DISPLAY", ":0")]), |_| false, || true), None);
    let reason = problem(env(&[("DISPLAY", ":7")]), |_| true, || false).expect("refused");
    assert!(reason.contains("DISPLAY=:7"), "{reason}");
}

#[test]
fn inherited_wayland_socket_is_trusted() {
    assert_eq!(
        problem(env(&[("WAYLAND_SOCKET", "3")]), |_| false, || false),
        None
    );
}
