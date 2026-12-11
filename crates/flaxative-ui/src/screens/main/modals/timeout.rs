//! "Timeout" of a community member (Server administration 27; spec §3.1 row 65, §3.5):
//! `fork:fluxer_app/src/features/moderation/components/modals/{TimeoutMemberModal.tsx,TimeoutMemberOptions.ts,TimeoutMemberModal.module.css}`,
//! opened from the member menu's and the voice participant menu's "Timeout".
//!
//! The store says whether it is open and for whom (`admin::members::modal`, a
//! [`ModerationModalBody::Timeout`]); the duration and the reason are this view's ([`Form`]).
//! As the original: the title "Time out {tag}", "Prevent **{tag}** from sending messages,
//! reacting, and joining voice channels for the specified duration.", the "Timeout
//! duration" dropdown of the six durations with 1 hour chosen and its helper "How long they
//! stay timed out.", "Reason (optional)" (three rows, at most 512 characters), the hint that
//! the reason shows in the activity log, and "Cancel" and the red "Timeout". "Timeout"
//! sends `MemberAction::Timeout` (the store adds the duration to its clock and leaves an
//! empty reason out); both buttons wait while the request is on its way. Cancel, Escape and
//! the backdrop close it.
//!
//! Divergence: the original puts a refusal in an error modal over this one
//! ("Failed to time out member. Try again."); here the store keeps the modal open with the
//! same text, shown above the buttons.

use std::time::Duration;

use flaxative_core::admin::members::{self, ModerationModalBody, TIMEOUT_DURATIONS};
use flaxative_core::admin::{AdminAction, MemberAction};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tc, tf};
use fluxer_proto::Snowflake;
use iced::widget::text::LineHeight;
use iced::widget::{Column, column, rich_text, span, text};
use iced::{Pixels, Shrink};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::palette;
use crate::widgets::form::{self, Choice};
use crate::widgets::{button, modal, text_input};

/// `TIMEOUT_DURATION_DESCRIPTOR`.
pub const DURATION_LABEL: &str = msg!("Timeout duration");
/// `HOW_LONG_THIS_USER_SHOULD_BE_TIMED_OUT_DESCRIPTOR`.
pub const DURATION_HELP: &str = msg!("How long they stay timed out.");
/// `REASON_OPTIONAL_DESCRIPTOR`.
pub const REASON_LABEL: &str = msg!("Reason (optional)");
/// The hint under the reason, with `formatGuildSettingsPath(i18n, 'audit_log')`.
pub const REASON_HINT: &str =
    msg!("This reason will be displayed in the activity log in {activityLogSettingsPath}.");
/// `GUILD_SETTINGS_LABEL_DESCRIPTOR` and the Activity log tab's label, joined by
/// `formatGuildSettingsPath` with " > ".
const COMMUNITY_SETTINGS: &str = msg!("Community settings");
const ACTIVITY_LOG: &str = msg!(ctx: "community-settings-tab", "Activity log");

/// The hint under the reason: [`REASON_HINT`] with the path to the activity log.
#[must_use]
pub fn reason_hint() -> String {
    let path = format!(
        "{} > {}",
        t(COMMUNITY_SETTINGS),
        tc("community-settings-tab", ACTIVITY_LOG)
    );
    tf!(REASON_HINT, activityLogSettingsPath = path)
}
/// The footer's buttons.
pub const CANCEL: &str = msg!("Cancel");
pub const SUBMIT: &str = msg!("Timeout");
/// `maxLength={512}`.
pub const REASON_MAX: usize = members::REASON_MAX;
/// `minRows={3}`.
const REASON_ROWS: u16 = 3;
/// `Modal.ContentLayout { gap: 1rem }`.
const GAP: f32 = 16.0;
/// `.inputContainer { gap: 0.375rem }`.
const FIELD_GAP: f32 = 6.0;
/// `FormCombobox.module.css` `.description { font-size: 0.875rem; line-height: 1.25rem;
/// color: var(--text-primary-muted) }`.
const HELP_SIZE: f32 = 14.0;
const HELP_LINE: f32 = 20.0;

