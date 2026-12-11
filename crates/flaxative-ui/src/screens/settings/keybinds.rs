//! Settings → Keybinds (Desktop shell plan, Task 36; spec §8.5), after the original's
//! `fork:fluxer_app/src/features/user/components/modals/tabs/KeybindsTab.tsx` and
//! `keybinds_tab/*`:
//!
//! - "Custom shortcuts" ([`model`], [`view`]): a row per action of `ShortcutAction::ALL`, its
//!   combos as key caps (`formatKeyComboParts`, `KeybindUtils.ts`), each with its "Global
//!   shortcut" switch where the action can be global and the back end is not the portal
//!   (`CustomKeybindRow.tsx:77`: the desktop assigns the keys there) and a delete button;
//!   "Add shortcut" opens the recorder ([`crate::widgets::keybind_recorder`]) in the row,
//!   "Reset to defaults" where the user changed the action, "Conflicts with {label}" where
//!   another action has the same combo (`combosLooseEqual`). The rows edit the store's
//!   `app.machine.shell.keybinds` (`KeybindAction`); push-to-talk's first combo is the Voice & video
//!   push-to-talk key, the same binding.
//! - "Default shortcuts" ([`defaults_model`], [`defaults_view`]): the fixed table of
//!   `crate::keybinds` as a read-only list, in the original's sections and order
//!   (`DefaultKeybindsList.tsx`, `keybinds_tab/shared.ts`: `SECTION_DISPLAY_ORDER`, the
//!   prev/next pairs on one row); "Open your settings" is `hideFromDefaults`.
//!
//! The original's custom list is of entries with an action picker; here each action has its
//! row and its combos, as the core's `Keybinds` holds them (one list per action). Ctrl+/ and
//! Ctrl+Shift+H open the page ([`open_page`]).
//!
//! On the portal back end each global-capable row has the system-wide hint under it
//! (`SystemShortcutRowHint`, Desktop shell 37: [`super::system_shortcuts::hint_view`]).
//!
//! Keys are never logged (spec §12): the models carry key caps for drawing only, and their
//! `Debug` prints none.

use std::fmt;

use flaxative_core::shell::system_shortcuts::{HintPlace, RowHint, row_hint, wanted_backend};
use flaxative_core::shell::{
    BackendKind, KeyCombo, KeybindAction, ShellAction, ShortcutAction, keybinds::conflicts,
};
use flaxative_core::{App, SettingsTab, UserAction};
use flaxative_i18n::{msg, t, tc, tf};
use iced::widget::{Column, Row, button, column, container, row, space, svg, text, toggler};
use iced::{Border, Center, Fill, Length, Padding, Pixels, Shadow};

use crate::Element;
use crate::keybinds::{Chord, Command, Key, table};
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::button as form_button;
use crate::widgets::keybind_recorder;

/// `CUSTOM_SHORTCUTS_DESCRIPTOR`.
pub const CUSTOM_TITLE: &str = msg!("Custom shortcuts");
/// `SHORTCUTS_ARE_PAUSED_WHILE_RECORDING_DESCRIPTOR`.
pub const CUSTOM_SUBTITLE: &str = msg!("Shortcuts are paused while recording.");
/// The custom list's "Add shortcut".
pub const ADD: &str = msg!("Add shortcut");
/// `RESET_TO_DEFAULTS_DESCRIPTOR`.
pub const RESET: &str = msg!("Reset to defaults");
/// `NO_SHORTCUT_SET_DESCRIPTOR`: an action without a combo.
pub const NO_SHORTCUT: &str = msg!("No shortcut set");
/// The row menu's "Global shortcut".
pub const GLOBAL: &str = msg!("Global shortcut");
/// The recorder's title, "Edit shortcut".
pub const RECORDER_TITLE: &str = msg!("Edit shortcut");
/// The recorder's hint, without the original's gamepad clause (spec §8.5).
pub const RECORDER_HINT: &str = msg!("Press a key or mouse button to bind. Escape cancels.");
/// The recorder while it waits, "Press a shortcut…".
pub const RECORDING: &str = msg!("Press a shortcut…");
/// The recorder's "Done", which stops it.
pub const DONE: &str = msg!("Done");

/// "Conflicts with {label}", the other action's label in the interface language.
#[must_use]
pub fn conflict_text(label: &'static str) -> String {
    tf!(CONFLICTS_WITH, conflictLabel = t(label))
}

/// The original's message of [`conflict_text`] (`CustomKeybindRow.tsx`).
const CONFLICTS_WITH: &str = msg!("Conflicts with {conflictLabel}");

/// What Ctrl+/ and Ctrl+Shift+H do: open the settings on this page.
#[must_use]
pub const fn open_page() -> UserAction {
    UserAction::OpenSettings(Some(SettingsTab::Keybinds))
}

