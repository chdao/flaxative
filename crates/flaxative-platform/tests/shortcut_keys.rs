//! The shortcut key tables and the fake back end (Desktop shell plan, Task 25; spec §8.2, §8.3).
//!
//! The vectors come from the original's own tables (`D/GlobalShortcutKeys.ts`,
//! `N/linux-input-hook/src/mouse.rs`, `N/linux-evdev/src/keymap.rs`,
//! `N/windows-input-hook/src/windows_mouse.rs`); the fork has no tests of them to copy.

use flaxative_core::shell::{
    BackendFailure, BackendKind, BackendStatus, KeyCombo, Modifiers, SessionEvent, ShortcutAction,
    ShortcutEvent, ShortcutInput,
};
use flaxative_platform::shortcuts::keys::{
    self, EVDEV_KEY_CODES, WINDOWS_SCAN_CODES, WINDOWS_VIRTUAL_KEY_CODES, WindowsMouse,
};
use flaxative_platform::shortcuts::{
    BackendError, BackendOutput, FakeBackend, PortalUpdate, ShortcutBackend, ShortcutSink,
    system_backend,
};

#[test]
fn every_dom_code_round_trips_per_table() {
    for &(code, dom) in EVDEV_KEY_CODES {
        assert_eq!(keys::evdev_to_dom(code), Some(dom), "evdev {code:#x}");
        let back = keys::dom_to_evdev(dom).expect("every evdev name has a code");
        assert_eq!(keys::evdev_to_dom(back), Some(dom));
        // X11 keycodes are evdev's plus 8.
        let x11 = u32::from(code) + keys::X11_KEYCODE_OFFSET;
        assert_eq!(keys::x11_to_dom(x11), Some(dom), "x11 {x11}");
        let x11_back = keys::dom_to_x11(dom).expect("every evdev name has an X11 keycode");
        assert_eq!(x11_back, u32::from(back) + keys::X11_KEYCODE_OFFSET);
        assert!(keys::is_known_dom_code(dom));
    }
    for &(key, dom) in WINDOWS_SCAN_CODES {
        let (scan, extended) = (key & 0xff, key & 0xe000 == 0xe000);
        assert_eq!(
            keys::windows_scan_to_dom(scan, extended),
            Some(dom),
            "scan {key:#x}"
        );
        let (scan_back, extended_back) =
            keys::dom_to_windows_scan(dom).expect("every scan name has a scan code");
        assert_eq!(
            keys::windows_scan_to_dom(scan_back, extended_back),
            Some(dom)
        );
        assert!(keys::is_known_dom_code(dom));
    }
    for &(vk, dom) in WINDOWS_VIRTUAL_KEY_CODES {
        assert_eq!(keys::windows_vk_to_dom(vk), Some(dom), "vk {vk:#x}");
        let back = keys::dom_to_windows_vk(dom).expect("every virtual key name has a code");
        assert_eq!(keys::windows_vk_to_dom(back), Some(dom));
    }
    // The tables' sizes, so a lost line is seen.
    assert_eq!(EVDEV_KEY_CODES.len(), 185);
    assert_eq!(WINDOWS_SCAN_CODES.len(), 157);
    assert_eq!(WINDOWS_VIRTUAL_KEY_CODES.len(), 144);

    // Where a name has two codes, the specific one is chosen.
    assert_eq!(keys::dom_to_evdev("LaunchApp1"), Some(0x094));
    assert_eq!(keys::dom_to_evdev("MediaSelect"), Some(0x0e2));
    assert_eq!(keys::dom_to_windows_vk("ShiftLeft"), Some(0xa0));
    assert_eq!(keys::dom_to_windows_scan("PrintScreen"), Some((0x37, true)));
    assert_eq!(keys::dom_to_windows_scan("Pause"), Some((0x45, false)));

    // Codes below X11's offset and unknown codes have no name.
    assert_eq!(keys::x11_to_dom(7), None);
    assert_eq!(keys::x11_to_dom(0), None);
    assert_eq!(keys::evdev_to_dom(0x054), None);
    assert_eq!(keys::dom_to_evdev("NotAKey"), None);
    assert!(!keys::is_known_dom_code("NotAKey"));
    assert_eq!(keys::x11_to_dom(38), Some("KeyA"));
    assert_eq!(keys::evdev_to_dom(30), Some("KeyA"));
}

