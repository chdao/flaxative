//! Key code tables for the shortcut back ends (spec §8.2): DOM `code` ↔ evdev code, X11
//! keycode (evdev + 8), Windows scan code (`0xE0xx` when extended) and virtual key; the
//! layout's key of an input; mouse button numbering; the XDG trigger strings the portal is
//! offered as preferred triggers.
//!
//! Ported from the original (AGPL-3.0-or-later, like this client), fork commit ba98441b4:
//! `fluxer_desktop/src/main/GlobalShortcutKeys.ts` (the tables, `windowsKeyToDomCode`,
//! `hookKeyNameToDomCode`, `usLayoutKeyToDomCode`, `comboToXdgTrigger`),
//! `fluxer_desktop/src/main/GlobalShortcutsNative.ts` (the Windows raw code),
//! `packages/desktop_ipc/src/GlobalShortcutKeyNames.ts` (`PUNCTUATION_KEY_CODES`,
//! `isPrintableShortcutKey`, `hookKeyNameForLayoutKey`),
//! `fluxer_desktop/native/linux-input-hook/src/mouse.rs`,
//! `fluxer_desktop/native/linux-evdev/src/keymap.rs` (the `BTN_*` buttons) and
//! `fluxer_desktop/native/windows-input-hook/src/windows_mouse.rs`.
//!
//! Everything here is a pure function over numbers and names: nothing is logged, and these
//! functions are what the back ends use to turn an OS event into a `ShortcutInput`.

use flaxative_core::shell::KeyCombo;

/// X11 keycodes are evdev codes plus 8.
pub const X11_KEYCODE_OFFSET: u32 = 8;

/// The prefix of an extended Windows scan code (`WINDOWS_EXTENDED_SCAN_PREFIX`).
pub const WINDOWS_EXTENDED_SCAN_PREFIX: u32 = 0xE000;

/// The raw code of a Windows key without a scan code: its virtual key with this flag
/// (`WINDOWS_VK_RAW_PREFIX`), so it never equals a scan code.
pub const WINDOWS_VK_RAW_PREFIX: u32 = 0x1_0000;

// ---------------------------------------------------------------------------------------
// Lookups
// ---------------------------------------------------------------------------------------

/// The code of `dom` in `table`. A name two codes share gets the later one: in the
/// original's tables the later entry is the specific key (`KEY_PROG1` over `KEY_COFFEE`,
/// `VK_LSHIFT` over `VK_SHIFT`, `0xE037` over `SysRq`).
fn code_of(table: &[(u16, &'static str)], dom: &str) -> Option<u16> {
    table
        .iter()
        .rev()
        .find(|(_, name)| *name == dom)
        .map(|(code, _)| *code)
}

fn name_of(table: &[(u16, &'static str)], code: u16) -> Option<&'static str> {
    table
        .iter()
        .find(|(entry, _)| *entry == code)
        .map(|(_, name)| *name)
}

/// The DOM `code` of an evdev key code (`evdevKeyToDomCode`).
#[must_use]
pub fn evdev_to_dom(code: u16) -> Option<&'static str> {
    name_of(EVDEV_KEY_CODES, code)
}

/// The evdev key code of a DOM `code`.
#[must_use]
pub fn dom_to_evdev(dom: &str) -> Option<u16> {
    code_of(EVDEV_KEY_CODES, dom)
}

/// The DOM `code` of an X11 keycode (`x11KeycodeToDomCode`).
#[must_use]
pub fn x11_to_dom(keycode: u32) -> Option<&'static str> {
    let evdev = keycode.checked_sub(X11_KEYCODE_OFFSET)?;
    evdev_to_dom(u16::try_from(evdev).ok()?)
}

/// The X11 keycode of a DOM `code`.
#[must_use]
pub fn dom_to_x11(dom: &str) -> Option<u32> {
    dom_to_evdev(dom).map(|code| u32::from(code) + X11_KEYCODE_OFFSET)
}

/// A Windows scan code as the table keys it (`windowsScanCodeKey`).
#[must_use]
pub fn windows_scan_key(scan: u16, extended: bool) -> u32 {
    let scan = u32::from(scan);
    if extended {
        WINDOWS_EXTENDED_SCAN_PREFIX | scan
    } else {
        scan
    }
}

/// The DOM `code` of a Windows scan code.
#[must_use]
pub fn windows_scan_to_dom(scan: u16, extended: bool) -> Option<&'static str> {
    let key = u16::try_from(windows_scan_key(scan, extended)).ok()?;
    name_of(WINDOWS_SCAN_CODES, key)
}

/// The Windows scan code of a DOM `code`, and whether it is extended. `Pause` is the plain
/// `0x45` a keyboard sends (its `0xE046` is Ctrl+Break); otherwise as [`code_of`].
#[must_use]
pub fn dom_to_windows_scan(dom: &str) -> Option<(u16, bool)> {
    let key = if dom == "Pause" {
        0x0045
    } else {
        code_of(WINDOWS_SCAN_CODES, dom)?
    };
    let extended = u32::from(key) & WINDOWS_EXTENDED_SCAN_PREFIX == WINDOWS_EXTENDED_SCAN_PREFIX;
    Some((key & 0xFF, extended))
}

/// The DOM `code` of a Windows virtual key.
#[must_use]
pub fn windows_vk_to_dom(vk: u16) -> Option<&'static str> {
    name_of(WINDOWS_VIRTUAL_KEY_CODES, vk)
}

/// The Windows virtual key of a DOM `code`.
#[must_use]
pub fn dom_to_windows_vk(dom: &str) -> Option<u16> {
    code_of(WINDOWS_VIRTUAL_KEY_CODES, dom)
}

/// The DOM `code` of a Windows key event (`windowsKeyToDomCode`): by its scan code, else
/// (no scan code, or one the table lacks) by its virtual key.
#[must_use]
pub fn windows_to_dom(scan: u16, extended: bool, vk: u16) -> Option<&'static str> {
    let by_scan = if scan == 0 {
        None
    } else {
        windows_scan_to_dom(scan, extended)
    };
    by_scan.or_else(|| windows_vk_to_dom(vk))
}

