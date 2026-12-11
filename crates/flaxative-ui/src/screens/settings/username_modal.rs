//! "Change your username" (Profile plan, Task 10; spec §8 "The username modal", §6.4):
//! `fork:fluxer_app/src/features/user/components/modals/FluxerTagChangeModal.{tsx,module.css}`
//! on an instance with unique usernames (`usernameOnly`: no tag field, no premium notes),
//! with `fork:fluxer_app/src/features/ui/components/form/UsernameValidationRules.{tsx,module.css}`.
//!
//! The store says whether it is open and what it shows
//! ([`flaxative_core::selectors::profile_edit::username`], a [`UsernameModel`]); the strings are
//! the core's (`flaxative_core::profile_edit::username`). As the original: a small modal titled
//! "Change your username", the description, the "Username" label, the server's refusal in
//! its red box, the field (placeholder "Marty_McFly"), the box of the two live rules (a
//! check in `--status-online` when met, an X in `--text-tertiary` when not), then "Cancel"
//! and "Continue". "Continue" answers only while the model says the draft can be sent
//! (every rule met, a new name, nothing out) and spins while the request is out; Enter in
//! the field is "Continue", Escape, the header's X, "Cancel" and the backdrop close it.
//!
//! The field takes the keyboard focus with its text selected when the modal opens
//! ([`State::sync`], the original's `initialFocusRef`); the shell runs the operations. The
//! identity check that "Continue" may ask for is drawn above it by the shell (`app::view`).
//! Neither [`Message`]'s `Debug` nor anything logged here holds the typed name.
//!
//! On an instance with tags (#1093) the field has `#` and the four-digit tag beside it
//! (`.fluxerTagInputRow`): read-only, with its tooltip, unless the account may choose its
//! tag; the upsell line under the rules where the instance shows premium; and "Username
//! already taken" over the modal when the tag check finds the name taken (its "Continue"
//! rerolls the tag).

use std::fmt;

use flaxative_core::profile_edit::username::{
    ALREADY_TAKEN, CANCEL, CHANGE_YOUR_USERNAME, CONTINUE, DESCRIPTION, PLACEHOLDER,
    REROLL_CANCEL_LINE, REROLL_LINE, TAG_UPSELL, USERNAME,
};
use flaxative_core::profile_edit::{ProfileAction, RuleState, UsernameAction};
use flaxative_core::selectors::profile_edit::{TagField, UsernameModel, username};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{t, tf};
use iced::widget::text::LineHeight;
use iced::widget::{Column, Row, column, container, stack, svg, text};
use iced::{Color, Fill, Padding, Pixels, border};

use crate::Element;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::{button, modal, text_input};

/// The widget id of the field, which takes the keyboard focus when the modal opens.
pub const FIELD_ID: &str = "username-modal-field";

/// `Modal.ContentLayout { gap: 1rem }`.
const CONTENT_GAP: f32 = 16.0;
/// `.fluxerTagContainer { gap: 0.25rem }`.
const CONTAINER_GAP: f32 = 4.0;
/// `.fluxerTagLabel { margin-bottom: 0.25rem; font-size: 0.875rem; font-weight: 600 }`.
const LABEL_MARGIN: f32 = 4.0;
const LABEL_SIZE: f32 = 14.0;
/// `.errorBox { margin-bottom: 0.25rem; padding: 0.5rem 0.75rem; border-radius: 0.375rem;
/// font-size: 0.875rem; line-height: 1.3 }`, its background the danger colour at 12 %.
const ERROR_MARGIN: f32 = 4.0;
const ERROR_PADDING: Padding = Padding {
    top: 8.0,
    right: 12.0,
    bottom: 8.0,
    left: 12.0,
};
const ERROR_RADIUS: f32 = 6.0;
const ERROR_SIZE: f32 = 14.0;
const ERROR_LINE: f32 = 18.2;
const ERROR_TINT: f32 = 0.12;
/// `.validationBox { margin-top: 0.5rem; padding: 0.75rem; border-radius: 0.375rem }`.
const RULES_MARGIN: f32 = 8.0;
const RULES_PADDING: f32 = 12.0;
const RULES_RADIUS: f32 = 6.0;
/// `UsernameValidationRules`: `.container { gap: 0.375rem }`, `.rule { gap: 0.5rem }`, the
/// 16 px bold icon 0.125rem down, the label 0.875rem with `line-height: 1.25`.
const RULES_GAP: f32 = 6.0;
const RULE_GAP: f32 = 8.0;
const RULE_ICON: f32 = 16.0;
const RULE_ICON_TOP: f32 = 2.0;
const RULE_SIZE: f32 = 14.0;
const RULE_LINE: f32 = 17.5;

