//! The data-request wizard of Settings → Privacy (Settings plan Task 18; spec §9.3, §9.4,
//! rows 50 and 51): "Export my data" and "Delete my messages"
//! (`fork:fluxer_app/src/features/user/components/modals/tabs/privacy_safety_tab/
//! data_request_modal/DataRequestModal.{tsx,module.css}`), a small modal whose steps are
//! the original's five: "What to include", "Which conversations", "Which communities",
//! "Time range", "Review and confirm".
//!
//! The draft, the steps shown, their two validations, the filter and the request are the
//! store's (`flaxative_core::settings::data_requests::Wizard`); this modal draws them and sends
//! `DataRequestAction`s. Nothing is sent before the confirm step's "Request export" or
//! "Delete messages"; a deletion then goes through the identity check, which the shell draws.
//!
//! The original's date fields are date-and-time pickers (`DateTimePickerField`); here each
//! is still a text field taking `YYYY-MM-DD` or `YYYY-MM-DD HH:MM` in the local time zone
//! (read by `screens::main::members_page::date_range::parse`; the picker the members page
//! uses is `widgets::date_time_picker`). What is typed is the modal's [`State`]
//! until it reads as a date, which the store then holds; a field that does not read keeps
//! "Continue" off and says so, as a picker could not hold such a value. The communities are
//! listed by name without their icons. `State` and [`Message`] debug as their names only:
//! they hold the deletion filter's dates and communities (spec §13.1).

use std::fmt;

use flaxative_core::App;
use flaxative_core::selectors::settings_pages;
use flaxative_core::settings::Private;
use flaxative_core::settings::data_requests::{
    DataRequestAction, DateMode, Kind, RequestKind, Scope, Step, Wizard, scope_choices,
};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::data_requests::GuildFilterMode;
use fluxer_proto::{Snowflake, Timestamp};
use iced::widget::text::LineHeight;
use iced::widget::{Column, column, container, scrollable, text};
use iced::{Fill, Length, Pixels, border};
use time::UtcOffset;

