//! The machine's interface language and its rules (i18n spec §5.5, §3.3, §3.4; plan Task 6).
//!
//! The language belongs to the machine, not to an account: the client can be signed in to
//! several. It is [`MachineSettings::language`](crate::MachineSettings::language), the
//! language the user chose on this machine ([`ChosenLanguage`], `None` while nobody chose),
//! kept in the machine's `[appearance]` table
//! ([`AppearanceLocal::language`](crate::settings::AppearanceLocal::language)). The process's language itself
//! is `flaxative-i18n`'s, set only by `apps/flaxative` (spec §5.2): the store asks for it with
//! [`Effect::ApplyLanguage`](crate::Effect::ApplyLanguage) and reads it back with
//! [`flaxative_i18n::language`]. Nothing stored (settings, drafts, the machine file) ever holds
//! translated text: only codes.
//!
//! The rules ([`reduce`], spec §5.5):
//!
//! 1. **Start**: [`startup_language`], which the runtime calls before the first frame.
//! 2. **First sign-in on a machine that never chose**: the account's `locale` is adopted
//!    (written to the machine and applied), as the original applies it on hydration.
//! 3. **The picker** ([`LanguageAction::Choose`]) writes the machine's language, applies it
//!    at once and patches the `locale` of the account in view. A refused patch leaves the
//!    language as chosen and raises a toast saying the account was not updated.
//! 4. **A `locale` change from the server for the account in view** (made on another device)
//!    is adopted; one for an account not in view is not.
//!
//! [`formatting_locale`] is the locale dates, times and numbers follow (spec §3.4): the
//! account's `regional_format` resolved against the language and the system's locale
//! ([`LanguageAction::SystemLocale`], kept in [`Machine::system_locale`](crate::Machine::system_locale)).

mod fold;

use std::fmt;
use std::num::NonZeroU8;
use std::sync::Arc;

use flaxative_i18n::{LOCALES, SOURCE, msg, resolve_locale};
use fluxer_proto::models::{RegionalFormat, UserSettingsPatch};
use fluxer_proto::{GatewayEvent, UserSettings};

use crate::app::App;
use crate::effect::{Effect, Effects, PersistOp};
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::settings::SettingsAction;

/// What changes the language: the picker, or the runtime's report of the system's locale.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanguageAction {
    /// "Interface language": one of the 44 codes of [`flaxative_i18n::LOCALES`]. Account
    /// scope: the account in view is the one whose `locale` is patched.
    Choose(&'static str),
    /// The system's locale (a BCP 47 tag such as `fr-CA`), as the runtime reads it at start
    /// and after a change. Machine scope. While the machine never chose a language, the
    /// language follows it.
    SystemLocale(String),
}

/// The toast of a refused `locale` patch (spec §5.5 rule 3): the language stays as chosen on
/// this machine (a deviation, spec §13), the account keeps its own.
pub const ACCOUNT_NOT_UPDATED: &str =
    msg!("The language changed on this device, but your account could not be updated.");

/// A language of the list as the machine stores it
/// ([`MachineSettings::language`](crate::MachineSettings::language)): one of the 44 codes of
/// [`flaxative_i18n::LOCALES`], held in one byte so that the startup load
/// ([`PersistResult::Loaded`](crate::PersistResult::Loaded)) keeps its size. Written to the
/// file as its code; `Debug` is the code.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChosenLanguage(NonZeroU8);

impl ChosenLanguage {
    /// The language with this exact code (`fr`, `pt-BR`); `None` for any other text.
    #[must_use]
    pub fn from_code(code: &str) -> Option<Self> {
        let index = LOCALES.iter().position(|locale| locale.code == code)?;
        u8::try_from(index + 1)
            .ok()
            .and_then(NonZeroU8::new)
            .map(Self)
    }

    /// Its code.
    #[must_use]
    pub fn code(self) -> &'static str {
        LOCALES
            .get(usize::from(self.0.get() - 1))
            .map_or(SOURCE, |locale| locale.code)
    }
}

