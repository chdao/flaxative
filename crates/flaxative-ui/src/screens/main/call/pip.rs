//! In-window picture-in-picture: while a stream is watched and another channel is open, a
//! floating 16:9 card in the bottom-right corner keeps it on screen (spec §10 "In-window
//! picture-in-picture"; `fork:fluxer_app/src/features/voice/components/{PiPOverlay.{tsx,module.css},pip_overlay/{PiPHeader,PiPFooter,PiPOverlayContextMenu}.tsx}`,
//! `features/ui/state/PiP.ts`, `pip_overlay/shared.ts`).
//!
//! ```text
//! +--------------------------------+
//! | <- Hangout                 [<>] |   "Back to call" (the call's channel), "Enter fullscreen"
//! |          the stream            |
//! | ada                     (o) 2  |   the streamer, who watches
//! +--------------------------------+
//! ```
//!
//! [`model`] decides whether it shows; [`over`] draws it over the main screen with its
//! context menu, whose one item turns the overlay off ("Disable screen share
//! picture-in-picture popouts", the setting `disable_pip_popout`). The original asks to
//! confirm that in a dialog first. The card can be dragged and snaps to the nearest corner
//! of the window when let go, which is remembered (`pip_corner`, #934;
//! [`floating`](crate::widgets::floating)); it is not resized. Its screen-share variant has
//! no disconnect button, as the original's (`PiPFooter`: `!isScreenShare`). The expand
//! button is not the original's: it opens the call with this stream in fullscreen, with the
//! wording and icon of the call's own fullscreen button (#934).

use flaxative_core::voice::{PipCorner, VoiceConnection, VoiceSettingChange};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use flaxative_video::FrameBus;
use fluxer_proto::Snowflake;
use fluxer_proto::stream::StreamKey;
use iced::widget::text::Wrapping;
use iced::widget::{Column, Row, Space, Stack, button, container, hover, responsive, svg, text};
use iced::{Bottom, Center, Color, Fill, Padding, Point, Size, border, gradient};

use super::corner_controls::ENTER_FULLSCREEN;
use super::stream_tile::{self, StreamTileModel};
use super::{State, VOICE_SURFACE_2, VOICE_TEXT_MUTED, VOICE_TEXT_STRONG};
use crate::Element;
use crate::screens::main::screenshare;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::context_menu::{self, Item, Menu};
use crate::widgets::floating::floating;
use crate::widgets::video::{Fit, video};

/// `BACK_TO_CALL_DESCRIPTOR`: what the header's button does (its label is the channel's
/// name).
pub const BACK_TO_CALL: &str = msg!("Back to call");
/// `DISABLE_SCREEN_SHARE_PIP_DESCRIPTOR`.
pub const DISABLE_POPOUTS: &str = msg!("Disable screen share picture-in-picture popouts");

/// `PIP_DEFAULT_WIDTH`, 16:9; at least 240 px, at most 70 % of the window.
const WIDTH: f32 = 320.0;
const MIN_WIDTH: f32 = 240.0;
const MAX_WINDOW_SHARE: f32 = 0.7;
const ASPECT: f32 = 16.0 / 9.0;
/// `.container { border-radius: 0.75rem }`.
const RADIUS: f32 = 12.0;
/// `.headerGradient`, `.footerGradient`: `height: 3rem`, `padding: 0.5rem 1.25rem`.
const GRADIENT_HEIGHT: f32 = 48.0;
const GRADIENT_PADDING: Padding = Padding {
    top: 8.0,
    right: 20.0,
    bottom: 8.0,
    left: 20.0,
};
/// `--voice-overlay-strong`.
const OVERLAY_STRONG: Color = palette::voice_call::OVERLAY_STRONG;
/// `.returnToCallLabel { font-size: 0.8125rem; font-weight: 600 }`, `.returnToCallIcon`
/// 0.875 rem, `gap: 0.375rem`.
const BACK_TEXT: f32 = 13.0;
const BACK_ICON: f32 = 14.0;
const BACK_GAP: f32 = 6.0;
/// `.streamerName`, `.spectatorBadge`: 0.75 rem, 500; `.spectatorIcon` 0.875 rem,
/// `gap: 0.1875rem`.
const FOOTER_TEXT: f32 = 12.0;
const FOOTER_ICON: f32 = 14.0;
const FOOTER_GAP: f32 = 3.0;
/// The expand button: a square as tall as the back button's line plus its padding, with
/// the 1 rem icon of the header icons, on a faint hover background.
const EXPAND: f32 = 24.0;
const EXPAND_ICON: f32 = 16.0;
const EXPAND_RADIUS: f32 = 6.0;
const EXPAND_HOVER: Color = palette::on_dark(0.16);