use super::chat::switch_group;
use super::security::{Kind as ButtonKind, submit_button};
use super::voice_video::overlay::switch;
use crate::Element;
use crate::screens::main::members_page::date_range;
use crate::theme::fonts::{FONT_SANS_BOLD, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::{DARK, Theme};
use crate::widgets::form::{Choice, dropdown, radio_group};
use crate::widgets::{button as buttons, modal, text_input};

/// `DataRequestModal.tsx:58`, `:62`: the modal's titles.
pub const EXPORT_TITLE: &str = msg!("Export my data");
pub const DELETE_TITLE: &str = msg!("Delete my messages");
/// The scopes' names and descriptions (`DataRequestModal.tsx:91-120`).
pub const EVERYTHING: &str = msg!("Everything");
pub const EVERYTHING_DESCRIPTION: &str = msg!(
    "Export every message you have ever sent, plus all of your account settings, memberships, and metadata."
);
pub const CUSTOM_SELECTION: &str = msg!("Custom selection");
pub const CUSTOM_SELECTION_DESCRIPTION: &str = msg!(
    "Choose which conversation kinds, communities, and time window to include in the archive."
);
pub const CHOOSE_WHAT: &str = msg!("Choose what to include");
pub const CHOOSE_WHAT_DESCRIPTION: &str = msg!("Pick which kinds of conversations to clean up.");
pub const INACCESSIBLE_ONLY: &str = msg!("Only places I can't access anymore");
pub const INACCESSIBLE_ONLY_DESCRIPTION: &str =
    msg!("Only delete messages from communities and group DMs you have left or been removed from.");
/// The steps' titles (`DataRequestModal.tsx:124`, `:128`, `:132`, `:136`, `:141`;
/// `DATE_MODE_LABEL_DESCRIPTOR`, `user/utils/UserMessageDescriptors.ts:741`).
pub const WHAT_TO_INCLUDE: &str = msg!("What to include");
pub const WHICH_CONVERSATIONS: &str = msg!("Which conversations");
pub const WHICH_CONVERSATIONS_BODY: &str =
    msg!("Toggle the kinds of conversations you want included.");
pub const WHICH_COMMUNITIES: &str = msg!("Which communities");
pub const TIME_RANGE: &str = msg!("Time range");
pub const REVIEW_AND_CONFIRM: &str = msg!("Review and confirm");
/// The kinds (`DataRequestModal.tsx:185`, `:190`; `KIND_GROUP_DMS_LABEL_DESCRIPTOR`,
/// `UserMessageDescriptors.ts:746`; `COMMUNITIES_DESCRIPTOR`,
/// `i18n/utils/CommonMessageDescriptors.ts:235`).
pub const OPEN_DMS: &str = msg!("Open DMs");
pub const CLOSED_DMS: &str = msg!("Closed DMs");
pub const GROUP_DMS: &str = msg!("Group DMs");
pub const COMMUNITIES: &str = msg!("Communities");
/// `DataRequestModal.tsx:196`, `:200`, `:204`, `:208`.
pub const COMMUNITY_FILTER: &str = msg!("Community filter");
pub const ALL_EXCEPT_SELECTED: &str = msg!("Include all except selected");
pub const ONLY_SELECTED: &str = msg!("Only the selected ones");
pub const NO_COMMUNITIES: &str = msg!("You aren't in any communities right now.");
/// `SUMMARY_ALL_TIME_DESCRIPTOR` (`UserMessageDescriptors.ts:751`), `DataRequestModal.tsx:213`,
/// `:217`, `:221`, `:225`.
pub const ALL_TIME: &str = msg!("All time");
pub const CUSTOM_RANGE: &str = msg!("Custom range");
pub const START_DATE: &str = msg!("Start date");
pub const END_DATE: &str = msg!("End date");
pub const DATE_HELPER: &str =
    msg!("Leave either field blank to leave that end of the window unbounded.");
/// The two validations (`DataRequestModal.tsx:229`, `:233`).
pub const NEED_INCLUSION: &str = msg!("Pick at least one kind of conversation to include.");
pub const DATE_RANGE_ERROR: &str = msg!("Start date must be earlier than end date.");
/// The confirm step's texts on an instance without email (`DataRequestModal.tsx:156`,
/// `:161`, `:165`), and the deletion's danger notice when the result comes as a direct
/// message (`DELETE_DANGER_NOTICE_DESCRIPTORS.dm`, `:170`).
pub const EXPORT_CONFIRM_EVERYTHING: &str = msg!(
    "We'll build a downloadable archive of every message you have ever sent. You can download it from this page when it's ready. The download expires after 7 days."
);
pub const EXPORT_CONFIRM_CUSTOM: &str = msg!(
    "We'll build a downloadable archive that matches the filters below. You can download it from this page when it's ready. The download expires after 7 days."
);
pub const DELETE_CONFIRM: &str =
    msg!("Permanently delete the messages that match the filters below. This cannot be undone.");
pub const DELETE_DANGER_NOTICE: &str =
    msg!("There is no recovery once this starts. We will DM you when it finishes.");
/// The summary's labels and values (`DataRequestModal.tsx:242`, `:246`, `:271`, `:275`,
/// `:279`; `SUMMARY_NONE_DESCRIPTOR`, `UserMessageDescriptors.ts:343`).
pub const SCOPE: &str = msg!("Scope");
pub const CONVERSATIONS: &str = msg!("Conversations");
pub const OPEN_DIRECT_MESSAGES: &str = msg!("Open direct messages");
pub const CLOSED_DIRECT_MESSAGES: &str = msg!("Closed direct messages");
pub const ALL_DIRECT_MESSAGES: &str = msg!("Direct messages (open and closed)");
pub const NONE: &str = msg!("None");
/// The footer (`CANCEL_DESCRIPTOR`, `GO_BACK_DESCRIPTOR`, `CONTINUE_DESCRIPTOR` of
/// `i18n/utils/CommonMessageDescriptors.ts:104,112,740`; `DataRequestModal.tsx:237`;
/// `DELETE_MESSAGES_DESCRIPTOR`, `UserMessageDescriptors.ts:756`).
pub const CANCEL: &str = msg!("Cancel");
pub const GO_BACK: &str = msg!("Go back");
pub const CONTINUE: &str = msg!("Continue");
pub const REQUEST_EXPORT: &str = msg!("Request export");
pub const DELETE_MESSAGES: &str = msg!("Delete messages");

/// The date fields' widget ids.
pub const START_ID: &str = "data-request-start";
pub const END_ID: &str = "data-request-end";

/// `.stepTitle { font-size: 1.0625rem; font-weight: 700 }`.
const STEP_TITLE_SIZE: f32 = 17.0;
/// `.step { gap: 0.875rem }`.
const STEP_GAP: f32 = 14.0;
/// `.dateFields { gap: 0.625rem }`, `.summaryList { gap: 0.625rem }`.
const SMALL_GAP: f32 = 10.0;
/// `.summaryList`, `.dangerNotice`, `.communityList { border-radius: 0.625rem }`.
const BOX_RADIUS: f32 = 10.0;
/// `.summaryList { padding: 0.875rem }`.
const BOX_PADDING: f32 = 14.0;
/// `.communityList { max-height: 17.5rem }`.
const COMMUNITY_LIST_HEIGHT: f32 = 280.0;
/// `.helper`, `.errorText`, `.summaryRowLabel { font-size: 0.75rem }`.
const SMALL_TEXT: f32 = 12.0;
/// `.dangerNotice { font-size: 0.8125rem; line-height: 1.5 }`.
const NOTICE_TEXT: f32 = 13.0;
/// The card's inner width: `modal::SMALL` without its padding.
const INNER_WIDTH: f32 = modal::SMALL - 32.0;

/// What the date fields hold as typed, while the wizard is open. `None`: the store's date
/// as written by [`date_range::format`]. Its `Debug` is its name only.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct State {
    start: Option<String>,
    end: Option<String>,
}

