//! Who watches a stream: the control pill's "{n} watching" slot and the popout it opens
//! (`fork:fluxer_app/src/features/voice/components/StreamSpectatorsPopout.{tsx,module.css}`,
//! the pill slot of `VoiceCallView.module.css` `.tileControlPillViewerSlot`).
//!
//! The popout opens once the pointer has rested on the slot for [`OPEN_DELAY`] and closes
//! [`CLOSE_DELAY`] after the pointer has left both the slot and the popout (`useHover` with
//! `delay: {open: 200, close: 500}`), so the pointer can cross the 8 px gap into it. Its
//! place is decided when it opens (`bottom-start`, `offset(8)`, `flip()`, `shift({padding:
//! 8})`, [`place`]) and does not follow the slot afterwards; above or below, it never covers
//! the slot that opened it. Which popout is open is view state ([`State`], in `Local`), drawn
//! over the main screen by [`over`] (Daily use 38); a click on a row opens that spectator's
//! profile popout next to the row, or with Shift alone mentions them, and closes the list.
//! The rows show each spectator's name and device; the avatars, the voice state icons and
//! the row's context menu are not drawn here yet.

use std::time::Duration;

use flaxative_core::UserAction;
use fluxer_proto::stream::{StreamKey, StreamScope};
use iced::{Point, Rectangle, Size};

use crate::screens::main::stream_hover::{hover_target, placed};
use crate::widgets::popout;

use flaxative_core::selectors::Spectator;
use flaxative_i18n::{msg, tf};
use iced::widget::text::Wrapping;
use iced::widget::{Column, Row, container, scrollable, space, stack, svg, text};
use iced::{Center, Fill, Length, Padding, Pixels, Shadow, Vector, border};

use super::{Message as CallMessage, VOICE_TEXT_STRONG};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::palette;

/// `SPECTATORS_WITH_COUNT_DESCRIPTOR`.
#[must_use]
pub fn title(count: usize) -> String {
    tf!(msg!("Spectators - {count}"), count = count)
}

/// `WATCHING_DESCRIPTOR`: the slot's label for screen readers, and its tooltip here.
#[must_use]
pub fn watching(count: usize) -> String {
    tf!(
        msg!("{length, plural, one {# watching} other {# watching}}"),
        length = count
    )
}

/// `.card`: `width: 13.75rem`, `max-height: 20rem`, `border-radius: 0.25rem`.
pub const CARD_WIDTH: f32 = 220.0;
pub const CARD_MAX_HEIGHT: f32 = 320.0;
const CARD_RADIUS: f32 = 4.0;
/// `.header`: `padding: 0.75rem 0.75rem 0.5rem`, `font-size: 0.75rem`.
const HEADER_PADDING: Padding = Padding {
    top: 12.0,
    right: 12.0,
    bottom: 8.0,
    left: 12.0,
};
const HEADER_TEXT: f32 = 12.0;
/// `.list { padding: 0 0.25rem 0.25rem }`; `.spectatorRow`: `gap: 0.5rem`,
/// `padding: 0.375rem 0.5rem`; `.spectatorName { font-size: 0.875rem }`.
const LIST_PADDING: Padding = Padding {
    top: 0.0,
    right: 4.0,
    bottom: 4.0,
    left: 4.0,
};
const ROW_GAP: f32 = 8.0;
const ROW_PADDING: Padding = Padding {
    top: 6.0,
    right: 8.0,
    bottom: 6.0,
    left: 8.0,
};
const NAME_TEXT: f32 = 14.0;
const DEVICE_ICON: f32 = 16.0;
/// `floatingMiddleware`: `offset(8)`.
pub const OFFSET: f32 = 8.0;
/// `.tileControlPillViewerSlot`: `gap: 0.1875rem`, `padding: 0 0.375rem`,
/// `font-size: 0.625rem`; `.tilePillIcon { 0.875rem }`.
const SLOT_GAP: f32 = 3.0;
const SLOT_PADDING_X: f32 = 6.0;
const SLOT_TEXT: f32 = 10.0;
pub(super) const PILL_ICON: f32 = 14.0;

/// `useHover`'s `delay.open` (`StreamSpectatorsPopout.tsx`).
pub const OPEN_DELAY: Duration = Duration::from_millis(200);
/// `useHover`'s `delay.close`.
pub const CLOSE_DELAY: Duration = Duration::from_millis(500);
/// `shift({padding: 8})`.
const SHIFT_PADDING: f32 = 8.0;

/// The open spectators popout. View state: it lives in the window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    open: Option<Open>,
}

