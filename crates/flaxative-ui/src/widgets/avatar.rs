//! Round avatar with an optional presence dot.
//!
//! The caller turns a user into a `flaxative_core::AvatarSource` (`flaxative_core::avatar_url`),
//! asks for it to be loaded with [`request`] and draws it with [`view`] and [`resolve`]:
//!
//! ```text
//! let source = flaxative_core::avatar_url(&endpoints, &user, 40);
//! let task = avatar::request(&mut images, &source); // in `update`
//! avatar::view(avatar::resolve(&images, &source), 40.0, Some(UserStatus::Online)) // in `view`
//! ```
//!
//! Presence geometry is the web app's `AvatarStatusGeometry.ts`. The web app cuts the dot's
//! surround out of the avatar with an SVG mask; here the surround is a ring painted in the
//! colour of the surface behind the avatar ([`view_on`]).

use std::sync::OnceLock;

use std::time::Duration;

use flaxative_core::{Avatar, AvatarSource, MediaImage};
use fluxer_proto::UserStatus;
use iced::widget::image::Handle;
use iced::widget::{Space, Stack, container};
use iced::{Color, Element, Length, Padding, Point, Rectangle, Task, border};
use image::imageops::FilterType;

use crate::images::{self, Images};
use crate::theme::Theme;

/// The web app's default avatars, `fluxer_app/src/media/images/avatars/{0..5}.png` (PNG
/// bytes). Public for the runtime, which gives them to desktop notifications (Daily use 28).
pub const DEFAULT_AVATARS: [&[u8]; 6] = [
    include_bytes!("../../assets/avatars/0.png"),
    include_bytes!("../../assets/avatars/1.png"),
    include_bytes!("../../assets/avatars/2.png"),
    include_bytes!("../../assets/avatars/3.png"),
    include_bytes!("../../assets/avatars/4.png"),
    include_bytes!("../../assets/avatars/5.png"),
];

/// Edge the default avatars are scaled to once, at first use (the files are 512 px; the web
/// app's default avatar request size is 160).
const DEFAULT_AVATAR_EDGE: u32 = 160;

/// What [`view`] draws.
#[derive(Clone, Debug)]
pub enum Source {
    /// A loaded image.
    Image(Handle),
    /// A bundled default avatar; the index wraps around the six available.
    Default(u8),
    /// A plain disc in `--background-secondary-alt`, shown while the image loads and, as in
    /// the web app, when it failed (`BaseAvatar.module.css:34-54`: the skeleton stays and
    /// the default avatar is not swapped in).
    Placeholder,
}

/// Starts loading the avatar if it is remote and was not requested before.
pub fn request(images: &mut Images, source: &AvatarSource) -> Task<images::Message> {
    match source {
        AvatarSource::Url(url) => images.request(url),
        AvatarSource::Default(_) => Task::none(),
    }
}

/// What to draw for `source` right now.
#[must_use]
pub fn resolve(images: &Images, source: &AvatarSource) -> Source {
    match source {
        AvatarSource::Url(url) => images
            .get(url)
            .map_or(Source::Placeholder, |handle| Source::Image(handle.clone())),
        AvatarSource::Default(index) => Source::Default(*index),
    }
}

/// What to draw for `avatar`: the animation's frame at `elapsed` when `animate` and it has
/// loaded, else the still image, else the placeholder (the still is shown while the
/// animation loads). Ask for the same URLs with [`wanted`].
#[must_use]
pub fn source(images: &Images, avatar: &Avatar, animate: bool, elapsed: Duration) -> Source {
    match avatar {
        Avatar::Remote(image) => {
            picture(images, image, animate, elapsed).map_or(Source::Placeholder, Source::Image)
        }
        Avatar::Default(index) => Source::Default(*index),
    }
}

/// The handle to draw for a media image: the frame of the animated variant at `elapsed`
/// when `animate` and it is loaded, else the still variant once loaded.
#[must_use]
pub fn picture(
    images: &Images,
    image: &MediaImage,
    animate: bool,
    elapsed: Duration,
) -> Option<Handle> {
    let animated = image
        .animated
        .as_ref()
        .filter(|_| animate)
        .and_then(|url| images.picture(url))
        .map(|picture| picture.frame_at(elapsed).clone());
    animated.or_else(|| images.get(&image.still).cloned())
}

