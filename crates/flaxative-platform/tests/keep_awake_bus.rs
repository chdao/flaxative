//! Keeping the display awake on Linux (#913), against fake inhibitor services on a private
//! bus: `dbus-daemon` with a minimal configuration that activates no service, so no
//! inhibitor ever reaches the desktop (an inhibitor taken on the real session would keep the
//! owner's screen awake). The client is given the private bus's address
//! (`keep_awake::on_bus`); nothing here reads `DBUS_SESSION_BUS_ADDRESS`.
//!
//! Each test serves some of the portal's `org.freedesktop.portal.Inhibit`,
//! `org.freedesktop.ScreenSaver` and `org.gnome.SessionManager`, and checks which one the
//! client takes, with what, and that dropping the inhibition releases exactly that one.
//!
//! Needs `dbus-daemon` (Debian/Ubuntu package `dbus`).
#![cfg(all(unix, not(target_os = "macos")))]

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Set in the child process of [`inhibition_ends_with_the_process`]: the bus to inhibit on.
const CHILD: &str = "FLUXER_KEEP_AWAKE_BUS_CHILD";

use flaxative_platform::keep_awake::{self, KeepAwakeError, Method, REASON};
use flaxative_platform::{APP_DISPLAY_NAME, APP_ID};
use futures_util::StreamExt;
use zbus::OwnedVariant;
use zbus::message::Type;

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const SCREENSAVER: &str = "org.freedesktop.ScreenSaver";
const GNOME_SESSION: &str = "org.gnome.SessionManager";
/// The request handle the fake portal answers.
const HANDLE: &str = "/org/freedesktop/portal/desktop/request/1_1/flaxative";
const SCREENSAVER_COOKIE: u32 = 41;
const GNOME_COOKIE: u32 = 42;

/// A private bus: the daemon is killed when this is dropped.
struct Bus {
    daemon: Child,
    address: String,
    _dir: tempfile::TempDir,
}

impl Bus {
    fn start() -> Self {
        let dir = tempfile::tempdir().expect("temp dir");
        // No <servicedir>: nothing is activated, the desktop's portal included.
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
            dir.path().display()
        );
        let config_path = dir.path().join("bus.conf");
        std::fs::write(&config_path, config).expect("write bus config");
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config_path.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("dbus-daemon runs (Debian/Ubuntu package `dbus`)");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().expect("stdout"))
            .read_line(&mut address)
            .expect("the bus address");
        let address = address.trim().to_owned();
        assert!(!address.is_empty(), "dbus-daemon printed no address");
        Self {
            daemon,
            address,
            _dir: dir,
        }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

/// A call one of the fake services received.
#[derive(Debug, PartialEq)]
struct Call {
    interface: String,
    member: String,
    path: String,
    /// What the call carried, as text: the flags, reason and cookie.
    args: String,
}

/// Serves `names` on `address` until the process ends; each call goes to the receiver
/// returned. Returns once the names are owned.
fn serve(address: &str, names: &'static [&'static str]) -> mpsc::Receiver<Call> {
    serve_with_senders(address, names).0
}

