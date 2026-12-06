//! fluxer-native patch (`PATCHES.md`, a): the clipboard keys of PC keyboards, which
//! GTK, Qt and Windows text boxes take besides Ctrl+C, Ctrl+X and Ctrl+V.
use crate::core::keyboard::{self, key};

/// A clipboard chord of the PC keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Chord {
    /// Shift+Insert: paste the clipboard (the CLIPBOARD selection, as Ctrl+V).
    Paste,
    /// Ctrl+Insert: copy the selection.
    Copy,
    /// Shift+Delete: cut the selection; without one, the widget deletes as Delete does.
    Cut,
}

impl Chord {
    /// The letter of the Ctrl (Cmd) chord a text input does the same for: `v`, `c`, and
    /// `x` when text is `selected` (else none: Shift+Delete deletes as Delete).
    pub(crate) fn command_letter(self, selected: bool) -> Option<char> {
        match self {
            Self::Paste => Some('v'),
            Self::Copy => Some('c'),
            Self::Cut => selected.then_some('x'),
        }
    }
}

/// The chord of `key` pressed with `modifiers`, if it is one. Alt and the logo key make
/// none, nor Ctrl and Shift together.
pub(crate) fn chord(
    key: &keyboard::Key,
    modifiers: keyboard::Modifiers,
) -> Option<Chord> {
    if modifiers.alt() || modifiers.logo() {
        return None;
    }
    let shift = modifiers.shift() && !modifiers.control();
    let control = modifiers.control() && !modifiers.shift();
    match key.as_ref() {
        keyboard::Key::Named(key::Named::Insert) if shift => Some(Chord::Paste),
        keyboard::Key::Named(key::Named::Insert) if control => {
            Some(Chord::Copy)
        }
        keyboard::Key::Named(key::Named::Delete) if shift => Some(Chord::Cut),
        _ => None,
    }
}