/// The raw code a Windows key's release is matched on (`keyCodeIdentity`): the scan key, or
/// the virtual key flagged with [`WINDOWS_VK_RAW_PREFIX`] when there is no scan code.
#[must_use]
pub fn windows_raw_code(scan: u16, extended: bool, vk: u16) -> u32 {
    if scan == 0 {
        WINDOWS_VK_RAW_PREFIX | u32::from(vk)
    } else {
        windows_scan_key(scan, extended)
    }
}

/// Whether a DOM `code` is one of the tables' (`KNOWN_DOM_CODES`; the original's macOS
/// table adds no name to these two).
#[must_use]
pub fn is_known_dom_code(dom: &str) -> bool {
    EVDEV_KEY_CODES
        .iter()
        .chain(WINDOWS_SCAN_CODES)
        .any(|(_, name)| *name == dom)
}

// ---------------------------------------------------------------------------------------
// Names and the layout
// ---------------------------------------------------------------------------------------

/// `PUNCTUATION_KEY_CODES`.
fn punctuation_code(key: char) -> Option<&'static str> {
    Some(match key {
        ' ' => "Space",
        '-' | '_' => "Minus",
        '=' | '+' => "Equal",
        ',' | '<' => "Comma",
        '.' | '>' => "Period",
        ';' | ':' => "Semicolon",
        '\'' | '"' => "Quote",
        '/' | '?' => "Slash",
        '\\' | '|' => "Backslash",
        '[' | '{' => "BracketLeft",
        ']' | '}' => "BracketRight",
        '`' | '~' => "Backquote",
        _ => return None,
    })
}

/// `NAMED_KEY_CODES`.
fn named_key_code(name: &str) -> Option<&'static str> {
    Some(match name {
        "Spacebar" => "Space",
        "Esc" => "Escape",
        "Return" => "Enter",
        "Break" => "Pause",
        "Clear" => "NumLock",
        "Apps" => "ContextMenu",
        "Up" => "ArrowUp",
        "Down" => "ArrowDown",
        "Left" => "ArrowLeft",
        "Right" => "ArrowRight",
        "Del" => "Delete",
        "LaunchMediaPlayer" => "MediaSelect",
        _ => return None,
    })
}

/// The single character of `text`, if it is one.
fn single_char(text: &str) -> Option<char> {
    let mut chars = text.chars();
    let first = chars.next()?;
    chars.next().is_none().then_some(first)
}

/// `c.toUpperCase()` when that is one ASCII character (as the original, `ı` gives `I`).
fn upper_ascii(c: char) -> Option<char> {
    let mut upper = c.to_uppercase();
    let first = upper.next()?;
    (upper.next().is_none() && first.is_ascii()).then_some(first)
}

/// The DOM `code` a hook's key name stands for (`hookKeyNameToDomCode`): `A`–`Z` and
/// `0`–`9`, the named keys, and the tables' own codes.
#[must_use]
pub fn hook_key_name_to_dom_code(name: &str) -> Option<String> {
    if let Some(c) = single_char(name) {
        if c.is_ascii_uppercase() {
            return Some(format!("Key{c}"));
        }
        if c.is_ascii_digit() {
            return Some(format!("Digit{c}"));
        }
    }
    if let Some(code) = named_key_code(name) {
        return Some(code.to_owned());
    }
    is_known_dom_code(name).then(|| name.to_owned())
}

/// The DOM `code` of a key on a US layout (`usLayoutKeyToDomCode`).
#[must_use]
pub fn us_layout_key_to_dom_code(key: &str) -> Option<String> {
    if let Some(c) = single_char(key) {
        if let Some(code) = punctuation_code(c) {
            return Some(code.to_owned());
        }
        return match upper_ascii(c) {
            Some(upper) if upper.is_ascii_uppercase() => Some(format!("Key{upper}")),
            Some(upper) if upper.is_ascii_digit() => Some(format!("Digit{upper}")),
            _ => None,
        };
    }
    hook_key_name_to_dom_code(key)
}