/// The URLs to request for `image`: the still one always, the animated one while it is to
/// animate.
pub fn wanted(image: &MediaImage, animate: bool) -> impl Iterator<Item = &url::Url> {
    std::iter::once(&image.still).chain(image.animated.as_ref().filter(|_| animate))
}

/// The bundled default avatar `index` (wrapping), decoded once and shared.
#[must_use]
pub fn default_avatar(index: u8) -> Handle {
    static HANDLES: OnceLock<[Handle; 6]> = OnceLock::new();
    let handles = HANDLES.get_or_init(|| DEFAULT_AVATARS.map(decode_default_avatar));
    handles[usize::from(index) % handles.len()].clone()
}

fn decode_default_avatar(bytes: &[u8]) -> Handle {
    match image::load_from_memory_with_format(bytes, image::ImageFormat::Png) {
        Ok(decoded) => {
            let scaled = decoded
                .resize_exact(
                    DEFAULT_AVATAR_EDGE,
                    DEFAULT_AVATAR_EDGE,
                    FilterType::Lanczos3,
                )
                .into_rgba8();
            Handle::from_rgba(scaled.width(), scaled.height(), scaled.into_raw())
        }
        // The files are compiled in and covered by a test; never panic at runtime anyway.
        Err(_) => Handle::from_rgba(1, 1, vec![0, 0, 0, 0]),
    }
}

/// Where the presence dot sits on an avatar (`StatusGeometry`), in logical pixels from the
/// avatar's top-left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StatusGeometry {
    /// Diameter of the dot.
    pub size: f32,
    /// Centre of the dot and of its surround.
    pub cx: f32,
    pub cy: f32,
    /// Radius of the surround separating the dot from the avatar.
    pub radius: f32,
}

/// `STATUS_GEOMETRY` (desktop): avatar size, dot size, centre, surround radius.
const STATUS_GEOMETRY: [(f32, StatusGeometry); 11] = [
    (16.0, geometry(10.0, 13.0, 5.0)),
    (20.0, geometry(10.0, 17.0, 6.0)),
    (24.0, geometry(10.0, 20.0, 7.0)),
    (32.0, geometry(10.0, 27.0, 8.0)),
    (36.0, geometry(10.0, 30.0, 8.0)),
    (40.0, geometry(12.0, 34.0, 9.0)),
    (44.0, geometry(14.0, 38.0, 10.0)),
    (48.0, geometry(14.0, 42.0, 10.0)),
    (56.0, geometry(16.0, 49.0, 11.0)),
    (80.0, geometry(16.0, 68.0, 11.2)),
    (120.0, geometry(24.0, 100.0, 16.8)),
];

const fn geometry(size: f32, centre: f32, radius: f32) -> StatusGeometry {
    StatusGeometry {
        size,
        cx: centre,
        cy: centre,
        radius,
    }
}

/// `getStatusGeometry(avatarSize)`: the table entry, or a linear interpolation between its
/// neighbours, or the nearest end scaled.
#[must_use]
pub fn status_geometry(avatar_size: f32) -> StatusGeometry {
    let table = &STATUS_GEOMETRY;
    let (first_size, first) = table[0];
    let (last_size, last) = table[table.len() - 1];
    if !avatar_size.is_finite() || avatar_size <= first_size {
        let scale = if avatar_size.is_finite() {
            (avatar_size / first_size).max(0.0)
        } else {
            1.0
        };
        return scaled(first, scale);
    }
    if avatar_size >= last_size {
        return scaled(last, avatar_size / last_size);
    }
    let upper = table
        .iter()
        .position(|(size, _)| *size >= avatar_size)
        .unwrap_or(table.len() - 1)
        .max(1);
    let (lower_size, from) = table[upper - 1];
    let (upper_size, to) = table[upper];
    let progress = (avatar_size - lower_size) / (upper_size - lower_size);
    let lerp = |a: f32, b: f32| a + (b - a) * progress;
    StatusGeometry {
        size: lerp(from.size, to.size),
        cx: lerp(from.cx, to.cx),
        cy: lerp(from.cy, to.cy),
        radius: lerp(from.radius, to.radius),
    }
}

