//! "Change nickname" of a community member (Server administration 27; spec §3.1 row 63,
//! §3.5): `fork:fluxer_app/src/features/user/components/modals/{ChangeNicknameModal,BaseChangeNicknameModal}.{tsx,module.css}`,
//! opened from the member menu's and the voice participant menu's "Change nickname".
//!
//! The store says whether it is open and for whom (`admin::members::modal`, a
//! [`ModerationModalBody::Nickname`]); the field is this view's ([`Form`]), starting from the
//! member's nickname. As the original: a small modal titled "Change nickname", the
//! "Nickname" field with the member's display name as its placeholder, at most 32
//! characters (`maxLength={32}`: typing past it is cut), the X that clears it while it has
//! text, and "Save" (Enter too). "Save" sends `MemberAction::SetNickname` with the text; the
//! store trims it, sends `null` for an empty one (`data.nick.trim() || null`), and closes the
//! modal on the answer. The header's X, Escape and the backdrop close it
//! (`AdminAction::CloseModal`). A refusal shows under the field (`useFormSubmit`'s
//! `defaultErrorField: 'nick'`).

use flaxative_core::admin::members::{self, ModerationModalBody};
use flaxative_core::admin::{AdminAction, MemberAction};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use iced::widget::{button as iced_button, container, stack, svg};
use iced::{Fill, Padding, Right};

use crate::Element;
use crate::theme::Theme;
use crate::theme::icons::{self, IconName};
use crate::widgets::{button, modal, text_input};

/// `CHANGE_NICKNAME_DESCRIPTOR`.
pub const TITLE: &str = msg!("Change nickname");
/// `NICKNAME_DESCRIPTOR`: the field's label.
pub const LABEL: &str = msg!("Nickname");
/// `CLEAR_NICKNAME_DESCRIPTOR`: the X in the field.
pub const CLEAR: &str = msg!("Clear nickname");
/// The footer's button.
pub const SAVE: &str = msg!("Save");
/// `maxLength={32}`.
pub const MAX_CHARS: usize = members::NICKNAME_MAX;

/// `.clearButton { padding: 0.25rem; inset-inline-end: 0.5rem }` around the 16 px `XIcon`
/// bold.
const CLEAR_ICON: f32 = 16.0;
const CLEAR_PADDING: f32 = 4.0;
const CLEAR_END: f32 = 8.0;
/// The input: 1.25rem of text in 0.625rem of padding above and below.
const INPUT_HEIGHT: f32 = text_input::LINE_HEIGHT + 20.0;
/// `.inputContainer { gap: 0.375rem }`.
const FIELD_GAP: f32 = 6.0;

/// What has been typed in the modal of one member; until the first edit the field shows the
/// member's nickname.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub guild_id: Snowflake,
    pub user_id: Snowflake,
    pub input: String,
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NicknameModel {
    pub title: String,
    pub label: String,
    /// The member's display name.
    pub placeholder: String,
    pub value: String,
    /// The X that clears the field shows (it has text).
    pub clear: bool,
    /// The line under the field: the store's refusal.
    pub error: Option<String>,
    pub save: String,
    /// The request is on its way: "Save" waits.
    pub submitting: bool,
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Input(String),
    /// The X in the field.
    Clear,
    /// "Save", or Enter in the field.
    Save,
    /// The header's X, Escape, the backdrop.
    Close,
}

/// The member whose nickname modal is open, with their nickname.
fn open(app: &App) -> Option<(members::ModerationModalModel, String, String)> {
    let model = members::modal(app)?;
    match &model.body {
        ModerationModalBody::Nickname {
            current,
            placeholder,
        } => {
            let (current, placeholder) = (current.clone(), placeholder.clone());
            Some((model, current, placeholder))
        }
        _ => None,
    }
}

/// `form` when it is about the member of the open modal.
fn matching(form: Option<&Form>, guild_id: Snowflake, user_id: Snowflake) -> Option<&Form> {
    form.filter(|form| form.guild_id == guild_id && form.user_id == user_id)
}

/// What the modal shows, while the store has it open.
#[must_use]
pub fn model(app: &App, form: Option<&Form>) -> Option<NicknameModel> {
    let (modal, current, placeholder) = open(app)?;
    let value =
        matching(form, modal.guild_id, modal.user_id).map_or(current, |form| form.input.clone());
    Some(NicknameModel {
        title: t(TITLE).to_owned(),
        label: t(LABEL).to_owned(),
        placeholder,
        clear: !value.is_empty(),
        value,
        error: modal.error,
        save: t(SAVE).to_owned(),
        submitting: modal.submitting,
    })
}

/// Forgets `form` unless the store's open modal is its member's nickname modal: what was
/// typed in a modal that closed is not shown when one opens again.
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
    let Some((modal, current, _)) = open(app) else {
        *form = None;
        return Vec::new();
    };
    if matching(form.as_ref(), modal.guild_id, modal.user_id).is_none() {
        *form = Some(Form {
            guild_id: modal.guild_id,
            user_id: modal.user_id,
            input: current,
        });
    }
    let Some(open) = form.as_mut() else {
        return Vec::new();
    };
    match message {
        Message::Input(input) => {
            open.input = input.chars().take(MAX_CHARS).collect();
            Vec::new()
        }
        Message::Clear => {
            open.input.clear();
            Vec::new()
        }
        Message::Close => {
            *form = None;
            vec![UserAction::Admin(AdminAction::CloseModal)]
        }
        Message::Save if modal.submitting => Vec::new(),
        Message::Save => vec![UserAction::Admin(AdminAction::Member(
            MemberAction::SetNickname(open.input.clone()),
        ))],
    }
}

/// `base` with the modal of `model` over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &NicknameModel,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    modal::over(base, view(model).map(wrap), close)
}

/// The card: `Modal.Root size="small"`, the field, "Save".
pub fn view<'a>(model: &NicknameModel) -> Element<'a, Message> {
    let input = text_input::input(&model.placeholder, &model.value)
        .on_input(Message::Input)
        .on_submit(Message::Save);
    let field = text_input::field(&model.label, input, model.error.clone());
    let field: Element<'a, Message> = if model.clear {
        let clear = iced_button(
            svg(icons::svg(IconName::X))
                .width(CLEAR_ICON)
                .height(CLEAR_ICON)
                .style(|theme: &Theme, status| svg::Style {
                    color: Some(if matches!(status, svg::Status::Hovered) {
                        theme.colors().text_primary
                    } else {
                        theme.colors().text_tertiary
                    }),
                }),
        )
        .padding(CLEAR_PADDING)
        .on_press(Message::Clear)
        .style(|_: &Theme, _| iced_button::Style::default());
        // In the input's middle, 0.5rem from its end: above the error line when there is one.
        let under = if model.error.is_some() {
            text_input::LINE_HEIGHT + FIELD_GAP
        } else {
            0.0
        };
        stack![
            field,
            container(clear)
                .width(Fill)
                .height(Fill)
                .align_x(Right)
                .align_bottom(Fill)
                .padding(Padding {
                    right: CLEAR_END,
                    bottom: under + (INPUT_HEIGHT - CLEAR_ICON - 2.0 * CLEAR_PADDING) / 2.0,
                    ..Padding::ZERO
                }),
        ]
        .into()
    } else {
        field
    };
    let save = button::primary(&model.save);
    let save = if model.submitting {
        save
    } else {
        save.on_press(Message::Save)
    };
    modal::card(
        &model.title,
        Some(Message::Close),
        field,
        vec![save.into()],
        modal::SMALL,
    )
}
