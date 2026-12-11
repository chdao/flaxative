//! Settings → Language (Settings spec §3.2 rows 19 to 22, i18n spec §5.6, §3.5): the
//! "Interface language" and "Regional format" pickers of the original
//! (`T/LanguageTab.tsx:543-588`, [`pickers`]), then its "Time format" and "Date format"
//! sections (`:589-617`, [`model`]), each a radio group whose choices carry the original's
//! sample line (`LanguageTab.tsx:485-536`,
//! `selectors::settings_pages::{time_format_choices, date_format_choices}`).
//!
//! ```text
//! Interface language
//! [ Français                    French  🇫🇷 v]
//! ┌ Help translate Fluxer into your language on weblate.fluxer.tools. ┐
//! Regional format
//! [ Same as language   11/24/2026, 2:30 PM · 1,234.56 v]
//! Dates, times and numbers follow this format. Prices stay in the currency of …
//! Time format                       Date format
//! (•) Auto                          (•) Auto
//!     Regional format: 2:30 PM          Regional format: 11/24/2026, 2:30 PM
//! ( ) 12-hour   2:30 PM             ( ) ISO 8601     2026-11-24 14:30
//! ( ) 24-hour   14:30               ( ) Day first    24/11/2026 2:30 PM
//!                                   ( ) Month first  11/24/2026 2:30 PM
//! ```
//!
//! "Interface language" was drawn only in developer mode until the strings were translated
//! (i18n plan Decision 3); since Task 28 everyone has it. Its options are the 44 languages by
//! code, each with its native name, its name in the current language and its flag (the Arab
//! League's for Arabic, the translate icon where the original has none); picking one sends
//! [`LanguageAction::Choose`]. "Regional format" writes the account's `regional_format`, as
//! "Time format" writes `time_format`. Both pickers search names, native names and codes
//! ignoring case and accents ([`search_matches`]). The page's last section, Spellcheck, is
//! [`super::spellcheck`]'s (i18n plan Task 34).

use std::collections::HashMap;
use std::sync::LazyLock;

use flaxative_core::language::{LanguageAction, search_matches};
use flaxative_core::selectors::language_page::{self, LanguageOption, RegionalOption};
use flaxative_core::selectors::profile::PRODUCT_NAME;
use flaxative_core::selectors::settings_pages::{self, FormatChoice};
use flaxative_core::settings::SettingsAction;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{Arg, LOCALES, Part, msg, t, t_rich};
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::{RegionalFormat, TimeFormat, TimestampFormat};
use iced::widget::{column, container, rich_text, span, svg, text};
use iced::{Fill, Pixels};
use url::Url;

use super::{border, section};
use crate::Element;
use crate::theme::fonts;
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::flag_banner::art;
use crate::widgets::form::{BODY_LINE_HEIGHT, BODY_SIZE, Choice, ChoiceMark, radio_group, select};

/// The section's title (`LanguageTab.tsx:592`, `<Trans>Time format</Trans>`).
pub const TIME_FORMAT: &str = msg!("Time format");
/// `DATE_FORMAT_DESCRIPTOR` (`settings_utils/section_registry/SharedDescriptors.ts:581-582`).
pub const DATE_FORMAT: &str = msg!("Date format");
/// `INTERFACE_LANGUAGE_DESCRIPTOR` (`user/utils/UserMessageDescriptors.ts`).
pub const INTERFACE_LANGUAGE: &str = msg!("Interface language");
/// `SEARCH_LANGUAGES_DESCRIPTOR` (`LanguageTab.tsx:114-117`): the field while its list is open.
pub const SEARCH_LANGUAGES: &str = msg!("Search languages…");
/// `SELECT_INTERFACE_LANGUAGE_DESCRIPTOR` (`LanguageTab.tsx:118-121`): the picker's accessible
/// name. iced has no accessible names; kept for when it has.
pub const SELECT_INTERFACE_LANGUAGE: &str = msg!("Select interface language");
/// `LANGUAGE_FLAG_DESCRIPTOR` (`LanguageTab.tsx:50`): a flag's alternative text, with
/// `languageName`. Not drawn, as [`SELECT_INTERFACE_LANGUAGE`].
pub const LANGUAGE_FLAG: &str = msg!("{languageName} flag");
/// The Weblate line under the picker (`LanguageTab.tsx:556-566`), with `PRODUCT_NAME` and
/// `I18N_WEBLATE_DOMAIN`; tag 0 is the link.
pub const HELP_TRANSLATE: &str =
    msg!("Help translate {PRODUCT_NAME} into your language on <0>{I18N_WEBLATE_DOMAIN}</0>.");
