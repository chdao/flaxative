//! Game activity, Task 15: the process id of an X11 window source (*activity spikes §3*,
//! `docs/superpowers/research/2026-11-21-activity-spikes.md`).
//!
//! The rule, [`window_pid`]: the X-Resource extension's `LocalClientPID` for the window's
//! client, which the X server takes from the connection's peer credentials and so names the
//! process as the host sees it, also for a client in another process-id namespace (a
//! Flatpak or `unshare`d game). `_NET_WM_PID` is never used: the client writes it itself, and
//! for a namespaced client it is an id of the namespace, which on the host belongs to some
//! other process. Without the extension, or when it answers nothing or 0, the source has no
//! id and quick share opens the picker.
//!
//! The table below runs everywhere. `window_sources_carry_the_owners_host_pid` asks the real
//! backend (`DesktopScreenCapturer`, libwebrtc's X11 window list plus XRes) for the window of
//! a client the test started itself, directly and in another process-id namespace. It runs
//! only when opted in with `FLUXER_X11_PID_TESTS=1` **and** inside a display that
//! `tools/overlay-private-display.sh` started for that run; anywhere else it is skipped, or
//! refused before any connection when opted in outside the script. It never connects to the
//! session's own X server and reads `/proc` only for the processes it started.
//!
//! ```text
//! FLUXER_X11_PID_TESTS=1 tools/overlay-private-display.sh xvfb -- \
//!     cargo test -p flaxative-capture --test x11_window_pid -- --nocapture
//! # XWayland under a compositor (libwebrtc reads the real environment, so hide Wayland):
//! FLUXER_X11_PID_TESTS=1 tools/overlay-private-display.sh sway -- \
//!     env -u WAYLAND_DISPLAY XDG_SESSION_TYPE=x11 \
//!     cargo test -p flaxative-capture --test x11_window_pid -- --nocapture
//! ```
#![cfg(target_os = "linux")]

use std::path::Path;

use flaxative_capture::desktop::window_pid;

#[test]
fn xres_wins() {
    assert_eq!(window_pid(Some(4_242_420)), Some(4_242_420));
    assert_eq!(window_pid(Some(1)), Some(1));
}

#[test]
fn property_alone_on_this_host() {
    // Without an XRes answer the window has no id, whatever `_NET_WM_PID` says: the rule
    // does not read the property at all (spikes §3: for a namespaced client it is another
    // process's id on the host).
    assert_eq!(window_pid(None), None);
}

#[test]
fn zero_is_none() {
    // An X server in another pid namespace answers 0 for a client it cannot see (spikes §3.1).
    assert_eq!(window_pid(Some(0)), None);
}

/// The opt-in switch of the private-display test.
const OPT_IN_ENV: &str = "FLUXER_X11_PID_TESTS";
/// Set by the test on the copy of itself it starts as the window's owner.
const CLIENT_ENV: &str = "FLUXER_X11_PID_WINDOW_CLIENT";
/// Set with [`CLIENT_ENV`]: the window title the client gives its window.
const TITLE_ENV: &str = "FLUXER_X11_PID_WINDOW_TITLE";

/// What the guard decided.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Guard {
    /// Not opted in: the test does nothing.
    Skip(String),
    /// Opted in, but not inside a private display: the test fails without connecting.
    Refuse(String),
    /// Inside a private X display (its name).
    Run(String),
}

