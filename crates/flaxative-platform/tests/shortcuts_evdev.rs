//! Global shortcuts by direct input (Desktop shell 29, spec §8.3, §12): the evdev back end's
//! state machine (every OS), its start on a folder of nodes that are no devices, and the
//! logind gate on a private bus (Linux).
//!
//! No test here opens `/dev/input`. The opt-in test `virtual_keyboard_seen`
//! (`FLUXER_UINPUT_TESTS=1`, `/dev/uinput` writable) makes a virtual keyboard and reads only
//! that device; its one key press (`F24`) does reach the desktop session.

use flaxative_core::shell::{BackendKind, ShortcutInput};
use flaxative_platform::shortcuts::evdev::{
    DeviceId, EvdevState, RawEvent, SYN_DROPPED, SYN_REPORT, is_full_keyboard,
};
use flaxative_platform::shortcuts::keys;

const KEY_A: u16 = 30;
const KEY_B: u16 = 48;
const LEFT_CTRL: u16 = 29;
const LEFT_SHIFT: u16 = 42;
const RIGHT_SHIFT: u16 = 54;

const KEYBOARD: DeviceId = DeviceId(0);
const MOUSE: DeviceId = DeviceId(1);

fn press(code: u16) -> RawEvent {
    RawEvent::key(code, 1)
}

fn release(code: u16) -> RawEvent {
    RawEvent::key(code, 0)
}

fn repeat(code: u16) -> RawEvent {
    RawEvent::key(code, 2)
}

fn report() -> RawEvent {
    RawEvent::syn(SYN_REPORT)
}

/// A state with a keyboard and a mouse, the session active.
fn active() -> EvdevState {
    let mut state = EvdevState::new();
    state.add_device(KEYBOARD);
    state.add_device(MOUSE);
    assert!(state.set_active(true).is_empty());
    state
}

fn feed(state: &mut EvdevState, device: DeviceId, events: &[RawEvent]) -> Vec<ShortcutInput> {
    state.feed(device, events, &mut || panic!("no resync expected"))
}

/// (DOM code or mouse button, pressed) of each input.
fn summary(inputs: &[ShortcutInput]) -> Vec<(String, bool)> {
    inputs
        .iter()
        .map(|input| {
            let name = match (&input.code, input.mouse_button) {
                (Some(code), _) => code.clone(),
                (None, Some(button)) => format!("mouse{button}"),
                (None, None) => "?".to_owned(),
            };
            (name, input.pressed)
        })
        .collect()
}

fn s(name: &str, pressed: bool) -> (String, bool) {
    (name.to_owned(), pressed)
}

#[test]
fn state_machine_press_release_repeat() {
    let mut state = active();
    let inputs = feed(
        &mut state,
        KEYBOARD,
        &[
            press(KEY_A),
            report(),
            repeat(KEY_A),
            report(),
            repeat(KEY_A),
            release(KEY_A),
            report(),
        ],
    );
    // Auto-repeat is ignored: one press, one release.
    assert_eq!(summary(&inputs), vec![s("KeyA", true), s("KeyA", false)]);
    let a = &inputs[0];
    assert_eq!(
        a.raw_code,
        u32::from(KEY_A),
        "the evdev code is the raw code"
    );
    assert_eq!(a.layout_key, None, "evdev knows no layout");
    assert_eq!(a.mouse_button, None);
    assert!(a.unflagged_modifiers.is_empty());
    assert_eq!(a.modifiers, flaxative_core::shell::Modifiers::default());

    // Mouse side buttons by the browser's numbering.
    let inputs = feed(
        &mut state,
        MOUSE,
        &[
            press(keys::BTN_SIDE),
            release(keys::BTN_SIDE),
            press(keys::BTN_EXTRA),
        ],
    );
    assert_eq!(
        summary(&inputs),
        vec![s("mouse3", true), s("mouse3", false), s("mouse4", true)]
    );
    assert_eq!(inputs[0].code, None);

    // A key with no DOM code, and codes that are not keys (a gamepad button, a relative
    // axis), make nothing.
    let unnamed = (1..0x100)
        .find(|code| keys::evdev_to_dom(*code).is_none())
        .expect("a key code without a DOM code");
    let nothing = feed(
        &mut state,
        KEYBOARD,
        &[
            press(unnamed),
            release(unnamed),
            press(0x130),
            RawEvent {
                kind: 0x02,
                code: 0,
                value: 5,
            },
            report(),
        ],
    );
    assert!(nothing.is_empty());

    // An unknown device makes nothing.
    assert!(feed(&mut state, DeviceId(9), &[press(KEY_A)]).is_empty());
}