fn scaled(geometry: StatusGeometry, scale: f32) -> StatusGeometry {
    StatusGeometry {
        size: geometry.size * scale,
        cx: geometry.cx * scale,
        cy: geometry.cy * scale,
        radius: geometry.radius * scale,
    }
}

/// `TYPING_WIDTH_MULTIPLIER`: the typing pill is this much wider than the status dot.
pub const TYPING_WIDTH_MULTIPLIER: f32 = 1.8;
/// `TYPING_BRIDGE_RIGHT_SHIFT_RATIO`: how much of its extra width the pill moves right.
pub const TYPING_BRIDGE_SHIFT_RATIO: f32 = 0.35;
/// `TYPING_DOT_SIZE_RATIO` and `TYPING_DOT_GAP_RATIO` (`BaseAvatar.tsx`), of the pill's height.
const TYPING_DOT_SIZE_RATIO: f32 = 0.25;
const TYPING_DOT_GAP_RATIO: f32 = 0.12;

/// Where the typing pill that replaces the presence dot sits (`getAvatarStatusLayout`'s
/// `innerTyping*` and `renderTypingCutouts`, #383), in logical pixels from the avatar's
/// top-left corner. It grows left from the dot and moves a little right, past the avatar's
/// edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypingGeometry {
    /// The pill, in the status colour.
    pub pill: Rectangle,
    /// The surround: a capsule of `radius` from the centre `left` to the centre `right`, at
    /// height `cy`.
    pub left: f32,
    pub right: f32,
    pub cy: f32,
    pub radius: f32,
    /// The three white dots' diameter and the gap between them.
    pub dot: f32,
    pub gap: f32,
}

/// The typing pill of an avatar of `avatar_size` (`getAvatarStatusLayout`).
#[must_use]
pub fn typing_geometry(avatar_size: f32) -> TypingGeometry {
    let status = status_geometry(avatar_size);
    let width = (status.size * TYPING_WIDTH_MULTIPLIER).round();
    let extend = (width - status.size).max(0.0);
    let shift = extend * TYPING_BRIDGE_SHIFT_RATIO;
    let right_edge = status.cx + status.size / 2.0 + shift;
    TypingGeometry {
        pill: Rectangle {
            x: right_edge - width,
            y: status.cy - status.size / 2.0,
            width,
            height: status.size,
        },
        left: status.cx - extend + shift,
        right: status.cx + shift,
        cy: status.cy,
        radius: status.radius,
        dot: (status.size * TYPING_DOT_SIZE_RATIO).round(),
        gap: (status.size * TYPING_DOT_GAP_RATIO).round(),
    }
}

/// Draws the typing pill of an avatar of `size` at `origin` (its top-left corner): the
/// surround in `backdrop`, the pill in `color` and its three white dots. The dots stay lit,
/// as the original's do while the window is not focused (their blink is not drawn).
pub(crate) fn draw_typing(
    renderer: &mut iced::Renderer,
    origin: Point,
    size: f32,
    color: Color,
    backdrop: Color,
) {
    use iced::advanced::renderer::{Quad, Renderer as _};
    let geometry = typing_geometry(size);
    let quad = |bounds: Rectangle, radius: f32| Quad {
        bounds,
        border: border::rounded(radius),
        ..Quad::default()
    };
    let surround = Rectangle {
        x: origin.x + geometry.left - geometry.radius,
        y: origin.y + geometry.cy - geometry.radius,
        width: geometry.right - geometry.left + 2.0 * geometry.radius,
        height: 2.0 * geometry.radius,
    };
    let pill = Rectangle {
        x: origin.x + geometry.pill.x,
        y: origin.y + geometry.pill.y,
        ..geometry.pill
    };
    renderer.with_layer(surround, |renderer| {
        renderer.fill_quad(quad(surround, geometry.radius), backdrop);
    });
    renderer.with_layer(surround, |renderer| {
        renderer.fill_quad(quad(pill, pill.height / 2.0), color);
        let total = 3.0 * geometry.dot + 2.0 * geometry.gap;
        let mut x = pill.center_x() - total / 2.0;
        let y = pill.center_y() - geometry.dot / 2.0;
        for _ in 0..3 {
            let dot = Rectangle {
                x,
                y,
                width: geometry.dot,
                height: geometry.dot,
            };
            renderer.fill_quad(quad(dot, geometry.dot / 2.0), Color::WHITE);
            x += geometry.dot + geometry.gap;
        }
    });
}