/// What the user did in the modal. `Debug` never prints the typed name.
#[derive(Clone, PartialEq, Eq)]
pub enum Message {
    /// The field's new text.
    Input(String),
    /// "Continue", or Enter in the field.
    Submit,
    /// "Cancel", the header's X, Escape, the backdrop.
    Close,
    /// The tag field's new text (#1093).
    Tag(String),
    /// "Username already taken"'s "Continue".
    ConfirmReroll,
    /// "Username already taken"'s "Cancel", its Escape and backdrop.
    CancelReroll,
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(text) => write!(f, "Input(<{} bytes>)", text.len()),
            Self::Submit => f.write_str("Submit"),
            Self::Close => f.write_str("Close"),
            Self::Tag(text) => f.debug_tuple("Tag").field(text).finish(),
            Self::ConfirmReroll => f.write_str("ConfirmReroll"),
            Self::CancelReroll => f.write_str("CancelReroll"),
        }
    }
}

/// Whether the modal was shown at the last [`State::sync`], to focus its field when it
/// opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    shown: bool,
}

impl State {
    /// Names the field when the modal has just opened: it takes the keyboard focus, its
    /// text selected.
    pub fn sync(&mut self, app: &App) -> Option<&'static str> {
        let now = app.profile_edit.username.is_some();
        let before = std::mem::replace(&mut self.shown, now);
        (now && !before).then_some(FIELD_ID)
    }
}

/// Turns a message into what the store is told: the draft as typed, "Continue" while the
/// model lets it be sent, the close. Nothing while the modal is not open.
#[must_use]
pub fn update(message: Message, app: &App) -> Option<UserAction> {
    let shown = username(app)?;
    let action = match message {
        Message::Input(text) => UsernameAction::Edit(text),
        Message::Submit if !shown.can_submit => return None,
        Message::Submit => UsernameAction::Submit,
        Message::Close => UsernameAction::Close,
        Message::Tag(text) => UsernameAction::EditTag(text),
        Message::ConfirmReroll => UsernameAction::ConfirmReroll,
        Message::CancelReroll => UsernameAction::CancelReroll,
    };
    Some(UserAction::Profile(ProfileAction::Username(action)))
}

/// `base` with the modal over it, while the store has it open.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    match username(app) {
        // "Username already taken" over the modal (#1093): Escape and the backdrop cancel it.
        Some(shown) if shown.reroll.is_some() => {
            let under = modal::over(base, view(&shown).map(wrap.clone()), wrap(Message::Close));
            let confirm = reroll_view(shown.reroll.as_deref().unwrap_or_default());
            crate::screens::main::screenshare::picker::on_escape_first(
                modal::over(
                    under,
                    confirm.map(wrap.clone()),
                    wrap(Message::CancelReroll),
                ),
                wrap(Message::CancelReroll),
            )
        }
        // Escape closes before the focused field can take it to unfocus itself.
        Some(shown) => crate::screens::main::screenshare::picker::on_escape_first(
            modal::over(base, view(&shown).map(wrap.clone()), wrap(Message::Close)),
            wrap(Message::Close),
        ),
        None => base,
    }
}

/// The card: `Modal.Root size="small"`, the description, the username block, "Cancel" and
/// "Continue".
pub fn view<'a>(model: &UsernameModel) -> Element<'a, Message> {
    let label = container(
        text(t(USERNAME))
            .size(LABEL_SIZE)
            .font(FONT_SANS_SEMIBOLD)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .padding(Padding {
        bottom: LABEL_MARGIN,
        ..Padding::ZERO
    });
    let mut input = text_input::synced(t(PLACEHOLDER), &model.draft)
        .id(FIELD_ID)
        .on_input(Message::Input);
    if model.can_submit {
        input = input.on_submit(Message::Submit);
    }
    let tag_error = model.tag.as_ref().and_then(|tag| tag.error);
    let field: Element<'a, Message> = match &model.tag {
        Some(tag) => Row::new()
            .push(container(input).width(Fill))
            .push(
                text("#")
                    .size(LABEL_SIZE)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_tertiary),
                    }),
            )
            .push(tag_input(tag))
            .spacing(8)
            .align_y(iced::Center)
            .into(),
        None => input.into(),
    };
    let upsell = model.tag.as_ref().filter(|tag| tag.upsell).map(|_| {
        text(t(TAG_UPSELL))
            .size(RULE_SIZE)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            })
    });
    let block = Column::new()
        .spacing(CONTAINER_GAP)
        .push(label)
        .push(
            model
                .error
                .clone()
                .or_else(|| tag_error.map(|error| t(error).to_owned()))
                .map(error_box),
        )
        .push(field)
        .push(rules(&model.rules))
        .push(upsell);
    let content =
        column![modal::description(t(DESCRIPTION).to_owned()), block].spacing(CONTENT_GAP);
    let cancel = button::secondary(t(CANCEL)).on_press(Message::Close);
    let submit: Element<'a, Message> = if model.saving {
        // `Button submitting`: the label kept for the width but hidden, the spinner over it;
        // the button keeps its colour and does not answer.
        stack![
            button::primary(t(CONTINUE)).style(|theme: &Theme, _| iced::widget::button::Style {
                text_color: Color::TRANSPARENT,
                ..palette::button::primary(theme, iced::widget::button::Status::Active)
            }),
            container(crate::screens::entity_settings::bar::spinner()).center(Fill),
        ]
        .into()
    } else {
        button::primary(t(CONTINUE))
            .on_press_maybe(model.can_submit.then_some(Message::Submit))
            .into()
    };
    modal::card(
        t(CHANGE_YOUR_USERNAME),
        Some(Message::Close),
        content.into(),
        vec![cancel.into(), submit],
        modal::SMALL,
    )
}