impl fmt::Debug for ChosenLanguage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ChosenLanguage({})", self.code())
    }
}

/// The language to start in (spec §5.5 rule 1, `detectPreferredLocale` of `I18n.ts`): the
/// forced one (`FLAXATIVE_LANG`), else the machine's, else the system's locale, each resolved
/// by the original's rules ([`resolve_locale`]); `en-US` when none resolves.
#[must_use]
pub fn startup_language(machine: Option<&str>, system: &str, forced: Option<&str>) -> &'static str {
    forced
        .and_then(resolve_locale)
        .or_else(|| machine.and_then(resolve_locale))
        .or_else(|| resolve_locale(system))
        .unwrap_or(SOURCE)
}

/// The locale dates, times and numbers follow (spec §3.4, `getFormattingLocale`): the
/// `regional_format` of this account (as shown, a change on its way included) resolved
/// against the current language and the system's locale.
#[must_use]
pub fn formatting_locale(app: &App) -> String {
    let regional = app
        .user_settings
        .queue
        .settings()
        .map(UserSettings::regional_format)
        .unwrap_or_default();
    resolve_regional_format(
        &regional,
        flaxative_i18n::language(),
        app.machine.system_locale.as_deref(),
    )
}

/// `resolveRegionalFormatLocale` of `Locales.ts`: "Same as language" is `language`, "System
/// format" the system's locale, a tag itself; then `resolveFormattingLocale`, which writes
/// `en-US` for what is not a locale ([`formatting_tag`]).
#[must_use]
pub fn resolve_regional_format(
    regional: &RegionalFormat,
    language: &str,
    system: Option<&str>,
) -> String {
    let tag = match regional {
        RegionalFormat::SameAsLanguage => Some(language),
        RegionalFormat::System => system,
        RegionalFormat::Tag(tag) => Some(tag.as_str()),
    };
    tag.and_then(formatting_tag)
        .unwrap_or_else(|| SOURCE.to_owned())
}

/// `tag` as a locale the formatter knows (a POSIX locale's `_`, encoding and modifier
/// mended: `fr_CA.UTF-8` is `fr-CA`), or `None` when it is not a well-formed BCP 47 tag
/// (empty, private use, a subtag of the wrong shape) or names a language ICU4X has no data
/// for, as the original asks `Intl` whether it knows the tag
/// ([`FormatLocale::parse`](crate::format::FormatLocale::parse)).
#[must_use]
pub fn formatting_tag(tag: &str) -> Option<String> {
    let tag = well_formed_tag(tag)?;
    crate::format::FormatLocale::parse(&tag).map(|_| tag)
}

/// `tag` as a well-formed BCP 47 language tag, a POSIX locale mended ([`formatting_tag`]
/// without asking ICU4X).
pub(crate) fn well_formed_tag(tag: &str) -> Option<String> {
    let tag = tag.trim();
    let tag = tag.split(['.', '@']).next().unwrap_or("");
    let subtags: Vec<&str> = tag.split(['-', '_']).collect();
    let (language, rest) = subtags.split_first()?;
    let language_ok = matches!(language.len(), 2 | 3 | 5..=8)
        && language.bytes().all(|b| b.is_ascii_alphabetic());
    let rest_ok = rest
        .iter()
        .all(|s| (1..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric()));
    (language_ok && rest_ok).then(|| subtags.join("-"))
}

/// `normalizeLanguageSearchText` of `LanguageTab.tsx`: accents dropped (the letters'
/// canonical decomposition, its combining marks removed) and lower case. What the pickers'
/// search fields compare.
#[must_use]
pub fn search_text(text: &str) -> String {
    text.chars()
        .map(|c| match fold::FROM.binary_search(&c) {
            Ok(index) => fold::TO[index],
            Err(_) => c,
        })
        .filter(|c| !('\u{300}'..='\u{36F}').contains(c))
        .flat_map(char::to_lowercase)
        // `İ` lowers to `i` and a combining dot.
        .filter(|c| !('\u{300}'..='\u{36F}').contains(c))
        .collect()
}