/// What the user did on the overlay.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The header's button: open the call's channel.
    BackToCall(Snowflake),
    /// The expand button: open the call's channel with this stream focused, in
    /// fullscreen.
    Expand {
        channel_id: Snowflake,
        key: StreamKey,
    },
    /// The card was dragged and dropped in this corner.
    Moved(PipCorner),
    /// A right-click at this point (window coordinates): open the menu.
    OpenMenu(Point),
    /// A click outside the open menu.
    CloseMenu,
    /// The menu's item: no more overlays.
    DisablePopouts,
    /// The info mark of the stream (#1166).
    Details(super::stream_details::Message),
}

impl Message {
    /// The store's word for this message; `None` for the menu, which is view state.
    #[must_use]
    pub fn into_action(self) -> Option<UserAction> {
        match self {
            Self::BackToCall(channel_id) => Some(UserAction::SelectChannel(channel_id)),
            Self::DisablePopouts => Some(UserAction::SetVoiceSetting(
                VoiceSettingChange::DisablePipPopout(true),
            )),
            Self::Moved(corner) => Some(UserAction::SetVoiceSetting(
                VoiceSettingChange::PipCorner(corner),
            )),
            // The screen does more than the store's word ([`super::super::update`]).
            Self::Expand { channel_id, .. } => Some(UserAction::SelectChannel(channel_id)),
            Self::OpenMenu(_) | Self::CloseMenu | Self::Details(_) => None,
        }
    }
}

/// The overlay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PipModel {
    /// The call's channel, which "Back to call" opens.
    pub channel_id: Snowflake,
    pub channel_name: String,
    /// The call is in a guild channel, whose name may hold a custom emoji (a DM's shows a
    /// token as text).
    pub guild_channel: bool,
    /// The watched stream, as its tile in the call shows it.
    pub stream: StreamTileModel,
    /// The corner the card sits in (`pip_corner`).
    pub corner: PipCorner,
}

/// The channel of the call the user is in, unless the connection failed.
#[must_use]
pub fn call_channel(app: &App) -> Option<Snowflake> {
    let connection = &app.voice.connection;
    if matches!(connection, VoiceConnection::Failed { .. }) {
        return None;
    }
    connection.target().map(|target| target.channel_id)
}

/// The overlay while a stream of the call is watched and another channel is open, unless
/// `disable_pip_popout`. It shows the focused stream, or the one watched last.
#[must_use]
pub fn model(app: &App, state: &State) -> Option<PipModel> {
    if app.machine.voice.settings.video.disable_pip_popout {
        return None;
    }
    let channel_id = call_channel(app)?;
    if app.ui.selected_channel == Some(channel_id) {
        return None;
    }
    let watching = &app.voice.streams.watching;
    let key = state
        .focus
        .as_ref()
        .filter(|key| watching.contains(key))
        .or_else(|| watching.last())?;
    let stream = stream_tile::model(app, channel_id)
        .into_iter()
        .find(|tile| tile.key == *key)?;
    Some(PipModel {
        channel_id,
        channel_name: app
            .channels
            .by_id
            .get(&channel_id)
            .and_then(|channel| channel.name.clone())
            .unwrap_or_default(),
        guild_channel: app
            .channels
            .by_id
            .get(&channel_id)
            .is_some_and(|channel| channel.guild_id.is_some()),
        stream,
        corner: app.machine.voice.settings.video.pip_corner,
    })
}