/// What the user did on the page.
#[derive(Clone, PartialEq, Eq)]
pub enum Message {
    /// "Add shortcut" of the action's row: the recorder opens for it.
    Record(ShortcutAction),
    /// The recorder caught a combo.
    Captured(KeyCombo),
    /// Escape, a click, or "Done" while the recorder waits.
    CancelRecord,
    /// The delete button of the action's combo at this index.
    Clear(ShortcutAction, usize),
    /// The "Global shortcut" switch of the action's combo at this index.
    SetGlobal(ShortcutAction, usize, bool),
    /// "Reset to defaults" of the action's row.
    ResetDefaults(ShortcutAction),
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Record(action) => f.debug_tuple("Record").field(action).finish(),
            Self::Captured(_) => f.write_str("Captured(…)"),
            Self::CancelRecord => f.write_str("CancelRecord"),
            Self::Clear(action, index) => {
                f.debug_tuple("Clear").field(action).field(index).finish()
            }
            Self::SetGlobal(action, index, on) => f
                .debug_tuple("SetGlobal")
                .field(action)
                .field(index)
                .field(on)
                .finish(),
            Self::ResetDefaults(action) => f.debug_tuple("ResetDefaults").field(action).finish(),
        }
    }
}

/// The store's action for `message`.
#[must_use]
pub fn update(message: Message) -> UserAction {
    let action = match message {
        Message::Record(action) => KeybindAction::Record(action),
        Message::Captured(combo) => KeybindAction::Captured(combo),
        Message::CancelRecord => KeybindAction::CancelRecord,
        Message::Clear(action, index) => KeybindAction::Clear(action, index),
        Message::SetGlobal(action, index, on) => KeybindAction::SetGlobal(action, index, on),
        Message::ResetDefaults(action) => KeybindAction::ResetDefaults(action),
    };
    UserAction::Shell(ShellAction::Keybind(action))
}

/// The action that stops the recorder, when it is recording: leaving the page does.
#[must_use]
pub fn stop_recording(app: &App) -> Option<UserAction> {
    app.machine
        .shell
        .recording
        .is_some()
        .then(|| update(Message::CancelRecord))
}

/// "Custom shortcuts".
#[derive(Clone, PartialEq, Eq)]
pub struct KeybindsModel {
    /// One row per action, in the order of `ShortcutAction::ALL`.
    pub rows: Vec<KeybindRow>,
    /// The action the recorder is open for.
    pub recording: Option<ShortcutAction>,
}

impl fmt::Debug for KeybindsModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeybindsModel")
            .field("rows", &self.rows)
            .field("recording", &self.recording)
            .finish()
    }
}

/// An action's row.
#[derive(Clone, PartialEq, Eq)]
pub struct KeybindRow {
    pub action: ShortcutAction,
    /// The original's label (`ShortcutAction::label`).
    pub label: &'static str,
    /// Its combos, in order.
    pub combos: Vec<ComboView>,
    /// The recorder is open for it.
    pub recording: bool,
    /// The user changed its combos: "Reset to defaults" is offered.
    pub custom: bool,
    /// "Conflicts with {label}" of the first other action with one of its combos.
    pub conflict: Option<String>,
    /// The system-wide hint under the row, on the portal back end (Desktop shell 37).
    pub hint: Option<RowHint>,
    /// A note under the row: "Stream the game I'm playing" where a share opens the system's
    /// dialog (Game activity spec §10).
    pub note: Option<&'static str>,
}

impl fmt::Debug for KeybindRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeybindRow")
            .field("action", &self.action)
            .field("combos", &self.combos.len())
            .field(
                "globals",
                &self.combos.iter().map(|c| c.global).collect::<Vec<_>>(),
            )
            .field("recording", &self.recording)
            .field("custom", &self.custom)
            .field("conflict", &self.conflict.is_some())
            .field("hint", &self.hint)
            .field("note", &self.note)
            .finish()
    }
}

/// A combo of a row.
#[derive(Clone, PartialEq, Eq)]
pub struct ComboView {
    /// Its key caps.
    pub caps: Vec<String>,
    /// Its "Global shortcut" switch; `None` where the switch is not shown.
    pub global: Option<bool>,
}

impl fmt::Debug for ComboView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComboView")
            .field("global", &self.global)
            .finish_non_exhaustive()
    }
}

/// Whether the session's back end is the portal (`GlobalShortcuts.isPortalBackend`): the
/// desktop assigns the keys, so no combo has a "Global shortcut" switch.
fn portal_backend(app: &App) -> bool {
    app.machine.shell.system_shortcuts.running == BackendKind::Portal
        || wanted_backend(app) == BackendKind::Portal
}

/// The note under `action`'s row: on a backend without an in-app picker, "Stream the game
/// I'm playing" brings the system's dialog up, over the game (Game activity spec §10).
fn note(app: &App, action: ShortcutAction) -> Option<&'static str> {
    (action == ShortcutAction::QuickShareGame
        && crate::screens::main::screenshare::system_dialog(app))
    .then_some(crate::screens::main::screenshare::STREAM_SYSTEM_DIALOG)
}

