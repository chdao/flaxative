//! Game activity, Task 3 (spike): from an X11 window to the process that drew it, for an
//! ordinary client and for a client in another process-id namespace (*activity spikes §3*,
//! `docs/superpowers/research/2026-11-21-activity-spikes.md`).
//!
//! The window sources of the X11 capture path carry no process id yet (`desktop/linux.rs`,
//! `pid: None`); quick share (game activity spec §10) needs one to find the game's window.
//! Two answers exist: the window's `_NET_WM_PID` property, which the client writes itself,
//! and the X-Resource extension's `QueryClientIds` with `LocalClientPID`, which the X server
//! answers from the connection's peer credentials. This test asks both of a window whose
//! owner it started itself: directly, under `unshare --user --pid --fork` and under
//! `bwrap --unshare-pid --proc /proc` (what Flatpak does for every app), and compares them
//! with the process id the host sees.
//!
//! It runs only when opted in with `FLUXER_SPIKE_TESTS=1` **and** inside a display that
//! `tools/overlay-private-display.sh` started for that run; anywhere else it is skipped, or
//! refused before any connection when opted in outside the script. It never connects to the
//! session's own X server, lists no window but its own client's and reads `/proc` only for
//! the processes it started.
//!
//! ```text
//! FLUXER_SPIKE_TESTS=1 tools/overlay-private-display.sh xvfb -- \
//!     cargo test -p flaxative-capture --test window_pid_spike -- --nocapture
//! FLUXER_SPIKE_TESTS=1 tools/overlay-private-display.sh sway -- \
//!     cargo test -p flaxative-capture --test window_pid_spike -- --nocapture
//! ```
#![cfg(target_os = "linux")]

use std::path::Path;

/// The opt-in switch of this spike.
const OPT_IN_ENV: &str = "FLUXER_SPIKE_TESTS";
/// Set by the test on the copy of itself it starts as the window's owner.
const CLIENT_ENV: &str = "FLUXER_SPIKE_WINDOW_CLIENT";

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

/// The guard over the variables `get` returns (empty values count as unset): the same rule
/// as the overlay's private-display tests (`flaxative-platform/tests/common/private_display.rs`).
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