/// `I18N_WEBLATE_DOMAIN` (`app/config/I18nDisplayConstants.ts:23`).
pub const WEBLATE_DOMAIN: &str = "weblate.fluxer.tools";
/// `I18N_WEBLATE_URL`.
pub const WEBLATE_URL: &str = "https://weblate.fluxer.tools";
/// `MISSING_LANGUAGE_DESCRIPTOR` (`LanguageTab.tsx:51-55`): the help article's link.
pub const MISSING_LANGUAGE: &str = msg!("Don't see your language?");
/// Under the picker when the language's script has no font here (i18n spec §7.1; the
/// client's own: Japanese, Korean and Chinese are not bundled).
pub const INSTALL_A_FONT: &str = msg!("Install a font for this language to see it correctly.");
/// `REGIONAL_FORMAT_DESCRIPTOR` (`SharedDescriptors.ts`).
pub const REGIONAL_FORMAT: &str = msg!("Regional format");
/// `SEARCH_REGIONAL_FORMATS_DESCRIPTOR` (`LanguageTab.tsx:77-80`).
pub const SEARCH_FORMATS: &str = msg!("Search formats…");
/// `SELECT_REGIONAL_FORMAT_DESCRIPTOR` (`LanguageTab.tsx:81-84`): the accessible name, not
/// drawn.
pub const SELECT_REGIONAL_FORMAT: &str = msg!("Select regional format");
/// `REGIONAL_FORMAT_HELP_DESCRIPTOR` (`LanguageTab.tsx:61-64`).
pub const REGIONAL_FORMAT_HELP: &str = msg!(
    "Dates, times and numbers follow this format. Prices stay in the currency of your billing country."
);

/// The languages whose script no bundled font draws (i18n spec §7.1): the system's fonts do,
/// when it has one.
const SYSTEM_FONT_LANGUAGES: [&str; 4] = ["ja", "ko", "zh-CN", "zh-TW"];

/// What the time and date sections show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageModel {
    pub time_format: TimeFormat,
    pub time_choices: Vec<FormatChoice<TimeFormat>>,
    pub timestamp_format: TimestampFormat,
    pub date_choices: Vec<FormatChoice<TimestampFormat>>,
}

/// The sections for the store `app`.
#[must_use]
pub fn model(app: &App) -> LanguageModel {
    let settings = settings_pages::time_settings(app);
    LanguageModel {
        time_format: settings.time_format,
        time_choices: settings_pages::time_format_choices(app),
        timestamp_format: settings.timestamp_format,
        date_choices: settings_pages::date_format_choices(app),
    }
}

/// What the "Interface language" and "Regional format" sections show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickersModel {
    /// "Interface language" (shown to everyone since i18n Task 28; `None` is kept for a page
    /// built without it).
    pub interface_language: Option<InterfaceLanguage>,
    /// The account's `regional_format`, as shown (a change on its way included).
    pub regional_format: RegionalFormat,
    /// "Same as language", "System format", then the 72 tags by name.
    pub regional_options: Vec<RegionalOption>,
}