/// The layout's key of an input, as the matcher wants it in `ShortcutInput::layout_key`:
/// `text` is what the keyboard layout makes of the key (one character). Letters come
/// upper-cased, digits as they are, punctuation as its key's name (`Minus`); anything else,
/// and every key of the numpad (which goes by its `code`), has none
/// (`isPrintableShortcutKey`, `shouldPreferLayoutKey`, `hookKeyNameForLayoutKey`).
#[must_use]
pub fn layout_key(code: Option<&str>, text: &str) -> Option<String> {
    if code.is_some_and(|code| code.starts_with("Numpad")) {
        return None;
    }
    let c = single_char(text)?;
    if let Some(name) = punctuation_code(c) {
        return Some(name.to_owned());
    }
    upper_ascii(c)
        .filter(|upper| upper.is_ascii_uppercase() || upper.is_ascii_digit())
        .map(|upper| upper.to_string())
}

// ---------------------------------------------------------------------------------------
// Mouse buttons (the browser's numbering: 0 left, 1 middle, 2 right, 3 back, 4 forward)
// ---------------------------------------------------------------------------------------

/// A mouse button of an X11 event (`browser_button`); the wheel (4–7) is none.
#[must_use]
pub fn x11_mouse_button(button: u32) -> Option<u8> {
    match button {
        1 => Some(0),
        2 => Some(1),
        3 => Some(2),
        8 => Some(3),
        9 => Some(4),
        _ => None,
    }
}

/// evdev's `BTN_LEFT`.
pub const BTN_LEFT: u16 = 0x110;
/// evdev's `BTN_RIGHT`.
pub const BTN_RIGHT: u16 = 0x111;
/// evdev's `BTN_MIDDLE`.
pub const BTN_MIDDLE: u16 = 0x112;
/// evdev's `BTN_SIDE`.
pub const BTN_SIDE: u16 = 0x113;
/// evdev's `BTN_EXTRA`.
pub const BTN_EXTRA: u16 = 0x114;
/// evdev's `BTN_FORWARD`.
pub const BTN_FORWARD: u16 = 0x115;
/// evdev's `BTN_BACK`.
pub const BTN_BACK: u16 = 0x116;

/// A mouse button of an evdev key event (`evdev_button_to_browser_button`).
#[must_use]
pub fn evdev_mouse_button(code: u16) -> Option<u8> {
    match code {
        BTN_LEFT => Some(0),
        BTN_MIDDLE => Some(1),
        BTN_RIGHT => Some(2),
        BTN_SIDE | BTN_BACK => Some(3),
        BTN_EXTRA | BTN_FORWARD => Some(4),
        _ => None,
    }
}

/// `WM_MOUSEMOVE`.
pub const WM_MOUSEMOVE: u32 = 0x0200;
/// `WM_LBUTTONDOWN`.
pub const WM_LBUTTONDOWN: u32 = 0x0201;
/// `WM_LBUTTONUP`.
pub const WM_LBUTTONUP: u32 = 0x0202;
/// `WM_RBUTTONDOWN`.
pub const WM_RBUTTONDOWN: u32 = 0x0204;
/// `WM_RBUTTONUP`.
pub const WM_RBUTTONUP: u32 = 0x0205;
/// `WM_MBUTTONDOWN`.
pub const WM_MBUTTONDOWN: u32 = 0x0207;
/// `WM_MBUTTONUP`.
pub const WM_MBUTTONUP: u32 = 0x0208;
/// `WM_MOUSEWHEEL`.
pub const WM_MOUSEWHEEL: u32 = 0x020A;
/// `WM_XBUTTONDOWN`.
pub const WM_XBUTTONDOWN: u32 = 0x020B;
/// `WM_XBUTTONUP`.
pub const WM_XBUTTONUP: u32 = 0x020C;
/// `WM_MOUSEHWHEEL`.
pub const WM_MOUSEHWHEEL: u32 = 0x020E;

/// What a Windows low-level mouse message is (`windows_mouse::Action`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowsMouse {
    /// A button went down or up.
    Button { button: u8, pressed: bool },
    /// The pointer or a wheel moved: the hook is alive (the watchdog).
    Activity,
    /// Nothing a shortcut uses.
    Ignored,
}

