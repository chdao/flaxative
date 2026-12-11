//! "Set your status" (`fork:fluxer_app/src/features/user/components/modals/CustomStatusModal.{tsx,module.css}`,
//! `feat/user/hooks/useCustomStatusDraft.tsx`; Daily use 32, spec §3.3): the text field
//! ("What's happening?", 128 characters with its `n/128` counter above it) with the emoji
//! button at its start ("Choose an emoji", or "Change emoji" over the chosen emoji) and, while
//! the draft has something, the X that clears it ("Clear custom status"); the footer's
//! "Clear after" select ("Don't clear", "15 minutes (today at 6:15 PM)", … "3 days (…)";
//! 24 hours for a new status) and "Update my status".
//!
//! The draft is this view's ([`Form`]); the ends of "Clear after" are counted when it opens
//! (`mountedAt`). The emoji button opens the expression picker's emoji tab in its pick-one
//! mode, which hands the emoji back here ([`pick`]). "Update my status" sends
//! `UserAction::SetCustomStatus` with the draft (`None` when it is empty: `buildDraftStatus`)
//! and closes the modal; the store shows it at once and undoes it if the write fails. The
//! profile preview above the field is left out.

use flaxative_core::chat::EmojiRef;
use flaxative_core::presence::ClearAfterOption;
use flaxative_core::{App, CustomStatusDraft, StatusDuration, UserAction};
use flaxative_i18n::{msg, t};
use iced::widget::{button as iced_button, column, container, pick_list, stack, svg, text};
use iced::{Center, Fill, Padding, Pixels, Rectangle, Right};
use std::fmt;

use crate::Element;
use crate::theme::Theme;
use crate::theme::icons::{self, IconName};
use crate::widgets::emoji::EmojiImages;
use crate::widgets::{button, modal, popout, text_input};

/// `SET_YOUR_STATUS_DESCRIPTOR`.
pub const TITLE: &str = msg!("Set your status");
/// `WHAT_S_HAPPENING_DESCRIPTOR`.
pub const PLACEHOLDER: &str = msg!("What's happening?");
/// `CHOOSE_AN_EMOJI_DESCRIPTOR`, `CHANGE_EMOJI_DESCRIPTOR`: the emoji button.
pub const CHOOSE_EMOJI: &str = msg!("Choose an emoji");
pub const CHANGE_EMOJI: &str = msg!("Change emoji");
/// `CLEAR_CUSTOM_STATUS_DESCRIPTOR`: the X.
pub const CLEAR: &str = msg!("Clear custom status");
/// The select's label.
pub const CLEAR_AFTER: &str = msg!("Clear after");
/// The footer's button.
pub const SUBMIT: &str = msg!("Update my status");
/// `maxLength={128}`.
pub const MAX_CHARS: usize = 128;

/// `.modalRoot { width: min(var(--custom-status-modal-width), 90vw) }`: the profile card
/// (18.75 rem and its borders), 2 rem of padding and two 3.75 rem gutters.
pub const WIDTH: f32 = 305.0 + 32.0 + 2.0 * 60.0;
/// `.emojiTriggerButton { width: 2rem }`, `.emojiPreviewImage { 1.375rem }`, the 22 px Smiley.
const EMOJI_BUTTON: f32 = 32.0;
const EMOJI_GLYPH: f32 = 22.0;
/// `.clearButtonIcon { width: 2rem }` around the 16 px bold X.
const CLEAR_BUTTON: f32 = 32.0;
const CLEAR_ICON: f32 = 16.0;
/// The input's own padding beside the two buttons.
const SIDE: f32 = 4.0;
/// `.characterCount`, `.expirationLabel { font-size: 0.75rem }`.
const SMALL_SIZE: f32 = 12.0;
const SMALL_LINE_HEIGHT: f32 = 16.0;
/// `.statusInputWrapper { gap: 0.35rem }`, `.expirationSelectWrapper { gap: 0.375rem }`.
const GAP: f32 = 6.0;
/// `.footer { gap: 0.75rem }`.
const FOOTER_GAP: f32 = 12.0;
/// The input: 1.25 rem of text in 0.625 rem of padding above and below.
const INPUT_HEIGHT: f32 = text_input::LINE_HEIGHT + 20.0;
/// `.layout.footer { padding: 1rem }`: the footer's distance from the content.
const PADDING: f32 = 16.0;