/// The "Interface language" section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterfaceLanguage {
    /// The language the interface is in.
    pub current: &'static str,
    /// The 44 languages, by code.
    pub options: Vec<LanguageOption>,
    /// "Install a font for this language to see it correctly." is shown.
    pub font_notice: bool,
    /// The help article "Don't see your language?" links to: the original's help centre
    /// (`HelpCenterUtils.getURL(TranslateFluxer)`), which only a hosted instance has. The
    /// store does not know whether its instance is hosted, so the link is not drawn yet.
    pub missing_language_url: Option<Url>,
}

/// The two pickers for the store `app`: "Interface language" and "Regional format".
#[must_use]
pub fn pickers(app: &App) -> PickersModel {
    let interface_language = Some({
        let current = flaxative_i18n::language();
        let options = language_page::language_options(app);
        InterfaceLanguage {
            font_notice: font_notice(&options, current, fonts::draws),
            current,
            options,
            missing_language_url: None,
        }
    });
    PickersModel {
        interface_language,
        regional_format: language_page::regional_format(app),
        regional_options: regional_options(app),
    }
}

/// Whether the font notice is shown under the picker set to `current` (i18n spec §7.1): the
/// language is one whose script is not bundled and `draws` (a font that can draw a text,
/// [`fonts::draws`]) fails on its native name.
#[must_use]
pub fn font_notice(
    options: &[LanguageOption],
    current: &str,
    draws: impl Fn(&str) -> bool,
) -> bool {
    SYSTEM_FONT_LANGUAGES.contains(&current)
        && options
            .iter()
            .find(|option| option.code == current)
            .is_some_and(|option| !draws(option.native_name))
}

/// [`language_page::regional_options`], kept while the language, the system's locale and the
/// account's format stay the same: each of its 74 samples formats a date and a number, too
/// many for every frame.
fn regional_options(app: &App) -> Vec<RegionalOption> {
    type Key = (&'static str, Option<String>, RegionalFormat);
    thread_local! {
        static KEPT: std::cell::RefCell<Option<(Key, Vec<RegionalOption>)>> =
            const { std::cell::RefCell::new(None) };
    }
    let key: Key = (
        flaxative_i18n::language(),
        app.machine.system_locale.clone(),
        language_page::regional_format(app),
    );
    KEPT.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some((held, options)) = kept.as_ref()
            && *held == key
        {
            return options.clone();
        }
        let options = language_page::regional_options(app);
        *kept = Some((key, options.clone()));
        options
    })
}

/// What the user did in the sections.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// A "Time format" radio.
    TimeFormat(TimeFormat),
    /// A "Date format" radio.
    DateFormat(TimestampFormat),
    /// An "Interface language" option: its code.
    Language(&'static str),
    /// A "Regional format" option.
    RegionalFormat(RegionalFormat),
    /// The Weblate link or "Don't see your language?": open it in the browser.
    OpenLink(Url),
}

/// The store's action for `message`: the account's member, written through the queue (the
/// language: [`LanguageAction::Choose`]; a link: open it); `None` for the choice already
/// made.
#[must_use]
pub fn update(message: Message, app: &App) -> Option<UserAction> {
    let current = settings_pages::time_settings(app);
    let patch = match message {
        Message::Language(code) if code == flaxative_i18n::language() => return None,
        Message::Language(code) => {
            return Some(UserAction::Language(LanguageAction::Choose(code)));
        }
        Message::RegionalFormat(format) if format == language_page::regional_format(app) => {
            return None;
        }
        Message::RegionalFormat(format) => UserSettingsPatch {
            regional_format: Some(format),
            ..UserSettingsPatch::default()
        },
        Message::OpenLink(url) => return Some(UserAction::OpenUrl(url)),
        Message::TimeFormat(format) if format == current.time_format => return None,
        Message::TimeFormat(format) => UserSettingsPatch {
            time_format: Some(format),
            ..UserSettingsPatch::default()
        },
        Message::DateFormat(format) if format == current.timestamp_format => return None,
        Message::DateFormat(format) => UserSettingsPatch {
            timestamp_format: Some(format),
            ..UserSettingsPatch::default()
        },
    };
    Some(UserAction::Settings(SettingsAction::Write(Box::new(patch))))
}