impl fmt::Debug for State {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("data_request::State")
    }
}

impl State {
    /// Whether nothing is typed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.start.is_none() && self.end.is_none()
    }
}

/// What the user did in the wizard. Its `Debug` holds no date and no community.
#[derive(Clone, PartialEq)]
pub enum Message {
    /// "Cancel" on the first step, the X, Escape, the backdrop.
    Close,
    /// A radio of "What to include".
    Scope(Scope),
    /// A switch of "Which conversations".
    Kind(Kind, bool),
    /// A choice of "Community filter".
    FilterMode(GuildFilterMode),
    /// A community's switch.
    Guild(Private<Snowflake>, bool),
    /// A choice of "Time range".
    DateMode(DateMode),
    /// "Start date" as typed.
    Start(String),
    /// "End date" as typed.
    End(String),
    /// "Continue".
    Next,
    /// "Go back".
    Back,
    /// "Request export" or "Delete messages".
    Submit,
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Close => f.write_str("Close"),
            Self::Scope(scope) => f.debug_tuple("Scope").field(scope).finish(),
            Self::Kind(kind, on) => f.debug_tuple("Kind").field(kind).field(on).finish(),
            Self::FilterMode(mode) => f.debug_tuple("FilterMode").field(mode).finish(),
            Self::Guild(..) => f.write_str("Guild(..)"),
            Self::DateMode(mode) => f.debug_tuple("DateMode").field(mode).finish(),
            Self::Start(_) => f.write_str("Start(..)"),
            Self::End(_) => f.write_str("End(..)"),
            Self::Next => f.write_str("Next"),
            Self::Back => f.write_str("Back"),
            Self::Submit => f.write_str("Submit"),
        }
    }
}

/// A field's text as the store's date: `Ok(None)` when empty, `Err` when it does not read.
fn read(field: &str, offset: UtcOffset) -> Result<Option<Timestamp>, date_range::InvalidDate> {
    match date_range::parse(field, offset)? {
        None => Ok(None),
        Some(seconds) => seconds
            .checked_mul(1000)
            .and_then(Timestamp::from_unix_millis)
            .map(Some)
            .ok_or(date_range::InvalidDate),
    }
}

