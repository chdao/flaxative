//! The X11 global shortcut back end (Desktop shell 27, spec §8.3): the record data parser,
//! the session check, the releases at the end of the stream; and, opt-in with
//! `FLUXER_X11_TESTS=1` (where `Xvfb` and `xdotool` are installed), a real XRecord stream on
//! a private headless X server. Never the developer's own display: it would read his keys.

use flaxative_core::shell::{BackendKind, Modifiers, ShortcutInput};
use flaxative_platform::shortcuts::xrecord::{
    self, DisplayServer, HeldInputs, Keymap, display_server_from, keysym_name, wayland_socket_path,
};

/// X11's `KeyPress`, `KeyRelease`, `ButtonPress`, `ButtonRelease`.
const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;

/// `ShiftMask`, `ControlMask`, `Mod1Mask` (Alt), `Mod4Mask` (Super).
const SHIFT: u16 = 1;
const CONTROL: u16 = 1 << 2;
const MOD1: u16 = 1 << 3;
const MOD4: u16 = 1 << 6;

/// One device event as the record stream carries it (`xEvent`, 32 bytes, the client's byte
/// order): type, detail, sequence, time, root, event, child, root x/y, event x/y, state,
/// same screen, pad.
fn event(kind: u8, detail: u8, state: u16) -> Vec<u8> {
    let mut bytes = vec![0_u8; 32];
    bytes[0] = kind;
    bytes[1] = detail;
    bytes[4..8].copy_from_slice(&0x0012_3456_u32.to_ne_bytes());
    bytes[8..12].copy_from_slice(&0x0000_04a9_u32.to_ne_bytes());
    bytes[20..22].copy_from_slice(&640_i16.to_ne_bytes());
    bytes[22..24].copy_from_slice(&480_i16.to_ne_bytes());
    bytes[28..30].copy_from_slice(&state.to_ne_bytes());
    bytes[30] = 1;
    bytes
}

/// A US keymap's first column for the keycodes the tests use (min keycode 8).
fn keymap() -> Keymap {
    let mut syms = vec![0_u32; 248];
    let mut set = |keycode: usize, keysym: u32| syms[keycode - 8] = keysym;
    set(58, 0x006d); // m
    set(38, 0x0061); // a
    set(50, 0xffe1); // Shift_L
    set(108, 0xffea); // Alt_R (ISO_Level3_Shift on some layouts; here Alt_R)
    set(65, 0x0020); // space
    set(20, 0x002d); // minus
    Keymap::new(8, 1, &syms)
}

fn key(
    code: &str,
    layout_key: Option<&str>,
    raw: u32,
    modifiers: Modifiers,
    pressed: bool,
) -> ShortcutInput {
    ShortcutInput {
        code: Some(code.to_owned()),
        layout_key: layout_key.map(str::to_owned),
        raw_code: raw,
        mouse_button: None,
        modifiers,
        unflagged_modifiers: vec!["AltRight".to_owned()],
        pressed,
    }
}

fn mouse(button: u8, modifiers: Modifiers, pressed: bool) -> ShortcutInput {
    ShortcutInput {
        code: None,
        layout_key: None,
        raw_code: 0,
        mouse_button: Some(button),
        modifiers,
        unflagged_modifiers: vec!["AltRight".to_owned()],
        pressed,
    }
}

const NONE: Modifiers = Modifiers {
    ctrl: false,
    alt: false,
    shift: false,
    meta: false,
};

