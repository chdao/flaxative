//! The composer's buttons (`textarea/TextareaButtons.tsx`, `TextareaButton.module.css`): the
//! plus button on the left and GIFs, Media, Stickers, Emojis and Send on the right, 2 rem
//! square with 1.375 rem icons, `--text-primary-muted` until hovered, each with its tooltip.
//! Which of them show follows the input-button settings (`Accessibility.show*Button`).

use flaxative_core::chat::{ChatSettingChange, ChatSettings};
use flaxative_i18n::{msg, t};
use iced::Rectangle;
use iced::widget::tooltip::Position;
use iced::widget::{button, container, svg};

use crate::Element;
use crate::theme::Theme;
use crate::theme::icons::{self, IconName};
use crate::widgets::{popout, tooltip::tooltip_for};

/// `--textarea-button-height`.
pub const SIZE: f32 = 32.0;
/// `--textarea-button-icon-size`.
pub const ICON_SIZE: f32 = 22.0;
/// `--composer-action-gap`.
pub const GAP: f32 = 4.0;
/// `.sideButtonPadding`: `(--message-avatar-size − --textarea-button-height) / 2`.
pub const SIDE_PADDING: f32 = 4.0;

/// The buttons on the right of the text box, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InputButton {
    Gifs,
    Media,
    Stickers,
    Emojis,
    Send,
}

impl InputButton {
    /// Every button, in order.
    pub const ALL: [Self; 5] = [
        Self::Gifs,
        Self::Media,
        Self::Stickers,
        Self::Emojis,
        Self::Send,
    ];

    /// The tooltip and accessible name: source text, drawn translated.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Gifs => msg!("GIFs"),
            Self::Media => msg!("Media"),
            Self::Stickers => msg!("Stickers"),
            Self::Emojis => msg!("Emojis"),
            Self::Send => msg!("Send message"),
        }
    }

    /// The label of its switch in the plus menu's "Customize" submenu: source text, drawn
    /// translated.
    #[must_use]
    pub const fn customize_label(self) -> &'static str {
        match self {
            Self::Gifs => msg!("Show GIFs button"),
            Self::Media => msg!("Show media button"),
            Self::Stickers => msg!("Show stickers button"),
            Self::Emojis => msg!("Show emoji button"),
            Self::Send => msg!("Show send button"),
        }
    }

    #[must_use]
    pub const fn icon(self) -> IconName {
        match self {
            Self::Gifs => IconName::Gif,
            Self::Media => IconName::ImageSquare,
            Self::Stickers => IconName::Sticker,
            Self::Emojis => IconName::Smiley,
            Self::Send => IconName::PaperPlaneRight,
        }
    }

    /// Whether the setting shows it.
    #[must_use]
    pub const fn shown(self, settings: &ChatSettings) -> bool {
        match self {
            Self::Gifs => settings.show_gif_button,
            Self::Media => settings.show_memes_button,
            Self::Stickers => settings.show_stickers_button,
            Self::Emojis => settings.show_emoji_button,
            Self::Send => settings.show_send_button,
        }
    }

    /// The setting change that shows (`true`) or hides it.
    #[must_use]
    pub const fn setting(self, show: bool) -> ChatSettingChange {
        match self {
            Self::Gifs => ChatSettingChange::ShowGifButton(show),
            Self::Media => ChatSettingChange::ShowMemesButton(show),
            Self::Stickers => ChatSettingChange::ShowStickersButton(show),
            Self::Emojis => ChatSettingChange::ShowEmojiButton(show),
            Self::Send => ChatSettingChange::ShowSendButton(show),
        }
    }
}

/// The buttons `settings` show; none when the user cannot send here (`if (disabled) return
/// null`).
#[must_use]
pub fn shown(settings: &ChatSettings, can_send: bool) -> Vec<InputButton> {
    if !can_send {
        return Vec::new();
    }
    InputButton::ALL
        .into_iter()
        .filter(|button| button.shown(settings))
        .collect()
}

/// A 2 rem icon button with `label` as its tooltip; `on_press` `None` is disabled
/// (`opacity: 0.7`).
pub fn icon_button<'a, Message: Clone + 'a>(
    icon: IconName,
    label: &str,
    on_press: Option<Message>,
    selected: bool,
) -> Element<'a, Message> {
    let disabled = on_press.is_none();
    styled_button(icon, label, on_press, selected, disabled)
}

fn styled_button<'a, Message: Clone + 'a>(
    icon: IconName,
    label: &str,
    on_press: Option<Message>,
    selected: bool,
    disabled: bool,
) -> Element<'a, Message> {
    let glyph = svg(icons::svg(icon))
        .width(ICON_SIZE)
        .height(ICON_SIZE)
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let color = if selected || matches!(status, svg::Status::Hovered) && !disabled {
                colors.text_primary
            } else if disabled {
                colors.text_primary_muted.scale_alpha(0.7)
            } else {
                colors.text_primary_muted
            };
            svg::Style { color: Some(color) }
        });
    let button = button(container(glyph).center(SIZE))
        .width(SIZE)
        .height(SIZE)
        .padding(0)
        .on_press_maybe(on_press)
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: (selected || hovered).then(|| colors.background_modifier_hover.into()),
                border: iced::border::rounded(theme.tokens().radii.md),
                ..button::Style::default()
            }
        });
    tooltip_for(button, label, Position::Top).into()
}

/// A button that opens the expression picker (GIFs, Media, Stickers, Emojis): a click reports
/// its bounds, which the picker opens above (`useTextareaExpressionPicker.tsx`); `selected`
/// while the picker shows its tab (`TextareaButton`'s `isSelected`).
pub fn expression_button<'a, Message: Clone + 'a>(
    button: InputButton,
    selected: bool,
    on_press: impl Fn(Rectangle) -> Message + 'a,
) -> Element<'a, Message> {
    // As for the plus button, the trigger takes the click.
    let glyph = styled_button(
        button.icon(),
        t(button.label()),
        None::<Message>,
        selected,
        false,
    );
    popout::trigger(glyph, on_press)
}

/// The plus button that opens the file dialog at once (the thread create pane's starter
/// composer, which has no plus menu here, #392): "Upload file".
pub fn upload<'a, Message: Clone + 'a>(on_press: Message) -> Element<'a, Message> {
    styled_button(
        IconName::PlusFill,
        super::plus_menu::PlusItem::UploadFile.label(),
        Some(on_press),
        false,
        false,
    )
}

/// The plus button: a click reports its bounds (the plus menu opens above it).
pub fn plus<'a, Message: Clone + 'a>(
    enabled: bool,
    on_press: impl Fn(Rectangle) -> Message + 'a,
) -> Element<'a, Message> {
    // The trigger takes the click, so the button under it has no action of its own; it
    // only looks disabled when the plus button is.
    let glyph = styled_button(IconName::PlusFill, "", None::<Message>, false, !enabled);
    if enabled {
        popout::trigger(glyph, on_press)
    } else {
        glyph
    }
}