/// An avatar-sized box that draws the typing pill over the avatar (see [`draw_typing`]).
struct TypingBadge {
    size: f32,
    color: Color,
    backdrop: Color,
}

impl<Message> iced::advanced::Widget<Message, Theme, iced::Renderer> for TypingBadge {
    fn size(&self) -> iced::Size<Length> {
        iced::Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }

    fn layout(
        &mut self,
        _tree: &mut iced::advanced::widget::Tree,
        _renderer: &iced::Renderer,
        limits: &iced::advanced::layout::Limits,
    ) -> iced::advanced::layout::Node {
        iced::advanced::layout::Node::new(limits.resolve(
            Length::Fixed(self.size),
            Length::Fixed(self.size),
            iced::Size::new(self.size, self.size),
        ))
    }

    fn draw(
        &self,
        _tree: &iced::advanced::widget::Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &iced::advanced::renderer::Style,
        layout: iced::advanced::Layout<'_>,
        _cursor: iced::mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds
            .expand(self.size / 2.0)
            .intersection(viewport)
            .is_none()
        {
            return;
        }
        draw_typing(
            renderer,
            bounds.position(),
            self.size,
            self.color,
            self.backdrop,
        );
    }
}

/// The colour of the typing pill for `status` (an offline or unknown status types in the
/// offline colour, as `BaseAvatar` does).
#[must_use]
pub fn typing_color(status: Option<&UserStatus>) -> Color {
    status.map_or_else(|| status_color(&UserStatus::Offline), status_color)
}

/// The dot colour of a status (`--status-*`); invisible and unknown statuses look offline,
/// as in the web app's `StatusIndicator`.
#[must_use]
pub fn status_color(status: &UserStatus) -> Color {
    let theme = crate::theme::view_theme();
    let colors = theme.colors();
    match status {
        UserStatus::Online => colors.status_online,
        UserStatus::Idle => colors.status_idle,
        UserStatus::Dnd => colors.status_dnd,
        UserStatus::Offline | UserStatus::Invisible | UserStatus::Unknown(_) => {
            colors.status_offline
        }
    }
}

/// A round avatar of `size` logical pixels, with a presence dot when `presence` is given and
/// the avatar is larger than 16 px. The dot's surround is `--background-secondary` (channel
/// sidebar and member list); use [`view_on`] on other surfaces.
pub fn view<'a, Message: 'a>(
    source: Source,
    size: f32,
    presence: Option<UserStatus>,
) -> Element<'a, Message, Theme> {
    view_on(
        source,
        size,
        presence,
        crate::theme::view_color(|colors| colors.background_secondary),
    )
}

/// [`view`] on a surface of colour `backdrop`.
pub fn view_on<'a, Message: 'a>(
    source: Source,
    size: f32,
    presence: Option<UserStatus>,
    backdrop: Color,
) -> Element<'a, Message, Theme> {
    view_faded(source, size, presence, backdrop, 1.0)
}