#[test]
fn parse_record_data() {
    let keymap = keymap();
    let ctrl_shift = Modifiers {
        ctrl: true,
        shift: true,
        ..NONE
    };

    // One key press and its release, the modifiers from the event's state.
    assert_eq!(
        xrecord::parse_record_data(&event(KEY_PRESS, 58, CONTROL | SHIFT), &keymap),
        vec![key("KeyM", Some("M"), 58, ctrl_shift, true)]
    );
    assert_eq!(
        xrecord::parse_record_data(&event(KEY_RELEASE, 58, CONTROL | SHIFT), &keymap),
        vec![key("KeyM", Some("M"), 58, ctrl_shift, false)]
    );

    // Alt and Super; a modifier key names itself; punctuation by its key's name.
    let alt_meta = Modifiers {
        alt: true,
        meta: true,
        ..NONE
    };
    assert_eq!(
        xrecord::parse_record_data(&event(KEY_PRESS, 38, MOD1 | MOD4), &keymap),
        vec![key("KeyA", Some("A"), 38, alt_meta, true)]
    );
    assert_eq!(
        xrecord::parse_record_data(&event(KEY_PRESS, 50, 0), &keymap),
        vec![key("ShiftLeft", Some("ShiftLeft"), 50, NONE, true)]
    );
    assert_eq!(
        xrecord::parse_record_data(&event(KEY_PRESS, 20, 0), &keymap),
        vec![key("Minus", Some("Minus"), 20, NONE, true)]
    );

    // A key without a keysym in the keymap still has its code.
    assert_eq!(
        xrecord::parse_record_data(&event(KEY_PRESS, 67, 0), &keymap),
        vec![key("F1", None, 67, NONE, true)]
    );

    // Mouse buttons in the browser's numbering; the wheel (4–7) is not one.
    assert_eq!(
        xrecord::parse_record_data(&event(BUTTON_PRESS, 8, CONTROL), &keymap),
        vec![mouse(3, Modifiers { ctrl: true, ..NONE }, true)]
    );
    assert_eq!(
        xrecord::parse_record_data(&event(BUTTON_RELEASE, 9, 0), &keymap),
        vec![mouse(4, NONE, false)]
    );
    assert_eq!(
        xrecord::parse_record_data(&event(BUTTON_PRESS, 1, 0), &keymap),
        vec![mouse(0, NONE, true)]
    );
    assert!(xrecord::parse_record_data(&event(BUTTON_PRESS, 4, 0), &keymap).is_empty());

    // Several events in one reply, in order; a synthetic or other event is skipped whole.
    let mut data = event(KEY_PRESS, 65, 0);
    data.extend(event(0x80 | KEY_PRESS, 38, 0));
    data.extend(event(6, 0, 0)); // MotionNotify
    data.extend(event(KEY_RELEASE, 65, 0));
    assert_eq!(
        xrecord::parse_record_data(&data, &keymap),
        vec![
            key("Space", Some("Space"), 65, NONE, true),
            key("Space", Some("Space"), 65, NONE, false),
        ]
    );

    // A truncated event ends the parse without a panic; so does nothing at all.
    let mut truncated = event(KEY_PRESS, 58, 0);
    truncated.extend(&event(KEY_RELEASE, 58, 0)[..20]);
    assert_eq!(
        xrecord::parse_record_data(&truncated, &keymap),
        vec![key("KeyM", Some("M"), 58, NONE, true)]
    );
    assert!(xrecord::parse_record_data(&[], &keymap).is_empty());
    assert!(xrecord::parse_record_data(&[KEY_PRESS], &keymap).is_empty());

    // A length field that would run past the end, or overflow, stops the parse.
    let mut long = vec![0_u8; 32];
    long[4..8].copy_from_slice(&u32::MAX.to_ne_bytes());
    long.extend(event(KEY_PRESS, 58, 0));
    assert!(xrecord::parse_record_data(&long, &keymap).is_empty());
}

#[test]
fn keysym_names_are_the_originals() {
    assert_eq!(keysym_name(0x006d), Some("M"));
    assert_eq!(keysym_name(0x0031), Some("1"));
    assert_eq!(keysym_name(0x007e), Some("Backquote"));
    assert_eq!(keysym_name(0xff80), Some("Space"));
    assert_eq!(keysym_name(0xff8d), Some("NumpadEnter"));
    assert_eq!(keysym_name(0x1008_ff12), Some("AudioVolumeMute"));
    assert_eq!(keysym_name(0x00e9), None);
    assert_eq!(keysym_name(0), None);
}

#[test]
fn keymap_reads_the_first_column() {
    // Two keysyms per keycode: the unshifted one is used, as the original's cache.
    let keymap = Keymap::new(8, 2, &[0x0061, 0x0041, 0x006d, 0x004d]);
    assert_eq!(keymap.keysym(8), 0x0061);
    assert_eq!(keymap.keysym(9), 0x006d);
    assert_eq!(keymap.keysym(10), 0);
    assert_eq!(keymap.keysym(7), 0);
    assert_eq!(Keymap::new(8, 0, &[1, 2]).keysym(8), 0);
    assert_eq!(format!("{:?}", keymap), "Keymap(…)");
}

