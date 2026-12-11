//! "Ban member" (Server administration 27; spec §3.1 row 67, §3.5):
//! `fork:fluxer_app/src/features/moderation/components/modals/{BanMemberModal.tsx,BanMemberModal.module.css}`
//! with `feat/moderation/constants/BanDeleteMessageOptions.ts`, opened from the member menu's
//! and the voice participant menu's "Ban member".
//!
//! The store says whether it is open and for whom (`admin::members::modal`, a
//! [`ModerationModalBody::Ban`]); the choices are this view's ([`Form`]), starting as
//! [`BanForm::default`] does. As the original: the title "Ban {tag}", the "Ban duration"
//! dropdown (Permanent, 1 hour … 1 month, "Custom…") with its helper "How long they stay
//! banned.", and after "Custom…" the "Custom ban duration (seconds)" field with "Any value
//! from 60 to 63072000 seconds." (choosing "Custom…" while the ban is permanent starts it
//! at 60 seconds); "Delete message history" as seven radio buttons, "Previous 24 hours"
//! chosen; "Reason (optional)" with "Enter a reason for the ban" (at most 512 characters);
//! "Cancel" and the red "Ban member", which sends `MemberAction::Ban`. Both buttons and the
//! fields wait while the request is on its way. Cancel, Escape and the backdrop close it.
//!
//! Divergences: the custom duration is clamped to 60–63 072 000 seconds as the original
//! clamps it, but the field keeps the digits as typed (the original rewrites the field with
//! the clamped number on every keystroke, which a native field cannot follow without
//! making "3600" impossible to type); the banner artwork above the fields is left out, as
//! the original leaves it out on a self-hosted instance (`RuntimeConfig.isSelfHosted()`);
//! a refusal shows above the buttons instead of in an error modal over this one.

use flaxative_core::admin::members::{
    self, BAN_DURATIONS, BAN_HISTORY, BanDuration, CUSTOM_BAN_DURATION_HELP,
    CUSTOM_BAN_DURATION_LABEL, ModerationModalBody,
};
use flaxative_core::admin::{AdminAction, BanForm, MemberAction};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use fluxer_proto::models::BanCreateRequest;
use iced::Shrink;
use iced::widget::{Column, column};

use super::timeout::{help, label};
use crate::Element;
use crate::theme::palette;
use crate::widgets::form::{self, Choice};
use crate::widgets::{button, modal, text_input};

/// `BAN_DURATION_DESCRIPTOR`, `HOW_LONG_THIS_USER_SHOULD_BE_BANNED_FOR_DESCRIPTOR`.
pub const DURATION_LABEL: &str = msg!("Ban duration");
pub const DURATION_HELP: &str = msg!("How long they stay banned.");
/// The radio group's heading (`.sectionTitle`).
pub const HISTORY_LABEL: &str = msg!("Delete message history");
/// `REASON_OPTIONAL_DESCRIPTOR`, `ENTER_A_REASON_FOR_THE_BAN_DESCRIPTOR`.
pub const REASON_LABEL: &str = msg!("Reason (optional)");
pub const REASON_PLACEHOLDER: &str = msg!("Enter a reason for the ban");
/// The footer's buttons.
pub const CANCEL: &str = msg!("Cancel");
pub const SUBMIT: &str = msg!("Ban member");
/// `maxLength={512}`.
pub const REASON_MAX: usize = members::REASON_MAX;
/// `.content { gap: 1rem }`.
const GAP: f32 = 16.0;
/// `.inputContainer { gap: 0.375rem }`; the section title's margin.
const FIELD_GAP: f32 = 6.0;

/// What has been chosen and typed in the modal of one member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub guild_id: Snowflake,
    pub user_id: Snowflake,
    /// The ban's length in seconds; 0 is permanent. With `custom`, the field's number
    /// clamped to the server's range.
    pub seconds: u64,
    /// "Custom…" is chosen.
    pub custom: bool,
    /// The custom field's digits, as typed.
    pub custom_text: String,
    /// "Delete message history", in seconds.
    pub history: u32,
    pub reason: String,
}

impl Form {
    fn new(guild_id: Snowflake, user_id: Snowflake) -> Self {
        let defaults = BanForm::default();
        Self {
            guild_id,
            user_id,
            seconds: defaults.duration_seconds,
            custom: false,
            custom_text: String::new(),
            history: defaults.delete_message_seconds,
            reason: defaults.reason,
        }
    }

