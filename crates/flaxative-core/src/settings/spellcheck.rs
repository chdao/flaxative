//! The account's spellcheck preferences (i18n Task 30, #1240, spec §8.4): block 101 of the
//! synced preferences, read and written as the original's
//! `fluxer_app/src/features/messaging/state/Spellcheck.ts` does.
//!
//! - **Reading** ([`values`]): the defaults (on, detect while typing) for what the account
//!   leaves out; the lists normalised as `normalizeLanguages` and `normalizePersonal`
//!   (`:36-51`): languages without empty tags and each tag once (exact match), words trimmed,
//!   without empty ones, each once; the order kept.
//! - **Changing** ([`SpellcheckAction`], `:176-217`): `ToggleLanguage` removes the first tag
//!   equal ignoring ASCII case or appends the tag as given; `AddWord` trims and appends a word
//!   not already there; `RemoveWord` trims and removes the word (case matters for words).
//! - **Writing**: an action that changes what is shown goes to the settings queue
//!   ([`SettingsQueue`](super::SettingsQueue)) like every synced preference, and is laid over
//!   the newest snapshot the server gave each time the queue rebuilds or sends (so a remote
//!   change or a conflict's newer snapshot is kept, and the action applied on it). Only block
//!   101 is rewritten, and in it only the members whose value changes; `engine` and unknown
//!   members are copied (`fluxer_proto::prefs::spellcheck`). While the account's snapshot
//!   cannot be read nothing synced is written: the actions wait, as every synced change does.
//!
//! The account in view decides: [`selectors::settings_pages::spellcheck`] reads the store it
//! is given, and the client sends a page's action to the account shown.
//!
//! [`selectors::settings_pages::spellcheck`]: crate::selectors::settings_pages::spellcheck

use std::fmt;

use fluxer_proto::prefs::{SpellcheckPrefs, SyncedPreferences};

use super::{SettingsAction, UserSettingsState};
use crate::effect::Effects;
use crate::event::{CoreEvent, UserAction};

/// A change of the spellcheck preferences, from the Language page's Spellcheck section or
/// the composer's context menu,
/// [`SettingsAction::Spellcheck`](super::SettingsAction::Spellcheck).
///
/// `Debug` never shows a personal word (they are the user's text).
#[derive(Clone, PartialEq, Eq)]
pub enum SpellcheckAction {
    /// "Enable spellcheck".
    SetEnabled(bool),
    /// "Detect while typing".
    SetAutoDetect(bool),
    /// A dictionary of the languages grid, by language tag: off if picked (whatever its
    /// case), else on.
    ToggleLanguage(String),
    /// "Add" / "Add to dictionary".
    AddWord(String),
    /// 'Remove "{word}" from dictionary' / "Remove from dictionary".
    RemoveWord(String),
}

impl fmt::Debug for SpellcheckAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SetEnabled(on) => f.debug_tuple("SetEnabled").field(on).finish(),
            Self::SetAutoDetect(on) => f.debug_tuple("SetAutoDetect").field(on).finish(),
            Self::ToggleLanguage(tag) => f.debug_tuple("ToggleLanguage").field(tag).finish(),
            Self::AddWord(_) => f.write_str("AddWord(..)"),
            Self::RemoveWord(_) => f.write_str("RemoveWord(..)"),
        }
    }
}

impl SpellcheckAction {
    /// Applies the action to normalised values, as the original's store does.
    pub fn apply(&self, value: &mut SpellcheckPrefs) {
        match self {
            Self::SetEnabled(on) => value.enabled = *on,
            Self::SetAutoDetect(on) => value.auto_detect = *on,
            Self::ToggleLanguage(tag) => {
                if let Some(at) = value
                    .languages
                    .iter()
                    .position(|known| known.eq_ignore_ascii_case(tag))
                {
                    value.languages.remove(at);
                } else if !tag.is_empty() {
                    value.languages.push(tag.clone());
                }
            }
            Self::AddWord(word) => {
                let word = word.trim();
                if !word.is_empty() && !value.personal_dictionary.iter().any(|w| w == word) {
                    value.personal_dictionary.push(word.to_owned());
                }
            }
            Self::RemoveWord(word) => {
                let word = word.trim();
                if !word.is_empty() {
                    value.personal_dictionary.retain(|w| w != word);
                }
            }
        }
    }
}

/// The account's values as the client uses them: the defaults when the snapshot is missing
/// or cannot be read, the lists normalised.
#[must_use]
pub fn values(prefs: Option<&SyncedPreferences>) -> SpellcheckPrefs {
    prefs.map_or_else(SpellcheckPrefs::default, |prefs| {
        normalised(prefs.spellcheck())
    })
}

/// The lists as `normalizeLanguages` and `normalizePersonal` leave them.
#[must_use]
pub fn normalised(mut value: SpellcheckPrefs) -> SpellcheckPrefs {
    let mut languages: Vec<String> = Vec::with_capacity(value.languages.len());
    for tag in value.languages {
        if !tag.is_empty() && !languages.contains(&tag) {
            languages.push(tag);
        }
    }
    let mut words: Vec<String> = Vec::with_capacity(value.personal_dictionary.len());
    for word in &value.personal_dictionary {
        let word = word.trim();
        if !word.is_empty() && !words.iter().any(|known| known == word) {
            words.push(word.to_owned());
        }
    }
    value.languages = languages;
    value.personal_dictionary = words;
    value
}

/// Lays `actions` over a snapshot, in order: block 101 is rewritten with the result, only
/// the members that change.
pub fn apply_to(actions: &[SpellcheckAction], prefs: &mut SyncedPreferences) {
    if actions.is_empty() {
        return;
    }
    let mut value = values(Some(prefs));
    for action in actions {
        action.apply(&mut value);
    }
    prefs.set_spellcheck(&value);
}

/// Hands a page's action to the queue when it changes what is shown. Runs after the queue
/// has reduced the event.
pub(crate) fn reduce(state: &mut UserSettingsState, event: &CoreEvent, effects: &mut Effects<'_>) {
    let CoreEvent::User(UserAction::Settings(SettingsAction::Spellcheck(action))) = event else {
        return;
    };
    if let Some(prefs) = state.queue.prefs() {
        let shown = values(Some(prefs));
        let mut next = shown.clone();
        action.apply(&mut next);
        if next == shown {
            return;
        }
    }
    state.queue.change_spellcheck(action.clone(), effects);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_hides_the_words() {
        let shown = format!(
            "{:?} {:?}",
            SpellcheckAction::AddWord("secretword".to_owned()),
            SpellcheckAction::RemoveWord("secretword".to_owned())
        );
        assert!(!shown.contains("secretword"), "{shown}");
    }
}