#[test]
fn syn_dropped_resyncs() {
    let mut state = active();
    let held = feed(
        &mut state,
        KEYBOARD,
        &[press(LEFT_CTRL), press(KEY_A), report()],
    );
    assert_eq!(
        summary(&held),
        vec![s("ControlLeft", true), s("KeyA", true)]
    );

    // Events between SYN_DROPPED and the next SYN_REPORT are skipped (the release of A, the
    // press of B); the device then says only Ctrl is down: A is released, with Ctrl held.
    let mut asked = 0;
    let inputs = state.feed(
        KEYBOARD,
        &[
            RawEvent::syn(SYN_DROPPED),
            release(KEY_A),
            press(KEY_B),
            report(),
            press(KEY_B),
        ],
        &mut || {
            asked += 1;
            Some(vec![LEFT_CTRL, KEY_B])
        },
    );
    assert_eq!(asked, 1);
    // B, down in the key state, is taken as held without a press of its own; the press after
    // the report is delivered.
    assert_eq!(summary(&inputs), vec![s("KeyA", false), s("KeyB", true)]);
    assert!(inputs[0].modifiers.ctrl, "Ctrl is still held");

    // The key state cannot be read: everything the device held is released.
    let inputs = state.feed(
        KEYBOARD,
        &[RawEvent::syn(SYN_DROPPED), report()],
        &mut || None,
    );
    assert_eq!(
        summary(&inputs),
        vec![s("ControlLeft", false), s("KeyB", false)]
    );
    assert!(state.release_all().is_empty());
}

#[test]
fn modifiers_across_devices() {
    let mut state = active();
    let _ = feed(
        &mut state,
        KEYBOARD,
        &[press(LEFT_CTRL), press(RIGHT_SHIFT)],
    );
    let inputs = feed(&mut state, MOUSE, &[press(keys::BTN_EXTRA)]);
    assert_eq!(summary(&inputs), vec![s("mouse4", true)]);
    let modifiers = inputs[0].modifiers;
    assert!(modifiers.ctrl && modifiers.shift && !modifiers.alt && !modifiers.meta);

    // A modifier's own press carries itself; its release does not.
    let mut state = active();
    let inputs = feed(
        &mut state,
        KEYBOARD,
        &[press(LEFT_SHIFT), release(LEFT_SHIFT)],
    );
    assert!(inputs[0].modifiers.shift);
    assert!(!inputs[1].modifiers.shift);

    // The same key held on two devices is released only when neither holds it.
    let mut state = active();
    let _ = feed(&mut state, KEYBOARD, &[press(KEY_A)]);
    let _ = feed(&mut state, MOUSE, &[press(KEY_A)]);
    assert!(
        state.remove_device(MOUSE).is_empty(),
        "the keyboard still holds A"
    );
    assert_eq!(
        summary(&state.remove_device(KEYBOARD)),
        vec![s("KeyA", false)]
    );
    assert!(state.remove_device(KEYBOARD).is_empty());
}