/// Which of the two fields hold a text that does not read as a date.
fn unreadable(state: &State, offset: UtcOffset) -> (bool, bool) {
    let bad = |field: &Option<String>| {
        field
            .as_deref()
            .is_some_and(|text| read(text, offset).is_err())
    };
    (bad(&state.start), bad(&state.end))
}

/// The fields block the "Time range" step: a custom range with a field that does not read.
fn fields_block(wizard: &Wizard, state: &State, offset: UtcOffset) -> bool {
    let (start, end) = unreadable(state, offset);
    wizard.step == Step::When && wizard.date_mode == DateMode::Custom && (start || end)
}

/// Takes in a new snapshot of the store: the typed dates are dropped with the wizard.
pub fn sync(state: &mut State, app: &App) {
    if settings_pages::data_request_wizard(app).is_none() {
        *state = State::default();
    }
}

/// The store's action for `message`, if any; what is typed in a date field is kept in
/// `state`, and only a date that reads reaches the store.
pub fn update(state: &mut State, message: Message, app: &App) -> Option<DataRequestAction> {
    let wizard = settings_pages::data_request_wizard(app)?;
    let offset = app.utc_offset();
    Some(match message {
        Message::Close => DataRequestAction::CloseWizard,
        Message::Scope(scope) => DataRequestAction::SetScope(scope),
        Message::Kind(kind, on) => DataRequestAction::SetKind { kind, on },
        Message::FilterMode(mode) => DataRequestAction::SetGuildFilterMode(mode),
        Message::Guild(guild_id, on) => DataRequestAction::SetGuild { guild_id, on },
        Message::DateMode(mode) => DataRequestAction::SetDateMode(mode),
        Message::Start(typed) => {
            let at = read(&typed, offset);
            state.start = Some(typed);
            DataRequestAction::SetStart(Private(at.ok()?))
        }
        Message::End(typed) => {
            let at = read(&typed, offset);
            state.end = Some(typed);
            DataRequestAction::SetEnd(Private(at.ok()?))
        }
        Message::Next if fields_block(wizard, state, offset) => return None,
        Message::Next => DataRequestAction::Next,
        Message::Back => DataRequestAction::Back,
        Message::Submit => DataRequestAction::Submit,
    })
}

/// The name and description of `scope` (`getVariantConfig`).
#[must_use]
pub const fn scope_text(scope: Scope) -> (&'static str, &'static str) {
    match scope {
        Scope::Everything => (EVERYTHING, EVERYTHING_DESCRIPTION),
        Scope::Custom => (CUSTOM_SELECTION, CUSTOM_SELECTION_DESCRIPTION),
        Scope::Selected => (CHOOSE_WHAT, CHOOSE_WHAT_DESCRIPTION),
        Scope::InaccessibleOnly => (INACCESSIBLE_ONLY, INACCESSIBLE_ONLY_DESCRIPTION),
    }
}

/// The label of a kind's switch.
const fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Dms => OPEN_DMS,
        Kind::ClosedDms => CLOSED_DMS,
        Kind::GroupDms => GROUP_DMS,
        Kind::Communities => COMMUNITIES,
    }
}

/// Whether `kind` is on in the draft.
const fn kind_on(wizard: &Wizard, kind: Kind) -> bool {
    match kind {
        Kind::Dms => wizard.include_dms,
        Kind::ClosedDms => wizard.include_dms_closed,
        Kind::GroupDms => wizard.include_group_dms,
        Kind::Communities => wizard.include_guilds,
    }
}

/// `.stepTitle`.
fn step_title<'a>(title: &'static str) -> Element<'a, Message> {
    text(t(title))
        .size(STEP_TITLE_SIZE)
        .line_height(1.3)
        .font(FONT_SANS_BOLD)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary),
        })
        .into()
}

/// `.errorText`: 12 px in `--status-danger`.
fn error<'a>(content: &'static str) -> Element<'a, Message> {
    text(t(content))
        .size(SMALL_TEXT)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().status_danger),
        })
        .into()
}