#[derive(Clone, Debug, PartialEq)]
struct Open {
    key: StreamKey,
    /// The slot's bounds when it opened, in window coordinates.
    anchor: Rectangle,
    /// The pointer is on the slot.
    slot: bool,
    /// The pointer is on the popout.
    card: bool,
}

impl State {
    /// The stream whose spectators are shown.
    #[must_use]
    pub fn open_key(&self) -> Option<&StreamKey> {
        self.open.as_ref().map(|open| &open.key)
    }

    /// Escape: the popout closes when it is open, as the other popouts do
    /// (`LayerManager.ts:38-53`); says whether it was. The pointer has to leave the slot and
    /// rest on it again to reopen it.
    pub fn escape(&mut self) -> bool {
        self.open.take().is_some()
    }

    /// Where the popout is anchored (the slot's bounds when it opened).
    #[must_use]
    pub fn anchor(&self) -> Option<Rectangle> {
        self.open.as_ref().map(|open| open.anchor)
    }
}

/// What happens on the slot and in the popout.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The pointer rested on the slot of `key` (at `anchor`, window coordinates).
    Open { key: StreamKey, anchor: Rectangle },
    /// The pointer has been away from the slot of `key` for [`CLOSE_DELAY`].
    SlotAway(StreamKey),
    /// The pointer is on the popout.
    CardEntered,
    /// The pointer has been away from the popout of `key` for [`CLOSE_DELAY`].
    CardAway(StreamKey),
    /// A spectator's row was clicked; `bounds` is the row in window coordinates.
    Pick {
        user_id: fluxer_proto::Snowflake,
        bounds: Rectangle,
    },
}

/// Applies `message` to `state` and says what the store has to be told: a picked row opens
/// the spectator's profile, seen from the stream's guild (Shift alone turns it into a
/// mention in `main::update`).
pub fn update(state: &mut State, message: Message) -> Vec<UserAction> {
    match message {
        Message::Open { key, anchor } => {
            match &mut state.open {
                // Its place stays the one it opened at.
                Some(open) if open.key == key => open.slot = true,
                _ => {
                    state.open = Some(Open {
                        key,
                        anchor,
                        slot: true,
                        card: false,
                    });
                }
            }
            Vec::new()
        }
        Message::SlotAway(key) => {
            if let Some(open) = state.open.as_mut().filter(|open| open.key == key) {
                open.slot = false;
                if !open.card {
                    state.open = None;
                }
            }
            Vec::new()
        }
        Message::CardEntered => {
            if let Some(open) = state.open.as_mut() {
                open.card = true;
            }
            Vec::new()
        }
        Message::CardAway(key) => {
            if let Some(open) = state.open.as_mut().filter(|open| open.key == key) {
                open.card = false;
                if !open.slot {
                    state.open = None;
                }
            }
            Vec::new()
        }
        Message::Pick { user_id, bounds } => {
            let Some(open) = state.open.take() else {
                return Vec::new();
            };
            let guild_id = match open.key.scope {
                StreamScope::Guild(guild) => Some(guild),
                StreamScope::Dm | StreamScope::Orphan => None,
            };
            vec![UserAction::OpenProfile {
                user_id,
                guild_id,
                anchor: flaxative_core::ProfileAnchor {
                    x: bounds.x,
                    y: bounds.y,
                    width: bounds.width,
                    height: bounds.height,
                },
            }]
        }
    }
}

/// Where the popout goes for a slot at `anchor` in a window of `window`: under it, aligned
/// to its start, 8 px away; above it when it does not fit below and does above; shifted
/// sideways to stay 8 px inside the window.
#[must_use]
pub fn place(anchor: Rectangle, size: Size, window: Size) -> Point {
    let below = anchor.y + anchor.height + OFFSET;
    let above = anchor.y - OFFSET - size.height;
    let y = if below + size.height > window.height - SHIFT_PADDING && above >= SHIFT_PADDING {
        above
    } else {
        below
    };
    let x = anchor
        .x
        .min(window.width - SHIFT_PADDING - size.width)
        .max(SHIFT_PADDING);
    Point::new(x, y)
}

