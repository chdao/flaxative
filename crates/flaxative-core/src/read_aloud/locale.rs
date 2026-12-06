//! The speech locale and the voice it chooses (read aloud spec §6.1, Charles Q4): the account's
//! synced `locale`, English (US) when missing or empty.

use super::voices::{Accent, NarratorVoice};
use crate::session::Session;

/// The speech locale of `session`'s account: its synced `locale`, `en-US` when missing or
/// empty.
#[must_use]
pub fn speech_locale(session: &Session) -> String {
    crate::report::locale(session)
}

/// The English accent of `locale` (`resolveKokoroLanguage`): `en-GB` is UK, `en` and any other
/// `en-*` US, anything else `None` (the system voice). Case and `_` do not matter.
#[must_use]
pub fn english_accent(locale: &str) -> Option<Accent> {
    let normalized = locale.trim().replace('_', "-").to_ascii_lowercase();
    if normalized == "en-gb" {
        Some(Accent::Uk)
    } else if normalized == "en" || normalized.starts_with("en-") {
        Some(Accent::Us)
    } else {
        None
    }
}

/// The narrator for `locale` (`resolveKokoroVoice`, read aloud Decision 4): none outside
/// English; a chosen voice whatever the English locale; else the locale's first voice
/// (`bf_emma` for `en-GB`, `af_heart` otherwise).
#[must_use]
pub fn resolve_voice(locale: &str, chosen: Option<NarratorVoice>) -> Option<NarratorVoice> {
    let accent = english_accent(locale)?;
    Some(chosen.unwrap_or(match accent {
        Accent::Us => NarratorVoice::AfHeart,
        Accent::Uk => NarratorVoice::BfEmma,
    }))
}
