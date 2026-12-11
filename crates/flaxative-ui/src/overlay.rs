//! The in-game overlay's content (Overlay spec §5.3, §8.1-§8.3; Overlay plan Task 6): the
//! panel of an [`OverlayFrame`] as an iced view ([`view`]), and the [`Renderer`] that draws it
//! with iced's software renderer into an [`OverlayBitmap`] for `flaxative-platform`'s overlay
//! window.
//!
//! ```text
//! let mut renderer = overlay::Renderer::new();          // on the overlay's thread, kept
//! for url in overlay::urls(&frame) { /* load it, then */ avatars.insert(&url, &loaded); }
//! let bitmap = renderer.render(&frame, &avatars, scale, opaque);
//! ```
//!
//! **The look is the channel sidebar's voice row** (`screens::main::voice_participants`):
//! its 24 px avatar with the speaking ring, its name style, the state icons of
//! [`voice_state_icons`] and the "LIVE" pill, its padding, gap and corners. Each row sits on
//! its own pill in the tooltip background token (`--background-tertiary`) at the frame's
//! opacity; rows are 4 px apart; the panel is as wide as its widest row and at most
//! [`PANEL_MAX_WIDTH`] logical pixels at medium size, longer names end in an ellipsis. Under
//! the rows: "+N more", then the join and leave notes; above them the "Reconnecting…" banner.
//! The pills line up on the side of the frame's corner. Nothing animates.
//!
//! **The bitmap** is sized to its content ([`Offscreen::render_fitted`]), drawn at the output's
//! scale times the frame's size factor (0.85, 1, 1.25), on a transparent background, or on the
//! tooltip background when the surface cannot blend (`opaque`). Its pixels are
//! **premultiplied** RGBA8 (spikes §1.3), what the back ends take after a byte swap.
//!
//! **No I/O**: the avatars come in decoded ([`Avatars`]); a row whose picture has not arrived
//! shows the bundled default avatar of its user. Spike Overlay 1 measured this renderer:
//! under 1 ms for ten rows at scale 1 once warm, about 10 ms for a renderer's first frame,
//! hence one [`Renderer`] kept across frames.

use std::collections::VecDeque;
use std::sync::OnceLock;

use flaxative_core::media_urls::default_avatar_index;
use flaxative_core::overlay::{
    AvatarRef, DeafMark, MuteMark, OverlayCorner, OverlayFrame, OverlayNote, OverlayRow,
};
use fluxer_proto::Snowflake;
use iced::widget::image::Handle;
use iced::widget::{Column, Row, container, text};
use iced::{Alignment, Color, Length, Pixels, border};
use image::RgbaImage;
use image::imageops::FilterType;
use url::Url;

use crate::Element;
use crate::UiMessage;
use crate::images::LoadedImage;
use crate::offscreen::Offscreen;
use crate::screens::main::voice_participants::{
    AVATAR_SIZE, NAME_LINE_HEIGHT, NAME_SIZE, ROW_GAP, ROW_PADDING, ROW_RADIUS,
};
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::{Theme, main_window_theme};
use crate::widgets::inline_flow::measure_text;
use crate::widgets::speaking_ring::speaking_ring;
use crate::widgets::voice_state_icons::{self, StateIcon, VoiceStateIcons};
use crate::widgets::{avatar, emoji_text, live_badge};

/// The widest the panel gets at medium size, in logical pixels (spec §8.1).
pub const PANEL_MAX_WIDTH: f32 = 240.0;
/// The most decoded avatars [`Avatars`] keeps (spec §8.4).
pub const MAX_AVATARS: usize = 32;
/// Rows are this far apart (spec §8.1).
pub const ROW_SPACING: f32 = 4.0;
/// The height of a row: the avatar with the row's padding above and below.
pub const ROW_HEIGHT: f32 = AVATAR_SIZE + ROW_PADDING.top + ROW_PADDING.bottom;
/// How tall the panel may be laid out, in logical pixels: more than ten rows, "+N more", three
/// notes and the banner take.
const PANEL_MAX_HEIGHT: u32 = 1000;
/// The edge an avatar is kept at: the row's 24 px at the largest size (1.25) and scale 2 is
/// 60 device pixels.
const AVATAR_EDGE: u32 = 64;