/// The guard over the variables `get` returns (empty values count as unset): the rule of
/// `tests/window_pid_spike.rs` and of the overlay's private-display tests.
fn guard_from(get: impl Fn(&str) -> Option<String>) -> Guard {
    let get = |name: &str| get(name).filter(|value| !value.is_empty());
    if get(OPT_IN_ENV).as_deref() != Some("1") {
        return Guard::Skip(format!(
            "set {OPT_IN_ENV}=1 and run through tools/overlay-private-display.sh"
        ));
    }
    if get("OVERLAY_INHERITED_SET").as_deref() != Some("1") {
        return Guard::Refuse("not inside tools/overlay-private-display.sh".to_owned());
    }
    if get("PRIVATE_DISPLAY_KIND").is_none() {
        return Guard::Refuse("no PRIVATE_DISPLAY_KIND: not inside the script".to_owned());
    }
    let runtime = get("XDG_RUNTIME_DIR");
    if runtime.is_some() && runtime == get("OVERLAY_INHERITED_RUNTIME") {
        return Guard::Refuse("the runtime directory is the inherited one".to_owned());
    }
    let Some(x11) = get("DISPLAY") else {
        return Guard::Refuse("no private X display is set".to_owned());
    };
    if let Some(inherited) = get("OVERLAY_INHERITED_DISPLAY")
        && x_display(&x11) == x_display(&inherited)
    {
        return Guard::Refuse("DISPLAY is the inherited one".to_owned());
    }
    Guard::Run(x11)
}

/// An X display name without its screen and with the local host spelt one way: `:0`,
/// `:0.1`, `unix:0` are all `:0`.
fn x_display(name: &str) -> String {
    let Some((host, rest)) = name.rsplit_once(':') else {
        return name.to_owned();
    };
    let number = rest.split('.').next().unwrap_or(rest);
    let host = if host == "unix" || host == "localhost" {
        ""
    } else {
        host
    };
    format!("{host}:{number}")
}

/// The descendants of `root`, from the `children` files of the processes the test started.
fn descendants(root: u32, proc_root: &Path) -> Vec<u32> {
    let mut found = Vec::new();
    let mut frontier = vec![root];
    while let Some(pid) = frontier.pop() {
        let file = proc_root.join(format!("{pid}/task/{pid}/children"));
        let Ok(children) = std::fs::read_to_string(file) else {
            continue;
        };
        for child in children
            .split_whitespace()
            .filter_map(|c| c.parse::<u32>().ok())
        {
            if child != root && !found.contains(&child) {
                found.push(child);
                frontier.push(child);
            }
        }
    }
    found
}

/// How the window's owner is started.
#[derive(Clone, Copy, Debug)]
enum Wrapper {
    /// A child of the test.
    Direct,
    /// `unshare --user --map-root-user --pid --fork`: a new user and process-id namespace.
    Unshare,
    /// `bwrap --unshare-pid --dev-bind / / --proc /proc`: what Flatpak runs every app in.
    Bwrap,
}

impl Wrapper {
    const ALL: [Wrapper; 3] = [Wrapper::Direct, Wrapper::Unshare, Wrapper::Bwrap];

    fn command(self, exe: &Path, title: &str) -> std::process::Command {
        let mut command = match self {
            Wrapper::Direct => std::process::Command::new(exe),
            Wrapper::Unshare => {
                let mut c = std::process::Command::new("unshare");
                c.args(["--user", "--map-root-user", "--pid", "--fork"])
                    .arg(exe);
                c
            }
            Wrapper::Bwrap => {
                let mut c = std::process::Command::new("bwrap");
                c.args(["--unshare-pid", "--dev-bind", "/", "/", "--proc", "/proc"])
                    .arg(exe);
                c
            }
        };
        command
            .args([
                "--exact",
                "window_client",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CLIENT_ENV, "1")
            .env(TITLE_ENV, title)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        command
    }

    fn installed(self) -> bool {
        let program = match self {
            Wrapper::Direct => return true,
            Wrapper::Unshare => "unshare",
            Wrapper::Bwrap => "bwrap",
        };
        std::process::Command::new(program)
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }
}

/// The window owner's side: a mapped, titled top-level window in the normal state (what a
/// window manager would mark, so libwebrtc lists it), `_NET_WM_PID` set to its own id as it
/// sees it (as toolkits do); `ready` on stdout, then it waits for stdin to close.
#[test]
fn window_client() {
    use std::io::{BufRead, Write};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        AtomEnum, ConnectionExt, CreateWindowAux, PropMode, WindowClass,
    };
    use x11rb::wrapper::ConnectionExt as _;