#[test]
fn extended_scan_codes() {
    assert_eq!(keys::windows_scan_key(0x1d, false), 0x001d);
    assert_eq!(keys::windows_scan_key(0x1d, true), 0xe01d);
    assert_eq!(keys::windows_scan_to_dom(0x1d, false), Some("ControlLeft"));
    assert_eq!(keys::windows_scan_to_dom(0x1d, true), Some("ControlRight"));
    assert_eq!(keys::windows_scan_to_dom(0x1c, true), Some("NumpadEnter"));
    assert_eq!(keys::windows_scan_to_dom(0x48, false), Some("Numpad8"));
    assert_eq!(keys::windows_scan_to_dom(0x48, true), Some("ArrowUp"));
    assert_eq!(keys::windows_scan_to_dom(0x45, false), Some("Pause"));
    assert_eq!(keys::windows_scan_to_dom(0x45, true), Some("NumLock"));
    // `windowsKeyToDomCode`: the scan code first, the virtual key when the scan code is 0
    // or unknown.
    assert_eq!(keys::windows_to_dom(0x1e, false, 0x41), Some("KeyA"));
    assert_eq!(keys::windows_to_dom(0, false, 0x41), Some("KeyA"));
    assert_eq!(
        keys::windows_to_dom(0x7f, false, 0xa3),
        Some("ControlRight")
    );
    assert_eq!(keys::windows_to_dom(0, false, 0xff), None);
    // The raw code a release is matched on: the scan key, or the virtual key flagged.
    assert_eq!(keys::windows_raw_code(0x1d, true, 0xa3), 0xe01d);
    assert_eq!(keys::windows_raw_code(0, false, 0xb3), 0x1_00b3);
}

#[test]
fn mouse_buttons_3_and_4() {
    // X11 (`N/linux-input-hook/src/mouse.rs`).
    assert_eq!(keys::x11_mouse_button(1), Some(0));
    assert_eq!(keys::x11_mouse_button(2), Some(1));
    assert_eq!(keys::x11_mouse_button(3), Some(2));
    assert_eq!(keys::x11_mouse_button(8), Some(3));
    assert_eq!(keys::x11_mouse_button(9), Some(4));
    for wheel in 4..=7 {
        assert_eq!(keys::x11_mouse_button(wheel), None);
    }
    // evdev (`N/linux-evdev/src/keymap.rs`).
    assert_eq!(keys::evdev_mouse_button(keys::BTN_LEFT), Some(0));
    assert_eq!(keys::evdev_mouse_button(keys::BTN_MIDDLE), Some(1));
    assert_eq!(keys::evdev_mouse_button(keys::BTN_RIGHT), Some(2));
    assert_eq!(keys::evdev_mouse_button(keys::BTN_SIDE), Some(3));
    assert_eq!(keys::evdev_mouse_button(keys::BTN_BACK), Some(3));
    assert_eq!(keys::evdev_mouse_button(keys::BTN_EXTRA), Some(4));
    assert_eq!(keys::evdev_mouse_button(keys::BTN_FORWARD), Some(4));
    assert_eq!(keys::evdev_mouse_button(0x117), None);
    // Windows (`N/windows-input-hook/src/windows_mouse.rs`).
    let button = |button, pressed| WindowsMouse::Button { button, pressed };
    assert_eq!(
        keys::windows_mouse(keys::WM_XBUTTONDOWN, 1),
        button(3, true)
    );
    assert_eq!(keys::windows_mouse(keys::WM_XBUTTONUP, 1), button(3, false));
    assert_eq!(
        keys::windows_mouse(keys::WM_XBUTTONDOWN, 2),
        button(4, true)
    );
    assert_eq!(keys::windows_mouse(keys::WM_XBUTTONUP, 2), button(4, false));
    assert_eq!(
        keys::windows_mouse(keys::WM_XBUTTONDOWN, 3),
        WindowsMouse::Ignored
    );
    assert_eq!(
        keys::windows_mouse(keys::WM_LBUTTONDOWN, 0),
        button(0, true)
    );
    assert_eq!(keys::windows_mouse(keys::WM_MBUTTONUP, 0), button(1, false));
    assert_eq!(
        keys::windows_mouse(keys::WM_RBUTTONDOWN, 0),
        button(2, true)
    );
    assert_eq!(
        keys::windows_mouse(keys::WM_MOUSEMOVE, 0),
        WindowsMouse::Activity
    );
    assert_eq!(
        keys::windows_mouse(keys::WM_MOUSEWHEEL, 0),
        WindowsMouse::Activity
    );
    assert_eq!(
        keys::windows_mouse(keys::WM_MOUSEHWHEEL, 0),
        WindowsMouse::Activity
    );
    assert_eq!(keys::windows_mouse(0x0400, 0), WindowsMouse::Ignored);
}