/// The card's size in a window of `window`.
#[must_use]
pub fn size(window: Size) -> Size {
    let width = if window.width.is_finite() {
        WIDTH.min(MAX_WINDOW_SHARE * window.width).max(MIN_WIDTH)
    } else {
        WIDTH
    };
    Size::new(width, width / ASPECT)
}

/// The card, `size` large: the stream, and while the pointer is on it "Back to call" over
/// the top and the streamer and the spectators over the bottom. A right-click opens the
/// menu.
pub fn card<'a>(pip: &PipModel, bus: &'a FrameBus, size: Size) -> Element<'a, Message> {
    card_with(pip, bus, size, None)
}

/// [`card`] with the channel name's emoji drawn as images from `images` (#655).
pub fn card_with<'a>(
    pip: &PipModel,
    bus: &'a FrameBus,
    size: Size,
    images: Option<&crate::widgets::emoji::EmojiImages<'_>>,
) -> Element<'a, Message> {
    let picture: Element<'a, Message> = match &pip.stream.video {
        Some(key) => video(bus, key.clone(), Fit::Contain).into(),
        None => Space::new().width(Fill).height(Fill).into(),
    };
    let base = container(picture)
        .width(size.width)
        .height(size.height)
        .clip(true)
        .style(|_theme: &Theme| container::Style {
            background: Some(VOICE_SURFACE_2.into()),
            border: border::rounded(RADIUS),
            ..container::Style::default()
        });
    let back = button(
        Row::new()
            .spacing(BACK_GAP)
            .align_y(Center)
            .push(glyph(IconName::ArrowLeft, BACK_ICON, VOICE_TEXT_STRONG))
            .push(
                crate::widgets::emoji_text::name_of(&pip.channel_name, images, pip.guild_channel)
                    .size(BACK_TEXT)
                    .line_height(BACK_TEXT * 1.2)
                    .font(FONT_SANS_SEMIBOLD)
                    .width(iced::Length::Shrink)
                    .style(|_: &Theme| iced::widget::text::Style {
                        color: Some(VOICE_TEXT_STRONG),
                    }),
            ),
    )
    .padding(0)
    .on_press(Message::BackToCall(pip.channel_id))
    .style(|_theme: &Theme, _status| button::Style {
        text_color: VOICE_TEXT_STRONG,
        ..button::Style::default()
    });
    let expand = button(
        container(glyph(IconName::CornersOut, EXPAND_ICON, VOICE_TEXT_STRONG)).center(EXPAND),
    )
    .padding(0)
    .on_press(Message::Expand {
        channel_id: pip.channel_id,
        key: pip.stream.key.clone(),
    })
    .style(|_theme: &Theme, status| button::Style {
        background: matches!(status, button::Status::Hovered | button::Status::Pressed)
            .then(|| EXPAND_HOVER.into()),
        border: border::rounded(EXPAND_RADIUS),
        text_color: VOICE_TEXT_STRONG,
        ..button::Style::default()
    });
    let header = container(
        Row::new()
            .align_y(Center)
            .push(
                container(crate::widgets::tooltip::tooltip_for(
                    back,
                    t(BACK_TO_CALL),
                    iced::widget::tooltip::Position::Bottom,
                ))
                .width(Fill),
            )
            .push(crate::widgets::tooltip::tooltip_for(
                expand,
                t(ENTER_FULLSCREEN),
                iced::widget::tooltip::Position::Bottom,
            )),
    )
    .width(Fill)
    .height(GRADIENT_HEIGHT)
    .padding(GRADIENT_PADDING)
    .style(|_theme: &Theme| shade(std::f32::consts::PI));
    let viewers = pip.stream.spectators.len();
    let footer = container(
        Row::new()
            .spacing(8)
            .align_y(Center)
            .push(
                container(
                    text(pip.stream.name.clone())
                        .size(FOOTER_TEXT)
                        .font(FONT_SANS_MEDIUM)
                        .wrapping(Wrapping::None)
                        .color(VOICE_TEXT_STRONG),
                )
                .width(Fill),
            )
            .push(
                pip.stream
                    .details
                    .as_ref()
                    .map(|target| super::stream_details::mark(target, Message::Details)),
            )
            .push((viewers > 0).then(|| {
                Row::new()
                    .spacing(FOOTER_GAP)
                    .align_y(Center)
                    .push(glyph(IconName::Eye, FOOTER_ICON, VOICE_TEXT_MUTED))
                    .push(
                        text(viewers.to_string())
                            .size(FOOTER_TEXT)
                            .font(FONT_SANS_MEDIUM)
                            .color(VOICE_TEXT_MUTED),
                    )
            })),
    )
    .width(Fill)
    .height(GRADIENT_HEIGHT)
    .padding(GRADIENT_PADDING)
    .align_y(Bottom)
    .style(|_theme: &Theme| shade(0.0));
    let chrome = Column::new()
        .width(size.width)
        .height(size.height)
        .push(header)
        .push(Space::new().height(Fill))
        .push(footer);
    // The chrome shows on hover, and stays while the stream's details are open (#1166).
    let content: Element<'a, Message> = if pip.stream.details_open {
        Stack::new().push(base).push(chrome).into()
    } else {
        hover(base, chrome)
    };
    let card = container(content)
        .width(size.width)
        .height(size.height)
        .style(|_theme: &Theme| container::Style {
            shadow: iced::Shadow {
                color: palette::shadow(0.5),
                offset: iced::Vector::new(0.0, 8.0),
                blur_radius: 32.0,
            },
            border: border::rounded(RADIUS),
            ..container::Style::default()
        });
    screenshare::on_right_press(card, Message::OpenMenu)
}