/// [`serve`], also returning the unique bus name of each caller, call by call.
fn serve_with_senders(
    address: &str,
    names: &'static [&'static str],
) -> (mpsc::Receiver<Call>, mpsc::Receiver<String>) {
    let (calls_tx, calls_rx) = mpsc::channel();
    let (senders_tx, senders_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    let address = address.to_owned();
    std::thread::spawn(move || {
        zbus::block_on(async move {
            let connection = zbus::connection::Builder::address(address.as_str())
                .build()
                .await
                .expect("connect to the private bus");
            for name in names {
                connection.request_name(*name).await.expect("own the name");
            }
            let mut messages = zbus::MessageStream::from(&connection);
            ready_tx.send(()).expect("ready");
            while let Some(Ok(message)) = messages.next().await {
                let header = message.header();
                if header.message_type() != Type::MethodCall {
                    continue;
                }
                let interface = header
                    .interface()
                    .map(|i| i.as_str().to_owned())
                    .unwrap_or_default();
                let member = header
                    .member()
                    .map(|m| m.as_str().to_owned())
                    .unwrap_or_default();
                let path = header
                    .path()
                    .map(|p| p.as_str().to_owned())
                    .unwrap_or_default();
                let body = message.body();
                let (args, replied) = match (interface.as_str(), member.as_str()) {
                    ("org.freedesktop.portal.Inhibit", "Inhibit") => {
                        let (window, flags, options): (String, u32, HashMap<String, OwnedVariant>) =
                            body.deserialize().expect("Inhibit(s, u, a{sv})");
                        let reason: String = options["reason"]
                            .try_clone()
                            .expect("clone")
                            .try_into()
                            .expect("a string");
                        assert!(options.contains_key("handle_token"), "{options:?}");
                        let handle = zbus::ObjectPath::try_from(HANDLE).expect("a path");
                        (
                            format!("window={window:?} flags={flags} reason={reason}"),
                            connection.reply(&header, &(handle,)).await,
                        )
                    }
                    ("org.freedesktop.portal.Request", "Close") => {
                        (String::new(), connection.reply(&header, &()).await)
                    }
                    ("org.freedesktop.ScreenSaver", "Inhibit") => {
                        let (app, reason): (String, String) =
                            body.deserialize().expect("Inhibit(s, s)");
                        (
                            format!("app={app} reason={reason}"),
                            connection.reply(&header, &(SCREENSAVER_COOKIE,)).await,
                        )
                    }
                    ("org.gnome.SessionManager", "Inhibit") => {
                        let (app, xid, reason, flags): (String, u32, String, u32) =
                            body.deserialize().expect("Inhibit(s, u, s, u)");
                        (
                            format!("app={app} xid={xid} reason={reason} flags={flags}"),
                            connection.reply(&header, &(GNOME_COOKIE,)).await,
                        )
                    }
                    ("org.freedesktop.ScreenSaver", "UnInhibit")
                    | ("org.gnome.SessionManager", "Uninhibit") => {
                        let (cookie,): (u32,) = body.deserialize().expect("(u)");
                        (
                            format!("cookie={cookie}"),
                            connection.reply(&header, &()).await,
                        )
                    }
                    _ => continue,
                };
                replied.expect("reply");
                if let Some(sender) = header.sender() {
                    let _ = senders_tx.send(sender.as_str().to_owned());
                }
                let _ = calls_tx.send(Call {
                    interface,
                    member,
                    path,
                    args,
                });
            }
        });
    });
    ready_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the fake services are up");
    (calls_rx, senders_rx)
}

fn next(calls: &mpsc::Receiver<Call>) -> Call {
    calls
        .recv_timeout(Duration::from_secs(10))
        .expect("a call reached the fake service")
}

fn call(interface: &str, member: &str, path: &str, args: String) -> Call {
    Call {
        interface: interface.to_owned(),
        member: member.to_owned(),
        path: path.to_owned(),
        args,
    }
}

#[test]
fn portal_first_and_closed_on_release() {
    let bus = Bus::start();
    // All three are there: the portal is asked first.
    let calls = serve(&bus.address, &[PORTAL, SCREENSAVER, GNOME_SESSION]);
    let inhibition = keep_awake::on_bus(&bus.address)
        .acquire()
        .expect("the portal inhibits");
    assert_eq!(inhibition.method(), Method::Portal);
    assert_eq!(
        next(&calls),
        call(
            "org.freedesktop.portal.Inhibit",
            "Inhibit",
            "/org/freedesktop/portal/desktop",
            format!("window=\"\" flags=8 reason={REASON}"),
        )
    );
    assert!(calls.try_recv().is_err(), "only the portal is asked");

    drop(inhibition);
    assert_eq!(
        next(&calls),
        call(
            "org.freedesktop.portal.Request",
            "Close",
            HANDLE,
            String::new()
        )
    );
    assert!(calls.try_recv().is_err());
}

#[test]
fn screensaver_without_the_portal() {
    let bus = Bus::start();
    let calls = serve(&bus.address, &[SCREENSAVER, GNOME_SESSION]);
    let inhibition = keep_awake::on_bus(&bus.address)
        .acquire()
        .expect("the screensaver inhibits");
    assert_eq!(inhibition.method(), Method::ScreenSaver);
    assert_eq!(
        next(&calls),
        call(
            SCREENSAVER,
            "Inhibit",
            "/org/freedesktop/ScreenSaver",
            format!("app={APP_DISPLAY_NAME} reason={REASON}"),
        )
    );
    drop(inhibition);
    assert_eq!(
        next(&calls),
        call(
            SCREENSAVER,
            "UnInhibit",
            "/org/freedesktop/ScreenSaver",
            format!("cookie={SCREENSAVER_COOKIE}"),
        )
    );
    assert!(calls.try_recv().is_err());
}

#[test]
fn gnome_session_last() {
    let bus = Bus::start();
    let calls = serve(&bus.address, &[GNOME_SESSION]);
    let inhibition = keep_awake::on_bus(&bus.address)
        .acquire()
        .expect("gnome-session inhibits");
    assert_eq!(inhibition.method(), Method::GnomeSession);
    assert_eq!(
        next(&calls),
        call(
            GNOME_SESSION,
            "Inhibit",
            "/org/gnome/SessionManager",
            format!("app={APP_ID} xid=0 reason={REASON} flags=8"),
        )
    );
    drop(inhibition);
    assert_eq!(
        next(&calls),
        call(
            GNOME_SESSION,
            "Uninhibit",
            "/org/gnome/SessionManager",
            format!("cookie={GNOME_COOKIE}"),
        )
    );
    assert!(calls.try_recv().is_err());
}

#[test]
fn nothing_to_inhibit_with_is_an_error_not_a_hang() {
    let bus = Bus::start();
    let started = Instant::now();
    let result = keep_awake::on_bus(&bus.address).acquire();
    assert!(
        matches!(result, Err(KeepAwakeError::Unsupported)),
        "{:?}",
        result.err()
    );
    let result = keep_awake::on_bus("unix:path=/nonexistent/flaxative-test/bus").acquire();
    assert!(
        matches!(result, Err(KeepAwakeError::NoBus(_))),
        "{:?}",
        result.err()
    );
    // A hang bound, generous for a loaded or parallel CI runner.
    assert!(started.elapsed() < Duration::from_secs(60));
}

/// The inhibitors release what a client holds when its bus connection goes, so an inhibition
/// cannot outlive the process, a crash included: the client's connection is the inhibition's
/// own, and it is gone once the process is. The child takes the portal's inhibition and exits
/// without releasing it.
#[test]
fn inhibition_ends_with_the_process() {
    let bus = Bus::start();
    let (calls, senders) = serve_with_senders(&bus.address, &[PORTAL]);
    let output = Command::new(std::env::current_exe().expect("this test binary"))
        .args(["child_side", "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, &bus.address)
        .output()
        .expect("run the child side");
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(next(&calls).member, "Inhibit");
    assert!(calls.try_recv().is_err(), "the child released nothing");
    let child = senders
        .recv_timeout(Duration::from_secs(10))
        .expect("the child's name");

    // The daemon notices the closed socket on its own time: asked until it has.
    let gone = zbus::block_on(async {
        let connection = zbus::connection::Builder::address(bus.address.as_str())
            .build()
            .await
            .expect("connect to the private bus");
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            let reply = connection
                .call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus"),
                    "NameHasOwner",
                    &(child.as_str(),),
                )
                .await
                .expect("NameHasOwner");
            if !reply.body().deserialize::<bool>().expect("a bool") {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    });
    assert!(gone, "the child's connection {child} outlived it");
}

/// The child side of [`inhibition_ends_with_the_process`]. Does nothing in a plain test run.
#[test]
fn child_side() {
    let Some(address) = std::env::var_os(CHILD) else {
        return;
    };
    let address = address.into_string().expect("a UTF-8 address");
    let inhibition = keep_awake::on_bus(&address)
        .acquire()
        .expect("the portal inhibits");
    assert_eq!(inhibition.method(), Method::Portal);
    // As a crash would: the process ends with the inhibition held.
    std::mem::forget(inhibition);
    std::process::exit(0);
}