#[test]
fn layout_key_only_for_printables() {
    // Letters upper-cased, digits as they are, punctuation by its key's name.
    assert_eq!(keys::layout_key(Some("KeyM"), "m").as_deref(), Some("M"));
    assert_eq!(keys::layout_key(Some("KeyQ"), "A").as_deref(), Some("A"));
    assert_eq!(keys::layout_key(Some("Digit7"), "7").as_deref(), Some("7"));
    assert_eq!(
        keys::layout_key(Some("Minus"), "-").as_deref(),
        Some("Minus")
    );
    assert_eq!(
        keys::layout_key(Some("Slash"), "?").as_deref(),
        Some("Slash")
    );
    assert_eq!(
        keys::layout_key(Some("Space"), " ").as_deref(),
        Some("Space")
    );
    assert_eq!(keys::layout_key(None, "z").as_deref(), Some("Z"));
    // Not printable, not one character, or not a key the hooks name.
    for text in [
        "",
        "Enter",
        "Dead",
        "Unidentified",
        "Process",
        "\r",
        "\u{8}",
        "é",
        "ab",
    ] {
        assert_eq!(keys::layout_key(Some("KeyE"), text), None, "{text:?}");
    }
    // The numpad goes by its code, never by the layout.
    assert_eq!(keys::layout_key(Some("Numpad7"), "7"), None);
    assert_eq!(keys::layout_key(Some("NumpadSubtract"), "-"), None);
}

#[test]
fn hook_names_and_us_layout_keys() {
    assert_eq!(
        keys::hook_key_name_to_dom_code("M").as_deref(),
        Some("KeyM")
    );
    assert_eq!(
        keys::hook_key_name_to_dom_code("4").as_deref(),
        Some("Digit4")
    );
    assert_eq!(
        keys::hook_key_name_to_dom_code("Esc").as_deref(),
        Some("Escape")
    );
    assert_eq!(
        keys::hook_key_name_to_dom_code("F13").as_deref(),
        Some("F13")
    );
    assert_eq!(keys::hook_key_name_to_dom_code("Whatever"), None);
    assert_eq!(
        keys::us_layout_key_to_dom_code("m").as_deref(),
        Some("KeyM")
    );
    assert_eq!(
        keys::us_layout_key_to_dom_code("{").as_deref(),
        Some("BracketLeft")
    );
    assert_eq!(
        keys::us_layout_key_to_dom_code("Return").as_deref(),
        Some("Enter")
    );
    assert_eq!(keys::us_layout_key_to_dom_code("é"), None);
}

fn combo(key: &str, code: Option<&str>) -> KeyCombo {
    KeyCombo {
        code: code.map(str::to_owned),
        key: key.to_owned(),
        ..KeyCombo::default()
    }
}

