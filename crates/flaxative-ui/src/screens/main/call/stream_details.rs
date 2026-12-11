//! Stream details (#1166, a Flaxative addition): the info mark of a video tile and the panel
//! it opens, with what the store knows of that video (`flaxative_core::voice::details`).
//!
//! ```text
//! +----------------------------------+
//! | Stream details            [Copy] |
//! | Resolution   2560 × 1440, 60 fps |
//! | Codec                        AV1 |
//! | Encoder        libaom, software  |   in the warning colour, with the reason under it
//! | Bitrate         8.4 of 20 Mbit/s |
//! | …                                |
//! +----------------------------------+
//! ```
//!
//! The mark (a circled "i" in the tile's HUD material, the size of the info pill) is on
//! every tile that plays or sends video: a watched screen share, the own share, a camera,
//! the picture-in-picture card. It shows while the pointer is on the tile, and stays while
//! its panel is open. A click opens the panel under it; a click on the mark again, a click
//! beside the panel or Escape closes it. The panel's rows come from the store, which reads
//! the statistics once a second while the panel is open; "Copy" puts them on the clipboard
//! as plain text (`main::update` hands them to the shell). Where the panel opens is view
//! state ([`State`]): the mark's bounds when it was clicked.

use flaxative_core::voice::details::{self, DetailRow, DetailsModel, DetailsTarget};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use flaxative_video::VideoKey;
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{Column, Row, button, container, mouse_area, space, stack, svg, text};
use iced::{Center, Color, Fill, Length, Padding, Pixels, Rectangle, Right, border};

use super::info_pill::{self, hud_shadow};
use super::tile::TileCamera;
use super::{VOICE_HUD_BORDER, VOICE_TEXT_STRONG};
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::widgets::popout::{self, Placement};
use crate::widgets::tooltip::tooltip_for;

/// The panel before the first reading came.
pub const WAITING: &str = msg!("Reading the statistics\u{2026}");

/// The mark: the info pill's height (`.pillOnTile`, 1.25 rem) and corners, a 16 px glyph.
pub const MARK: f32 = info_pill::HEIGHT;
const MARK_GLYPH: f32 = 16.0;
const MARK_RADIUS: f32 = 7.0;
/// The panel: as wide as the voice connection's popout content, its padding and corners
/// (`.popoutContainer`).
pub const PANEL_WIDTH: f32 = 320.0;
const PANEL_PADDING: f32 = 12.0;
const PANEL_GAP: f32 = 10.0;
const PANEL_RADIUS: f32 = 8.0;
const TITLE_SIZE: f32 = 14.0;
/// `.popoutStatLabel`, `.popoutStatValue`.
const STAT_SIZE: f32 = 12.0;
const STAT_LINE_HEIGHT: f32 = 16.0;
const ROWS_GAP: f32 = 4.0;
const COPY_PADDING: Padding = Padding {
    top: 2.0,
    right: 8.0,
    bottom: 2.0,
    left: 8.0,
};

/// Where the open panel is anchored. View state: it lives in the window.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    anchor: Option<(DetailsTarget, Rectangle)>,
}

impl State {
    /// The video whose mark was clicked last, and where.
    #[must_use]
    pub fn anchor(&self) -> Option<&(DetailsTarget, Rectangle)> {
        self.anchor.as_ref()
    }
}

/// What happens on a mark and in the panel.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The mark of `target` was clicked; `anchor` is its bounds in window coordinates.
    Toggle {
        target: DetailsTarget,
        anchor: Rectangle,
    },
    /// A click beside the panel.
    Close,
    /// "Copy": the rows go to the clipboard (the shell writes them).
    Copy,
}

/// Applies `message` and says what the store has to be told: the mark opens the panel of
/// its video, or closes it when it is the one open.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::Toggle { target, anchor } => {
            if app.voice.details.open_target() == Some(&target) {
                state.anchor = None;
            } else {
                state.anchor = Some((target.clone(), anchor));
            }
            vec![UserAction::OpenStreamDetails(target)]
        }
        Message::Close => {
            state.anchor = None;
            vec![UserAction::CloseStreamDetails]
        }
        Message::Copy => Vec::new(),
    }
}