/// One picture of the panel (spikes §1.3): `width × height` device pixels, **premultiplied**
/// RGBA8, row-major, `width × 4` bytes per row. `scale` is the scale factor of the output it
/// was drawn for (the size factor is in the pixels, not in `scale`). The runtime hands it to
/// `flaxative_platform::overlay::OverlayBitmap::new`, which has the same fields.
#[derive(Clone, Debug, PartialEq)]
pub struct OverlayBitmap {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub pixels: Vec<u8>,
}

/// The decoded avatars the panel draws, by URL, at most [`MAX_AVATARS`] (the oldest goes
/// first). Pictures are scaled once to the row's size when they arrive; `avatar::view` makes
/// them round.
#[derive(Clone, Debug, Default)]
pub struct Avatars {
    /// Oldest first.
    entries: VecDeque<(Url, Handle)>,
}

impl Avatars {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Keeps the picture `image` loaded from `url` (its first frame, for an animation).
    /// Returns `false`, keeping nothing, for an image without pixels (an SVG).
    pub fn insert(&mut self, url: &Url, image: &LoadedImage) -> bool {
        match image.first() {
            Some(picture) => {
                self.insert_rgba(url, picture.clone());
                true
            }
            None => false,
        }
    }

    /// Keeps `picture` as the avatar at `url`, replacing what was there.
    pub fn insert_rgba(&mut self, url: &Url, picture: RgbaImage) {
        let handle = round_handle(picture);
        self.entries.retain(|(kept, _)| kept != url);
        self.entries.push_back((url.clone(), handle));
        while self.entries.len() > MAX_AVATARS {
            self.entries.pop_front();
        }
    }

    /// Whether the avatar at `url` is here.
    #[must_use]
    pub fn contains(&self, url: &Url) -> bool {
        self.get(url).is_some()
    }

    fn get(&self, url: &Url) -> Option<&Handle> {
        self.entries
            .iter()
            .find(|(kept, _)| kept == url)
            .map(|(_, handle)| handle)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// What to draw for `avatar` of the user `user_id`: the picture when it has arrived,
    /// else the user's default avatar, both at the row's size ([`square`]).
    fn source(&self, avatar: &AvatarRef, user_id: &str) -> avatar::Source {
        let handle = match avatar {
            AvatarRef::Default(index) => default_avatar(*index),
            AvatarRef::Url(url) => Url::parse(url)
                .ok()
                .and_then(|url| self.get(&url).cloned())
                .unwrap_or_else(|| default_avatar(default_index(user_id))),
        };
        avatar::Source::Image(handle)
    }
}

/// The bundled default avatar `index` (wrapping), at the row's size, decoded once.
fn default_avatar(index: u8) -> Handle {
    static HANDLES: OnceLock<Vec<Handle>> = OnceLock::new();
    let handles = HANDLES.get_or_init(|| {
        avatar::DEFAULT_AVATARS
            .iter()
            .map(|bytes| {
                image::load_from_memory_with_format(bytes, image::ImageFormat::Png).map_or_else(
                    // Compiled in and covered by the widget's test; never panic anyway.
                    |_| Handle::from_rgba(1, 1, vec![0; 4]),
                    |decoded| round_handle(decoded.into_rgba8()),
                )
            })
            .collect()
    });
    handles[usize::from(index) % handles.len()].clone()
}

fn round_handle(picture: RgbaImage) -> Handle {
    let picture = square(picture);
    Handle::from_rgba(picture.width(), picture.height(), picture.into_raw())
}

/// `picture` cut to its centred square and scaled to [`AVATAR_EDGE`].
///
/// iced's software renderer ignores an image's border radius (`iced_tiny_skia` 0.14.1,
/// `engine.rs` `draw_image` draws the raster without it); `avatar::view` masks the picture
/// round there (`widgets::round_image`, #1065), once per picture, at this size.
fn square(picture: RgbaImage) -> RgbaImage {
    let side = picture.width().min(picture.height()).max(1);
    let square = image::imageops::crop_imm(
        &picture,
        (picture.width() - side.min(picture.width())) / 2,
        (picture.height() - side.min(picture.height())) / 2,
        side,
        side,
    )
    .to_image();
    if side == AVATAR_EDGE {
        square
    } else {
        image::imageops::resize(&square, AVATAR_EDGE, AVATAR_EDGE, FilterType::Triangle)
    }
}

/// The default avatar of `user_id` (`default_avatar_index` of the snowflake; 0 for an id that
/// is not one).
fn default_index(user_id: &str) -> u8 {
    user_id
        .parse()
        .map_or(0, |id| default_avatar_index(Snowflake(id)))
}

/// The avatar URLs `frame` shows, each once, in the order they appear: what the runtime
/// loads. Default avatars and strings that are not URLs are left out.
#[must_use]
pub fn urls(frame: &OverlayFrame) -> Vec<Url> {
    let mut urls: Vec<Url> = Vec::new();
    let avatars = frame
        .rows
        .iter()
        .map(|row| &row.avatar)
        .chain(frame.notes.iter().map(|note| &note.avatar));
    for avatar in avatars {
        if let AvatarRef::Url(url) = avatar
            && let Ok(url) = Url::parse(url)
            && !urls.contains(&url)
        {
            urls.push(url);
        }
    }
    urls
}

/// The panel of `frame`, at medium size and scale 1 (the [`Renderer`] scales it): the banner,
/// the rows, "+N more" and the notes, one under the other, lined up on the corner's side.
/// Its colours are the theme's it is drawn with (the [`Renderer`]'s: the main window's).
pub fn view<'a, Message: 'a>(frame: &OverlayFrame, avatars: &Avatars) -> Element<'a, Message> {
    let pill_opacity = f32::from(frame.opacity.min(100)) / 100.0;
    let align = match frame.corner {
        OverlayCorner::TopLeft | OverlayCorner::BottomLeft => Alignment::Start,
        OverlayCorner::TopRight | OverlayCorner::BottomRight => Alignment::End,
    };
    let mut lines: Vec<Element<'a, Message>> = Vec::new();
    if let Some(banner) = frame.banner {
        lines.push(text_line(banner.text(), |theme| {
            theme.colors().text_warning
        }));
    }
    lines.extend(frame.rows.iter().map(|row| row_view(row, avatars)));
    if let Some(more) = frame.more_text() {
        lines.push(text_line(&more, |theme| theme.colors().text_primary_muted));
    }
    lines.extend(frame.notes.iter().map(|note| note_view(note, avatars)));
    lines
        .into_iter()
        .fold(
            Column::new().spacing(ROW_SPACING).align_x(align),
            |column, line| column.push(pill(line, pill_opacity)),
        )
        .into()
}