/// What has been chosen and typed in the modal of one member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub guild_id: Snowflake,
    pub user_id: Snowflake,
    /// The chosen duration, in seconds.
    pub seconds: u64,
    pub reason: String,
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeoutModel {
    /// "Time out {tag}".
    pub title: String,
    /// The tag shown in bold in the description.
    pub tag: String,
    /// "Prevent {tag} from …".
    pub description: String,
    /// The durations, in order, and the chosen one.
    pub durations: Vec<(u64, &'static str)>,
    pub seconds: u64,
    pub reason: String,
    /// The store's refusal of the last try.
    pub error: Option<String>,
    /// The request is on its way: the fields and buttons wait.
    pub submitting: bool,
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// A duration of the dropdown, in seconds.
    Duration(u64),
    Reason(String),
    /// The red "Timeout".
    Submit,
    /// Cancel, Escape, the backdrop.
    Close,
}

/// The open timeout modal and its default duration.
fn open(app: &App) -> Option<(members::ModerationModalModel, String, u64)> {
    let model = members::modal(app)?;
    match &model.body {
        ModerationModalBody::Timeout {
            description,
            default_seconds,
        } => {
            let (description, seconds) = (description.clone(), *default_seconds);
            Some((model, description, seconds))
        }
        _ => None,
    }
}

fn matching(form: Option<&Form>, guild_id: Snowflake, user_id: Snowflake) -> Option<&Form> {
    form.filter(|form| form.guild_id == guild_id && form.user_id == user_id)
}

/// What the modal shows, while the store has it open.
#[must_use]
pub fn model(app: &App, form: Option<&Form>) -> Option<TimeoutModel> {
    let (modal, description, default_seconds) = open(app)?;
    let form = matching(form, modal.guild_id, modal.user_id);
    let around = tf!(msg!("Time out {tag}"), tag = super::ARGUMENT_MARK);
    let tag = super::argument_in(&modal.title, &around)
        .unwrap_or_default()
        .to_owned();
    Some(TimeoutModel {
        title: modal.title,
        tag,
        description,
        durations: TIMEOUT_DURATIONS
            .iter()
            .map(|choice| (choice.seconds, choice.label))
            .collect(),
        seconds: form.map_or(default_seconds, |form| form.seconds),
        reason: form.map(|form| form.reason.clone()).unwrap_or_default(),
        error: modal.error,
        submitting: modal.submitting,
    })
}

/// Forgets `form` unless the store's open modal is its member's timeout modal.
pub fn sync(form: &mut Option<Form>, app: &App) {
    let keep = form.as_ref().is_some_and(|form| {
        open(app).is_some_and(|(modal, _, _)| {
            modal.guild_id == form.guild_id && modal.user_id == form.user_id
        })
    });
    if !keep {
        *form = None;
    }
}

/// Applies `message` to the open modal and says what the store is told.
pub fn update(form: &mut Option<Form>, message: Message, app: &App) -> Vec<UserAction> {
    let Some((modal, _, default_seconds)) = open(app) else {
        *form = None;
        return Vec::new();
    };
    if matching(form.as_ref(), modal.guild_id, modal.user_id).is_none() {
        *form = Some(Form {
            guild_id: modal.guild_id,
            user_id: modal.user_id,
            seconds: default_seconds,
            reason: String::new(),
        });
    }
    let Some(open) = form.as_mut() else {
        return Vec::new();
    };
    if modal.submitting && message != Message::Close {
        return Vec::new();
    }
    match message {
        Message::Duration(seconds) => {
            if TIMEOUT_DURATIONS
                .iter()
                .any(|choice| choice.seconds == seconds)
            {
                open.seconds = seconds;
            }
            Vec::new()
        }
        Message::Reason(reason) => {
            open.reason = reason.chars().take(REASON_MAX).collect();
            Vec::new()
        }
        Message::Close => {
            *form = None;
            vec![UserAction::Admin(AdminAction::CloseModal)]
        }
        Message::Submit => vec![UserAction::Admin(AdminAction::Member(
            MemberAction::Timeout {
                duration: Duration::from_secs(open.seconds),
                reason: open.reason.clone(),
            },
        ))],
    }
}

/// `base` with the modal of `model` over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &TimeoutModel,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    modal::over(base, view(model).map(wrap), close)
}

/// A field's label (`.label`: 0.875 rem, medium).
pub(super) fn label<'a, M: 'a>(content: &str) -> Element<'a, M> {
    text(content.to_owned())
        .size(text_input::TEXT_SIZE)
        .line_height(Pixels(text_input::LINE_HEIGHT))
        .font(FONT_SANS_MEDIUM)
        .into()
}

/// A field's helper under it (`.description`).
pub(super) fn help<'a, M: 'a>(content: &str) -> Element<'a, M> {
    text(content.to_owned())
        .size(HELP_SIZE)
        .line_height(Pixels(HELP_LINE))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        })
        .into()
}

/// `description` with `tag` in bold (`<strong>`), in `Modal.Description`'s look.
fn description<'a>(description: &str, tag: &str) -> Element<'a, Message> {
    let Some((before, after)) = description.split_once(tag).filter(|_| !tag.is_empty()) else {
        return modal::description(description.to_owned());
    };
    let spans: iced::widget::text::Rich<'a, (), Message, Theme> = rich_text![
        span(before.to_owned()),
        span(tag.to_owned()).font(FONT_SANS_SEMIBOLD),
        span(after.to_owned()),
    ]
    .size(modal::DESCRIPTION_SIZE)
    .line_height(LineHeight::Absolute(Pixels(modal::DESCRIPTION_LINE)))
    .style(|theme: &Theme| text::Style {
        color: Some(theme.colors().text_primary_muted),
    });
    spans.into()
}

/// The card: `Modal.Root size="small"`.
pub fn view<'a>(model: &TimeoutModel) -> Element<'a, Message> {
    let choices: Vec<Choice<u64>> = model
        .durations
        .iter()
        .map(|(seconds, label)| Choice::new(*seconds, t(label)))
        .collect();
    let submitting = model.submitting;
    let duration = column![
        label(t(DURATION_LABEL)),
        // While the request is on its way, the store's answer decides and a pick does
        // nothing (`update`).
        form::dropdown(
            &choices,
            &model.seconds,
            modal::SMALL - 32.0,
            Message::Duration
        ),
        help(t(DURATION_HELP)),
    ]
    .spacing(FIELD_GAP);
    let reason: Element<'a, Message> =
        text_input::multiline(&model.reason, REASON_MAX, Message::Reason)
            .label(t(REASON_LABEL))
            .without_counter()
            .min_rows(REASON_ROWS)
            .into();
    let mut content = Column::new()
        .spacing(GAP)
        .push(description(&model.description, &model.tag))
        .push(duration)
        .push(reason)
        .push(modal::description(reason_hint()));
    if let Some(error) = &model.error {
        content = content.push(text_input::error_text(error.clone()));
    }
    let cancel = button::secondary(t(CANCEL)).width(Shrink);
    let submit = button::secondary(t(SUBMIT))
        .style(palette::button::danger)
        .width(Shrink);
    let (cancel, submit) = if submitting {
        (cancel, submit)
    } else {
        (
            cancel.on_press(Message::Close),
            submit.on_press(Message::Submit),
        )
    };
    modal::card(
        &model.title,
        None,
        content.into(),
        vec![cancel.into(), submit.into()],
        modal::SMALL,
    )
}