/// What "Copy" puts on the clipboard: the open panel's rows; `None` without a panel.
#[must_use]
pub fn copy_text(app: &App) -> Option<String> {
    details::stream_details(app).map(|model| model.copy_text())
}

/// The video a stream tile showing `video` is about: the own share's capture, or a received
/// video; `None` for a preview or nothing.
#[must_use]
pub fn for_video(video: Option<&VideoKey>) -> Option<DetailsTarget> {
    match video? {
        VideoKey::LocalCapture => Some(DetailsTarget::OwnScreenShare),
        VideoKey::LocalCamera => Some(DetailsTarget::OwnCamera),
        VideoKey::Remote { sid } => Some(DetailsTarget::Remote { sid: sid.clone() }),
        _ => None,
    }
}

/// The video a participant tile's camera shows; `None` while it shows none.
#[must_use]
pub fn for_camera(camera: &TileCamera) -> Option<DetailsTarget> {
    match camera {
        TileCamera::Video { key, .. } => for_video(Some(&super::tile::video_key(key))),
        _ => None,
    }
}

/// Whether the panel of `target` is open.
#[must_use]
pub fn is_open(app: &App, target: Option<&DetailsTarget>) -> bool {
    target.is_some_and(|target| app.voice.details.open_target() == Some(target))
}

/// The mark of `target`: a click reports its bounds, wrapped by `wrap`.
pub fn mark<'a, M: Clone + 'a>(
    target: &DetailsTarget,
    wrap: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    let chip = container(
        svg(icons::svg(IconName::Info))
            .width(MARK_GLYPH)
            .height(MARK_GLYPH)
            .style(|_theme: &Theme, _| svg::Style {
                color: Some(VOICE_TEXT_STRONG),
            }),
    )
    .center(Length::Fixed(MARK))
    .style(|_theme: &Theme| container::Style {
        background: Some(Color::BLACK.into()),
        border: border::rounded(MARK_RADIUS)
            .width(1.0)
            .color(VOICE_HUD_BORDER),
        shadow: hud_shadow(),
        ..container::Style::default()
    });
    let target = target.clone();
    let pointer = mouse_area(chip).interaction(iced::mouse::Interaction::Pointer);
    let trigger = popout::trigger(pointer, move |anchor| {
        wrap(Message::Toggle {
            target: target.clone(),
            anchor,
        })
    });
    tooltip_for(trigger, t(details::TITLE), Position::Bottom).into()
}

/// `base` with the open panel over it, under the mark that opened it. Only the panel the
/// store has open and this window anchored is drawn; a click beside it closes it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    state: &State,
    app: &App,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let model = details::stream_details(app);
    match (model, state.anchor.as_ref()) {
        (Some(model), Some((target, anchor))) if model.target == *target => popout::view_at(
            base,
            panel(&model).map(wrap.clone()),
            *anchor,
            Placement::BottomStart,
            wrap(Message::Close),
        ),
        _ => stack![base].into(),
    }
}