/// "Custom shortcuts" for the store.
#[must_use]
pub fn model(app: &App) -> KeybindsModel {
    let keybinds = &app.machine.shell.keybinds;
    let pairs = conflicts(keybinds);
    let portal = portal_backend(app);
    let rows = ShortcutAction::ALL
        .into_iter()
        .map(|action| {
            let switch = action.global_capable() && !portal;
            let conflict = pairs.iter().find_map(|(first, second)| {
                if *first == action {
                    Some(*second)
                } else if *second == action {
                    Some(*first)
                } else {
                    None
                }
            });
            KeybindRow {
                action,
                label: action.source_label(),
                combos: keybinds
                    .effective(action)
                    .iter()
                    .map(|combo| ComboView {
                        caps: combo_caps(combo),
                        global: switch.then_some(combo.global),
                    })
                    .collect(),
                recording: app.machine.shell.recording == Some(action),
                custom: keybinds.custom.contains_key(&action),
                conflict: conflict.map(|other| conflict_text(other.source_label())),
                hint: row_hint(app, action, HintPlace::Row),
                note: note(app, action),
            }
        })
        .collect();
    KeybindsModel {
        rows,
        recording: app.machine.shell.recording,
    }
}

// ---------------------------------------------------------------------------------------
// Key caps (`formatKeyComboParts`, `formatPrimaryKeySymbol` of `KeybindUtils.ts`)
// ---------------------------------------------------------------------------------------

/// The modifiers' caps (`SHIFT_KEY_DESCRIPTOR`, `CTRL_DESCRIPTOR`, `ALT_DESCRIPTOR`,
/// `WIN_DESCRIPTOR`), the source text: [`modifier_name`] compares them, a cap shows `t` of it.
const SHIFT: &str = msg!("Shift");
const CTRL: &str = msg!("Ctrl");
const ALT: &str = msg!("Alt");
const WIN: &str = msg!("Win");
/// `SPACE_DESCRIPTOR`, `ENTER_DESCRIPTOR`, `ESC_DESCRIPTOR`, `TAB_DESCRIPTOR`.
const SPACE: &str = msg!("Space");
const ENTER: &str = msg!("Enter");
const ESC: &str = msg!("Esc");
const TAB: &str = msg!("Tab");
/// The context of the original's key names (`keyboard-key-name`).
const KEY_NAME: &str = "keyboard-key-name";
/// The context of the original's mouse button names (`mouse-button-name`).
const MOUSE_BUTTON_NAME: &str = "mouse-button-name";
/// `LEFT_KEY_DESCRIPTOR`, `RIGHT_KEY_DESCRIPTOR`: both sides of one modifier.
const LEFT_KEY: &str = msg!(ctx: "keyboard-key-name", "Left {keyName}");
const RIGHT_KEY: &str = msg!(ctx: "keyboard-key-name", "Right {keyName}");
/// `NUMPAD_KEY_DESCRIPTOR`.
const NUMPAD_KEY: &str = msg!(ctx: "keyboard-key-name", "Numpad {keyName}");
/// `LAUNCH_APP_DESCRIPTOR`.
const LAUNCH_APP: &str = msg!(ctx: "keyboard-key-name", "Launch app {appNumber}");
/// `MOUSE_BUTTON_DESCRIPTOR`: a button [`MOUSE_BUTTONS`] does not name.
const MOUSE_BUTTON: &str = msg!(ctx: "mouse-button-name", "Mouse button {button}");

/// The key caps of a combo (`formatKeyComboParts`, not on macOS): Ctrl, Win, Shift, Alt,
/// then the key or the mouse button; "Left Shift", "Right Shift" for both sides of one
/// modifier.
#[must_use]
pub fn combo_caps(combo: &KeyCombo) -> Vec<String> {
    let mut caps: Vec<String> = Vec::new();
    if combo.modifier_only && combo.both_sides {
        let name = if combo.shift {
            Some(SHIFT)
        } else if combo.ctrl {
            Some(CTRL)
        } else if combo.alt {
            Some(ALT)
        } else if combo.meta {
            Some(WIN)
        } else {
            None
        };
        if let Some(name) = name {
            let name = t(name);
            return vec![
                tf!(ctx: KEY_NAME, LEFT_KEY, keyName = name),
                tf!(ctx: KEY_NAME, RIGHT_KEY, keyName = name),
            ];
        }
    }
    for (on, name) in [
        (combo.ctrl, CTRL),
        (combo.meta, WIN),
        (combo.shift, SHIFT),
        (combo.alt, ALT),
    ] {
        if on {
            caps.push(t(name).to_owned());
        }
    }
    if let Some(button) = combo.mouse_button {
        caps.push(mouse_button_name(button));
        return caps;
    }
    let code = combo.code.as_deref().unwrap_or("");
    // A numpad key by its code (`formatNumpadKey`), else the key's name, else its code.
    let raw = if code.starts_with("Numpad") || combo.key.is_empty() {
        code
    } else {
        combo.key.as_str()
    };
    if raw.is_empty() || represented_by_modifier(raw, combo) {
        return caps;
    }
    if combo.modifier_only && modifier_name(raw).is_some() && !caps.is_empty() {
        return caps;
    }
    caps.push(primary_key_symbol(raw));
    caps
}