/// Draws "Time format", then "Date format" under a section border, as two sections of the
/// original's page.
pub fn view<'a>(model: &LanguageModel) -> Element<'a, Message> {
    let time: Vec<(TimeFormat, &str, Option<&str>)> = model
        .time_choices
        .iter()
        .map(|choice| (choice.value, t(choice.label), Some(choice.sample.as_str())))
        .collect();
    let date: Vec<(TimestampFormat, &str, Option<&str>)> = model
        .date_choices
        .iter()
        .map(|choice| (choice.value, t(choice.label), Some(choice.sample.as_str())))
        .collect();
    let spacing = DARK.spacing.s6;
    column![
        section(
            t(TIME_FORMAT),
            None,
            Some(radio_group(
                &time,
                Some(model.time_format),
                Message::TimeFormat
            )),
        ),
        border(),
        section(
            t(DATE_FORMAT),
            None,
            Some(radio_group(
                &date,
                Some(model.timestamp_format),
                Message::DateFormat
            )),
        ),
    ]
    .spacing(spacing)
    .into()
}

/// `.languageControls { gap: var(--spacing-4) }`.
const CONTROLS_GAP: f32 = 16.0;
/// `.notice { padding: var(--spacing-3); border-radius: 0.375rem }`.
const NOTICE_PADDING: f32 = 12.0;
const NOTICE_RADIUS: f32 = 6.0;
/// `.noticeText + .noticeText { margin-top: var(--spacing-2) }`.
const NOTICE_GAP: f32 = 8.0;

/// Draws "Interface language" (when shown) and "Regional format", a section border between
/// them.
pub fn pickers_view<'a>(model: &PickersModel) -> Element<'a, Message> {
    let mut page = column![].spacing(DARK.spacing.s6);
    if let Some(interface) = &model.interface_language {
        page = page.push(interface_view(interface)).push(border());
    }
    page.push(regional_view(model)).into()
}

/// "Interface language": the picker, the font notice, then the notice box with the Weblate
/// line and "Don't see your language?".
fn interface_view<'a>(model: &InterfaceLanguage) -> Element<'a, Message> {
    let choices: Vec<Choice<&'static str>> = model
        .options
        .iter()
        .map(|option| {
            Choice::new(option.code, option.native_name)
                .detail(option.name)
                .mark(mark_of(option.code))
                .keywords(option.search.clone())
        })
        .collect();
    let picker = select(&choices, Some(&model.current), Message::Language)
        .search_with(search_matches)
        .search_placeholder(t(SEARCH_LANGUAGES));
    let mut lines = column![help_translate()].spacing(NOTICE_GAP);
    if let Some(url) = &model.missing_language_url {
        let link = url.clone();
        lines = lines.push(fonts::align_start(
            rich_text([span(t(MISSING_LANGUAGE))
                .link(Message::OpenLink(link))
                .underline(true)
                .color(palette::view_color(|colors| colors.text_link))])
            .on_link_click(std::convert::identity)
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT)),
        ));
    }
    let notice = container(lines)
        .width(Fill)
        .padding(NOTICE_PADDING)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_secondary_alt.into()),
                border: iced::border::rounded(NOTICE_RADIUS)
                    .width(1)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        });
    let mut controls = column![Element::from(picker)].spacing(CONTROLS_GAP);
    if model.font_notice {
        controls = controls.push(notice_text(t(INSTALL_A_FONT)));
    }
    section(
        t(INTERFACE_LANGUAGE),
        None,
        Some(controls.push(notice).into()),
    )
}

