//! "Change friend nickname" (`fork:fluxer_app/src/features/relationship/components/modals/ChangeFriendNicknameModal.tsx`,
//! `feat/user/components/modals/BaseChangeNicknameModal.{tsx,module.css}`): a small modal
//! titled "Change nickname" with the "Nickname" field (the friend's display name as its
//! placeholder, the X that clears it while it has text) and "Save".
//!
//! The field is this view's ([`Form`]); "Save" sends `FriendAction::SetNickname` with the
//! trimmed text, `None` when nothing is left (`data.nick.trim() || null`). More than 32
//! characters is refused here with the original's "Nickname must not exceed 32
//! characters" (`maxLength: 32`), and the store refuses it too. The modal then waits for the
//! server's answer, "Save" disabled (`isSubmitting`): taken, it closes with the "Nickname
//! updated" toast; refused, it stays open under the store's error ([`follow`], #633).

use flaxative_core::{App, FriendAction, FriendSurface, UserAction};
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
/// `NICKNAME_MUST_NOT_EXCEED_32_CHARACTERS_DESCRIPTOR`.
pub const TOO_LONG: &str = msg!("Nickname must not exceed 32 characters");
/// `maxLength: 32`.
pub const MAX_CHARS: usize = 32;

/// `.clearButton { padding: 0.25rem; inset-inline-end: 0.5rem }` around the 16 px `XIcon`
/// bold.
const CLEAR_ICON: f32 = 16.0;
const CLEAR_PADDING: f32 = 4.0;
const CLEAR_END: f32 = 8.0;
/// The input: 1.25rem of text in 0.625rem of padding above and below.
const INPUT_HEIGHT: f32 = text_input::LINE_HEIGHT + 20.0;
/// `.inputContainer { gap: 0.375rem }`.
const FIELD_GAP: f32 = 6.0;

/// The modal's field: whose nickname, what is typed, and the refusal of the last "Save".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub user_id: Snowflake,
    pub input: String,
    error: Option<String>,
    /// "Save" was pressed: the new nickname is on its way, until the store's answer.
    sending: bool,
}

impl Form {
    /// The modal for `user_id`, starting from their nickname (`relationship?.nickname ?? ''`).
    #[must_use]
    pub fn open(user_id: Snowflake, current: Option<String>) -> Self {
        Self {
            user_id,
            input: current.unwrap_or_default(),
            error: None,
            sending: false,
        }
    }

    /// Whether the modal waits for the server's answer to "Save".
    #[must_use]
    pub const fn sending(&self) -> bool {
        self.sending
    }
}

/// Follows the store after a snapshot: the server took a nickname (`saved` is the count of
/// those seen so far, [`flaxative_core::social::Social::nicknames_saved`]): the toast, and the
/// waiting modal closes; a "Save" no longer on its way without that (refused, or never sent)
/// leaves the modal open to try again. The toast's text, when there is one.
pub fn follow(form: &mut Option<Form>, saved: &mut u64, app: &App) -> Option<&'static str> {
    let now = app.social.nicknames_saved;
    // A new account's store counts from 0 again.
    if now < *saved {
        *saved = now;
    }
    let took = now > *saved;
    *saved = now;
    if let Some(open) = form.as_mut().filter(|open| open.sending) {
        if took {
            *form = None;
        } else if !app.social.nickname_saving(open.user_id) {
            open.sending = false;
        }
    }
    took.then(|| t(flaxative_core::social::NICKNAME_UPDATED))
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendNicknameModel {
    pub title: String,
    pub label: String,
    /// The friend's display name (`user.displayName`).
    pub placeholder: String,
    pub value: String,
    /// The X that clears the field shows (it has text).
    pub clear: bool,
    /// The line under the field.
    pub error: Option<String>,
    pub save: String,
    /// "Save" waits for the server's answer: it is disabled.
    pub sending: bool,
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

/// What the modal of `form` shows.
#[must_use]
pub fn model(app: &App, form: &Form) -> FriendNicknameModel {
    let placeholder = app
        .users
        .get(form.user_id)
        .or_else(|| {
            flaxative_core::social::relationship(app, form.user_id)
                .and_then(|relationship| relationship.user.as_ref())
        })
        .map(|user| {
            user.global_name
                .clone()
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| user.username.clone())
        })
        .unwrap_or_default();
    FriendNicknameModel {
        title: t(TITLE).to_owned(),
        label: t(LABEL).to_owned(),
        placeholder,
        value: form.input.clone(),
        clear: !form.input.is_empty(),
        error: form.error.clone(),
        save: t(SAVE).to_owned(),
        sending: form.sending,
    }
}

/// Applies `message` to the open modal and says what the store is told: "Save" sends the
/// nickname, unless it is too long, and the modal waits for the answer ([`follow`]).
pub fn update(form: &mut Option<Form>, message: Message) -> Vec<UserAction> {
    let Some(open) = form.as_mut() else {
        return Vec::new();
    };
    match message {
        Message::Input(input) => {
            open.input = input;
            open.error = None;
            Vec::new()
        }
        Message::Clear => {
            open.input.clear();
            open.error = None;
            Vec::new()
        }
        Message::Close => {
            *form = None;
            Vec::new()
        }
        Message::Save if open.sending => Vec::new(),
        Message::Save => {
            let nickname = open.input.trim();
            if nickname.chars().count() > MAX_CHARS {
                open.error = Some(t(TOO_LONG).to_owned());
                return Vec::new();
            }
            let nickname = (!nickname.is_empty()).then(|| nickname.to_owned());
            let user_id = open.user_id;
            open.sending = true;
            vec![UserAction::Friend {
                action: FriendAction::SetNickname(user_id, nickname),
                surface: FriendSurface::Menu,
                confirmed: false,
            }]
        }
    }
}

/// `base` with the modal of `model` over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &FriendNicknameModel,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    modal::over(base, view(model).map(wrap), close)
}

/// The card: `Modal.Root size="small"`, the field, "Save".
pub fn view<'a>(model: &FriendNicknameModel) -> Element<'a, Message> {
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
    modal::card(
        &model.title,
        Some(Message::Close),
        field,
        vec![
            button::primary(&model.save)
                .on_press_maybe((!model.sending).then_some(Message::Save))
                .into(),
        ],
        modal::SMALL,
    )
}