/// Whether an option whose search text is `search` ([`search_text`]) is shown for what the
/// user typed: everything for an empty query, else the options that contain it.
#[must_use]
pub fn search_matches(search: &str, query: &str) -> bool {
    let query = search_text(query.trim());
    query.is_empty() || search.contains(&query)
}

/// The `locale` the account shows (`None` before its settings), for [`reduce`] to compare
/// before and after an event.
pub(crate) fn shown_locale(app: &App) -> Option<Option<String>> {
    app.user_settings
        .queue
        .settings()
        .map(|settings| settings.locale().map(str::to_owned))
}

/// The language's rules, after the settings queue and `persist` (spec §5.5). `before` is
/// [`shown_locale`] before the event. Choosing writes the machine's language, applies it
/// and, signed in, patches the account's `locale` (a follow-up through the queue).
pub(crate) fn reduce(
    app: &mut App,
    event: &CoreEvent,
    before: Option<Option<String>>,
    effects: &mut Effects<'_>,
    follow_ups: &mut Vec<CoreEvent>,
) {
    match event {
        CoreEvent::User(UserAction::Language(LanguageAction::Choose(code))) => {
            let Some(code) = resolve_locale(code) else {
                tracing::debug!("not a language of the list; not chosen");
                return;
            };
            adopt(app, code, effects);
            if app.session.user().is_some() {
                follow_ups.push(CoreEvent::User(UserAction::Settings(
                    SettingsAction::Write(Box::new(UserSettingsPatch {
                        locale: Some(code.to_owned()),
                        ..UserSettingsPatch::default()
                    })),
                )));
            }
        }
        CoreEvent::User(UserAction::Language(LanguageAction::SystemLocale(tag))) => {
            let machine = Arc::make_mut(&mut app.machine);
            if machine.system_locale.as_deref() != Some(tag.as_str()) {
                machine.system_locale = Some(tag.clone());
            }
            let chosen = machine
                .settings
                .as_ref()
                .and_then(|settings| settings.appearance.language);
            if chosen.is_none() {
                let code = startup_language(None, tag, None);
                if code != flaxative_i18n::language() {
                    effects.push(Effect::ApplyLanguage(code));
                }
            }
        }
        // A refused patch of the `locale` just chosen: the shown copy went back to the
        // server's while the machine keeps the choice.
        CoreEvent::EffectFailed { .. } => {
            let after = shown_locale(app);
            let chosen = machine_language(app);
            if let Some(Some(sent)) = &before
                && after.as_ref() != before.as_ref()
                && chosen == Some(sent.as_str())
            {
                app.admin.toast = Some(flaxative_i18n::t(ACCOUNT_NOT_UPDATED).to_owned());
            }
        }
        CoreEvent::Gateway(GatewayEvent::Ready(_) | GatewayEvent::UserSettingsUpdate(_))
        | CoreEvent::Api(
            ApiResult::UserSettingsWritten { .. }
            | ApiResult::UserSettingsPatched { .. }
            | ApiResult::UserSettingsFetched(_),
        ) => follow_account(app, before, effects),
        _ => {}
    }
}

/// Rules 2 and 4: the account's `locale` as the server gave it, adopted when the account is
/// in view and either it is the first this session shows (and the machine never chose) or
/// it changed.
fn follow_account(app: &mut App, before: Option<Option<String>>, effects: &mut Effects<'_>) {
    let after = shown_locale(app);
    if after == before || !app.in_view() {
        return;
    }
    let Some(code) = after.flatten().as_deref().and_then(resolve_locale) else {
        return;
    };
    let chosen = machine_language(app);
    // The first settings of a session: adopted only on a machine that never chose.
    if before.is_none() && chosen.is_some() {
        return;
    }
    let current = chosen
        .and_then(resolve_locale)
        .unwrap_or_else(flaxative_i18n::language);
    if code != current {
        adopt(app, code, effects);
    }
}