/// The key caps of a chord of the fixed table.
#[must_use]
pub fn chord_caps(chord: Chord) -> Vec<String> {
    let mut caps = Vec::new();
    for (on, name) in [(chord.ctrl, CTRL), (chord.shift, SHIFT), (chord.alt, ALT)] {
        if on {
            caps.push(t(name).to_owned());
        }
    }
    let key = match chord.key {
        Key::Char(c) => primary_key_symbol(&c.to_string()),
        Key::Up => primary_key_symbol("ArrowUp"),
        Key::Down => primary_key_symbol("ArrowDown"),
        Key::Left => primary_key_symbol("ArrowLeft"),
        Key::Right => primary_key_symbol("ArrowRight"),
        Key::Tab => primary_key_symbol("Tab"),
        Key::Escape => primary_key_symbol("Escape"),
        Key::Enter => primary_key_symbol("Enter"),
        Key::PageUp => primary_key_symbol("PageUp"),
        Key::PageDown => primary_key_symbol("PageDown"),
    };
    caps.push(key);
    caps
}

/// `MOUSE_BUTTON_DESCRIPTORS`, by the DOM's button number.
const MOUSE_BUTTONS: [&str; 5] = [
    msg!(ctx: "mouse-button-name", "Left mouse button"),
    msg!(ctx: "mouse-button-name", "Middle mouse button"),
    msg!(ctx: "mouse-button-name", "Right mouse button"),
    msg!(ctx: "mouse-button-name", "Mouse back button"),
    msg!(ctx: "mouse-button-name", "Mouse forward button"),
];

/// A mouse button's cap (`formatMouseButton`).
fn mouse_button_name(button: u8) -> String {
    match MOUSE_BUTTONS.get(usize::from(button)) {
        Some(name) => tc(MOUSE_BUTTON_NAME, name).to_owned(),
        None => tf!(ctx: MOUSE_BUTTON_NAME, MOUSE_BUTTON, button = button),
    }
}

/// The modifier a key name stands for, as its cap's source text.
fn modifier_name(key: &str) -> Option<&'static str> {
    Some(match key {
        "Shift" | "ShiftLeft" | "ShiftRight" => SHIFT,
        "Control" | "ControlLeft" | "ControlRight" => CTRL,
        "Alt" | "AltLeft" | "AltRight" => ALT,
        "Meta" | "MetaLeft" | "MetaRight" => WIN,
        _ => return None,
    })
}

/// `isPrimaryKeyAlreadyRepresentedByModifier`.
fn represented_by_modifier(raw: &str, combo: &KeyCombo) -> bool {
    match modifier_name(raw) {
        Some(SHIFT) => combo.shift,
        Some(CTRL) => combo.ctrl,
        Some(ALT) => combo.alt,
        Some(WIN) => combo.meta,
        _ => false,
    }
}

/// `KEY_DESCRIPTORS`: the source text, marked with the `keyboard-key-name` context.
fn described_key(raw: &str) -> Option<&'static str> {
    Some(match raw {
        "PageUp" => msg!(ctx: "keyboard-key-name", "Page up"),
        "PageDown" => msg!(ctx: "keyboard-key-name", "Page down"),
        "PrintScreen" => msg!(ctx: "keyboard-key-name", "Print screen"),
        "ScrollLock" => msg!(ctx: "keyboard-key-name", "Scroll lock"),
        "Pause" | "Break" => msg!(ctx: "keyboard-key-name", "Pause / Break"),
        "NumLock" => msg!(ctx: "keyboard-key-name", "Num lock"),
        "ContextMenu" => msg!(ctx: "keyboard-key-name", "Menu"),
        "Home" => msg!(ctx: "keyboard-key-name", "Home"),
        "End" => msg!(ctx: "keyboard-key-name", "End"),
        "Insert" => msg!(ctx: "keyboard-key-name", "Insert"),
        "Delete" => msg!(ctx: "keyboard-key-name", "Delete"),
        "AudioVolumeMute" => msg!(ctx: "keyboard-key-name", "Volume mute"),
        "AudioVolumeDown" => msg!(ctx: "keyboard-key-name", "Volume down"),
        "AudioVolumeUp" => msg!(ctx: "keyboard-key-name", "Volume up"),
        "MediaTrackNext" => msg!(ctx: "keyboard-key-name", "Media next"),
        "MediaTrackPrevious" => msg!(ctx: "keyboard-key-name", "Media previous"),
        "MediaStop" => msg!(ctx: "keyboard-key-name", "Media stop"),
        "MediaPlayPause" => msg!(ctx: "keyboard-key-name", "Media play/pause"),
        "BrowserBack" => msg!(ctx: "keyboard-key-name", "Browser back"),
        "BrowserForward" => msg!(ctx: "keyboard-key-name", "Browser forward"),
        "BrowserRefresh" => msg!(ctx: "keyboard-key-name", "Browser refresh"),
        "BrowserStop" => msg!(ctx: "keyboard-key-name", "Browser stop"),
        "BrowserSearch" => msg!(ctx: "keyboard-key-name", "Browser search"),
        "BrowserFavorites" => msg!(ctx: "keyboard-key-name", "Browser favorites"),
        "BrowserHome" => msg!(ctx: "keyboard-key-name", "Browser home"),
        "LaunchMail" => msg!(ctx: "keyboard-key-name", "Launch mail"),
        "LaunchMediaPlayer" => msg!(ctx: "keyboard-key-name", "Launch media"),
        "Power" => msg!(ctx: "keyboard-key-name", "Power"),
        "Sleep" => msg!(ctx: "keyboard-key-name", "Sleep"),
        "WakeUp" => msg!(ctx: "keyboard-key-name", "Wake up"),
        "Convert" => msg!(ctx: "keyboard-key-name", "Convert"),
        "NonConvert" => msg!(ctx: "keyboard-key-name", "Non-convert"),
        "KanaMode" => msg!(ctx: "keyboard-key-name", "Kana"),
        _ => return None,
    })
}

