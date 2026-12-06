//! The vertical volume control (`MediaVerticalVolumeControl.tsx`): the mute button, and over
//! it while the pointer is on either a vertical slider. Dragging the slider moves it only;
//! letting it go sends the volume to the store (`commitVolume` on `pointerup`), which saves it
//! and applies it to every open video.

use flaxative_core::chat::video::VideoPlayerModel;
use iced::widget::{container, mouse_area, pin, vertical_slider};
use iced::{Point, Size, border};

use super::controls::{self, BUTTON, ROW_PADDING};
use super::{Message, PlayerLocal, progress};
use crate::Element;
use crate::theme::Theme;
use crate::theme::icons::IconName;

/// The slider's panel: 1.5 rem wide, 5.5 rem high, over the mute button.
const PANEL_WIDTH: f32 = 24.0;
const PANEL_HEIGHT: f32 = 88.0;
const PANEL_PADDING: f32 = 8.0;
/// The mute button's place in the row: after the row's padding, play/pause and the gap.
const BUTTON_LEFT: f32 = ROW_PADDING.left + BUTTON + 2.0;

/// `getVolumeIcon` (`MediaVolumeControl.tsx`): muted or 0, then by thirds.
#[must_use]
pub fn icon(volume: f32, muted: bool) -> IconName {
    if muted || volume <= 0.0 {
        IconName::SpeakerX
    } else if volume < 0.33 {
        IconName::SpeakerNone
    } else if volume < 0.67 {
        IconName::SpeakerLow
    } else {
        IconName::SpeakerHigh
    }
}

/// The volume and mute shown: the one being dragged (muted at 0), else the store's.
#[must_use]
pub fn shown(model: &VideoPlayerModel, local: &PlayerLocal) -> (f32, bool) {
    match local.volume_draft {
        Some(volume) => (volume, volume <= 0.0),
        None => (model.volume, model.muted),
    }
}

/// The mute button; the pointer on it opens the slider.
pub(super) fn button<'a>(
    model: &VideoPlayerModel,
    local: &PlayerLocal,
    label: &str,
) -> Element<'a, Message> {
    let id = model.id;
    let (volume, muted) = shown(model, local);
    mouse_area(controls::icon_button(
        icon(volume, muted),
        18.0,
        label,
        Message::ToggleMute(id),
    ))
    .on_enter(Message::VolumeOpen { id, open: true })
    .into()
}

/// The slider over the mute button while it is open, in a player `size` large.
pub(super) fn popup<'a>(
    model: &VideoPlayerModel,
    local: &PlayerLocal,
    size: Size,
) -> Option<Element<'a, Message>> {
    if !(local.volume_open || local.volume_draft.is_some()) {
        return None;
    }
    let id = model.id;
    let (volume, muted) = shown(model, local);
    let slider = vertical_slider(0.0..=1.0, if muted { 0.0 } else { volume }, move |volume| {
        Message::VolumeDraft { id, volume }
    })
    .step(0.01)
    .on_release(Message::VolumeRelease(id))
    .style(crate::theme::palette::slider::vertical);
    let panel = container(slider)
        .width(PANEL_WIDTH)
        .height(PANEL_HEIGHT)
        .padding([PANEL_PADDING, 0.0])
        .center_x(PANEL_WIDTH)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_primary.into()),
            border: border::rounded(6),
            ..container::Style::default()
        });
    let panel = mouse_area(panel).on_exit(Message::VolumeOpen { id, open: false });
    let top = size.height - controls::row_height() - (progress::HEIGHT - 8.0) - PANEL_HEIGHT;
    Some(
        pin(panel)
            .position(Point::new(BUTTON_LEFT, top.max(0.0)))
            .width(size.width)
            .height(size.height)
            .into(),
    )
}