/// The machine's language as stored.
fn machine_language(app: &App) -> Option<&'static str> {
    app.machine
        .settings
        .as_ref()
        .and_then(|settings| settings.appearance.language)
        .map(ChosenLanguage::code)
}

/// Writes `code` as the machine's language (persisted when it changed) and asks the runtime
/// to apply it.
fn adopt(app: &mut App, code: &'static str, effects: &mut Effects<'_>) {
    let machine = Arc::make_mut(&mut app.machine);
    let chosen = ChosenLanguage::from_code(code);
    if let Some(settings) = machine.settings.as_mut()
        && chosen.is_some()
        && settings.appearance.language != chosen
    {
        settings.appearance.language = chosen;
        effects.push(Effect::Persist(PersistOp::SaveMachineSettings(Box::new(
            settings.clone(),
        ))));
    }
    effects.push(Effect::ApplyLanguage(code));
}

/// One of the original's regional formats (`RegionalFormatLocales` of `Locales.ts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionalTag {
    /// The tag, also the account's `regional_format`.
    pub tag: &'static str,
    /// Its name in English, as `Intl.DisplayNames(['en-US'], {type: 'language'})` writes it:
    /// a message, display it with [`flaxative_i18n::t`]. The original asks `Intl` for the
    /// name in the current language; these are the client's own messages.
    pub english_name: &'static str,
}

const fn regional(tag: &'static str, english_name: &'static str) -> RegionalTag {
    RegionalTag { tag, english_name }
}