/// `formatNumpadKey`.
fn numpad_key(raw: &str) -> Option<String> {
    let rest = raw.strip_prefix("Numpad")?;
    let name = match rest {
        "Enter" => t(ENTER),
        "Decimal" => ".",
        "Add" => "+",
        "Subtract" => "-",
        "Multiply" => "*",
        "Divide" => "/",
        "Equal" => "=",
        "Comma" => ",",
        digit if digit.len() == 1 && digit.chars().all(|c| c.is_ascii_digit()) => digit,
        _ => return None,
    };
    Some(tf!(ctx: KEY_NAME, NUMPAD_KEY, keyName = name))
}

/// `formatPrimaryKeySymbol`, not on macOS.
fn primary_key_symbol(raw: &str) -> String {
    if let Some(name) = modifier_name(raw) {
        return t(name).to_owned();
    }
    let fixed = match raw {
        " " | "Spacebar" | "Space" => Some(t(SPACE)),
        "ArrowUp" => Some("▲"),
        "ArrowDown" => Some("▼"),
        "ArrowLeft" => Some("◀"),
        "ArrowRight" => Some("▶"),
        "Escape" => Some(t(ESC)),
        "Backspace" => Some("⌫"),
        "Enter" | "Return" => Some(t(ENTER)),
        "Tab" => Some(t(TAB)),
        "Backquote" | "`" => Some("`"),
        "Quote" => Some("'"),
        "[" | "BracketLeft" => Some("["),
        "]" | "BracketRight" => Some("]"),
        "IntlBackslash" => Some("Intl \\"),
        "IntlRo" => Some("Intl Ro"),
        "IntlYen" => Some("Intl Yen"),
        _ => None,
    };
    if let Some(fixed) = fixed {
        return fixed.to_owned();
    }
    if let Some(letter) = raw.strip_prefix("Key")
        && letter.len() == 1
        && letter.chars().all(|c| c.is_ascii_uppercase())
    {
        return letter.to_owned();
    }
    if let Some(digit) = raw.strip_prefix("Digit")
        && digit.len() == 1
        && digit.chars().all(|c| c.is_ascii_digit())
    {
        return digit.to_owned();
    }
    if let Some(numpad) = numpad_key(raw) {
        return numpad;
    }
    if let Some(app) = raw.strip_prefix("LaunchApp")
        && matches!(app, "1" | "2")
    {
        return tf!(ctx: KEY_NAME, LAUNCH_APP, appNumber = app);
    }
    if let Some(described) = described_key(raw) {
        return tc(KEY_NAME, described).to_owned();
    }
    if raw.chars().count() == 1 {
        return raw.to_uppercase();
    }
    raw.to_owned()
}

// ---------------------------------------------------------------------------------------
// Default shortcuts
// ---------------------------------------------------------------------------------------

/// "Default shortcuts": the fixed table in the original's sections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultsModel {
    /// The sections with a row, in the original's order (`DEFAULT_KEYBIND_SECTIONS`).
    pub sections: Vec<DefaultsSection>,
}

/// A section of the defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultsSection {
    /// `sectionLabels`.
    pub title: &'static str,
    pub rows: Vec<DefaultRow>,
}

/// A row of the defaults: a label and its chords (two for a prev/next pair).
#[derive(Clone, PartialEq, Eq)]
pub struct DefaultRow {
    pub label: &'static str,
    /// The key caps of each chord.
    pub chords: Vec<Vec<String>>,
}

impl fmt::Debug for DefaultRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DefaultRow")
            .field("label", &self.label)
            .field("chords", &self.chords)
            .finish()
    }
}