/// The pill's viewer slot of `key`: an eye and the count; resting the pointer on it opens
/// the spectators popout.
pub fn slot<'a>(key: &StreamKey, count: usize, height: f32) -> Element<'a, CallMessage> {
    let content = Row::new()
        .spacing(SLOT_GAP)
        .align_y(Center)
        .push(
            svg(icons::svg(IconName::Eye))
                .width(PILL_ICON)
                .height(PILL_ICON)
                .style(|_theme: &Theme, _| svg::Style {
                    color: Some(VOICE_TEXT_STRONG),
                }),
        )
        .push(
            text(count.to_string())
                .size(SLOT_TEXT)
                .line_height(Pixels(SLOT_TEXT * 1.2))
                .font(FONT_SANS_SEMIBOLD)
                .wrapping(Wrapping::None)
                .color(VOICE_TEXT_STRONG),
        );
    let slot = container(content)
        .center_y(Length::Fixed(height))
        .padding(Padding {
            left: SLOT_PADDING_X,
            right: SLOT_PADDING_X,
            ..Padding::ZERO
        });
    let open_key = key.clone();
    hover_target(
        slot.into(),
        OPEN_DELAY,
        CLOSE_DELAY,
        move |anchor| {
            CallMessage::Spectators(Message::Open {
                key: open_key.clone(),
                anchor,
            })
        },
        CallMessage::Spectators(Message::SlotAway(key.clone())),
    )
}

/// `base` with the open popout over it, under its slot. Always a stack of two, so the base
/// keeps its widget state when the popout opens and closes.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    state: &State,
    app: &flaxative_core::App,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let layer: Element<'a, M> = match &state.open {
        Some(open) => {
            let list = flaxative_core::selectors::spectators(app, &open.key);
            if list.is_empty() {
                space().into()
            } else {
                let card = hover_target(
                    card(&list).map(wrap.clone()),
                    Duration::ZERO,
                    CLOSE_DELAY,
                    {
                        let wrap = wrap.clone();
                        move |_| wrap(Message::CardEntered)
                    },
                    wrap(Message::CardAway(open.key.clone())),
                );
                placed(card, open.anchor, place)
            }
        }
        None => space().into(),
    };
    stack![base, layer].width(Fill).height(Fill).into()
}

/// The popout: "Spectators - {count}" over one row per spectator.
pub fn card<'a>(spectators: &[Spectator]) -> Element<'a, Message> {
    let header = container(
        text(title(spectators.len()).to_uppercase())
            .size(HEADER_TEXT)
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    )
    .padding(HEADER_PADDING);
    let rows = spectators
        .iter()
        .fold(Column::new(), |list, spectator| list.push(row(spectator)));
    let list = scrollable(container(rows).padding(LIST_PADDING).width(Fill));
    container(Column::new().push(header).push(list))
        .width(CARD_WIDTH)
        .max_height(CARD_MAX_HEIGHT)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_primary.into()),
                border: border::rounded(CARD_RADIUS)
                    .width(1.0)
                    .color(colors.background_modifier_accent),
                // `0 0.25rem 0.5rem var(--menu-shadow)`, the middle of the card's shadows.
                shadow: Shadow {
                    color: palette::shadow(0.3),
                    offset: Vector::new(0.0, 4.0),
                    blur_radius: 8.0,
                },
                ..container::Style::default()
            }
        })
        .into()
}

/// `.spectatorRow`: the name, then the device.
fn row<'a>(spectator: &Spectator) -> Element<'a, Message> {
    let display_name = spectator.display_name.clone();
    let is_mobile = spectator.is_mobile;
    let name = move || {
        text(display_name.clone())
            .size(NAME_TEXT)
            .line_height(Pixels(NAME_TEXT * 1.25))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .width(Fill)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            })
    };
    let device = move || {
        svg(icons::svg(if is_mobile {
            IconName::DeviceMobile
        } else {
            IconName::Desktop
        }))
        .width(DEVICE_ICON)
        .height(DEVICE_ICON)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().text_primary_muted),
        })
    };
    let user_id = spectator.user_id;
    let line = |hovered: bool| -> Element<'a, Message> {
        container(
            Row::new()
                .spacing(ROW_GAP)
                .align_y(Center)
                .push(name())
                .push(device()),
        )
        .width(Fill)
        .padding(ROW_PADDING)
        .clip(true)
        .style(move |theme: &Theme| container::Style {
            // `.spectatorRow:hover { background-color: var(--background-modifier-hover) }`.
            background: hovered.then(|| theme.colors().background_modifier_hover.into()),
            border: border::rounded(CARD_RADIUS),
            ..container::Style::default()
        })
        .into()
    };
    // The trigger reports the row's window bounds, where the profile popout opens.
    popout::trigger(
        iced::widget::hover(line(false), line(true)),
        move |bounds| Message::Pick { user_id, bounds },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles_count_the_spectators() {
        assert_eq!(title(3), "Spectators - 3");
        assert_eq!(watching(1), "1 watching");
        assert_eq!(watching(2), "2 watching");
    }
}
