//! Round pictures on both renderers (#1065).
//!
//! iced's software renderer ignores an image's border radius (`iced_tiny_skia` 0.14.1,
//! `engine.rs` `draw_image` draws the raster without it), so on a machine without a usable
//! GPU every round avatar came out square (only the in-game overlay masked its own). The
//! avatars of the client and of the overlay are masked here, only when the software renderer
//! draws them: [`masked`] is the picture cut to its centred square with the
//! outside of the inscribed circle made transparent (anti-aliased), kept per image so it is
//! made once. The wgpu renderer keeps drawing the picture itself with its border radius.
//!
//! [`view`] is a round picture of a fixed edge (an avatar); [`for_renderer`] is the handle a
//! widget that draws its own images (the group DM cluster) passes to `draw_image`.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

use iced::advanced::image::{self as advanced_image, Renderer as _};
use iced::advanced::renderer;
use iced::advanced::widget::Tree;
use iced::advanced::{Layout, Widget, layout};
use iced::widget::image::{FilterMethod, Handle};
use iced::{ContentFit, Element, Length, Rectangle, Size, mouse};
use image::RgbaImage;

use crate::theme::Theme;

/// At most this many masked pictures are kept; past it the store starts again (an animated
/// avatar makes one per frame).
const MAX_MASKED: usize = 512;

/// A picture of edge `size`, cut to a circle (`ContentFit::Cover`), at `opacity`.
pub fn view<'a, Message: 'a>(
    handle: Handle,
    size: f32,
    opacity: f32,
) -> Element<'a, Message, Theme> {
    let picture = iced::widget::image(handle.clone())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .content_fit(ContentFit::Cover)
        .opacity(opacity)
        .border_radius(size / 2.0)
        .into();
    Element::new(RoundImage {
        picture,
        handle,
        opacity,
    })
}

/// The handle to draw `handle` with on `renderer` as a round picture: itself on the wgpu
/// renderer (which honours the border radius), [`masked`] on the software renderer.
#[must_use]
pub fn for_renderer(renderer: &iced::Renderer, handle: &Handle) -> Handle {
    if is_software(renderer) {
        masked(handle)
    } else {
        handle.clone()
    }
}

/// Whether `renderer` is iced's software renderer (tiny-skia), the one that ignores an
/// image's border radius.
#[must_use]
pub fn is_software(renderer: &iced::Renderer) -> bool {
    !matches!(renderer, iced::Renderer::Primary(_))
}

/// `handle`'s picture cut to its centred square and masked to the circle it holds, made once
/// per image. A picture that cannot be read here (a file path, undecodable bytes) is given
/// back as it is.
#[must_use]
pub fn masked(handle: &Handle) -> Handle {
    static MASKED: OnceLock<Mutex<HashMap<advanced_image::Id, Handle>>> = OnceLock::new();
    let store = MASKED.get_or_init(Mutex::default);
    let id = handle.id();
    if let Some(found) = store
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&id)
    {
        return found.clone();
    }
    let picture = match handle {
        Handle::Rgba {
            width,
            height,
            pixels,
            ..
        } => RgbaImage::from_raw(*width, *height, pixels.to_vec()),
        Handle::Bytes(_, bytes) => image::load_from_memory(bytes)
            .ok()
            .map(image::DynamicImage::into_rgba8),
        // No I/O from the UI: a path is drawn as it is.
        Handle::Path(..) => None,
    };
    let Some(picture) = picture else {
        return handle.clone();
    };
    let round = round(picture);
    let made = Handle::from_rgba(round.width(), round.height(), round.into_raw());
    let mut store = store.lock().unwrap_or_else(PoisonError::into_inner);
    if store.len() >= MAX_MASKED {
        store.clear();
    }
    store.insert(id, made.clone());
    made
}

/// `picture` cut to its centred square, with each pixel's alpha multiplied by how much of it
/// the inscribed circle covers (sampled 4 × 4 times; straight alpha).
#[must_use]
pub fn round(picture: RgbaImage) -> RgbaImage {
    let side = picture.width().min(picture.height());
    let mut square = if picture.width() == picture.height() {
        picture
    } else {
        image::imageops::crop_imm(
            &picture,
            (picture.width() - side) / 2,
            (picture.height() - side) / 2,
            side,
            side,
        )
        .to_image()
    };
    const SAMPLES: u32 = 4;
    #[expect(clippy::cast_precision_loss, reason = "picture edges are small")]
    let radius = side as f32 / 2.0;
    for (x, y, pixel) in square.enumerate_pixels_mut() {
        let mut inside = 0u32;
        for sy in 0..SAMPLES {
            for sx in 0..SAMPLES {
                #[expect(clippy::cast_precision_loss, reason = "small pixel coordinates")]
                let (px, py) = (
                    x as f32 + (sx as f32 + 0.5) / SAMPLES as f32 - radius,
                    y as f32 + (sy as f32 + 0.5) / SAMPLES as f32 - radius,
                );
                if px * px + py * py <= radius * radius {
                    inside += 1;
                }
            }
        }
        let alpha = u32::from(pixel.0[3]) * inside / (SAMPLES * SAMPLES);
        pixel.0[3] = u8::try_from(alpha).unwrap_or(u8::MAX);
    }
    square
}

/// See [`view`]: iced's image on the wgpu renderer, the masked picture on the software one.
struct RoundImage<'a, Message> {
    picture: Element<'a, Message, Theme>,
    handle: Handle,
    opacity: f32,
}

impl<Message> Widget<Message, Theme, iced::Renderer> for RoundImage<'_, Message> {
    fn size(&self) -> Size<Length> {
        self.picture.as_widget().size()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.picture)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.picture));
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.picture
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if !is_software(renderer) {
            self.picture.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout,
                cursor,
                viewport,
            );
            return;
        }
        let bounds = layout.bounds();
        if bounds.intersection(viewport).is_none() {
            return;
        }
        // The masked picture is square: drawn over the whole bounds, it is `Cover`.
        let mut image = advanced_image::Image::new(masked(&self.handle));
        image.filter_method = FilterMethod::Linear;
        image.opacity = self.opacity;
        image.snap = true;
        renderer.draw_image(image, bounds, bounds);
    }
}