#[test]
fn xwayland_refused() {
    // `env.rs:18-20`: only a pure X11 session records.
    let session = display_server_from(Some("wayland"), Some(":0"), true);
    assert_eq!(session, DisplayServer::WaylandWithXwayland);
    assert!(!session.supports_global_xrecord());
    assert_eq!(
        display_server_from(Some("wayland"), None, true),
        DisplayServer::Wayland
    );
    assert_eq!(
        display_server_from(None, Some(":0"), true),
        DisplayServer::WaylandWithXwayland
    );
    assert_eq!(
        display_server_from(None, None, false),
        DisplayServer::Unknown
    );
    assert!(!DisplayServer::Unknown.supports_global_xrecord());
    // `XDG_SESSION_TYPE=x11` wins over a Wayland socket; no type and no socket is X11.
    assert_eq!(
        display_server_from(Some("x11"), Some(":0"), true),
        DisplayServer::X11
    );
    assert_eq!(
        display_server_from(None, Some(":0"), false),
        DisplayServer::X11
    );
    assert_eq!(
        display_server_from(Some("tty"), Some(""), false),
        DisplayServer::Unknown
    );
    assert!(DisplayServer::X11.supports_global_xrecord());

    assert_eq!(
        wayland_socket_path(Some("wayland-0".as_ref()), Some("/run/user/1000".as_ref())),
        Some(std::path::Path::new("/run/user/1000").join("wayland-0"))
    );
    // An absolute name is the socket itself (a Unix path; not absolute on Windows).
    if cfg!(unix) {
        assert_eq!(
            wayland_socket_path(Some("/tmp/w".as_ref()), None),
            Some("/tmp/w".into())
        );
    }
    assert_eq!(
        wayland_socket_path(Some("".as_ref()), Some("/run".as_ref())),
        None
    );
    assert_eq!(wayland_socket_path(Some("wayland-0".as_ref()), None), None);
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn xwayland_session_refuses_to_start() {
    use flaxative_platform::shortcuts::xrecord::XRecordBackend;
    use flaxative_platform::shortcuts::{BackendError, ShortcutBackend, ShortcutSink};

    for session in [
        DisplayServer::WaylandWithXwayland,
        DisplayServer::Wayland,
        DisplayServer::Unknown,
    ] {
        let mut backend = XRecordBackend::with_session(session, None);
        assert_eq!(backend.kind(), BackendKind::XRecord);
        let (sink, outputs) = ShortcutSink::channel();
        assert_eq!(backend.start(sink), Err(BackendError::Unsupported));
        backend.stop();
        assert!(
            outputs.try_recv().is_err(),
            "nothing is sent when nothing ran"
        );
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn no_x_server_fails_to_start() {
    use flaxative_platform::shortcuts::xrecord::XRecordBackend;
    use flaxative_platform::shortcuts::{BackendError, ShortcutBackend, ShortcutSink};

    let mut backend = XRecordBackend::with_session(
        DisplayServer::X11,
        Some("unix:/nonexistent/flaxative-x".into()),
    );
    let (sink, outputs) = ShortcutSink::channel();
    assert_eq!(backend.start(sink), Err(BackendError::StartFailed));
    backend.stop();
    assert!(outputs.try_recv().is_err());
}

#[test]
fn system_backend_has_xrecord_on_x11_systems() {
    let backend = flaxative_platform::shortcuts::system_backend(BackendKind::XRecord);
    if cfg!(all(unix, not(target_os = "macos"))) {
        assert_eq!(backend.map(|b| b.kind()), Some(BackendKind::XRecord));
    } else {
        assert!(backend.is_none());
    }
}

#[test]
fn stream_end_releases() {
    let keymap = keymap();
    let mut held = HeldInputs::default();
    for input in xrecord::parse_record_data(&event(KEY_PRESS, 58, CONTROL), &keymap) {
        held.track(&input);
    }
    for input in xrecord::parse_record_data(&event(BUTTON_PRESS, 8, 0), &keymap) {
        held.track(&input);
    }
    // A key pressed and released is not held any more; a repeat is held once.
    for data in [
        event(KEY_PRESS, 65, 0),
        event(KEY_RELEASE, 65, 0),
        event(KEY_PRESS, 58, CONTROL),
    ] {
        for input in xrecord::parse_record_data(&data, &keymap) {
            held.track(&input);
        }
    }

    // The stream ended: every held key and button is released, without modifiers.
    assert_eq!(
        held.take_releases(&keymap),
        vec![
            key("KeyM", Some("M"), 58, NONE, false),
            mouse(3, NONE, false)
        ]
    );
    assert!(held.take_releases(&keymap).is_empty(), "released once");
}

/// A private headless X server on a free display, killed on drop.
#[cfg(all(unix, not(target_os = "macos")))]
struct Xvfb {
    child: std::process::Child,
    display: String,
}

#[cfg(all(unix, not(target_os = "macos")))]
impl Xvfb {
    /// Starts `Xvfb` on the first display without a lock file from :90 on, and waits for its
    /// socket.
    fn start() -> Self {
        use std::path::Path;
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        let number = (90..200)
            .find(|n| {
                !Path::new(&format!("/tmp/.X{n}-lock")).exists()
                    && !Path::new(&format!("/tmp/.X11-unix/X{n}")).exists()
            })
            .expect("a free X display");
        let display = format!(":{number}");
        let child = Command::new("Xvfb")
            .args([
                display.as_str(),
                "-nolisten",
                "tcp",
                "-screen",
                "0",
                "640x480x24",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("Xvfb starts");
        let server = Self { child, display };
        let socket = format!("/tmp/.X11-unix/X{number}");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !Path::new(&socket).exists() {
            assert!(Instant::now() < deadline, "Xvfb did not open its socket");
            std::thread::sleep(Duration::from_millis(50));
        }
        server
    }

    fn xdotool(&self, args: &[&str]) {
        let status = std::process::Command::new("xdotool")
            .args(args)
            .env("DISPLAY", &self.display)
            .status()
            .expect("xdotool runs");
        assert!(status.success());
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
impl Drop for Xvfb {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn press_and_release_seen_while_unfocused() {
    use std::time::Duration;

    use flaxative_core::shell::BackendStatus;
    use flaxative_platform::shortcuts::xrecord::XRecordBackend;
    use flaxative_platform::shortcuts::{BackendOutput, ShortcutBackend, ShortcutSink};

    if std::env::var_os("FLUXER_X11_TESTS").is_none() {
        eprintln!("skipped: set FLUXER_X11_TESTS=1 (needs Xvfb and xdotool)");
        return;
    }
    let server = Xvfb::start();
    let mut backend =
        XRecordBackend::with_session(DisplayServer::X11, Some(server.display.clone()));
    let (sink, outputs) = ShortcutSink::channel();
    backend.start(sink).expect("XRecord starts on Xvfb");
    let next = || {
        outputs
            .recv_timeout(Duration::from_secs(5))
            .expect("an output")
    };
    assert_eq!(
        next(),
        BackendOutput::Status(BackendStatus::Started(BackendKind::XRecord))
    );

    // No window of ours exists, let alone has the focus: the keys go to the root window.
    server.xdotool(&["keydown", "ctrl+m"]);
    server.xdotool(&["keyup", "m"]);
    server.xdotool(&["mousedown", "1"]);
    let inputs: Vec<ShortcutInput> = std::iter::repeat_with(next)
        .take(4)
        .map(|output| match output {
            BackendOutput::Input(input) => input,
            other => panic!("expected an input, got {other:?}"),
        })
        .collect();
    assert_eq!(inputs[0].code.as_deref(), Some("ControlLeft"));
    assert!(inputs[0].pressed);
    assert_eq!(inputs[1].code.as_deref(), Some("KeyM"));
    assert_eq!(inputs[1].layout_key.as_deref(), Some("M"));
    assert!(inputs[1].pressed && inputs[1].modifiers.ctrl);
    assert_eq!(inputs[2].code.as_deref(), Some("KeyM"));
    assert!(!inputs[2].pressed);
    assert_eq!(inputs[3].mouse_button, Some(0));
    assert!(inputs[3].pressed);

    // Stopping releases what is still held (Ctrl and the button), then reports once.
    backend.stop();
    let mut rest = Vec::new();
    while let Ok(output) = outputs.recv_timeout(Duration::from_secs(1)) {
        rest.push(output);
    }
    let released: Vec<_> = rest
        .iter()
        .filter_map(|output| match output {
            BackendOutput::Input(input) => Some(input.clone()),
            _ => None,
        })
        .collect();
    assert!(released.iter().all(|input| !input.pressed));
    assert!(
        released
            .iter()
            .any(|input| input.code.as_deref() == Some("ControlLeft"))
    );
    assert!(released.iter().any(|input| input.mouse_button == Some(0)));
    assert_eq!(
        rest.last(),
        Some(&BackendOutput::Status(BackendStatus::Stopped))
    );
    assert_eq!(
        rest.iter()
            .filter(|output| **output == BackendOutput::Status(BackendStatus::Stopped))
            .count(),
        1
    );
    backend.stop();
    assert!(outputs.recv_timeout(Duration::from_millis(200)).is_err());
}