/// `DEFAULT_KEYBIND_SECTIONS` that the fixed table has rows in, with their labels and the
/// order of their rows (`SECTION_DISPLAY_ORDER`, by label; a label not listed comes after,
/// in the table's order).
const SECTIONS: [(&str, &[&str]); 4] = [
    (
        msg!("Default shortcuts"),
        &[msg!("Show keyboard shortcuts list")],
    ),
    (
        msg!("Navigation"),
        &[
            msg!("Toggle quick switcher"),
            msg!("Switch between communities"),
            msg!("Switch between channels"),
            msg!("Toggle between last community and DMs"),
            msg!("Move back through viewed channel history"),
            msg!("Move forward through viewed channel history"),
            msg!("Jump between unread channels"),
            msg!("Jump between unread channels with mentions"),
            msg!("Jump to the current call"),
            msg!("Create or join a community"),
        ],
    ),
    (
        msg!("Chat"),
        &[
            msg!("Focus the text area"),
            msg!("Upload a file"),
            msg!("Toggle saved media"),
            msg!("Toggle pinned messages"),
            msg!("Toggle the inbox"),
            msg!("Toggle the member list or voice chat"),
            msg!("Scroll chat up"),
            msg!("Scroll chat down"),
            msg!("Jump to the oldest unread message"),
            msg!("Mark channel as read"),
            msg!("Mark community as read"),
            msg!("Mark top inbox channel as read"),
            msg!("Start a group DM"),
            msg!("Copy channel link"),
        ],
    ),
    (
        msg!("Miscellaneous"),
        &[msg!("Search messages"), msg!("Open help")],
    ),
];

/// The section of a keybind of the fixed table (`section` of `InputKeybind.ts`); `None` for
/// `hideFromDefaults` ("Open your settings").
fn section_of(command: &Command, label: &str) -> Option<usize> {
    use flaxative_core::NavAction;
    Some(match command {
        Command::OpenKeybinds if label == msg!("Show keyboard shortcuts list") => 0,
        Command::Switcher(_)
        | Command::Navigate(
            NavAction::Guild(_)
            | NavAction::Channel(_)
            | NavAction::History(_)
            | NavAction::Unread(_)
            | NavAction::Mention(_)
            | NavAction::CurrentCall
            | NavAction::ToggleGuildDms
            | NavAction::GuildSlot(_)
            | NavAction::AddGuild,
        ) => 1,
        Command::Navigate(_)
        | Command::TogglePins
        | Command::ToggleInbox
        | Command::ToggleMembers
        | Command::ScrollPage(_)
        | Command::FocusComposer
        | Command::Upload
        | Command::SendVoiceMessage
        | Command::SavedMedia => 2,
        Command::FocusSearch | Command::OpenKeybinds => 3,
        // `hideFromDefaults` (`InputKeybind.ts:845-859`).
        Command::ToggleSettings | Command::Zoom(_) => return None,
        // Not a keybind of the table: the search field's own keys.
        Command::SettingsSearch(_) => return None,
    })
}

/// "Default shortcuts" from the fixed table.
#[must_use]
pub fn defaults_model() -> DefaultsModel {
    let mut grouped: Vec<Vec<(&'static str, Chord)>> = vec![Vec::new(); SECTIONS.len()];
    for keybind in table() {
        if let Some(section) = section_of(&keybind.command, keybind.label) {
            grouped[section].push((keybind.label, keybind.chord));
        }
    }
    let sections = SECTIONS
        .iter()
        .zip(grouped)
        .filter(|(_, entries)| !entries.is_empty())
        .map(|((title, order), mut entries)| {
            // A stable sort: the listed labels first in their order, the rest as the table.
            entries.sort_by_key(|(label, _)| {
                order
                    .iter()
                    .position(|listed| listed == label)
                    .unwrap_or(usize::MAX)
            });
            let mut rows: Vec<DefaultRow> = Vec::new();
            for (label, chord) in entries {
                match rows.last_mut() {
                    // A prev/next pair shares its label: one row (`SHORTCUT_MERGE_PAIRS`).
                    Some(last) if last.label == label => last.chords.push(chord_caps(chord)),
                    _ => rows.push(DefaultRow {
                        label,
                        chords: vec![chord_caps(chord)],
                    }),
                }
            }
            DefaultsSection { title, rows }
        })
        .collect();
    DefaultsModel { sections }
}

// ---------------------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------------------

/// `.customTitle { font-size: 0.9375rem; line-height: 1.25rem }`.
const TITLE_SIZE: f32 = 15.0;
const TITLE_LINE_HEIGHT: f32 = 20.0;
/// `.customSubtitle { font-size: 0.75rem; line-height: 1rem }`, the hints' and the
/// conflict's size.
const SMALL_SIZE: f32 = 12.0;
const SMALL_LINE_HEIGHT: f32 = 16.0;
/// `.defaultLabel { font-size: 0.875rem }`.
const LABEL_SIZE: f32 = 14.0;
/// `.defaultChip { height: 1.375rem; padding: 0 0.375rem }`.
const CHIP_HEIGHT: f32 = 22.0;
const CHIP_PADDING: f32 = 6.0;
/// `.defaultRow { min-height: 2.75rem }`.
const DEFAULT_ROW_MIN_HEIGHT: f32 = 44.0;
/// The small buttons (`Button small`): 32 px high.
const SMALL_BUTTON_HEIGHT: f32 = 32.0;
/// `.dotsButton { width: 1.75rem }`: the delete button.
const ICON_BUTTON: f32 = 28.0;
const ICON_SIZE: f32 = 16.0;
/// `.recorderBox { min-height: 3.5rem }`.
const RECORDER_MIN_HEIGHT: f32 = 56.0;

fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary_muted),
    }
}