/// A labelled dropdown as `Combobox` draws it: the label over the control.
fn combobox<'a, T>(
    label: &str,
    choices: &[Choice<T>],
    selected: &T,
    on_pick: impl Fn(T) -> Message + 'a,
) -> Element<'a, Message>
where
    T: Clone + PartialEq + 'a,
{
    column![
        text(label.to_owned())
            .size(text_input::TEXT_SIZE)
            .line_height(Pixels(text_input::LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM),
        dropdown(choices, selected, INNER_WIDTH, on_pick),
    ]
    .spacing(DARK.spacing.s2)
    .into()
}

/// A bordered box on `--background-secondary` (`.summaryList`, `.communityList`).
fn boxed<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    container(content)
        .padding(BOX_PADDING)
        .width(Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary.into()),
            border: border::rounded(BOX_RADIUS)
                .width(1.0)
                .color(theme.colors().background_header_secondary),
            ..container::Style::default()
        })
        .into()
}

/// Draws the wizard on the step its draft is at.
pub fn view<'a>(app: &App, wizard: &Wizard, state: &State) -> Element<'a, Message> {
    let offset = app.utc_offset();
    let content: Element<'a, Message> = match wizard.step {
        Step::Scope => scope_step(wizard),
        Step::Kinds => kinds_step(wizard),
        Step::Communities => communities_step(app, wizard),
        Step::When => when_step(wizard, state, offset),
        Step::Confirm => confirm_step(app, wizard),
    };
    let first = wizard.visible_steps().first() == Some(&wizard.step);
    let submitting = wizard.submitting();
    let (secondary, back) = if first {
        (CANCEL, Message::Close)
    } else {
        (GO_BACK, Message::Back)
    };
    let back = buttons::secondary(t(secondary))
        .width(Length::Shrink)
        .on_press_maybe((!submitting).then_some(back));
    let primary = if wizard.step == Step::Confirm {
        let (label, kind) = match wizard.kind {
            RequestKind::Export => (REQUEST_EXPORT, ButtonKind::Primary),
            RequestKind::Delete => (DELETE_MESSAGES, ButtonKind::Danger),
        };
        submit_button(t(label), kind, submitting, Some(Message::Submit))
    } else {
        let enabled = wizard.can_continue() && !fields_block(wizard, state, offset);
        buttons::primary(t(CONTINUE))
            .width(Length::Shrink)
            .on_press_maybe(enabled.then_some(Message::Next))
            .into()
    };
    let title = match wizard.kind {
        RequestKind::Export => EXPORT_TITLE,
        RequestKind::Delete => DELETE_TITLE,
    };
    modal::card(
        t(title),
        Some(Message::Close),
        content,
        vec![back.into(), primary],
        modal::SMALL,
    )
}

fn scope_step<'a>(wizard: &Wizard) -> Element<'a, Message> {
    let options: Vec<(Scope, &str, Option<&str>)> = scope_choices(wizard.kind)
        .into_iter()
        .map(|scope| {
            let (name, description) = scope_text(scope);
            (scope, t(name), Some(t(description)))
        })
        .collect();
    column![
        step_title(WHAT_TO_INCLUDE),
        radio_group(&options, Some(wizard.scope), Message::Scope),
    ]
    .spacing(STEP_GAP)
    .into()
}

fn kinds_step<'a>(wizard: &Wizard) -> Element<'a, Message> {
    let switches = Kind::ALL
        .into_iter()
        .map(|kind| {
            switch(
                t(kind_label(kind)),
                None,
                kind_on(wizard, kind),
                true,
                move |on| Message::Kind(kind, on),
            )
        })
        .collect();
    let mut step = column![
        step_title(WHICH_CONVERSATIONS),
        super::body_text(t(WHICH_CONVERSATIONS_BODY)),
        switch_group(switches),
    ]
    .spacing(STEP_GAP);
    if wizard.needs_inclusion() {
        step = step.push(error(NEED_INCLUSION));
    }
    step.into()
}