#[test]
fn inactive_session_releases_and_mutes() {
    // Not delivering until the session is known to be active.
    let mut state = EvdevState::new();
    state.add_device(KEYBOARD);
    assert!(!state.delivering());
    assert!(feed(&mut state, KEYBOARD, &[press(KEY_A)]).is_empty());

    let mut state = active();
    let _ = feed(&mut state, KEYBOARD, &[press(LEFT_CTRL), press(KEY_A)]);
    // The session goes inactive (locked, another seat's turn): everything is released.
    let released = state.set_active(false);
    assert_eq!(
        summary(&released),
        vec![s("ControlLeft", false), s("KeyA", false)]
    );
    assert!(!released[1].modifiers.ctrl, "nothing is held any more");
    assert!(!state.delivering());
    // Nothing is read while inactive, and nothing is released twice.
    assert!(feed(&mut state, KEYBOARD, &[press(KEY_B), release(KEY_A)]).is_empty());
    assert!(state.set_active(false).is_empty());
    // Active again: delivered again, from a clean slate.
    assert!(state.set_active(true).is_empty());
    assert_eq!(
        summary(&feed(&mut state, KEYBOARD, &[press(KEY_B)])),
        vec![s("KeyB", true)]
    );
}

#[test]
fn full_keyboard_needs_the_first_rows() {
    assert!(is_full_keyboard(|code| code < 0x100));
    assert!(!is_full_keyboard(|code| code != 16), "no Q");
    assert!(!is_full_keyboard(|code| code >= 0x110), "a mouse");
}

#[cfg(target_os = "linux")]
mod linux {
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use flaxative_core::shell::BackendKind;
    use flaxative_platform::shortcuts::evdev::{
        EvdevBackend, EvdevOptions, SessionGating, SessionWatch, keyboard_readable_in,
    };
    use flaxative_platform::shortcuts::{
        BackendError, BackendOutput, ShortcutBackend, ShortcutSink, system_backend,
    };
    use zbus::OwnedObjectPath;
    use zbus::object_server::SignalEmitter;
    use zbus::{Connection, interface};

    fn options(dir: &std::path::Path) -> EvdevOptions {
        EvdevOptions {
            input_dir: dir.to_path_buf(),
            seat: "seat0".to_owned(),
            gating: SessionGating::Off,
        }
    }