/// [`view_on`] with the presence dot turned into the typing pill while `typing`
/// (`StatusAwareAvatar isTyping`, the DM list, #383); the pill shows on an offline user too.
pub fn view_typing<'a, Message: 'a>(
    source: Source,
    size: f32,
    presence: Option<UserStatus>,
    backdrop: Color,
    typing: bool,
) -> Element<'a, Message, Theme> {
    let size = if size.is_finite() { size.max(0.0) } else { 0.0 };
    if !typing || size <= 16.0 {
        return view_on(source, size, presence, backdrop);
    }
    let color = typing_color(presence.as_ref());
    Stack::new()
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .push(view_faded(source, size, None, backdrop, 1.0))
        .push(Element::new(TypingBadge {
            size,
            color,
            backdrop,
        }))
        .into()
}

/// [`view_on`] with the picture drawn at `opacity` (an offline member, 0.3).
pub fn view_faded<'a, Message: 'a>(
    source: Source,
    size: f32,
    presence: Option<UserStatus>,
    backdrop: Color,
    opacity: f32,
) -> Element<'a, Message, Theme> {
    let size = if size.is_finite() { size.max(0.0) } else { 0.0 };
    let face: Element<'a, Message, Theme> = match source {
        Source::Image(handle) => face_image(handle, size, opacity),
        Source::Default(index) => face_image(default_avatar(index), size, opacity),
        Source::Placeholder => disc(
            size,
            crate::theme::view_color(|colors| colors.background_secondary_alt).scale_alpha(opacity),
        ),
    };
    // `supportsStatus` in the web app's `AvatarStatusLayout.ts`.
    let Some(status) = presence.filter(|_| size > 16.0) else {
        return face;
    };

    let geometry = status_geometry(size);
    let place = |element: Element<'a, Message, Theme>, diameter: f32| {
        container(element)
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .padding(Padding {
                top: geometry.cy - diameter / 2.0,
                left: geometry.cx - diameter / 2.0,
                right: 0.0,
                bottom: 0.0,
            })
    };
    Stack::new()
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .push(face)
        .push(place(
            disc(geometry.radius * 2.0, backdrop),
            geometry.radius * 2.0,
        ))
        .push(place(
            disc(geometry.size, status_color(&status)),
            geometry.size,
        ))
        .into()
}

/// The picture, round on both renderers (the software one ignores a border radius, #1065).
fn face_image<'a, Message: 'a>(
    handle: Handle,
    size: f32,
    opacity: f32,
) -> Element<'a, Message, Theme> {
    super::round_image::view(handle, size, opacity)
}