/// A key cap (`.defaultChip`).
fn chip<'a, M: 'a>(cap: &str) -> Element<'a, M> {
    container(
        text(cap.to_owned())
            .size(SMALL_SIZE)
            .font(FONT_SANS_MEDIUM)
            .wrapping(text::Wrapping::None),
    )
    .center_y(CHIP_HEIGHT)
    .align_x(Center)
    .padding(Padding {
        left: CHIP_PADDING,
        right: CHIP_PADDING,
        ..Padding::ZERO
    })
    .width(Length::Shrink)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_primary.into()),
            border: Border {
                color: colors.background_modifier_accent,
                width: 1.0,
                radius: 4.0.into(),
            },
            text_color: Some(colors.text_primary),
            shadow: Shadow::default(),
            ..container::Style::default()
        }
    })
    .into()
}

/// The caps of one combo or chord, 4 px apart (`.defaultChips`).
fn chips<'a, M: 'a>(caps: &[String]) -> Element<'a, M> {
    let mut chips = Row::new().spacing(4).align_y(Center);
    for cap in caps {
        chips = chips.push(chip(cap));
    }
    container(chips).width(Length::Shrink).into()
}

/// A bordered card (`.customRow`, `.defaultsSectionRows`).
fn card_style(
    background: fn(&Theme) -> iced::Color,
    radius: f32,
) -> impl Fn(&Theme) -> container::Style {
    move |theme: &Theme| container::Style {
        background: Some(background(theme).into()),
        border: Border {
            color: theme.colors().background_modifier_accent,
            width: 1.0,
            radius: radius.into(),
        },
        ..container::Style::default()
    }
}

/// A small button with a label (`Button small`).
fn small_button<'a>(label: &str, primary: bool, on_press: Message) -> Element<'a, Message> {
    let button = if primary {
        form_button::primary(label)
    } else {
        form_button::secondary(label)
    };
    button
        .width(Length::Shrink)
        .height(SMALL_BUTTON_HEIGHT)
        .padding([0, 12])
        .on_press(on_press)
        .into()
}

/// "Custom shortcuts": the header, then a card per action.
pub fn view<'a>(model: &KeybindsModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    // `.customHeaderText { gap: 0.125rem }`
    let header = column![
        text(t(CUSTOM_TITLE))
            .size(TITLE_SIZE)
            .line_height(Pixels(TITLE_LINE_HEIGHT))
            .font(FONT_SANS_SEMIBOLD),
        text(t(CUSTOM_SUBTITLE))
            .size(SMALL_SIZE)
            .line_height(Pixels(SMALL_LINE_HEIGHT))
            .style(muted),
    ]
    .spacing(2);
    let mut rows = Column::new().spacing(spacing.s2).width(Fill);
    for keybind_row in &model.rows {
        rows = rows.push(action_row(keybind_row));
    }
    // `.customSection { gap: var(--spacing-3) }`
    column![header, rows].spacing(spacing.s3).width(Fill).into()
}

/// An action's card: its label and buttons, its combos, the recorder while it is open for
/// it, the conflict.
fn action_row<'a>(keybind_row: &KeybindRow) -> Element<'a, Message> {
    let action = keybind_row.action;
    let mut head = row![
        text(t(keybind_row.label))
            .size(LABEL_SIZE)
            .font(FONT_SANS_MEDIUM)
            .width(Fill)
    ]
    .spacing(DARK.spacing.s2)
    .align_y(Center);
    if keybind_row.custom {
        head = head.push(small_button(
            t(RESET),
            false,
            Message::ResetDefaults(action),
        ));
    }
    head = head.push(small_button(t(ADD), true, Message::Record(action)));

    let mut body = Column::new().spacing(8).width(Fill).push(head);
    if keybind_row.combos.is_empty() && !keybind_row.recording {
        body = body.push(
            text(t(NO_SHORTCUT))
                .size(SMALL_SIZE)
                .line_height(Pixels(SMALL_LINE_HEIGHT))
                .style(muted),
        );
    }
    for (index, combo) in keybind_row.combos.iter().enumerate() {
        body = body.push(combo_line(action, index, combo));
    }
    if keybind_row.recording {
        body = body.push(recording_box());
    }
    if let Some(hint) = &keybind_row.hint {
        body = body.push(super::system_shortcuts::hint_view(hint));
    }
    if let Some(note) = keybind_row.note {
        body = body.push(
            text(t(note))
                .size(SMALL_SIZE)
                .line_height(Pixels(SMALL_LINE_HEIGHT))
                .style(muted),
        );
    }
    if let Some(conflict) = &keybind_row.conflict {
        body = body.push(conflict_line(conflict));
    }
    // `.customRow { gap: 0.5rem; padding: 0.625rem 0.75rem }`
    container(body)
        .padding([10, 12])
        .width(Fill)
        .style(card_style(
            |theme| theme.colors().background_secondary,
            DARK.radii.md,
        ))
        .into()
}