/// The Weblate line: the product's name, and the domain as the link.
fn help_translate<'a>() -> Element<'a, Message> {
    let parts = t_rich(
        HELP_TRANSLATE,
        &[
            ("PRODUCT_NAME", Arg::Text(PRODUCT_NAME)),
            ("I18N_WEBLATE_DOMAIN", Arg::Text(WEBLATE_DOMAIN)),
        ],
    );
    let link = Url::parse(WEBLATE_URL).ok();
    let mut spans = Vec::new();
    for part in parts {
        match part {
            Part::Text(plain) => spans.push(span(plain)),
            Part::Tag(_, inner) => {
                let mut linked = span(plain_text(&inner))
                    .underline(true)
                    .color(palette::view_color(|colors| colors.text_link));
                if let Some(url) = &link {
                    linked = linked.link(Message::OpenLink(url.clone()));
                }
                spans.push(linked);
            }
        }
    }
    fonts::align_start(
        rich_text(spans)
            .on_link_click(std::convert::identity)
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    )
}

/// The text of `parts`, tags dropped.
fn plain_text(parts: &[Part]) -> String {
    parts
        .iter()
        .map(|part| match part {
            Part::Text(plain) => plain.clone(),
            Part::Tag(_, inner) => plain_text(inner),
        })
        .collect()
}

/// `.noticeText`: 14 px in `--text-primary-muted`, at the start of the line.
fn notice_text<'a>(content: &str) -> Element<'a, Message> {
    fonts::align_start(
        text(content.to_owned())
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    )
}

/// "Regional format": the picker and the help line under it.
fn regional_view<'a>(model: &PickersModel) -> Element<'a, Message> {
    let choices: Vec<Choice<RegionalFormat>> = model
        .regional_options
        .iter()
        .map(|option| {
            Choice::new(option.value.clone(), option.name.clone())
                .detail(option.sample.clone())
                .keywords(option.search.clone())
        })
        .collect();
    let picker = select(
        &choices,
        Some(&model.regional_format),
        Message::RegionalFormat,
    )
    .search_with(search_matches)
    .search_placeholder(t(SEARCH_FORMATS));
    section(
        t(REGIONAL_FORMAT),
        None,
        Some(
            column![Element::from(picker), notice_text(t(REGIONAL_FORMAT_HELP))]
                .spacing(CONTROLS_GAP)
                .into(),
        ),
    )
}

/// The mark of the language `code` (`renderLanguageMark`): the Arab League's flag for
/// Arabic (`flagImageUrl`), the bundled flag of the country its flag emoji names, else the
/// translate icon.
#[must_use]
pub fn mark_of(code: &str) -> Option<ChoiceMark> {
    MARKS.get(code).cloned()
}

/// Every language's mark, made once so that each keeps its image's id.
static MARKS: LazyLock<HashMap<&'static str, ChoiceMark>> = LazyLock::new(|| {
    LOCALES
        .iter()
        .map(|locale| {
            let mark = if locale.code == "ar" {
                ChoiceMark::Image(svg::Handle::from_memory(ARAB_LEAGUE_FLAG))
            } else {
                locale
                    .flag
                    .and_then(flag_code)
                    .and_then(|code| fluxer_proto::models::FlagCode::new(&code))
                    .and_then(|code| art::art_for(&code))
                    .map_or_else(
                        || ChoiceMark::Icon(icons::svg(IconName::Translate)),
                        |bytes| ChoiceMark::Image(svg::Handle::from_memory(bytes)),
                    )
            };
            (locale.code, mark)
        })
        .collect()
});

/// The fork's `arab-league-flag.svg` (`assets/flags/README.md`).
const ARAB_LEAGUE_FLAG: &[u8] = include_bytes!("../../../assets/flags/arab-league.svg");

/// The region a flag emoji names: its two regional indicator symbols as letters
/// (`🇫🇷` is `FR`); `None` for anything else.
#[must_use]
pub fn flag_code(emoji: &str) -> Option<String> {
    const FIRST: u32 = 0x1F1E6;
    let letters: Option<String> = emoji
        .chars()
        .map(|c| {
            let offset = u32::from(c)
                .checked_sub(FIRST)
                .filter(|offset| *offset < 26)?;
            char::from_u32(u32::from(b'A') + offset)
        })
        .collect();
    letters.filter(|letters| letters.len() == 2)
}