    if std::env::var(CLIENT_ENV).as_deref() != Ok("1") {
        return;
    }
    let title = std::env::var(TITLE_ENV).unwrap_or_default();
    // Only ever started by `window_sources_carry_the_owners_host_pid`, which checked the
    // display.
    let (conn, screen) = x11rb::connect(None).expect("the private display");
    let root = conn.setup().roots[screen].root;
    let window = conn.generate_id().unwrap();
    conn.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        window,
        root,
        0,
        0,
        64,
        64,
        0,
        WindowClass::INPUT_OUTPUT,
        x11rb::COPY_FROM_PARENT,
        &CreateWindowAux::new(),
    )
    .unwrap();
    let atom = |name: &[u8]| conn.intern_atom(false, name).unwrap().reply().unwrap().atom;
    let (net_wm_pid, wm_state) = (atom(b"_NET_WM_PID"), atom(b"WM_STATE"));
    // A bare Xvfb has no window manager to create the EWMH atoms, and libwebrtc's window list
    // asks for properties by atoms it looks up without creating them (an Xlib `BadAtom`
    // would end the test process): create them, as any window manager does at start.
    for name in [
        &b"_NET_WM_WINDOW_TYPE"[..],
        b"_NET_WM_WINDOW_TYPE_NORMAL",
        b"_NET_WM_STATE",
        b"_NET_WM_STATE_HIDDEN",
        b"_NET_WM_NAME",
        b"_NET_WM_ICON",
        b"_NET_FRAME_EXTENTS",
        b"_NET_ACTIVE_WINDOW",
        b"_NET_CLIENT_LIST",
        b"_NET_CLIENT_LIST_STACKING",
        b"_NET_WM_DESKTOP",
        b"_NET_CURRENT_DESKTOP",
        b"UTF8_STRING",
    ] {
        atom(name);
    }
    conn.change_property32(
        PropMode::REPLACE,
        window,
        net_wm_pid,
        AtomEnum::CARDINAL,
        &[std::process::id()],
    )
    .unwrap();
    conn.change_property8(
        PropMode::REPLACE,
        window,
        AtomEnum::WM_NAME,
        AtomEnum::STRING,
        title.as_bytes(),
    )
    .unwrap();
    // ICCCM WM_STATE { state: NormalState (1), icon: None }.
    conn.change_property32(PropMode::REPLACE, window, wm_state, wm_state, &[1, 0])
        .unwrap();
    conn.map_window(window).unwrap();
    // A round trip: the server has handled everything above before the line goes out.
    conn.get_input_focus().unwrap().reply().unwrap();
    let mut out = std::io::stdout().lock();
    writeln!(out, "ready").unwrap();
    out.flush().unwrap();
    drop(out);
    let mut line = String::new();
    while std::io::stdin()
        .lock()
        .read_line(&mut line)
        .is_ok_and(|n| n > 0)
    {
        line.clear();
    }
}