fn communities_step<'a>(app: &App, wizard: &Wizard) -> Element<'a, Message> {
    let modes = [
        Choice::new(GuildFilterMode::Exclude, t(ALL_EXCEPT_SELECTED)),
        Choice::new(GuildFilterMode::IncludeOnly, t(ONLY_SELECTED)),
    ];
    let guilds = settings_pages::data_request_guilds(app);
    let list: Element<'a, Message> = if guilds.is_empty() {
        // `.communityListEmpty`: 13 px in `--text-tertiary`, centred.
        container(
            text(t(NO_COMMUNITIES))
                .size(NOTICE_TEXT)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
        )
        .padding(DARK.spacing.s4)
        .center_x(Fill)
        .into()
    } else {
        let mut rows = Column::new().spacing(DARK.spacing.s3);
        for (id, name) in guilds {
            rows = rows.push(switch(
                name,
                None,
                wizard.guild_chosen(id),
                true,
                move |on| Message::Guild(Private(id), on),
            ));
        }
        container(boxed(scrollable(rows).into()))
            .max_height(COMMUNITY_LIST_HEIGHT)
            .into()
    };
    column![
        step_title(WHICH_COMMUNITIES),
        combobox(
            t(COMMUNITY_FILTER),
            &modes,
            &wizard.guild_filter_mode,
            Message::FilterMode
        ),
        list,
    ]
    .spacing(STEP_GAP)
    .into()
}

fn when_step<'a>(wizard: &Wizard, state: &State, offset: UtcOffset) -> Element<'a, Message> {
    let modes = [
        Choice::new(DateMode::AllTime, t(ALL_TIME)),
        Choice::new(DateMode::Custom, t(CUSTOM_RANGE)),
    ];
    let mut step = column![
        step_title(TIME_RANGE),
        combobox(t(TIME_RANGE), &modes, &wizard.date_mode, Message::DateMode),
    ]
    .spacing(STEP_GAP);
    if wizard.date_mode == DateMode::Custom {
        let shown = |typed: &Option<String>, stored: Option<Timestamp>| {
            typed.clone().unwrap_or_else(|| {
                stored
                    .map(|at| date_range::format(at.unix_millis().div_euclid(1000), offset))
                    .unwrap_or_default()
            })
        };
        let (start_bad, end_bad) = unreadable(state, offset);
        let field =
            |label: &str, value: String, id: &'static str, bad: bool, on: fn(String) -> Message| {
                text_input::field(
                    label,
                    text_input::input(t(date_range::PLACEHOLDER), &value)
                        .id(id)
                        .on_input(on),
                    bad.then(|| t(date_range::INVALID_DATE).to_owned()),
                )
            };
        let mut fields = column![
            field(
                t(START_DATE),
                shown(&state.start, wizard.start),
                START_ID,
                start_bad,
                Message::Start
            ),
            field(
                t(END_DATE),
                shown(&state.end, wizard.end),
                END_ID,
                end_bad,
                Message::End
            ),
            // `.helper`: 12 px in `--text-tertiary`.
            text(t(DATE_HELPER))
                .size(SMALL_TEXT)
                .line_height(1.4)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                }),
        ]
        .spacing(SMALL_GAP);
        if wizard.date_range_error() {
            fields = fields.push(error(DATE_RANGE_ERROR));
        }
        step = step.push(fields);
    }
    step.into()
}

/// The summary's "Conversations" (`DataRequestModal.tsx:761-774`).
fn conversations(wizard: &Wizard) -> String {
    let mut parts = Vec::new();
    match (wizard.include_dms, wizard.include_dms_closed) {
        (true, true) => parts.push(ALL_DIRECT_MESSAGES),
        (true, false) => parts.push(OPEN_DIRECT_MESSAGES),
        (false, true) => parts.push(CLOSED_DIRECT_MESSAGES),
        (false, false) => {}
    }
    if wizard.include_group_dms {
        parts.push(GROUP_DMS);
    }
    if wizard.include_guilds {
        parts.push(COMMUNITIES);
    }
    if parts.is_empty() {
        t(NONE).to_owned()
    } else {
        parts.into_iter().map(t).collect::<Vec<_>>().join(", ")
    }
}