/// The process ids of a `/proc/<pid>/status` text's `NSpid:` line, outermost first.
fn nspid(status: &str) -> Vec<u32> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("NSpid:"))
        .map(|rest| {
            rest.split_whitespace()
                .map_while(|pid| pid.parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// The window id and the process id a client line (`window=<id> pid=<pid>`) reports; libtest
/// may have written `test spike_client ... ` before it on the same line.
fn parse_client_line(line: &str) -> Option<(u32, u32)> {
    let ids = &line[line.find("window=")?..];
    let (window, pid) = ids.trim().split_once(' ')?;
    let window = window.strip_prefix("window=")?.parse().ok()?;
    let pid = pid.strip_prefix("pid=")?.parse().ok()?;
    Some((window, pid))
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
    /// `bwrap --unshare-pid --dev-bind / / --proc /proc`: what Flatpak runs every app in
    /// (`flatpak-run.c`, `--unshare-pid` unless the parent shares its pids).
    Bwrap,
}

impl Wrapper {
    const ALL: [Wrapper; 3] = [Wrapper::Direct, Wrapper::Unshare, Wrapper::Bwrap];

    fn command(self, exe: &Path) -> std::process::Command {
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
            .args(["--exact", "spike_client", "--nocapture", "--test-threads=1"])
            .env(CLIENT_ENV, "1")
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

/// What the X server says about one window, and what the host knows about its owner.
#[derive(Debug)]
struct Observation {
    wrapper: Wrapper,
    /// The process id the client sees for itself (what it wrote into `_NET_WM_PID`).
    inner_pid: u32,
    /// The client's process id as the host sees it (`None`: not found among the test's
    /// descendants).
    host_pid: Option<u32>,
    /// `_NET_WM_PID` read back from the window.
    net_wm_pid: Option<u32>,
    /// XRes `QueryClientIds`, `LocalClientPID`, for the window's client.
    xres_pid: Option<u32>,
}

/// The window owner's side: a window with `_NET_WM_PID` set to its own process id as it sees
/// it (as toolkits do), its ids on stdout, then it waits for stdin to close.
#[test]
fn spike_client() {
    use std::io::{BufRead, Write};
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        AtomEnum, ConnectionExt, CreateWindowAux, PropMode, WindowClass,
    };
    use x11rb::wrapper::ConnectionExt as _;

    if std::env::var(CLIENT_ENV).as_deref() != Ok("1") {
        return;
    }
    // Only ever started by `window_pid_and_xres_per_namespace`, which checked the display.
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
    let net_wm_pid = conn
        .intern_atom(false, b"_NET_WM_PID")
        .unwrap()
        .reply()
        .unwrap()
        .atom;
    conn.change_property32(
        PropMode::REPLACE,
        window,
        net_wm_pid,
        AtomEnum::CARDINAL,
        &[std::process::id()],
    )
    .unwrap();
    conn.map_window(window).unwrap();
    // A round trip: the server has handled everything above before the line goes out.
    conn.get_input_focus().unwrap().reply().unwrap();
    let mut out = std::io::stdout().lock();
    writeln!(out, "window={window} pid={}", std::process::id()).unwrap();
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

/// Starts the client under `wrapper` and asks the X server about its window.
fn observe(wrapper: Wrapper, exe: &Path) -> Observation {
    use std::io::BufRead;
    use x11rb::connection::RequestConnection;
    use x11rb::protocol::res::{ClientIdMask, ClientIdSpec, ConnectionExt as _};
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};

    let mut child = wrapper.command(exe).spawn().expect("start the client");
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if let Some(ids) = parse_client_line(&line) {
                let _ = tx.send(ids);
                break;
            }
        }
    });
    let (window, inner_pid) = rx
        .recv_timeout(std::time::Duration::from_secs(30))
        .unwrap_or_else(|_| panic!("{wrapper:?}: the client reported no window"));

    let (conn, _) = x11rb::connect(None).expect("the private display");
    let net_wm_pid_atom = conn
        .intern_atom(false, b"_NET_WM_PID")
        .unwrap()
        .reply()
        .unwrap()
        .atom;
    let net_wm_pid = conn
        .get_property(false, window, net_wm_pid_atom, AtomEnum::CARDINAL, 0, 1)
        .unwrap()
        .reply()
        .ok()
        .and_then(|reply| reply.value32().and_then(|mut values| values.next()));
    let xres_pid = if conn
        .extension_information(x11rb::protocol::res::X11_EXTENSION_NAME)
        .unwrap()
        .is_some()
    {
        conn.res_query_version(1, 2).unwrap().reply().unwrap();
        conn.res_query_client_ids(&[ClientIdSpec {
            client: window,
            mask: ClientIdMask::LOCAL_CLIENT_PID,
        }])
        .unwrap()
        .reply()
        .ok()
        .and_then(|reply| {
            reply
                .ids
                .into_iter()
                .find(|id| id.spec.mask == ClientIdMask::LOCAL_CLIENT_PID)
                .and_then(|id| id.value.first().copied())
        })
    } else {
        None
    };

    // The host's id of the client: the child itself, or the one of its descendants whose
    // innermost namespace id is the one it reported. Only the test's own processes are read.
    let proc_root = Path::new("/proc");
    let host_pid = match wrapper {
        Wrapper::Direct => Some(child.id()),
        Wrapper::Unshare | Wrapper::Bwrap => {
            descendants(child.id(), proc_root).into_iter().find(|pid| {
                let status = std::fs::read_to_string(proc_root.join(format!("{pid}/status")))
                    .unwrap_or_default();
                let levels = nspid(&status);
                levels.len() > 1 && levels.last() == Some(&inner_pid)
            })
        }
    };

    drop(child.stdin.take());
    let _ = child.kill();
    let _ = child.wait();
    Observation {
        wrapper,
        inner_pid,
        host_pid,
        net_wm_pid,
        xres_pid,
    }
}

/// The spike: `_NET_WM_PID` and XRes for a direct client and for clients in another
/// process-id namespace, in a private display only.
#[test]
fn window_pid_and_xres_per_namespace() {
    let display = match guard_from(|name| std::env::var(name).ok()) {
        Guard::Skip(reason) => {
            eprintln!("skipped: {reason}");
            return;
        }
        Guard::Refuse(reason) => panic!("refused to run the window pid spike: {reason}"),
        Guard::Run(display) => display,
    };
    let kind = std::env::var("PRIVATE_DISPLAY_KIND").unwrap_or_default();
    let exe = std::env::current_exe().unwrap();
    eprintln!("display {display} ({kind})");
    eprintln!("| wrapper | pid inside | pid on the host | _NET_WM_PID | XRes LocalClientPID |");
    let mut seen = Vec::new();
    for wrapper in Wrapper::ALL {
        if !wrapper.installed() {
            eprintln!("| {wrapper:?} | not installed: not checked | | | |");
            continue;
        }
        let o = observe(wrapper, &exe);
        eprintln!(
            "| {:?} | {} | {:?} | {:?} | {:?} |",
            o.wrapper, o.inner_pid, o.host_pid, o.net_wm_pid, o.xres_pid
        );
        seen.push(o);
    }
    for o in &seen {
        // The property is whatever the client wrote: its own view of its id.
        assert_eq!(o.net_wm_pid, Some(o.inner_pid), "{o:?}");
        let host = o
            .host_pid
            .unwrap_or_else(|| panic!("host pid not found: {o:?}"));
        match o.wrapper {
            Wrapper::Direct => assert_eq!(o.inner_pid, host, "{o:?}"),
            // In another namespace the property is not the host's id ...
            Wrapper::Unshare | Wrapper::Bwrap => assert_ne!(o.inner_pid, host, "{o:?}"),
        }
        // ... and the X server's own answer is.
        assert_eq!(o.xres_pid, Some(host), "{o:?}");
    }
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
        assert!(matches!(
            guard_from(env(&[(OPT_IN_ENV, "")])),
            Guard::Skip(_)
        ));
    }

    #[test]
    fn guard_refuses_outside_the_private_display_script() {
        assert!(matches!(
            guard_from(env(&[(OPT_IN_ENV, "1"), ("DISPLAY", ":0")])),
            Guard::Refuse(_)
        ));
        let no_kind: Vec<_> = PRIVATE
            .iter()
            .copied()
            .filter(|(k, _)| *k != "PRIVATE_DISPLAY_KIND")
            .collect();
        assert!(matches!(guard_from(env(&no_kind)), Guard::Refuse(_)));
    }

    #[test]
    fn guard_refuses_the_inherited_display_and_runtime() {
        let mut same_display = PRIVATE.to_vec();
        same_display.retain(|(k, _)| *k != "DISPLAY");
        same_display.push(("DISPLAY", "unix:0.0"));
        assert!(matches!(guard_from(env(&same_display)), Guard::Refuse(_)));

        let mut same_runtime = PRIVATE.to_vec();
        same_runtime.retain(|(k, _)| *k != "XDG_RUNTIME_DIR");
        same_runtime.push(("XDG_RUNTIME_DIR", "/run/user/1000"));
        assert!(matches!(guard_from(env(&same_runtime)), Guard::Refuse(_)));

        let mut no_x = PRIVATE.to_vec();
        no_x.retain(|(k, _)| *k != "DISPLAY");
        assert!(matches!(guard_from(env(&no_x)), Guard::Refuse(_)));
    }

    #[test]
    fn guard_runs_inside_a_private_x_display() {
        assert_eq!(guard_from(env(PRIVATE)), Guard::Run(":7".to_owned()));
    }

    #[test]
    fn x_display_names_compare_without_screen_or_host_spelling() {
        assert_eq!(x_display(":0"), ":0");
        assert_eq!(x_display(":0.1"), ":0");
        assert_eq!(x_display("unix:0"), ":0");
        assert_eq!(x_display("localhost:3.0"), ":3");
        assert_ne!(x_display(":10"), x_display(":1"));
    }

    #[test]
    fn nspid_reads_every_level() {
        let status = "Name:\tx\nPid:\t4242\nNSpid:\t4242\t2\nPPid:\t1\n";
        assert_eq!(nspid(status), vec![4242, 2]);
        assert_eq!(nspid("NSpid:\t17\n"), vec![17]);
        assert!(nspid("Pid:\t17\n").is_empty());
        assert!(nspid("NSpid:\tgarbage\n").is_empty());
    }

    #[test]
    fn client_lines_parse() {
        assert_eq!(
            parse_client_line("window=2097153 pid=2"),
            Some((2_097_153, 2))
        );
        assert_eq!(
            parse_client_line("test spike_client ... window=2097152 pid=17"),
            Some((2_097_152, 17))
        );
        assert_eq!(parse_client_line("running 1 test"), None);
        assert_eq!(parse_client_line("window=x pid=2"), None);
    }

    #[test]
    fn descendants_follow_the_children_files() {
        let root = tempfile::tempdir().unwrap();
        let write = |pid: u32, children: &str| {
            let dir = root.path().join(format!("{pid}/task/{pid}"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("children"), children).unwrap();
        };
        write(100, "101 102 ");
        write(101, "103 ");
        write(102, "");
        write(103, "");
        let mut found = descendants(100, root.path());
        found.sort_unstable();
        assert_eq!(found, vec![101, 102, 103]);
        assert!(descendants(999, root.path()).is_empty());
    }
}