/// The 72 regional formats, in the original's order.
pub const REGIONAL_TAGS: [RegionalTag; 72] = [
    regional("ar-AE", msg!("Arabic (United Arab Emirates)")),
    regional("ar-EG", msg!("Arabic (Egypt)")),
    regional("ar-SA", msg!("Arabic (Saudi Arabia)")),
    regional("be-BY", msg!("Belarusian (Belarus)")),
    regional("bg-BG", msg!("Bulgarian (Bulgaria)")),
    regional("bn-BD", msg!("Bangla (Bangladesh)")),
    regional("bn-IN", msg!("Bangla (India)")),
    regional("ca-ES", msg!("Catalan (Spain)")),
    regional("cs-CZ", msg!("Czech (Czechia)")),
    regional("da-DK", msg!("Danish (Denmark)")),
    regional("de-AT", msg!("Austrian German")),
    regional("de-CH", msg!("Swiss High German")),
    regional("de-DE", msg!("German (Germany)")),
    regional("el-GR", msg!("Greek (Greece)")),
    regional("en-AU", msg!("Australian English")),
    regional("en-CA", msg!("Canadian English")),
    regional("en-GB", msg!("British English")),
    regional("en-IE", msg!("English (Ireland)")),
    regional("en-IN", msg!("English (India)")),
    regional("en-NZ", msg!("English (New Zealand)")),
    regional("en-PH", msg!("English (Philippines)")),
    regional("en-SG", msg!("English (Singapore)")),
    regional("en-US", msg!("American English")),
    regional("en-ZA", msg!("English (South Africa)")),
    regional("es-419", msg!("Latin American Spanish")),
    regional("es-AR", msg!("Spanish (Argentina)")),
    regional("es-CL", msg!("Spanish (Chile)")),
    regional("es-CO", msg!("Spanish (Colombia)")),
    regional("es-ES", msg!("European Spanish")),
    regional("es-MX", msg!("Mexican Spanish")),
    regional("es-US", msg!("Spanish (United States)")),
    regional("et-EE", msg!("Estonian (Estonia)")),
    regional("fi-FI", msg!("Finnish (Finland)")),
    regional("fil-PH", msg!("Filipino (Philippines)")),
    regional("fr-BE", msg!("French (Belgium)")),
    regional("fr-CA", msg!("Canadian French")),
    regional("fr-CH", msg!("Swiss French")),
    regional("fr-FR", msg!("French (France)")),
    regional("he-IL", msg!("Hebrew (Israel)")),
    regional("hi-IN", msg!("Hindi (India)")),
    regional("hr-HR", msg!("Croatian (Croatia)")),
    regional("hu-HU", msg!("Hungarian (Hungary)")),
    regional("id-ID", msg!("Indonesian (Indonesia)")),
    regional("is-IS", msg!("Icelandic (Iceland)")),
    regional("it-CH", msg!("Italian (Switzerland)")),
    regional("it-IT", msg!("Italian (Italy)")),
    regional("ja-JP", msg!("Japanese (Japan)")),
    regional("ko-KR", msg!("Korean (South Korea)")),
    regional("lt-LT", msg!("Lithuanian (Lithuania)")),
    regional("lv-LV", msg!("Latvian (Latvia)")),
    regional("ms-MY", msg!("Malay (Malaysia)")),
    regional("nb-NO", msg!("Norwegian Bokmål (Norway)")),
    regional("nl-BE", msg!("Flemish")),
    regional("nl-NL", msg!("Dutch (Netherlands)")),
    regional("pl-PL", msg!("Polish (Poland)")),
    regional("pt-BR", msg!("Brazilian Portuguese")),
    regional("pt-PT", msg!("European Portuguese")),
    regional("ro-RO", msg!("Romanian (Romania)")),
    regional("ru-RU", msg!("Russian (Russia)")),
    regional("sk-SK", msg!("Slovak (Slovakia)")),
    regional("sl-SI", msg!("Slovenian (Slovenia)")),
    regional("sq-AL", msg!("Albanian (Albania)")),
    regional("sr-RS", msg!("Serbian (Serbia)")),
    regional("sv-FI", msg!("Swedish (Finland)")),
    regional("sv-SE", msg!("Swedish (Sweden)")),
    regional("th-TH", msg!("Thai (Thailand)")),
    regional("tr-TR", msg!("Turkish (Türkiye)")),
    regional("uk-UA", msg!("Ukrainian (Ukraine)")),
    regional("vi-VN", msg!("Vietnamese (Vietnam)")),
    regional("zh-CN", msg!("Chinese (China)")),
    regional("zh-HK", msg!("Chinese (Hong Kong SAR China)")),
    regional("zh-TW", msg!("Chinese (Taiwan)")),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fold_table_is_sorted_and_folds() {
        assert!(fold::FROM.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(search_text("Čeština"), "cestina");
        assert_eq!(search_text("Tiếng Việt"), "tieng viet");
        assert_eq!(search_text("Ελληνικά"), "ελληνικα");
        assert_eq!(search_text("Română"), "romana");
        assert_eq!(search_text("İstanbul"), "istanbul");
        // Already decomposed: the marks go.
        assert_eq!(search_text("Franc\u{327}ais"), "francais");
        // No decomposition: kept.
        assert_eq!(search_text("Øresund Łódź"), "øresund łodz");
    }

    #[test]
    fn formatting_tags_are_mended_or_refused() {
        assert_eq!(formatting_tag("fr_CA.UTF-8").as_deref(), Some("fr-CA"));
        assert_eq!(formatting_tag("de_DE@euro").as_deref(), Some("de-DE"));
        assert_eq!(formatting_tag("es-419").as_deref(), Some("es-419"));
        assert_eq!(formatting_tag("C"), None);
        assert_eq!(formatting_tag(""), None);
        assert_eq!(formatting_tag("x-pseudo"), None);
        assert_eq!(formatting_tag("en US"), None);
        // Well formed, but no language ICU4X knows.
        assert_eq!(formatting_tag("xx-YY"), None);
        assert_eq!(formatting_tag("tok"), None);
    }
}