/// The summary's "Communities" (`DataRequestModal.tsx:262-269,775-779`).
fn communities(wizard: &Wizard) -> String {
    let (count, exclude) = match wizard.guild_filter_mode {
        GuildFilterMode::Exclude => (wizard.excluded_guild_ids.len(), true),
        GuildFilterMode::IncludeOnly => (wizard.included_guild_ids.len(), false),
    };
    if exclude {
        tf!(
            msg!("All except {count, plural, one {# community} other {# communities}}"),
            count = count
        )
    } else {
        tf!(
            msg!("Only {count, plural, one {# community} other {# communities}}"),
            count = count
        )
    }
}

/// The summary's "Time range" (`DataRequestModal.tsx:250-261,780-794`), the dates as
/// `formatDateForSummary` (`Nov 24, 2026`).
fn time_range(app: &App, wizard: &Wizard) -> String {
    let day = |at: Timestamp| {
        flaxative_core::time::format::short_date(
            at.as_offset_date_time(),
            app.utc_offset(),
            settings_pages::time_settings(app),
        )
    };
    if wizard.date_mode == DateMode::AllTime {
        return t(ALL_TIME).to_owned();
    }
    match (wizard.start, wizard.end) {
        (Some(start), Some(end)) => {
            tf!(msg!("{start} to {end}"), start = day(start), end = day(end))
        }
        (Some(start), None) => tf!(msg!("From {start}"), start = day(start)),
        (None, Some(end)) => tf!(msg!("Until {end}"), end = day(end)),
        (None, None) => t(ALL_TIME).to_owned(),
    }
}

/// `.summaryRow`: the label (12 px, semibold, `--text-tertiary`) over the value.
fn summary_row<'a>(label: &'static str, value: String) -> Element<'a, Message> {
    column![
        text(t(label))
            .size(SMALL_TEXT)
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
        text(value)
            .size(text_input::TEXT_SIZE)
            .line_height(1.4)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
    ]
    .spacing(2.0)
    .into()
}

fn confirm_step<'a>(app: &App, wizard: &Wizard) -> Element<'a, Message> {
    let custom = wizard.is_custom_scope();
    let steps = wizard.visible_steps();
    let body = match (wizard.kind, custom) {
        (RequestKind::Delete, _) => DELETE_CONFIRM,
        (RequestKind::Export, true) => EXPORT_CONFIRM_CUSTOM,
        (RequestKind::Export, false) => EXPORT_CONFIRM_EVERYTHING,
    };
    let mut summary = Column::new()
        .spacing(SMALL_GAP)
        .push(summary_row(SCOPE, t(scope_text(wizard.scope).0).to_owned()));
    if custom {
        summary = summary.push(summary_row(CONVERSATIONS, conversations(wizard)));
    }
    if steps.contains(&Step::Communities) {
        summary = summary.push(summary_row(COMMUNITIES, communities(wizard)));
    }
    if steps.contains(&Step::When) {
        summary = summary.push(summary_row(TIME_RANGE, time_range(app, wizard)));
    }
    let mut step = column![
        step_title(REVIEW_AND_CONFIRM),
        super::body_text(t(body)),
        boxed(summary.into()),
    ]
    .spacing(STEP_GAP);
    if wizard.kind == RequestKind::Delete {
        // `.dangerNotice`: a `--status-danger` border around 13 px text.
        step = step.push(
            container(
                text(t(DELETE_DANGER_NOTICE))
                    .size(NOTICE_TEXT)
                    .line_height(LineHeight::Relative(1.5))
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_primary),
                    }),
            )
            .padding([12.0, 14.0])
            .width(Fill)
            .style(|theme: &Theme| container::Style {
                border: border::rounded(BOX_RADIUS)
                    .width(1.0)
                    .color(theme.colors().status_danger),
                ..container::Style::default()
            }),
        );
    }
    step.into()
}