/// The panel: the title and "Copy", then one row per known value.
pub fn panel<'a>(model: &DetailsModel) -> Element<'a, Message> {
    let copy = button(
        text(t(details::COPY))
            .size(STAT_SIZE)
            .line_height(Pixels(STAT_LINE_HEIGHT))
            .font(FONT_SANS_SEMIBOLD),
    )
    .padding(COPY_PADDING)
    .on_press_maybe((!model.rows.is_empty()).then_some(Message::Copy))
    .style(crate::theme::palette::button::secondary);
    let header = Row::new()
        .align_y(Center)
        .push(
            text(t(details::TITLE))
                .size(TITLE_SIZE)
                .font(FONT_SANS_SEMIBOLD)
                .wrapping(Wrapping::None)
                .width(Fill),
        )
        .push(copy);
    let rows: Element<'a, Message> = if model.rows.is_empty() {
        text(t(WAITING))
            .size(STAT_SIZE)
            .line_height(Pixels(STAT_LINE_HEIGHT))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_tertiary),
            })
            .into()
    } else {
        model
            .rows
            .iter()
            .fold(Column::new().spacing(ROWS_GAP), |rows, row| {
                rows.push(stat(row))
            })
            .into()
    };
    container(Column::new().spacing(PANEL_GAP).push(header).push(rows))
        .width(PANEL_WIDTH)
        .padding(PANEL_PADDING)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_tertiary.into()),
                text_color: Some(colors.text_primary),
                border: border::rounded(PANEL_RADIUS)
                    .width(1)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        })
        .into()
}

/// A row: the label on the left, the value on the right; a warning's value and its
/// sentence in the warning colour.
fn stat<'a>(row: &DetailRow) -> Element<'a, Message> {
    let warning = row.warning;
    let line = Row::new()
        .spacing(8)
        .align_y(Center)
        .push(
            text(row.label)
                .size(STAT_SIZE)
                .line_height(Pixels(STAT_LINE_HEIGHT))
                .font(FONT_SANS_MEDIUM)
                .wrapping(Wrapping::None)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_secondary),
                }),
        )
        .push(space().width(Fill))
        .push(
            container(
                text(row.value.clone())
                    .size(STAT_SIZE)
                    .line_height(Pixels(STAT_LINE_HEIGHT))
                    .font(FONT_SANS_SEMIBOLD)
                    .align_x(Right)
                    .style(move |theme: &Theme| text::Style {
                        color: warning.then_some(theme.colors().text_warning),
                    }),
            )
            .align_right(Length::Shrink),
        );
    let note = row.note.clone().map(|note| {
        text(note)
            .size(STAT_SIZE)
            .line_height(Pixels(STAT_LINE_HEIGHT))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_warning),
            })
    });
    Column::new().spacing(2).push(line).push(note).into()
}

/// `content`'s room, nothing else: laid out as `content` is, never drawn, operated on or
/// given events. The info mark's layer puts it where the HUD is, so the mark lands left of
/// the HUD without drawing the HUD a second time.
pub(super) fn room_of<'a, M: 'a>(content: Element<'a, M>) -> Element<'a, M> {
    Element::new(Room { content })
}

struct Room<'a, M> {
    content: Element<'a, M>,
}

impl<M> iced::advanced::Widget<M, Theme, iced::Renderer> for Room<'_, M> {
    fn children(&self) -> Vec<iced::advanced::widget::Tree> {
        vec![iced::advanced::widget::Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut iced::advanced::widget::Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> iced::Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut iced::advanced::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn draw(
        &self,
        _tree: &iced::advanced::widget::Tree,
        _renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &iced::advanced::renderer::Style,
        _layout: iced::advanced::Layout<'_>,
        _cursor: iced::mouse::Cursor,
        _viewport: &Rectangle,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_name_their_video() {
        assert_eq!(
            for_video(Some(&VideoKey::LocalCapture)),
            Some(DetailsTarget::OwnScreenShare)
        );
        assert_eq!(
            for_video(Some(&VideoKey::Remote {
                sid: "TR_a".to_owned()
            })),
            Some(DetailsTarget::Remote {
                sid: "TR_a".to_owned()
            })
        );
        assert_eq!(
            for_video(Some(&VideoKey::Preview {
                stream_key: "k".to_owned()
            })),
            None
        );
        assert_eq!(for_video(None), None);
        assert_eq!(for_camera(&TileCamera::Loading), None);
        assert_eq!(
            for_camera(&TileCamera::Video {
                key: flaxative_core::voice::camera::CameraVideoKey::LocalCamera,
                mirrored: true,
            }),
            Some(DetailsTarget::OwnCamera)
        );
    }
}