/// `screen` with the overlay of `pip` in its corner, which it can be dragged from, and its
/// menu while it is open at `menu`.
pub fn over<'a, M: Clone + 'a>(
    screen: Element<'a, M>,
    pip: &PipModel,
    menu: Option<Point>,
    bus: &'a FrameBus,
    images: Option<crate::widgets::emoji::EmojiImages<'a>>,
    map: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let pip = pip.clone();
    let on_card = map.clone();
    let placed = responsive(move |window| {
        let on_drop = on_card.clone();
        floating(
            card_with(&pip, bus, size(window), images.as_ref()).map(on_card.clone()),
            pip.corner,
            move |corner| on_drop(Message::Moved(corner)),
        )
    });
    let screen: Element<'a, M> = Stack::new().push(screen).push(placed).into();
    match menu {
        Some(anchor) => context_menu::view(
            screen,
            Menu {
                items: vec![Item::Action {
                    label: t(DISABLE_POPOUTS).to_owned(),
                    on_press: map(Message::DisablePopouts),
                    danger: false,
                    hint: None,
                    disabled: false,
                    icon: None,
                }],
                anchor,
                open_submenu: None,
                on_submenu: Box::new({
                    let map = map.clone();
                    move |_| map(Message::CloseMenu)
                }),
                on_close: map(Message::CloseMenu),
            },
        ),
        // The menu's layer, a stack open or not (#552).
        None => crate::widgets::covered::alone(screen),
    }
}

/// `.headerGradient` / `.footerGradient`: `--voice-overlay-strong` fading out towards the
/// middle; `angle` π from the top, 0 from the bottom.
fn shade(angle: f32) -> container::Style {
    container::Style {
        background: Some(
            gradient::Linear::new(angle)
                .add_stop(0.0, OVERLAY_STRONG)
                .add_stop(1.0, Color::TRANSPARENT)
                .into(),
        ),
        border: border::rounded(RADIUS),
        ..container::Style::default()
    }
}

fn glyph<'a>(name: IconName, size: f32, color: Color) -> Element<'a, Message> {
    svg(icons::svg(name))
        .width(size)
        .height(size)
        .style(move |_theme: &Theme, _| svg::Style { color: Some(color) })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_and_back_are_store_words_or_view_state() {
        assert!(Message::OpenMenu(Point::ORIGIN).into_action().is_none());
        assert!(Message::CloseMenu.into_action().is_none());
        assert!(matches!(
            Message::DisablePopouts.into_action(),
            Some(UserAction::SetVoiceSetting(
                VoiceSettingChange::DisablePipPopout(true)
            ))
        ));
    }
}