/// `content` on its pill: the row's padding and corners, in the tooltip background at
/// `opacity`.
fn pill<'a, Message: 'a>(content: Element<'a, Message>, opacity: f32) -> Element<'a, Message> {
    container(content)
        .padding(ROW_PADDING)
        .height(ROW_HEIGHT)
        .center_y(ROW_HEIGHT)
        .style(move |theme: &Theme| container::Style {
            background: Some(
                theme
                    .colors()
                    .background_tertiary
                    .scale_alpha(opacity)
                    .into(),
            ),
            border: border::rounded(ROW_RADIUS),
            ..container::Style::default()
        })
        .into()
}

/// The room a name has in a row with an avatar and icons `icons` wide (0: none).
fn name_room(icons: f32) -> f32 {
    let icons = if icons > 0.0 { ROW_GAP + icons } else { 0.0 };
    (PANEL_MAX_WIDTH - ROW_PADDING.left - ROW_PADDING.right - AVATAR_SIZE - ROW_GAP - icons)
        .max(0.0)
}

/// How wide [`voice_state_icons::view`] draws `icons`.
fn icons_width(icons: &VoiceStateIcons) -> f32 {
    let shown = icons.shown();
    let widths: f32 = shown
        .iter()
        .map(|icon| match icon {
            StateIcon::Live => live_badge_width(),
            _ => voice_state_icons::ICON_SIZE,
        })
        .sum();
    // At most four icons.
    #[expect(clippy::cast_precision_loss, reason = "a handful of icons")]
    let gaps = shown.len().saturating_sub(1) as f32 * voice_state_icons::GAP;
    widths + gaps
}

/// The "LIVE" pill's width: its label and padding.
fn live_badge_width() -> f32 {
    measure_text(
        &live_badge::label(),
        FONT_SANS_SEMIBOLD,
        live_badge::LABEL_SIZE,
    ) + live_badge::PADDING.left
        + live_badge::PADDING.right
}

/// The marks of `row` as the sidebar's state icons.
fn state_icons(row: &OverlayRow) -> VoiceStateIcons {
    VoiceStateIcons {
        camera: row.camera,
        self_mute: row.mute == MuteMark::Muted,
        server_mute: row.mute == MuteMark::ServerMuted,
        self_deaf: row.deaf == DeafMark::Deafened,
        server_deaf: row.deaf == DeafMark::ServerDeafened,
        permission_mute: false,
        live: row.live,
    }
}

/// One user: the sidebar's voice row (avatar with the speaking ring, name, state icons). The
/// name is bright while speaking and on the own row, as `.participantRowSpeaking` and
/// `.participantNameCurrent` make it.
fn row_view<'a, Message: 'a>(row: &OverlayRow, avatars: &Avatars) -> Element<'a, Message> {
    let face = speaking_ring(
        avatar::view(avatars.source(&row.avatar, &row.user_id), AVATAR_SIZE, None),
        AVATAR_SIZE,
        row.speaking,
    );
    let icons = state_icons(row);
    let width = icons_width(&icons);
    let bright = row.speaking || row.is_self;
    Row::new()
        .push(face)
        .push(name(&row.name, name_room(width), bright))
        .push((width > 0.0).then(|| voice_state_icons::view(icons, row.is_self)))
        .spacing(ROW_GAP)
        .align_y(Alignment::Center)
        .into()
}