    #[test]
    fn unreadable_reports_permission() {
        let dir = tempfile::tempdir().expect("temp dir");
        let node = dir.path().join("event0");
        std::fs::write(&node, b"").expect("node");
        std::fs::set_permissions(&node, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        if std::fs::File::open(&node).is_ok() {
            eprintln!("skipped: this user reads a mode 000 file (root)");
            return;
        }
        let (sink, outputs) = ShortcutSink::channel();
        let mut backend = EvdevBackend::with_options(options(dir.path()));
        assert_eq!(backend.kind(), BackendKind::Evdev);
        assert_eq!(backend.start(sink), Err(BackendError::Permission));
        assert!(outputs.try_recv().is_err(), "a failed start sends nothing");
        assert!(!keyboard_readable_in(dir.path()));
        backend.stop();
        assert!(outputs.try_recv().is_err(), "nothing ran, nothing stops");
    }

    #[test]
    fn no_keyboard_is_start_failed() {
        // An empty folder, and a node that is a plain file (not an input device).
        let dir = tempfile::tempdir().expect("temp dir");
        let (sink, outputs) = ShortcutSink::channel();
        let mut backend = EvdevBackend::with_options(options(dir.path()));
        assert_eq!(backend.start(sink.clone()), Err(BackendError::StartFailed));
        std::fs::write(dir.path().join("event3"), b"not a device").expect("node");
        assert_eq!(backend.start(sink), Err(BackendError::StartFailed));
        assert!(!keyboard_readable_in(dir.path()));
        assert!(outputs.try_recv().is_err());
    }

    #[test]
    fn system_backend_is_evdev() {
        let backend = system_backend(BackendKind::Evdev).expect("Linux has direct input");
        assert_eq!(backend.kind(), BackendKind::Evdev);
        // Dropped without a start: nothing to stop.
    }

    /// A private bus: the daemon is killed when this is dropped.
    struct Bus {
        daemon: Child,
        address: String,
        _dir: tempfile::TempDir,
    }

    impl Bus {
        fn start() -> Self {
            let dir = tempfile::tempdir().expect("temp dir");
            // No <servicedir>: nothing is activated.
            let config = format!(
                r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>system</type>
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

    const SESSION_PATH: &str = "/org/freedesktop/login1/session/c7";

    /// `org.freedesktop.login1.Manager`: knows one session, `c7`.
    struct Manager {
        calls: Arc<Mutex<Vec<String>>>,
    }

    #[interface(name = "org.freedesktop.login1.Manager")]
    impl Manager {
        #[zbus(name = "GetSession")]
        fn get_session(&self, id: String) -> zbus::fdo::Result<OwnedObjectPath> {
            self.calls
                .lock()
                .expect("calls")
                .push(format!("GetSession {id}"));
            if id == "c7" {
                Ok(OwnedObjectPath::try_from(SESSION_PATH).expect("path"))
            } else {
                Err(zbus::fdo::Error::Failed(format!("No session '{id}' known")))
            }
        }

        #[zbus(name = "GetSessionByPID")]
        fn get_session_by_pid(&self, _pid: u32) -> zbus::fdo::Result<OwnedObjectPath> {
            self.calls
                .lock()
                .expect("calls")
                .push("GetSessionByPID".to_owned());
            Err(zbus::fdo::Error::Failed(
                "PID does not belong to any known session".to_owned(),
            ))
        }

        #[zbus(name = "GetUserByPID")]
        fn get_user_by_pid(&self, _pid: u32) -> zbus::fdo::Result<OwnedObjectPath> {
            self.calls
                .lock()
                .expect("calls")
                .push("GetUserByPID".to_owned());
            Err(zbus::fdo::Error::Failed(
                "PID does not belong to any known user".to_owned(),
            ))
        }
    }

    /// `org.freedesktop.login1.Session` with its `Active` property.
    struct Session {
        active: bool,
    }

    #[interface(name = "org.freedesktop.login1.Session")]
    impl Session {
        #[zbus(property, name = "Active")]
        fn active(&self) -> bool {
            self.active
        }
    }

    struct FakeLogind {
        conn: Connection,
        calls: Arc<Mutex<Vec<String>>>,
    }

    impl FakeLogind {
        fn start(bus: &Bus, active: bool) -> Self {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let conn = zbus::block_on(async {
                zbus::connection::Builder::address(bus.address.as_str())
                    .serve_at(
                        "/org/freedesktop/login1",
                        Manager {
                            calls: Arc::clone(&calls),
                        },
                    )
                    .serve_at(SESSION_PATH, Session { active })
                    .name("org.freedesktop.login1")
                    .build()
                    .await
            })
            .expect("the fake logind is up");
            Self { conn, calls }
        }

        fn set_active(&self, active: bool) {
            zbus::block_on(async {
                let session = self
                    .conn
                    .object_server()
                    .interface::<_, Session>(SESSION_PATH)
                    .await
                    .expect("the session");
                session.get_mut().await.active = active;
                let emitter: &SignalEmitter<'_> = session.signal_emitter();
                session
                    .get()
                    .await
                    .active_changed(emitter)
                    .await
                    .expect("PropertiesChanged");
            });
        }
    }

    fn watch(bus: &Bus, session_id: &str) -> (SessionWatch, mpsc::Receiver<bool>) {
        let (sender, receiver) = mpsc::channel();
        let watch = SessionWatch::spawn(
            SessionGating::Bus {
                address: bus.address.clone(),
                session_id: Some(session_id.to_owned()),
            },
            move |active| {
                let _ = sender.send(active);
            },
        )
        .expect("the watch runs");
        (watch, receiver)
    }

    fn next(receiver: &mpsc::Receiver<bool>) -> bool {
        receiver
            .recv_timeout(Duration::from_secs(10))
            .expect("a session state")
    }

    #[test]
    fn logind_session_gates_delivery() {
        let bus = Bus::start();
        let logind = FakeLogind::start(&bus, true);
        let (watch, states) = watch(&bus, "c7");
        assert!(next(&states), "the session is active");
        logind.set_active(false);
        // The property stream may repeat the value it started with; the change arrives.
        let mut state = next(&states);
        if state {
            state = next(&states);
        }
        assert!(!state, "locked");
        logind.set_active(true);
        assert!(next(&states), "unlocked");
        assert_eq!(
            logind
                .calls
                .lock()
                .expect("calls")
                .first()
                .map(String::as_str),
            Some("GetSession c7")
        );
        drop(watch);
    }

    #[test]
    fn without_logind_gating_is_off() {
        // No logind on the bus: delivery is not gated (the original's behaviour).
        let bus = Bus::start();
        let (_watch, states) = watch(&bus, "c7");
        assert!(next(&states));
        assert!(states.recv_timeout(Duration::from_millis(300)).is_err());

        // logind without a session for this process: not gated either.
        let logind = FakeLogind::start(&bus, false);
        let (_watch, states) = watch(&bus, "c9");
        assert!(next(&states));
        let calls = logind.calls.lock().expect("calls").clone();
        assert_eq!(
            calls,
            vec!["GetSession c9", "GetSessionByPID", "GetUserByPID"]
        );
    }

    #[test]
    fn gating_off_reports_active_at_once() {
        let (sender, receiver) = mpsc::channel();
        let _watch = SessionWatch::spawn(SessionGating::Off, move |active| {
            let _ = sender.send(active);
        })
        .expect("nothing to start");
        assert_eq!(receiver.try_recv(), Ok(true));
    }

    /// A virtual keyboard through `uinput`: the back end, reading only that device, sees its
    /// press and release, and its stop releases and reports once.
    #[test]
    fn virtual_keyboard_seen() {
        if std::env::var_os("FLUXER_UINPUT_TESTS").is_none() {
            eprintln!("skipped: set FLUXER_UINPUT_TESTS=1 (needs a writable /dev/uinput)");
            return;
        }
        use evdev::uinput::VirtualDevice;
        use evdev::{AttributeSet, EventType, InputEvent, KeyCode};

        let mut keys = AttributeSet::<KeyCode>::new();
        for code in 1..0x100 {
            keys.insert(KeyCode::new(code));
        }
        let mut device = VirtualDevice::builder()
            .expect("/dev/uinput")
            .name("Flaxative test keyboard")
            .with_keys(&keys)
            .expect("keys")
            .build()
            .expect("a virtual keyboard");
        let node = device
            .enumerate_dev_nodes_blocking()
            .expect("its nodes")
            .flatten()
            .find(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("event"))
            })
            .expect("an event node");
        // A folder holding only that node, so no real device is read.
        let dir = tempfile::tempdir().expect("temp dir");
        std::os::unix::fs::symlink(&node, dir.path().join("event0")).expect("link");

        let (sink, outputs) = ShortcutSink::channel();
        let mut backend = EvdevBackend::with_options(options(dir.path()));
        backend.start(sink).expect("starts");
        assert_eq!(
            outputs.recv_timeout(Duration::from_secs(5)),
            Ok(BackendOutput::Status(
                flaxative_core::shell::BackendStatus::Started(BackendKind::Evdev)
            ))
        );
        const KEY_F24: u16 = 194;
        device
            .emit(&[InputEvent::new(EventType::KEY.0, KEY_F24, 1)])
            .expect("press");
        device
            .emit(&[InputEvent::new(EventType::KEY.0, KEY_F24, 0)])
            .expect("release");
        let mut seen = Vec::new();
        while seen.len() < 2 {
            match outputs
                .recv_timeout(Duration::from_secs(5))
                .expect("an input")
            {
                BackendOutput::Input(input) => seen.push((input.code, input.pressed)),
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(
            seen,
            vec![
                (Some("F24".to_owned()), true),
                (Some("F24".to_owned()), false)
            ]
        );
        backend.stop();
        assert_eq!(
            outputs.recv_timeout(Duration::from_secs(5)),
            Ok(BackendOutput::Status(
                flaxative_core::shell::BackendStatus::Stopped
            ))
        );
        backend.stop();
        assert!(outputs.try_recv().is_err(), "stopped once");
    }
}

#[test]
fn kind_is_evdev_everywhere() {
    // The back end's kind exists on every OS; only Linux builds it.
    assert_eq!(
        flaxative_platform::shortcuts::system_backend(BackendKind::Evdev).is_some(),
        cfg!(target_os = "linux")
    );
}