#[test]
fn xdg_trigger_strings() {
    let ctrl_shift_m = KeyCombo {
        ctrl: true,
        shift: true,
        ..combo("M", Some("KeyM"))
    };
    assert_eq!(
        keys::xdg_trigger(&ctrl_shift_m).as_deref(),
        Some("CTRL+SHIFT+m")
    );
    let all = KeyCombo {
        ctrl: true,
        alt: true,
        shift: true,
        meta: true,
        ..combo("F5", Some("F5"))
    };
    assert_eq!(
        keys::xdg_trigger(&all).as_deref(),
        Some("CTRL+ALT+SHIFT+LOGO+F5")
    );
    // The letter by the layout, as recorded.
    assert_eq!(
        keys::xdg_trigger(&combo("q", Some("KeyA"))).as_deref(),
        Some("q")
    );
    // Without a code, the US layout gives one.
    assert_eq!(
        keys::xdg_trigger(&combo("-", None)).as_deref(),
        Some("minus")
    );
    assert_eq!(
        keys::xdg_trigger(&combo("Escape", None)).as_deref(),
        Some("Escape")
    );
    // Keysyms of the table.
    let cases = [
        ("Space", "space"),
        ("Enter", "Return"),
        ("Backspace", "BackSpace"),
        ("Quote", "apostrophe"),
        ("Backquote", "grave"),
        ("PageUp", "Prior"),
        ("PageDown", "Next"),
        ("ArrowLeft", "Left"),
        ("PrintScreen", "Print"),
        ("ScrollLock", "Scroll_Lock"),
        ("ContextMenu", "Menu"),
        ("MediaPlayPause", "XF86AudioPlay"),
        ("AudioVolumeMute", "XF86AudioMute"),
        ("Digit0", "0"),
        ("F24", "F24"),
    ];
    for (code, keysym) in cases {
        assert_eq!(
            keys::xdg_trigger(&combo("Unidentified", Some(code))).as_deref(),
            Some(keysym),
            "{code}"
        );
    }
    // A numpad digit has no keysym in the table, and is not taken by its letter rule.
    assert_eq!(keys::xdg_trigger(&combo("7", Some("Numpad7"))), None);
    assert_eq!(
        keys::xdg_trigger(&combo("Unidentified", Some("AudioVolumeUp"))),
        None
    );
}

#[test]
fn no_trigger_for_mouse_or_modifier_only() {
    let mouse = KeyCombo {
        mouse_button: Some(3),
        ..combo("Mouse4", None)
    };
    assert_eq!(keys::xdg_trigger(&mouse), None);
    let modifier_only = KeyCombo {
        ctrl: true,
        modifier_only: true,
        ..combo("Control", Some("ControlLeft"))
    };
    assert_eq!(keys::xdg_trigger(&modifier_only), None);
    let both_sides = KeyCombo {
        shift: true,
        both_sides: true,
        ..combo("Shift", Some("ShiftLeft"))
    };
    assert_eq!(keys::xdg_trigger(&both_sides), None);
}

fn input(code: &str, pressed: bool) -> ShortcutInput {
    ShortcutInput {
        code: Some(code.to_owned()),
        layout_key: None,
        raw_code: u32::from(keys::dom_to_evdev(code).unwrap_or(0)),
        mouse_button: None,
        modifiers: Modifiers::default(),
        unflagged_modifiers: Vec::new(),
        pressed,
    }
}

fn drain(rx: &std::sync::mpsc::Receiver<BackendOutput>) -> Vec<BackendOutput> {
    rx.try_iter().collect()
}