/// Classifies a low-level mouse message; `xbutton` is the high word of `mouseData`
/// (`XBUTTON1` = 1 is back, `XBUTTON2` = 2 forward).
#[must_use]
pub fn windows_mouse(message: u32, xbutton: u16) -> WindowsMouse {
    let button = |button, pressed| WindowsMouse::Button { button, pressed };
    match message {
        WM_MOUSEMOVE | WM_MOUSEWHEEL | WM_MOUSEHWHEEL => WindowsMouse::Activity,
        WM_LBUTTONDOWN => button(0, true),
        WM_LBUTTONUP => button(0, false),
        WM_RBUTTONDOWN => button(2, true),
        WM_RBUTTONUP => button(2, false),
        WM_MBUTTONDOWN => button(1, true),
        WM_MBUTTONUP => button(1, false),
        WM_XBUTTONDOWN | WM_XBUTTONUP => match xbutton {
            1 => button(3, message == WM_XBUTTONDOWN),
            2 => button(4, message == WM_XBUTTONDOWN),
            _ => WindowsMouse::Ignored,
        },
        _ => WindowsMouse::Ignored,
    }
}

// ---------------------------------------------------------------------------------------
// XDG portal triggers
// ---------------------------------------------------------------------------------------

/// `XDG_CODE_KEYSYMS`: the keysym of a DOM `code`, for the portal's `preferred_trigger`.
fn xdg_keysym(code: &str) -> Option<String> {
    if let Some(letter) = code.strip_prefix("Key")
        && let Some(c) = single_char(letter).filter(char::is_ascii_uppercase)
    {
        return Some(c.to_ascii_lowercase().to_string());
    }
    if let Some(digit) = code.strip_prefix("Digit")
        && single_char(digit).is_some_and(|c| c.is_ascii_digit())
    {
        return Some(digit.to_owned());
    }
    if let Some(number) = code.strip_prefix('F')
        && !number.starts_with('0')
        && number.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n))
    {
        return Some(code.to_owned());
    }
    let keysym = match code {
        "Space" => "space",
        "Enter" => "Return",
        "Tab" => "Tab",
        "Escape" => "Escape",
        "Backspace" => "BackSpace",
        "Minus" => "minus",
        "Equal" => "equal",
        "BracketLeft" => "bracketleft",
        "BracketRight" => "bracketright",
        "Backslash" => "backslash",
        "Semicolon" => "semicolon",
        "Quote" => "apostrophe",
        "Backquote" => "grave",
        "Comma" => "comma",
        "Period" => "period",
        "Slash" => "slash",
        "Home" => "Home",
        "End" => "End",
        "PageUp" => "Prior",
        "PageDown" => "Next",
        "Insert" => "Insert",
        "Delete" => "Delete",
        "ArrowLeft" => "Left",
        "ArrowRight" => "Right",
        "ArrowUp" => "Up",
        "ArrowDown" => "Down",
        "PrintScreen" => "Print",
        "ScrollLock" => "Scroll_Lock",
        "Pause" => "Pause",
        "ContextMenu" => "Menu",
        "MediaPlayPause" => "XF86AudioPlay",
        "MediaTrackNext" => "XF86AudioNext",
        "MediaTrackPrevious" => "XF86AudioPrev",
        "MediaStop" => "XF86AudioStop",
        "AudioVolumeMute" => "XF86AudioMute",
        _ => return None,
    };
    Some(keysym.to_owned())
}