/// The modal's draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub text: String,
    pub emoji: Option<EmojiRef>,
    /// "Clear after"; `None` is "Don't clear".
    pub clear_after: Option<StatusDuration>,
    /// The select's choices, with their ends counted when the modal opened.
    options: Vec<ClearAfterOption>,
}

impl Form {
    /// The modal as it opens: the current custom status, and the "Clear after" its end fits
    /// (24 hours for a new one).
    #[must_use]
    pub fn open(app: &App) -> Self {
        let modal = flaxative_core::selectors::custom_status_modal(app);
        Self {
            text: modal.text.chars().take(MAX_CHARS).collect(),
            emoji: modal.emoji,
            clear_after: modal.selected,
            options: modal.clear_after,
        }
    }

    /// The draft has something to save (`draftStatus` is not null).
    #[must_use]
    pub fn has_draft(&self) -> bool {
        !self.text.trim().is_empty() || self.emoji.is_some()
    }
}

/// An emoji picked in the expression picker's pick-one mode: the draft's emoji now
/// (`handleEmojiSelect`).
pub fn pick(form: &mut Option<Form>, emoji: EmojiRef) {
    if let Some(form) = form {
        form.emoji = Some(emoji);
    }
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomStatusModel {
    pub title: String,
    pub placeholder: String,
    pub text: String,
    /// `{statusText.length}/128`.
    pub counter: String,
    pub emoji: Option<EmojiRef>,
    /// What the emoji button says it does.
    pub emoji_label: &'static str,
    /// The X shows (the draft has something).
    pub clear: bool,
    pub clear_after_label: String,
    pub options: Vec<ClearAfterOption>,
    pub selected: Option<StatusDuration>,
    pub submit: String,
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    Input(String),
    /// The emoji button, at these bounds (window coordinates): open the picker beside it.
    Emoji(Rectangle),
    /// The X: the draft is emptied (`handleClearDraft`).
    Clear,
    ClearAfter(Option<StatusDuration>),
    /// "Update my status", or Enter in the field.
    Submit,
    /// The header's X, Escape, the backdrop.
    Close,
}

/// What the modal of `form` shows.
#[must_use]
pub fn model(_app: &App, form: &Form) -> CustomStatusModel {
    CustomStatusModel {
        title: t(TITLE).to_owned(),
        placeholder: t(PLACEHOLDER).to_owned(),
        text: form.text.clone(),
        counter: format!("{}/{MAX_CHARS}", form.text.chars().count()),
        emoji: form.emoji.clone(),
        emoji_label: t(if form.emoji.is_some() {
            CHANGE_EMOJI
        } else {
            CHOOSE_EMOJI
        }),
        clear: form.has_draft(),
        clear_after_label: t(CLEAR_AFTER).to_owned(),
        options: form.options.clone(),
        selected: form.clear_after,
        submit: t(SUBMIT).to_owned(),
    }
}

/// What applying a message asks of the screen besides the store.
#[derive(Debug, Default)]
pub struct Outcome {
    pub actions: Vec<UserAction>,
    /// Open the expression picker's emoji tab in its pick-one mode beside this button.
    pub pick_emoji: Option<Rectangle>,
}

/// Applies `message` to the open modal.
pub fn update(form: &mut Option<Form>, message: Message) -> Outcome {
    let Some(open) = form.as_mut() else {
        return Outcome::default();
    };
    match message {
        Message::Input(input) => {
            // `event.target.value.slice(0, 128)`.
            open.text = input.chars().take(MAX_CHARS).collect();
        }
        Message::Emoji(anchor) => {
            return Outcome {
                actions: Vec::new(),
                pick_emoji: Some(anchor),
            };
        }
        Message::Clear => {
            open.text.clear();
            open.emoji = None;
        }
        Message::ClearAfter(duration) => open.clear_after = duration,
        Message::Close => *form = None,
        Message::Submit => {
            let draft = open.has_draft().then(|| CustomStatusDraft {
                text: open.text.trim().to_owned(),
                emoji: open.emoji.clone(),
                clear_after: open.clear_after,
            });
            *form = None;
            return Outcome {
                actions: vec![UserAction::SetCustomStatus(draft)],
                pick_emoji: None,
            };
        }
    }
    Outcome::default()
}

/// A "Clear after" choice as the select lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Choice(ClearAfterOption);

impl fmt::Display for Choice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.label)
    }
}

/// `base` with the modal of `model` over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &CustomStatusModel,
    images: Option<EmojiImages<'_>>,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Close);
    modal::over(base, view(model, images).map(wrap), close)
}