/// `.discriminatorInput`: the four-digit tag, 5 rem wide; read-only (`.discriminatorInputDisabled`)
/// with its tooltip unless the account may choose its tag.
fn tag_input<'a>(tag: &TagField) -> Element<'a, Message> {
    let mut input = text_input::synced("0000", &tag.discriminator).width(80.0);
    if tag.editable {
        input = input.on_input(Message::Tag);
    }
    match tag.note {
        Some(note) => {
            crate::widgets::tooltip::tooltip_for(input, note, iced::widget::tooltip::Position::Top)
                .into()
        }
        None => input.into(),
    }
}

/// "Username already taken" (`ConfirmModal`): the taken `name#tag`, that the tag will be
/// rerolled, "Cancel" and "Continue".
pub fn reroll_view<'a>(taken: &str) -> Element<'a, Message> {
    let content = column![
        modal::description(tf!(REROLL_LINE, tag = taken)),
        text(t(REROLL_CANCEL_LINE))
            .size(RULE_SIZE)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    ]
    .spacing(8);
    modal::card(
        t(ALREADY_TAKEN),
        Some(Message::CancelReroll),
        content.into(),
        vec![
            button::secondary(t(CANCEL))
                .on_press(Message::CancelReroll)
                .into(),
            button::primary(t(CONTINUE))
                .on_press(Message::ConfirmReroll)
                .into(),
        ],
        modal::SMALL,
    )
}

/// `.errorBox`: the server's refusal, `--status-danger` on its 12 % tint, above the field.
fn error_box<'a>(error: String) -> Element<'a, Message> {
    let tinted = container(
        text(error)
            .size(ERROR_SIZE)
            .line_height(LineHeight::Absolute(Pixels(ERROR_LINE)))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().status_danger),
            }),
    )
    .width(Fill)
    .padding(ERROR_PADDING)
    .style(|theme: &Theme| {
        let danger = theme.colors().status_danger;
        container::Style {
            background: Some(
                Color {
                    a: danger.a * ERROR_TINT,
                    ..danger
                }
                .into(),
            ),
            border: border::rounded(ERROR_RADIUS).width(1.0).color(danger),
            ..container::Style::default()
        }
    });
    container(tinted)
        .padding(Padding {
            bottom: ERROR_MARGIN,
            ..Padding::ZERO
        })
        .into()
}

/// `.validationBox` with `UsernameValidationRules` in it.
fn rules<'a>(rules: &[RuleState; 2]) -> Element<'a, Message> {
    let list = Column::with_children(rules.iter().map(|rule| rule_row(*rule))).spacing(RULES_GAP);
    container(
        container(list)
            .width(Fill)
            .padding(RULES_PADDING)
            .style(|theme: &Theme| {
                let colors = theme.colors();
                container::Style {
                    background: Some(colors.background_secondary.into()),
                    border: border::rounded(RULES_RADIUS)
                        .width(1.0)
                        .color(colors.background_modifier_accent),
                    ..container::Style::default()
                }
            }),
    )
    .padding(Padding {
        top: RULES_MARGIN - CONTAINER_GAP,
        ..Padding::ZERO
    })
    .into()
}

/// One rule: the check or the X, then its label, both green when met.
fn rule_row<'a>(rule: RuleState) -> Element<'a, Message> {
    let colour = move |theme: &Theme| {
        let colors = theme.colors();
        if rule.valid {
            colors.status_online
        } else {
            colors.text_tertiary
        }
    };
    let icon = svg(icons::svg(if rule.valid {
        IconName::Check
    } else {
        IconName::X
    }))
    .width(RULE_ICON)
    .height(RULE_ICON)
    .style(move |theme: &Theme, _| svg::Style {
        color: Some(colour(theme)),
    });
    let icon = container(icon).padding(Padding {
        top: RULE_ICON_TOP,
        ..Padding::ZERO
    });
    let label = text(t(rule.label))
        .size(RULE_SIZE)
        .line_height(LineHeight::Absolute(Pixels(RULE_LINE)))
        .style(move |theme: &Theme| text::Style {
            color: Some(colour(theme)),
        })
        .width(Fill);
    Row::new().push(icon).push(label).spacing(RULE_GAP).into()
}