    /// What "Ban member" sends.
    #[must_use]
    pub fn submission(&self) -> BanForm {
        BanForm {
            duration_seconds: self.seconds,
            delete_message_seconds: self.history,
            reason: self.reason.clone(),
        }
    }
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BanModel {
    /// "Ban {tag}".
    pub title: String,
    /// The dropdown's choice: a duration, or [`BanDuration::Custom`].
    pub duration: BanDuration,
    /// The custom field, while "Custom…" is chosen.
    pub custom: Option<String>,
    /// "Delete message history", in seconds.
    pub history: u32,
    pub reason: String,
    /// The store's refusal of the last try.
    pub error: Option<String>,
    /// The request is on its way: the fields and buttons wait.
    pub submitting: bool,
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Duration(BanDuration),
    /// The custom field's text.
    Custom(String),
    /// A "Delete message history" radio, in seconds.
    History(u32),
    Reason(String),
    /// The red "Ban member".
    Submit,
    /// Cancel, Escape, the backdrop.
    Close,
}

/// The open ban modal.
fn open(app: &App) -> Option<members::ModerationModalModel> {
    members::modal(app).filter(|model| model.body == ModerationModalBody::Ban)
}

fn matching(form: Option<&Form>, guild_id: Snowflake, user_id: Snowflake) -> Option<&Form> {
    form.filter(|form| form.guild_id == guild_id && form.user_id == user_id)
}

/// What the modal shows, while the store has it open.
#[must_use]
pub fn model(app: &App, form: Option<&Form>) -> Option<BanModel> {
    let modal = open(app)?;
    let fresh;
    let form = match matching(form, modal.guild_id, modal.user_id) {
        Some(form) => form,
        None => {
            fresh = Form::new(modal.guild_id, modal.user_id);
            &fresh
        }
    };
    Some(BanModel {
        title: modal.title,
        duration: if form.custom {
            BanDuration::Custom
        } else {
            BanDuration::Seconds(form.seconds)
        },
        custom: form.custom.then(|| form.custom_text.clone()),
        history: form.history,
        reason: form.reason.clone(),
        error: modal.error,
        submitting: modal.submitting,
    })
}

/// Forgets `form` unless the store's open modal is its member's ban modal.
pub fn sync(form: &mut Option<Form>, app: &App) {
    let keep = form.as_ref().is_some_and(|form| {
        open(app)
            .is_some_and(|modal| modal.guild_id == form.guild_id && modal.user_id == form.user_id)
    });
    if !keep {
        *form = None;
    }
}

/// `seconds` within the server's temporary ban range (`MIN_TEMP_BAN_DURATION_SECONDS`,
/// `MAX_TEMP_BAN_DURATION_SECONDS`).
fn clamp(seconds: u64) -> u64 {
    seconds.clamp(
        BanCreateRequest::MIN_TEMP_BAN_SECONDS,
        BanCreateRequest::MAX_TEMP_BAN_SECONDS,
    )
}

/// Applies `message` to the open modal and says what the store is told.
pub fn update(form: &mut Option<Form>, message: Message, app: &App) -> Vec<UserAction> {
    let Some(modal) = open(app) else {
        *form = None;
        return Vec::new();
    };
    if matching(form.as_ref(), modal.guild_id, modal.user_id).is_none() {
        *form = Some(Form::new(modal.guild_id, modal.user_id));
    }
    let Some(open) = form.as_mut() else {
        return Vec::new();
    };
    if modal.submitting && message != Message::Close {
        return Vec::new();
    }
    match message {
        Message::Duration(BanDuration::Custom) => {
            open.custom = true;
            if open.seconds == 0 {
                open.seconds = BanCreateRequest::MIN_TEMP_BAN_SECONDS;
            }
            open.custom_text = open.seconds.to_string();
        }
        Message::Duration(BanDuration::Seconds(seconds)) => {
            open.custom = false;
            open.seconds = seconds;
        }
        // `if (raw === '') return; … if (Number.isNaN(parsed)) return;`, then clamped.
        Message::Custom(raw) if open.custom => {
            let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
            if let Ok(parsed) = digits.parse::<u64>() {
                open.seconds = clamp(parsed);
            } else if !digits.is_empty() {
                // More digits than a u64 holds: the longest ban.
                open.seconds = BanCreateRequest::MAX_TEMP_BAN_SECONDS;
            }
            open.custom_text = digits;
        }
        Message::Custom(_) => {}
        Message::History(seconds) => {
            if BAN_HISTORY.iter().any(|choice| choice.seconds == seconds) {
                open.history = seconds;
            }
        }
        Message::Reason(reason) => open.reason = reason.chars().take(REASON_MAX).collect(),
        Message::Close => {
            *form = None;
            return vec![UserAction::Admin(AdminAction::CloseModal)];
        }
        Message::Submit => {
            return vec![UserAction::Admin(AdminAction::Member(MemberAction::Ban(
                open.submission(),
            )))];
        }
    }
    Vec::new()
}

/// `base` with the modal of `model` over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &BanModel,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    modal::over(base, view(model).map(wrap), close)
}

/// The card: `Modal.Root size="small"`.
pub fn view<'a>(model: &BanModel) -> Element<'a, Message> {
    let choices: Vec<Choice<BanDuration>> = BAN_DURATIONS
        .iter()
        .map(|choice| Choice::new(choice.value, t(choice.label)))
        .collect();
    let mut duration = Column::new()
        .spacing(FIELD_GAP)
        .push(label(t(DURATION_LABEL)))
        .push(form::dropdown(
            &choices,
            &model.duration,
            modal::SMALL - 32.0,
            Message::Duration,
        ));
    duration = duration.push(help(t(DURATION_HELP)));
    if let Some(custom) = &model.custom {
        let input = text_input::input("", custom).on_input(Message::Custom);
        duration = duration
            .push(text_input::field(t(CUSTOM_BAN_DURATION_LABEL), input, None))
            .push(help(t(CUSTOM_BAN_DURATION_HELP)));
    }
    let options: Vec<(u32, &str, Option<&str>)> = BAN_HISTORY
        .iter()
        .map(|choice| (choice.seconds, t(choice.label), None))
        .collect();
    let history = column![
        label(t(HISTORY_LABEL)),
        form::radio_group(&options, Some(model.history), Message::History),
    ]
    .spacing(FIELD_GAP);
    let reason = text_input::field(
        t(REASON_LABEL),
        text_input::input(t(REASON_PLACEHOLDER), &model.reason).on_input(Message::Reason),
        None,
    );
    let mut content = Column::new()
        .spacing(GAP)
        .push(duration)
        .push(history)
        .push(reason);
    if let Some(error) = &model.error {
        content = content.push(text_input::error_text(error.clone()));
    }
    let cancel = button::secondary(t(CANCEL)).width(Shrink);
    let submit = button::secondary(t(SUBMIT))
        .style(palette::button::danger)
        .width(Shrink);
    let (cancel, submit) = if model.submitting {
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