/// The card: `Modal.Root size="medium"`.
pub fn view<'a>(
    model: &CustomStatusModel,
    images: Option<EmojiImages<'_>>,
) -> Element<'a, Message> {
    let counter = container(
        text(model.counter.clone())
            .size(SMALL_SIZE)
            .line_height(Pixels(SMALL_LINE_HEIGHT))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .width(Fill)
    .align_x(Right);
    let input = text_input::input(&model.placeholder, &model.text)
        .on_input(Message::Input)
        .on_submit(Message::Submit)
        .padding(Padding {
            top: 10.0,
            bottom: 10.0,
            left: SIDE + EMOJI_BUTTON + 8.0,
            right: SIDE + CLEAR_BUTTON + 8.0,
        });
    let glyph: Element<'a, Message> = match &model.emoji {
        Some(emoji) => super::super::status_popout::emoji_glyph(emoji, EMOJI_GLYPH, images),
        None => svg(icons::svg(IconName::Smiley))
            .width(EMOJI_GLYPH)
            .height(EMOJI_GLYPH)
            .style(|theme: &Theme, status| svg::Style {
                color: Some(if matches!(status, svg::Status::Hovered) {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_primary_muted
                }),
            })
            .into(),
    };
    let emoji_button = popout::trigger(
        container(glyph)
            .center(EMOJI_BUTTON)
            .style(|_: &Theme| container::Style {
                border: iced::border::rounded(EMOJI_BUTTON / 2.0),
                ..container::Style::default()
            }),
        Message::Emoji,
    );
    let emoji_button = crate::widgets::tooltip::tooltip_for(
        emoji_button,
        model.emoji_label,
        iced::widget::tooltip::Position::Top,
    );
    let mut field = stack![
        input,
        container(emoji_button)
            .height(INPUT_HEIGHT)
            .center_y(INPUT_HEIGHT)
            .padding(Padding {
                left: SIDE,
                ..Padding::ZERO
            }),
    ];
    if model.clear {
        let clear = iced_button(
            container(
                svg(icons::svg(IconName::X))
                    .width(CLEAR_ICON)
                    .height(CLEAR_ICON)
                    .style(|theme: &Theme, status| svg::Style {
                        color: Some(if matches!(status, svg::Status::Hovered) {
                            theme.colors().text_primary
                        } else {
                            theme.colors().text_primary_muted
                        }),
                    }),
            )
            .center(CLEAR_BUTTON),
        )
        .padding(0)
        .on_press(Message::Clear)
        .style(|theme: &Theme, status| iced_button::Style {
            background: matches!(
                status,
                iced_button::Status::Hovered | iced_button::Status::Pressed
            )
            .then(|| theme.colors().background_modifier_hover.into()),
            border: iced::border::rounded(CLEAR_BUTTON / 2.0),
            ..iced_button::Style::default()
        });
        field = field.push(
            container(crate::widgets::tooltip::tooltip_for(
                clear,
                t(CLEAR),
                iced::widget::tooltip::Position::Top,
            ))
            .width(Fill)
            .height(INPUT_HEIGHT)
            .align_x(Right)
            .center_y(INPUT_HEIGHT)
            .padding(Padding {
                right: SIDE,
                ..Padding::ZERO
            }),
        );
    }
    let content = column![counter, field].spacing(GAP);

    let choices: Vec<Choice> = model.options.iter().cloned().map(Choice).collect();
    let current = choices
        .iter()
        .find(|choice| choice.0.duration == model.selected)
        .cloned();
    let select = pick_list(choices, current, |choice: Choice| {
        Message::ClearAfter(choice.0.duration)
    })
    .text_size(text_input::TEXT_SIZE)
    .padding([10, 12])
    .width(Fill);
    let expiration = column![
        text(model.clear_after_label.clone())
            .size(SMALL_SIZE)
            .line_height(Pixels(SMALL_LINE_HEIGHT))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            }),
        select,
    ]
    .spacing(GAP);
    let submit = button::primary(&model.submit)
        .width(Fill)
        .on_press(Message::Submit);
    // The footer's select and button stretch across (`stretchButtons`), under the field.
    let footer = column![expiration, submit]
        .spacing(FOOTER_GAP)
        .align_x(Center);
    let body = column![
        content,
        container(footer).padding(Padding {
            top: PADDING,
            ..Padding::ZERO
        })
    ];
    modal::card(
        &model.title,
        Some(Message::Close),
        body.into(),
        Vec::new(),
        WIDTH,
    )
}