/// `xdgKeysymForCombo`: a recorded letter by itself (lower-cased), unless it came from the
/// numpad; otherwise the keysym of its code (or of its key on a US layout).
fn xdg_keysym_for_combo(combo: &KeyCombo) -> Option<String> {
    let numpad = combo
        .code
        .as_deref()
        .is_some_and(|code| code.starts_with("Numpad"));
    if let Some(c) = single_char(&combo.key).filter(char::is_ascii_alphabetic)
        && !numpad
    {
        return Some(c.to_ascii_lowercase().to_string());
    }
    let code = match combo.code.as_deref().filter(|code| !code.is_empty()) {
        Some(code) => code.to_owned(),
        None => us_layout_key_to_dom_code(&combo.key)?,
    };
    xdg_keysym(&code).filter(|keysym| {
        keysym
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// The XDG shortcut trigger of a combo (`comboToXdgTrigger`), offered to the portal as a
/// shortcut's `preferred_trigger`: `CTRL`, `ALT`, `SHIFT`, `LOGO` in that order, then the
/// keysym, joined by `+` (`CTRL+SHIFT+m`). A mouse button, a modifier alone, or a key
/// without a keysym in the table has none.
#[must_use]
pub fn xdg_trigger(combo: &KeyCombo) -> Option<String> {
    if combo.mouse_button.is_some() || combo.modifier_only || combo.both_sides {
        return None;
    }
    let keysym = xdg_keysym_for_combo(combo)?;
    let mut parts: Vec<&str> = Vec::with_capacity(5);
    if combo.ctrl {
        parts.push("CTRL");
    }
    if combo.alt {
        parts.push("ALT");
    }
    if combo.shift {
        parts.push("SHIFT");
    }
    if combo.meta {
        parts.push("LOGO");
    }
    parts.push(&keysym);
    Some(parts.join("+"))
}

// ---------------------------------------------------------------------------------------
// The tables (generated from `GlobalShortcutKeys.ts`; do not reorder)
// ---------------------------------------------------------------------------------------

/// Linux evdev key codes (`input-event-codes.h`) and their DOM `code`s: `EVDEV_KEY_CODES`.
/// X11 keycodes are these plus [`X11_KEYCODE_OFFSET`].
#[rustfmt::skip]
pub const EVDEV_KEY_CODES: &[(u16, &str)] = &[
    (0x001, "Escape"),
    (0x002, "Digit1"),
    (0x003, "Digit2"),
    (0x004, "Digit3"),
    (0x005, "Digit4"),
    (0x006, "Digit5"),
    (0x007, "Digit6"),
    (0x008, "Digit7"),
    (0x009, "Digit8"),
    (0x00a, "Digit9"),
    (0x00b, "Digit0"),
    (0x00c, "Minus"),
    (0x00d, "Equal"),
    (0x00e, "Backspace"),
    (0x00f, "Tab"),
    (0x010, "KeyQ"),
    (0x011, "KeyW"),
    (0x012, "KeyE"),
    (0x013, "KeyR"),
    (0x014, "KeyT"),
    (0x015, "KeyY"),
    (0x016, "KeyU"),
    (0x017, "KeyI"),
    (0x018, "KeyO"),
    (0x019, "KeyP"),
    (0x01a, "BracketLeft"),
    (0x01b, "BracketRight"),
    (0x01c, "Enter"),
    (0x01d, "ControlLeft"),
    (0x01e, "KeyA"),
    (0x01f, "KeyS"),
    (0x020, "KeyD"),
    (0x021, "KeyF"),
    (0x022, "KeyG"),
    (0x023, "KeyH"),
    (0x024, "KeyJ"),
    (0x025, "KeyK"),
    (0x026, "KeyL"),
    (0x027, "Semicolon"),
    (0x028, "Quote"),
    (0x029, "Backquote"),
    (0x02a, "ShiftLeft"),
    (0x02b, "Backslash"),
    (0x02c, "KeyZ"),
    (0x02d, "KeyX"),
    (0x02e, "KeyC"),
    (0x02f, "KeyV"),
    (0x030, "KeyB"),
    (0x031, "KeyN"),
    (0x032, "KeyM"),
    (0x033, "Comma"),
    (0x034, "Period"),
    (0x035, "Slash"),
    (0x036, "ShiftRight"),
    (0x037, "NumpadMultiply"),
    (0x038, "AltLeft"),
    (0x039, "Space"),
    (0x03a, "CapsLock"),
    (0x03b, "F1"),
    (0x03c, "F2"),
    (0x03d, "F3"),
    (0x03e, "F4"),
    (0x03f, "F5"),
    (0x040, "F6"),
    (0x041, "F7"),
    (0x042, "F8"),
    (0x043, "F9"),
    (0x044, "F10"),
    (0x045, "NumLock"),
    (0x046, "ScrollLock"),
    (0x047, "Numpad7"),
    (0x048, "Numpad8"),
    (0x049, "Numpad9"),
    (0x04a, "NumpadSubtract"),
    (0x04b, "Numpad4"),
    (0x04c, "Numpad5"),
    (0x04d, "Numpad6"),
    (0x04e, "NumpadAdd"),
    (0x04f, "Numpad1"),
    (0x050, "Numpad2"),
    (0x051, "Numpad3"),
    (0x052, "Numpad0"),
    (0x053, "NumpadDecimal"),
    (0x055, "Lang5"),
    (0x056, "IntlBackslash"),
    (0x057, "F11"),
    (0x058, "F12"),
    (0x059, "IntlRo"),
    (0x05a, "Lang3"),
    (0x05b, "Lang4"),
    (0x05c, "Convert"),
    (0x05d, "KanaMode"),
    (0x05e, "NonConvert"),
    (0x060, "NumpadEnter"),
    (0x061, "ControlRight"),
    (0x062, "NumpadDivide"),
    (0x063, "PrintScreen"),
    (0x064, "AltRight"),
    (0x066, "Home"),
    (0x067, "ArrowUp"),
    (0x068, "PageUp"),
    (0x069, "ArrowLeft"),
    (0x06a, "ArrowRight"),
    (0x06b, "End"),
    (0x06c, "ArrowDown"),
    (0x06d, "PageDown"),
    (0x06e, "Insert"),
    (0x06f, "Delete"),
    (0x071, "AudioVolumeMute"),
    (0x072, "AudioVolumeDown"),
    (0x073, "AudioVolumeUp"),
    (0x074, "Power"),
    (0x075, "NumpadEqual"),
    (0x077, "Pause"),
    (0x078, "ShowAllWindows"),
    (0x079, "NumpadComma"),
    (0x07a, "Lang1"),
    (0x07b, "Lang2"),
    (0x07c, "IntlYen"),
    (0x07d, "MetaLeft"),
    (0x07e, "MetaRight"),
    (0x07f, "ContextMenu"),
    (0x080, "BrowserStop"),
    (0x081, "Again"),
    (0x083, "Undo"),
    (0x084, "Select"),
    (0x085, "Copy"),
    (0x086, "Open"),
    (0x087, "Paste"),
    (0x088, "Find"),
    (0x089, "Cut"),
    (0x08a, "Help"),
    (0x08c, "LaunchApp2"),
    (0x08e, "Sleep"),
    (0x08f, "WakeUp"),
    (0x090, "LaunchApp1"),
    (0x094, "LaunchApp1"),
    (0x095, "LaunchApp2"),
    (0x09b, "LaunchMail"),
    (0x09c, "BrowserFavorites"),
    (0x09e, "BrowserBack"),
    (0x09f, "BrowserForward"),
    (0x0a1, "Eject"),
    (0x0a3, "MediaTrackNext"),
    (0x0a4, "MediaPlayPause"),
    (0x0a5, "MediaTrackPrevious"),
    (0x0a6, "MediaStop"),
    (0x0a7, "MediaRecord"),
    (0x0a8, "MediaRewind"),
    (0x0ab, "MediaSelect"),
    (0x0ac, "BrowserHome"),
    (0x0ad, "BrowserRefresh"),
    (0x0b3, "NumpadParenLeft"),
    (0x0b4, "NumpadParenRight"),
    (0x0b7, "F13"),
    (0x0b8, "F14"),
    (0x0b9, "F15"),
    (0x0ba, "F16"),
    (0x0bb, "F17"),
    (0x0bc, "F18"),
    (0x0bd, "F19"),
    (0x0be, "F20"),
    (0x0bf, "F21"),
    (0x0c0, "F22"),
    (0x0c1, "F23"),
    (0x0c2, "F24"),
    (0x0c9, "MediaPause"),
    (0x0cf, "MediaPlay"),
    (0x0d0, "MediaFastForward"),
    (0x0d9, "BrowserSearch"),
    (0x0e0, "BrightnessDown"),
    (0x0e1, "BrightnessUp"),
    (0x0e2, "MediaSelect"),
    (0x0e3, "DisplayToggleIntExt"),
    (0x0e7, "MailSend"),
    (0x0e8, "MailReply"),
    (0x0e9, "MailForward"),
    (0x16c, "BrowserFavorites"),
    (0x174, "ZoomToggle"),
    (0x1d0, "Fn"),
    (0x243, "LaunchControlPanel"),
    (0x244, "SelectTask"),
    (0x245, "LaunchScreenSaver"),
    (0x247, "LaunchAssistant"),
    (0x248, "KeyboardLayoutSelect"),
];
/// Windows scan codes, extended ones as `0xE0xx` ([`windows_scan_key`]), and their DOM
/// `code`s: `WINDOWS_SCAN_CODES`.
#[rustfmt::skip]
pub const WINDOWS_SCAN_CODES: &[(u16, &str)] = &[
    (0x0001, "Escape"),
    (0x0002, "Digit1"),
    (0x0003, "Digit2"),
    (0x0004, "Digit3"),
    (0x0005, "Digit4"),
    (0x0006, "Digit5"),
    (0x0007, "Digit6"),
    (0x0008, "Digit7"),
    (0x0009, "Digit8"),
    (0x000a, "Digit9"),
    (0x000b, "Digit0"),
    (0x000c, "Minus"),
    (0x000d, "Equal"),
    (0x000e, "Backspace"),
    (0x000f, "Tab"),
    (0x0010, "KeyQ"),
    (0x0011, "KeyW"),
    (0x0012, "KeyE"),
    (0x0013, "KeyR"),
    (0x0014, "KeyT"),
    (0x0015, "KeyY"),
    (0x0016, "KeyU"),
    (0x0017, "KeyI"),
    (0x0018, "KeyO"),
    (0x0019, "KeyP"),
    (0x001a, "BracketLeft"),
    (0x001b, "BracketRight"),
    (0x001c, "Enter"),
    (0x001d, "ControlLeft"),
    (0x001e, "KeyA"),
    (0x001f, "KeyS"),
    (0x0020, "KeyD"),
    (0x0021, "KeyF"),
    (0x0022, "KeyG"),
    (0x0023, "KeyH"),
    (0x0024, "KeyJ"),
    (0x0025, "KeyK"),
    (0x0026, "KeyL"),
    (0x0027, "Semicolon"),
    (0x0028, "Quote"),
    (0x0029, "Backquote"),
    (0x002a, "ShiftLeft"),
    (0x002b, "Backslash"),
    (0x002c, "KeyZ"),
    (0x002d, "KeyX"),
    (0x002e, "KeyC"),
    (0x002f, "KeyV"),
    (0x0030, "KeyB"),
    (0x0031, "KeyN"),
    (0x0032, "KeyM"),
    (0x0033, "Comma"),
    (0x0034, "Period"),
    (0x0035, "Slash"),
    (0x0036, "ShiftRight"),
    (0x0037, "NumpadMultiply"),
    (0x0038, "AltLeft"),
    (0x0039, "Space"),
    (0x003a, "CapsLock"),
    (0x003b, "F1"),
    (0x003c, "F2"),
    (0x003d, "F3"),
    (0x003e, "F4"),
    (0x003f, "F5"),
    (0x0040, "F6"),
    (0x0041, "F7"),
    (0x0042, "F8"),
    (0x0043, "F9"),
    (0x0044, "F10"),
    (0x0045, "Pause"),
    (0x0046, "ScrollLock"),
    (0x0047, "Numpad7"),
    (0x0048, "Numpad8"),
    (0x0049, "Numpad9"),
    (0x004a, "NumpadSubtract"),
    (0x004b, "Numpad4"),
    (0x004c, "Numpad5"),
    (0x004d, "Numpad6"),
    (0x004e, "NumpadAdd"),
    (0x004f, "Numpad1"),
    (0x0050, "Numpad2"),
    (0x0051, "Numpad3"),
    (0x0052, "Numpad0"),
    (0x0053, "NumpadDecimal"),
    (0x0054, "PrintScreen"),
    (0x0056, "IntlBackslash"),
    (0x0057, "F11"),
    (0x0058, "F12"),
    (0x0059, "NumpadEqual"),
    (0x0064, "F13"),
    (0x0065, "F14"),
    (0x0066, "F15"),
    (0x0067, "F16"),
    (0x0068, "F17"),
    (0x0069, "F18"),
    (0x006a, "F19"),
    (0x006b, "F20"),
    (0x006c, "F21"),
    (0x006d, "F22"),
    (0x006e, "F23"),
    (0x0070, "KanaMode"),
    (0x0071, "Lang2"),
    (0x0072, "Lang1"),
    (0x0073, "IntlRo"),
    (0x0076, "F24"),
    (0x0077, "Lang4"),
    (0x0078, "Lang3"),
    (0x0079, "Convert"),
    (0x007b, "NonConvert"),
    (0x007d, "IntlYen"),
    (0x007e, "NumpadComma"),
    (0xe008, "Undo"),
    (0xe00a, "Paste"),
    (0xe010, "MediaTrackPrevious"),
    (0xe017, "Cut"),
    (0xe018, "Copy"),
    (0xe019, "MediaTrackNext"),
    (0xe01c, "NumpadEnter"),
    (0xe01d, "ControlRight"),
    (0xe020, "AudioVolumeMute"),
    (0xe021, "LaunchApp2"),
    (0xe022, "MediaPlayPause"),
    (0xe024, "MediaStop"),
    (0xe02c, "Eject"),
    (0xe02e, "AudioVolumeDown"),
    (0xe030, "AudioVolumeUp"),
    (0xe032, "BrowserHome"),
    (0xe035, "NumpadDivide"),
    (0xe037, "PrintScreen"),
    (0xe038, "AltRight"),
    (0xe03b, "Help"),
    (0xe045, "NumLock"),
    (0xe046, "Pause"),
    (0xe047, "Home"),
    (0xe048, "ArrowUp"),
    (0xe049, "PageUp"),
    (0xe04b, "ArrowLeft"),
    (0xe04d, "ArrowRight"),
    (0xe04f, "End"),
    (0xe050, "ArrowDown"),
    (0xe051, "PageDown"),
    (0xe052, "Insert"),
    (0xe053, "Delete"),
    (0xe05b, "MetaLeft"),
    (0xe05c, "MetaRight"),
    (0xe05d, "ContextMenu"),
    (0xe05e, "Power"),
    (0xe05f, "Sleep"),
    (0xe063, "WakeUp"),
    (0xe065, "BrowserSearch"),
    (0xe066, "BrowserFavorites"),
    (0xe067, "BrowserRefresh"),
    (0xe068, "BrowserStop"),
    (0xe069, "BrowserForward"),
    (0xe06a, "BrowserBack"),
    (0xe06b, "LaunchApp1"),
    (0xe06c, "LaunchMail"),
    (0xe06d, "MediaSelect"),
];
/// Windows virtual keys and their DOM `code`s, for keys without a scan code:
/// `WINDOWS_VIRTUAL_KEY_CODES`.
#[rustfmt::skip]
pub const WINDOWS_VIRTUAL_KEY_CODES: &[(u16, &str)] = &[
    (0x08, "Backspace"),
    (0x09, "Tab"),
    (0x0c, "Numpad5"),
    (0x0d, "Enter"),
    (0x10, "ShiftLeft"),
    (0x11, "ControlLeft"),
    (0x12, "AltLeft"),
    (0x13, "Pause"),
    (0x14, "CapsLock"),
    (0x15, "KanaMode"),
    (0x1b, "Escape"),
    (0x1c, "Convert"),
    (0x1d, "NonConvert"),
    (0x20, "Space"),
    (0x21, "PageUp"),
    (0x22, "PageDown"),
    (0x23, "End"),
    (0x24, "Home"),
    (0x25, "ArrowLeft"),
    (0x26, "ArrowUp"),
    (0x27, "ArrowRight"),
    (0x28, "ArrowDown"),
    (0x2c, "PrintScreen"),
    (0x2d, "Insert"),
    (0x2e, "Delete"),
    (0x30, "Digit0"),
    (0x31, "Digit1"),
    (0x32, "Digit2"),
    (0x33, "Digit3"),
    (0x34, "Digit4"),
    (0x35, "Digit5"),
    (0x36, "Digit6"),
    (0x37, "Digit7"),
    (0x38, "Digit8"),
    (0x39, "Digit9"),
    (0x41, "KeyA"),
    (0x42, "KeyB"),
    (0x43, "KeyC"),
    (0x44, "KeyD"),
    (0x45, "KeyE"),
    (0x46, "KeyF"),
    (0x47, "KeyG"),
    (0x48, "KeyH"),
    (0x49, "KeyI"),
    (0x4a, "KeyJ"),
    (0x4b, "KeyK"),
    (0x4c, "KeyL"),
    (0x4d, "KeyM"),
    (0x4e, "KeyN"),
    (0x4f, "KeyO"),
    (0x50, "KeyP"),
    (0x51, "KeyQ"),
    (0x52, "KeyR"),
    (0x53, "KeyS"),
    (0x54, "KeyT"),
    (0x55, "KeyU"),
    (0x56, "KeyV"),
    (0x57, "KeyW"),
    (0x58, "KeyX"),
    (0x59, "KeyY"),
    (0x5a, "KeyZ"),
    (0x5b, "MetaLeft"),
    (0x5c, "MetaRight"),
    (0x5d, "ContextMenu"),
    (0x5f, "Sleep"),
    (0x60, "Numpad0"),
    (0x61, "Numpad1"),
    (0x62, "Numpad2"),
    (0x63, "Numpad3"),
    (0x64, "Numpad4"),
    (0x65, "Numpad5"),
    (0x66, "Numpad6"),
    (0x67, "Numpad7"),
    (0x68, "Numpad8"),
    (0x69, "Numpad9"),
    (0x6a, "NumpadMultiply"),
    (0x6b, "NumpadAdd"),
    (0x6c, "NumpadComma"),
    (0x6d, "NumpadSubtract"),
    (0x6e, "NumpadDecimal"),
    (0x6f, "NumpadDivide"),
    (0x70, "F1"),
    (0x71, "F2"),
    (0x72, "F3"),
    (0x73, "F4"),
    (0x74, "F5"),
    (0x75, "F6"),
    (0x76, "F7"),
    (0x77, "F8"),
    (0x78, "F9"),
    (0x79, "F10"),
    (0x7a, "F11"),
    (0x7b, "F12"),
    (0x7c, "F13"),
    (0x7d, "F14"),
    (0x7e, "F15"),
    (0x7f, "F16"),
    (0x80, "F17"),
    (0x81, "F18"),
    (0x82, "F19"),
    (0x83, "F20"),
    (0x84, "F21"),
    (0x85, "F22"),
    (0x86, "F23"),
    (0x87, "F24"),
    (0x90, "NumLock"),
    (0x91, "ScrollLock"),
    (0x92, "NumpadEqual"),
    (0xa0, "ShiftLeft"),
    (0xa1, "ShiftRight"),
    (0xa2, "ControlLeft"),
    (0xa3, "ControlRight"),
    (0xa4, "AltLeft"),
    (0xa5, "AltRight"),
    (0xa6, "BrowserBack"),
    (0xa7, "BrowserForward"),
    (0xa8, "BrowserRefresh"),
    (0xa9, "BrowserStop"),
    (0xaa, "BrowserSearch"),
    (0xab, "BrowserFavorites"),
    (0xac, "BrowserHome"),
    (0xad, "AudioVolumeMute"),
    (0xae, "AudioVolumeDown"),
    (0xaf, "AudioVolumeUp"),
    (0xb0, "MediaTrackNext"),
    (0xb1, "MediaTrackPrevious"),
    (0xb2, "MediaStop"),
    (0xb3, "MediaPlayPause"),
    (0xb4, "LaunchMail"),
    (0xb5, "MediaSelect"),
    (0xb6, "LaunchApp1"),
    (0xb7, "LaunchApp2"),
    (0xba, "Semicolon"),
    (0xbb, "Equal"),
    (0xbc, "Comma"),
    (0xbd, "Minus"),
    (0xbe, "Period"),
    (0xbf, "Slash"),
    (0xc0, "Backquote"),
    (0xdb, "BracketLeft"),
    (0xdc, "Backslash"),
    (0xdd, "BracketRight"),
    (0xde, "Quote"),
    (0xe2, "IntlBackslash"),
];