/// A filled circle.
fn disc<'a, Message: 'a>(diameter: f32, color: Color) -> Element<'a, Message, Theme> {
    container(Space::new())
        .width(Length::Fixed(diameter))
        .height(Length::Fixed(diameter))
        .style(move |_theme: &Theme| container::Style {
            background: Some(color.into()),
            border: border::rounded(diameter / 2.0),
            ..container::Style::default()
        })
        .into()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use iced::advanced::image::Handle as RawHandle;
    use iced::futures::future::BoxFuture;
    use url::Url;

    use super::*;
    use crate::images::{ImageError, ImageLoader, LoadedImage, Picture};

    struct NoLoader;

    impl ImageLoader for NoLoader {
        fn load(&self, _url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
            Box::pin(async { Err(ImageError("offline".to_owned())) })
        }
    }

    #[test]
    fn every_default_avatar_decodes_to_a_square_rgba_image() {
        for index in 0..6 {
            match default_avatar(index) {
                RawHandle::Rgba { width, height, .. } => {
                    assert_eq!((width, height), (DEFAULT_AVATAR_EDGE, DEFAULT_AVATAR_EDGE));
                }
                other => panic!("default avatar {index} is not RGBA: {other:?}"),
            }
        }
        // Out-of-range indices wrap instead of panicking.
        assert_eq!(default_avatar(6).id(), default_avatar(0).id());
        assert_eq!(default_avatar(255).id(), default_avatar(3).id());
    }

    #[test]
    fn status_geometry_matches_the_web_app_table() {
        assert_eq!(status_geometry(40.0), geometry(12.0, 34.0, 9.0));
        assert_eq!(status_geometry(32.0), geometry(10.0, 27.0, 8.0));
        assert_eq!(status_geometry(120.0), geometry(24.0, 100.0, 16.8));
        // Between 40 and 44: halfway.
        assert_eq!(status_geometry(42.0), geometry(13.0, 36.0, 9.5));
        // Beyond the ends: scaled.
        assert_eq!(status_geometry(240.0), geometry(48.0, 200.0, 33.6));
        assert_eq!(status_geometry(8.0), geometry(5.0, 6.5, 2.5));
        // Nonsense sizes do not panic.
        let _ = status_geometry(f32::NAN);
        let _ = status_geometry(-1.0);
        let _ = status_geometry(f32::INFINITY);
    }

    /// `getAvatarStatusLayout(32)`: a 10 px dot becomes an 18 px pill moved 2.8 px right,
    /// its surround a capsule of the dot's radius (#383).
    #[test]
    fn typing_pill_matches_the_web_app_layout() {
        let geometry = typing_geometry(32.0);
        assert!((geometry.pill.width - 18.0).abs() < 1e-4);
        assert!((geometry.pill.height - 10.0).abs() < 1e-4);
        // innerTypingRight = 32 - 27 - 5 - 2.8 = -2.8: the pill ends past the edge.
        assert!((geometry.pill.x + geometry.pill.width - 34.8).abs() < 1e-4);
        assert!((geometry.pill.y - 22.0).abs() < 1e-4);
        assert!((geometry.left - 21.8).abs() < 1e-4);
        assert!((geometry.right - 29.8).abs() < 1e-4);
        assert!((geometry.radius - 8.0).abs() < 1e-4);
        assert!((geometry.dot - 3.0).abs() < 1e-4);
        assert!((geometry.gap - 1.0).abs() < 1e-4);
        // The pill sits inside its surround.
        assert!(geometry.pill.x >= geometry.left - geometry.radius);
        assert!(geometry.pill.x + geometry.pill.width <= geometry.right + geometry.radius);
        assert_eq!(typing_color(None), status_color(&UserStatus::Offline));
    }

    #[test]
    fn status_colors_come_from_the_tokens() {
        let colors = &crate::theme::DARK.colors;
        assert_eq!(status_color(&UserStatus::Online), colors.status_online);
        assert_eq!(status_color(&UserStatus::Idle), colors.status_idle);
        assert_eq!(status_color(&UserStatus::Dnd), colors.status_dnd);
        assert_eq!(status_color(&UserStatus::Offline), colors.status_offline);
        assert_eq!(status_color(&UserStatus::Invisible), colors.status_offline);
        assert_eq!(
            status_color(&UserStatus::Unknown("streaming".to_owned())),
            colors.status_offline
        );
    }

    #[test]
    fn remote_avatar_is_a_placeholder_until_loaded() {
        let mut images = Images::new(Arc::new(NoLoader));
        let url = Url::parse("https://media.example/avatars/1/abc.webp?size=128").expect("url");
        let source = AvatarSource::Url(url.clone());

        assert!(matches!(resolve(&images, &source), Source::Placeholder));
        let _ = request(&mut images, &source);
        assert!(matches!(resolve(&images, &source), Source::Placeholder));

        images.update(images::Message::Loaded {
            url,
            result: Ok(Picture::Still(Handle::from_rgba(1, 1, vec![0, 0, 0, 255]))),
        });
        assert!(matches!(resolve(&images, &source), Source::Image(_)));
        assert!(matches!(
            resolve(&images, &AvatarSource::Default(4)),
            Source::Default(4)
        ));
    }

    #[test]
    fn view_builds_for_every_source_and_odd_sizes() {
        let sources = || {
            [
                Source::Image(Handle::from_rgba(1, 1, vec![0, 0, 0, 255])),
                Source::Default(2),
                Source::Placeholder,
            ]
        };
        for size in [0.0, 16.0, 40.0, 80.0, f32::NAN, -4.0] {
            for source in sources() {
                let _: Element<'_, (), Theme> = view(source.clone(), size, None);
                let _: Element<'_, (), Theme> = view(source, size, Some(UserStatus::Idle));
            }
        }
    }
}
