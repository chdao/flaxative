//! A confirmation before something cannot be undone: `ConfirmModal`
//! (`fork:fluxer_app/src/features/app/components/dialogs/ConfirmModal.tsx`), a title, a
//! sentence, "Cancel" and the action's button, red when it destroys something.
//!
//! The soundboard asks it before deleting a sound (#139,
//! `GuildSoundboardTab.tsx`'s `handleDelete`); the entrance-sound library before deleting
//! one of its sounds. Only the action's button does anything.

use flaxative_i18n::{msg, t, tf};
use iced::widget::{Space, column, container, row, text};
use iced::{Center, Fill, Pixels, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::palette;

pub const CANCEL: &str = msg!("Cancel");
pub const DELETE: &str = msg!("Delete");
pub const DELETE_SOUND_TITLE: &str = msg!("Delete sound");

/// `.modal { width: 27.5rem }`-sized card.
const WIDTH: f32 = 440.0;
const PADDING: f32 = 16.0;
const TITLE_SIZE: f32 = 18.0;
const TEXT_SIZE: f32 = 14.0;

/// What the confirmation says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Confirm {
    pub title: String,
    pub body: String,
    /// The action's button.
    pub confirm: String,
    pub cancel: String,
    /// The action's button is red (`primaryVariant="danger"`).
    pub danger: bool,
}

/// The confirmation before a soundboard sound named `name` is deleted.
#[must_use]
pub fn delete_sound(name: &str) -> Confirm {
    Confirm {
        title: t(DELETE_SOUND_TITLE).to_owned(),
        body: tf!(
            msg!("Delete {name}? Members will no longer be able to play it."),
            name = name
        ),
        confirm: t(DELETE).to_owned(),
        cancel: t(CANCEL).to_owned(),
        danger: true,
    }
}

/// The card: `on_confirm` from the action's button, `on_cancel` from "Cancel".
pub fn view<'a, Message: Clone + 'a>(
    dialog: &Confirm,
    on_confirm: Message,
    on_cancel: Message,
) -> Element<'a, Message> {
    let action = crate::widgets::button::primary(&dialog.confirm).on_press(on_confirm);
    let action = if dialog.danger {
        action.style(palette::button::danger)
    } else {
        action
    };
    container(
        column![
            text(dialog.title.clone())
                .size(TITLE_SIZE)
                .line_height(Pixels(24.0))
                .font(FONT_SANS_SEMIBOLD),
            text(dialog.body.clone())
                .size(TEXT_SIZE)
                .style(palette::text::muted),
            row![
                Space::new().width(Fill),
                crate::widgets::button::secondary(&dialog.cancel).on_press(on_cancel),
                action,
            ]
            .spacing(8)
            .align_y(Center),
        ]
        .spacing(16),
    )
    .width(WIDTH)
    .padding(PADDING)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_tertiary.into()),
            text_color: Some(colors.text_primary),
            border: border::rounded(8.0)
                .width(1.0)
                .color(colors.background_modifier_accent),
            ..container::Style::default()
        }
    })
    .into()
}