/// The real backend lists a client's window with the client's id on the host: its own for a
/// direct child, the host's (not the namespace's) for a namespaced one.
#[test]
fn window_sources_carry_the_owners_host_pid() {
    use std::io::BufRead;

    use flaxative_capture::{DesktopScreenCapturer, ScreenCapturer, SourceKind};

    let display = match guard_from(|name| std::env::var(name).ok()) {
        Guard::Skip(reason) => {
            eprintln!("skipped: {reason}");
            return;
        }
        Guard::Refuse(reason) => panic!("refused to run the window pid test: {reason}"),
        Guard::Run(display) => display,
    };
    let exe = std::env::current_exe().unwrap();
    // libwebrtc reads the process environment for the session; an X11 session only.
    let x11_env = |name: &str| match name {
        "WAYLAND_DISPLAY" | "XDG_SESSION_TYPE" => None,
        other => std::env::var(other).ok(),
    };
    eprintln!("display {display}");
    let mut checked = 0;
    for (n, wrapper) in Wrapper::ALL.into_iter().enumerate() {
        if !wrapper.installed() {
            eprintln!("{wrapper:?}: not installed, not checked");
            continue;
        }
        let title = format!("fluxer-x11-window-pid-{n}");
        let mut child = wrapper
            .command(&exe, &title)
            .spawn()
            .expect("start the client");
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if line.contains("ready") {
                    let _ = tx.send(());
                    break;
                }
            }
        });
        rx.recv_timeout(std::time::Duration::from_secs(30))
            .unwrap_or_else(|_| panic!("{wrapper:?}: the client reported no window"));

        let mut capturer = DesktopScreenCapturer::with_env(x11_env).expect("an X11 capturer");
        // Under a window manager the map is a request it answers in its own time: list until
        // the window shows up.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let source = loop {
            let sources = capturer.list_sources(false).expect("the source list");
            if let Some(source) = sources
                .into_iter()
                .find(|s| s.kind == SourceKind::Window && s.title == title)
            {
                break source;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{wrapper:?}: the client's window is not listed"
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
        };
        let family: Vec<u32> = std::iter::once(child.id())
            .chain(descendants(child.id(), Path::new("/proc")))
            .collect();
        let pid = source.pid.expect("the window has a process id");
        match wrapper {
            Wrapper::Direct => assert_eq!(pid, child.id(), "{wrapper:?}"),
            // Inside its namespace the client is 1 or 2; the source names its host id, one of
            // the processes the test started.
            Wrapper::Unshare | Wrapper::Bwrap => {
                assert!(pid > 2, "{wrapper:?}: {pid} is a namespace's id");
                assert!(
                    family.contains(&pid),
                    "{wrapper:?}: {pid} not in {family:?}"
                );
            }
        }
        // Its state hints (quick share chooses among a game's windows by them): the client's
        // 64×64 window, not fullscreen, not hidden.
        assert_eq!(source.hints.size, Some((64, 64)), "{wrapper:?}");
        assert!(
            !source.hints.fullscreen && !source.hints.minimized,
            "{wrapper:?}"
        );
        // Source ids are unchanged: still `window:<X11 window id>`.
        assert!(source.id.starts_with("window:"), "{}", source.id);
        eprintln!("{wrapper:?}: ok");
        checked += 1;

        drop(child.stdin.take());
        let _ = child.kill();
        let _ = child.wait();
    }
    assert!(checked > 0);
}

#[cfg(test)]
mod pure {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        }
    }

    const PRIVATE: &[(&str, &str)] = &[
        (OPT_IN_ENV, "1"),
        ("OVERLAY_INHERITED_SET", "1"),
        ("PRIVATE_DISPLAY_KIND", "xvfb"),
        ("XDG_RUNTIME_DIR", "/tmp/overlay-private.x/run"),
        ("OVERLAY_INHERITED_RUNTIME", "/run/user/1000"),
        ("OVERLAY_INHERITED_DISPLAY", ":0"),
        ("DISPLAY", ":7"),
    ];

    #[test]
    fn guard_skips_without_the_opt_in() {
        assert!(matches!(guard_from(env(&[])), Guard::Skip(_)));
        assert!(matches!(
            guard_from(env(&[(OPT_IN_ENV, "0")])),
            Guard::Skip(_)
        ));
    }

    #[test]
    fn guard_refuses_the_session_display() {
        assert!(matches!(
            guard_from(env(&[(OPT_IN_ENV, "1"), ("DISPLAY", ":0")])),
            Guard::Refuse(_)
        ));
        let mut same_display = PRIVATE.to_vec();
        same_display.retain(|(k, _)| *k != "DISPLAY");
        same_display.push(("DISPLAY", "unix:0.0"));
        assert!(matches!(guard_from(env(&same_display)), Guard::Refuse(_)));
        let mut same_runtime = PRIVATE.to_vec();
        same_runtime.retain(|(k, _)| *k != "XDG_RUNTIME_DIR");
        same_runtime.push(("XDG_RUNTIME_DIR", "/run/user/1000"));
        assert!(matches!(guard_from(env(&same_runtime)), Guard::Refuse(_)));
    }

    #[test]
    fn guard_runs_inside_a_private_x_display() {
        assert_eq!(guard_from(env(PRIVATE)), Guard::Run(":7".to_owned()));
    }
}
