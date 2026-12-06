//! Settings → Language (Settings spec §3.2 rows 21 and 22, §7.4): the "Time format" and
//! "Date format" sections of the original (`T/LanguageTab.tsx:589-617`), each a radio group
//! whose choices carry the original's sample line (`LanguageTab.tsx:485-536`,
//! `selectors::settings_pages::{time_format_choices, date_format_choices}`).
//!
//! ```text
//! Time format                       Date format
//! (•) Auto                          (•) Auto
//!     Regional format: 2:30 PM          Regional format: 11/24/2026, 2:30 PM
//! ( ) 12-hour   2:30 PM             ( ) ISO 8601     2026-11-24 14:30
//! ( ) 24-hour   14:30               ( ) Day first    24/11/2026 2:30 PM
//!                                   ( ) Month first  11/24/2026 2:30 PM
//! ```
//!
//! The interface language, the regional format and spellcheck stay with their sub-project
//! (spec §4.2, "Interface language and spellcheck"): the page has no locale picker.

use flaxative_core::selectors::settings_pages::{self, FormatChoice};
use flaxative_core::settings::SettingsAction;
use flaxative_core::{App, UserAction};
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::{TimeFormat, TimestampFormat};
use iced::widget::column;

use super::{border, section};
use crate::Element;
use crate::theme::DARK;
use crate::widgets::form::radio_group;

/// The section's title (`LanguageTab.tsx:592`, `<Trans>Time format</Trans>`).
pub const TIME_FORMAT: &str = "Time format";
/// `DATE_FORMAT_DESCRIPTOR` (`settings_utils/section_registry/SharedDescriptors.ts:581-582`).
pub const DATE_FORMAT: &str = "Date format";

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

/// What the user did in the sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// A "Time format" radio.
    TimeFormat(TimeFormat),
    /// A "Date format" radio.
    DateFormat(TimestampFormat),
}

/// The store's action for `message`: the account's member, written through the queue;
/// `None` for the choice already made.
#[must_use]
pub fn update(message: Message, app: &App) -> Option<UserAction> {
    let current = settings_pages::time_settings(app);
    let patch = match message {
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
        .map(|choice| (choice.value, choice.label, Some(choice.sample.as_str())))
        .collect();
    let date: Vec<(TimestampFormat, &str, Option<&str>)> = model
        .date_choices
        .iter()
        .map(|choice| (choice.value, choice.label, Some(choice.sample.as_str())))
        .collect();
    let spacing = DARK.spacing.s6;
    column![
        section(
            TIME_FORMAT,
            None,
            Some(radio_group(
                &time,
                Some(model.time_format),
                Message::TimeFormat
            )),
        ),
        border(),
        section(
            DATE_FORMAT,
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