/// "Ada joined" or "Ada left": the user's avatar and the line, as a row.
fn note_view<'a, Message: 'a>(note: &OverlayNote, avatars: &Avatars) -> Element<'a, Message> {
    Row::new()
        .push(avatar::view(
            avatars.source(&note.avatar, &note.user_id),
            AVATAR_SIZE,
            None,
        ))
        .push(name(&note.text(), name_room(0.0), false))
        .spacing(ROW_GAP)
        .align_y(Alignment::Center)
        .into()
}

/// A name (or a note) on one line in the sidebar's name style, cut with an ellipsis past
/// `room`.
fn name<'a, Message: 'a>(name: &str, room: f32, bright: bool) -> Element<'a, Message> {
    container(
        emoji_text::name(name, None)
            .size(NAME_SIZE)
            .line_height(NAME_LINE_HEIGHT)
            .font(FONT_SANS_MEDIUM)
            .style(move |theme: &Theme| text::Style {
                color: Some(if bright {
                    theme.colors().text_primary
                } else {
                    theme.colors().text_primary_muted
                }),
            }),
    )
    .max_width(room)
    .into()
}

/// A line of text alone on a pill ("+3 more", the banner) in the name style.
fn text_line<'a, Message: 'a>(
    line: &str,
    color: impl Fn(&Theme) -> Color + 'a,
) -> Element<'a, Message> {
    container(
        text(line.to_owned())
            .size(NAME_SIZE)
            .line_height(Pixels(NAME_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .wrapping(text::Wrapping::None)
            .style(move |theme: &Theme| text::Style {
                color: Some(color(theme)),
            }),
    )
    .max_width(name_room(0.0) + AVATAR_SIZE + ROW_GAP)
    .clip(true)
    .width(Length::Shrink)
    .into()
}

/// Draws overlay frames with iced's software renderer, on the thread that created it. Keep
/// one: its glyph, image and SVG caches make every frame after the first cheap.
pub struct Renderer {
    offscreen: Offscreen,
}

impl Default for Renderer {
    fn default() -> Self {
        Self::new()
    }
}

impl Renderer {
    /// iced's software renderer, created on the calling thread. No GPU, no window.
    #[must_use]
    pub fn new() -> Self {
        Self {
            offscreen: Offscreen::tiny_skia(),
        }
    }

    /// `frame` as a bitmap for an output of scale factor `scale` (a scale that is not a
    /// positive number draws at 1): as small as the panel, transparent around the pills, or
    /// on the tooltip background when `opaque` (or the frame says so). Drawn with the main
    /// window's theme as last published ([`main_window_theme`]). Never panics.
    pub fn render(
        &mut self,
        frame: &OverlayFrame,
        avatars: &Avatars,
        scale: f32,
        opaque: bool,
    ) -> OverlayBitmap {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let theme = main_window_theme();
        self.offscreen.set_theme(theme);
        let clear = if opaque || frame.opaque {
            Color {
                a: 1.0,
                ..theme.colors().background_tertiary
            }
        } else {
            Color::TRANSPARENT
        };
        // The width cap is a whole number of logical pixels.
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the cap is a small positive constant"
        )]
        let max = (PANEL_MAX_WIDTH.ceil() as u32, PANEL_MAX_HEIGHT);
        let image = self.offscreen.render_fitted(
            view::<UiMessage>(frame, avatars),
            max,
            scale * frame.size.scale(),
            clear,
        );
        OverlayBitmap {
            width: image.width(),
            height: image.height(),
            scale,
            pixels: image.into_raw(),
        }
    }
}