#[test]
fn fake_backend_scripts() {
    let script = vec![
        BackendOutput::Input(input("KeyM", true)),
        BackendOutput::Input(input("KeyM", false)),
    ];
    let (mut backend, control) = FakeBackend::scripted(BackendKind::Evdev, script.clone());
    assert_eq!(backend.kind(), BackendKind::Evdev);
    let (sink, rx) = ShortcutSink::channel();

    // Nothing reaches the sink before the start.
    assert!(!control.emit(BackendOutput::Input(input("KeyA", true))));
    backend.start(sink).expect("the fake starts");
    let mut expected = vec![BackendOutput::Status(BackendStatus::Started(
        BackendKind::Evdev,
    ))];
    expected.extend(script);
    assert_eq!(drain(&rx), expected);

    // Outputs emitted while running arrive in order.
    let event = BackendOutput::Event(ShortcutEvent {
        action: ShortcutAction::PushToTalk,
        pressed: true,
    });
    assert!(control.emit(event.clone()));
    assert!(control.emit(BackendOutput::Session(SessionEvent::Locked)));
    assert_eq!(
        drain(&rx),
        vec![event, BackendOutput::Session(SessionEvent::Locked)]
    );

    // What the runtime asked is recorded.
    let bound = vec![(ShortcutAction::ToggleMute, combo("M", Some("KeyM")))];
    backend.set_bindings(&bound);
    backend.capture(true);
    assert_eq!(control.bindings(), bound);
    assert!(control.capturing());
    assert!(control.running());
    assert_eq!(control.starts(), 1);

    // Stopping reports it and closes the sink.
    backend.stop();
    assert_eq!(
        drain(&rx),
        vec![BackendOutput::Status(BackendStatus::Stopped)]
    );
    assert!(!control.running());
    assert!(!control.capturing());
    assert!(!control.emit(BackendOutput::Input(input("KeyA", true))));
    assert!(drain(&rx).is_empty());
    backend.stop();
    assert!(drain(&rx).is_empty(), "a second stop reports nothing");
}

#[test]
fn fake_backend_fails_as_told() {
    let (mut backend, control) = FakeBackend::new(BackendKind::XRecord);
    control.fail_next_start(BackendError::Unsupported);
    let (sink, rx) = ShortcutSink::channel();
    let error = backend.start(sink.clone()).expect_err("told to fail");
    assert_eq!(error, BackendError::Unsupported);
    assert_eq!(error.failure(), BackendFailure::Unsupported);
    assert!(drain(&rx).is_empty());
    assert!(!control.running());
    // The next start succeeds.
    backend.start(sink).expect("starts");
    assert_eq!(
        drain(&rx),
        vec![BackendOutput::Status(BackendStatus::Started(
            BackendKind::XRecord
        ))]
    );
    assert_eq!(
        BackendError::Permission.failure(),
        BackendFailure::Permission
    );
    assert_eq!(
        BackendError::StartFailed.failure(),
        BackendFailure::StartFailed
    );
}

#[test]
fn sink_from_a_function_and_after_the_receiver_is_gone() {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let into = std::sync::Arc::clone(&seen);
    let sink = ShortcutSink::new(move |output| {
        into.lock().expect("lock").push(output);
    });
    sink.send(BackendOutput::Status(BackendStatus::Stopped));
    assert_eq!(seen.lock().expect("lock").len(), 1);

    let (sink, rx) = ShortcutSink::channel();
    drop(rx);
    // A sink whose receiver is gone drops what it is given, without a panic.
    sink.send(BackendOutput::Status(BackendStatus::Stopped));
}

#[test]
fn outputs_print_no_key() {
    let outputs = [
        BackendOutput::Input(input("KeyM", true)),
        BackendOutput::Portal(PortalUpdate::Triggers(vec![(
            ShortcutAction::ToggleMute,
            "Ctrl+Shift+M".to_owned(),
        )])),
        BackendOutput::Portal(PortalUpdate::Bound(vec![(
            ShortcutAction::PushToTalk,
            "F13".to_owned(),
        )])),
    ];
    for output in outputs {
        let printed = format!("{output:?}");
        for leak in ["KeyM", "Ctrl", "F13", "Shift+M"] {
            assert!(!printed.contains(leak), "{printed}");
        }
    }
    let (sink, _rx) = ShortcutSink::channel();
    assert_eq!(format!("{sink:?}"), "ShortcutSink");
}

#[test]
fn no_system_backend_before_the_os_tasks() {
    // `BackendKind::None` never has one; the others arrive with Tasks 26–29.
    assert!(system_backend(BackendKind::None).is_none());
}