/// A combo: its caps, its "Global shortcut" switch where shown, its delete button.
fn combo_line<'a>(action: ShortcutAction, index: usize, combo: &ComboView) -> Element<'a, Message> {
    let mut line = row![chips(&combo.caps), space().width(Fill)]
        .spacing(DARK.spacing.s3)
        .align_y(Center);
    if let Some(global) = combo.global {
        line = line.push(
            row![
                text(t(GLOBAL))
                    .size(SMALL_SIZE)
                    .line_height(Pixels(SMALL_LINE_HEIGHT))
                    .style(muted),
                toggler(global)
                    .size(16)
                    .on_toggle(move |on| Message::SetGlobal(action, index, on))
                    .style(palette::toggler::form),
            ]
            .spacing(8)
            .align_y(Center),
        );
    }
    let delete = button(
        container(
            svg(icons::svg(IconName::Trash))
                .width(ICON_SIZE)
                .height(ICON_SIZE)
                .style(palette::svg::icon_muted),
        )
        .center(Fill),
    )
    .width(ICON_BUTTON)
    .height(ICON_BUTTON)
    .padding(0)
    .on_press(Message::Clear(action, index))
    .style(palette::button::ghost);
    line.push(delete).into()
}

/// The recorder while it waits (`.popout` with `.recorderBoxRecording`): the title and hint,
/// the box in `--status-danger`, "Done".
fn recording_box<'a>() -> Element<'a, Message> {
    let header = column![
        text(t(RECORDER_TITLE)).size(15).font(FONT_SANS_SEMIBOLD),
        text(t(RECORDER_HINT))
            .size(13)
            .line_height(Pixels(18.0))
            .style(muted),
    ]
    .spacing(4);
    let recorder_box = container(text(t(RECORDING)).size(15).font(FONT_SANS_SEMIBOLD).style(
        |theme: &Theme| text::Style {
            color: Some(theme.colors().status_danger),
        },
    ))
    .center_x(Fill)
    .center_y(RECORDER_MIN_HEIGHT)
    .padding([12, 16])
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.control_button_danger_hover_bg.into()),
            border: Border {
                color: colors.status_danger,
                width: 2.0,
                radius: DARK.radii.lg.into(),
            },
            ..container::Style::default()
        }
    });
    let done = row![
        space().width(Fill),
        small_button(t(DONE), false, Message::CancelRecord)
    ];
    let content = container(column![header, recorder_box, done].spacing(12).width(Fill))
        .padding(14)
        .width(Fill)
        .style(card_style(|theme| theme.colors().background_textarea, 8.0));
    keybind_recorder::recorder(content, Message::Captured, Message::CancelRecord)
}

/// "Conflicts with {label}" (`.conflictWarning`): the warning icon and the text in
/// `--accent-warning`.
fn conflict_line<'a>(conflict: &str) -> Element<'a, Message> {
    row![
        svg(icons::svg(IconName::Warning))
            .width(14)
            .height(14)
            .style(|theme: &Theme, _status| svg::Style {
                color: Some(theme.colors().accent_warning),
            }),
        text(conflict.to_owned())
            .size(SMALL_SIZE)
            .line_height(Pixels(SMALL_LINE_HEIGHT))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().accent_warning),
            }),
    ]
    .spacing(4)
    .align_y(Center)
    .into()
}

/// "Default shortcuts": each section's title over its rows on one bordered card.
pub fn defaults_view<'a, M: 'a>(model: &DefaultsModel) -> Element<'a, M> {
    let spacing = DARK.spacing;
    let mut sections = Column::new().spacing(spacing.s4).width(Fill);
    for section in &model.sections {
        let mut rows = Column::new().width(Fill);
        for (index, default_row) in section.rows.iter().enumerate() {
            if index > 0 {
                rows = rows.push(super::border());
            }
            let mut chords = Row::new().spacing(spacing.s3).align_y(Center);
            for chord in &default_row.chords {
                chords = chords.push(chips(chord));
            }
            rows = rows.push(
                container(
                    row![
                        text(t(default_row.label))
                            .size(LABEL_SIZE)
                            .width(Fill),
                        chords
                    ]
                    .spacing(spacing.s3)
                    .align_y(Center),
                )
                // `.defaultRow { padding: var(--spacing-3); min-height: 2.75rem }`
                .padding([0.0, spacing.s3])
                .center_y(DEFAULT_ROW_MIN_HEIGHT)
                .width(Fill),
            );
        }
        let card = container(rows).width(Fill).style(card_style(
            |theme| theme.colors().background_textarea,
            DARK.radii.lg,
        ));
        sections = sections.push(
            column![
                text(t(section.title))
                    .size(LABEL_SIZE)
                    .font(FONT_SANS_SEMIBOLD),
                card
            ]
            .spacing(spacing.s2),
        );
    }
    sections.into()
}
