//! A member's flag behind their member-list row (flag banners, #1528; Charles, 2026-11-29:
//! "make it dynamic based on the selected country … bonus points if they're not generated
//! webp/gif and they're rendered realtime", then: "I'd prefer if they were like... angled (z
//! axis) and not that bright?", "ours fades to completely black on the left which I do not
//! like").
//!
//! A flag banner is not a picture file: the server sends a code ([`FlagCode`]), and the client
//! draws the flag from art it bundles ([`art`]: lipis/flag-icons for the countries, `EU` and
//! `UN`, Wikimedia Commons for Quebec and Maryland; no request), composed once per size and theme ([`compose`], [`raster`]), never per
//! frame: the flag's tint across the whole row at a rising alpha, the flag leaned, muted and
//! satin-shaded in the row's right part behind a slanted soft edge.
//!
//! **Layout.** The banner covers the whole row; over it the member banners' scrim behind the
//! row's text ([`nameplate::draw_scrim`], in the dark themes at [`SCRIM_SHARE`] of the
//! banners' alpha: the flag is muted and the tint faint where the text is, so a lighter scrim
//! keeps the name at [`nameplate::MIN_CONTRAST`]), then the corners outside the rounded box, as
//! for banners.
//!
//! **Still** (not hovered, reduced motion, the window not focused, the software renderer, a
//! failed pipeline): the banner as an image.
//!
//! **Waving** (the hovered row after the banner dwell, or the picker's preview; the gates of
//! `media::member_banner_animates`): the GPU draws the same banner through [`wave`]'s shader,
//! the wind moving the flag's part along its leaned stripes and a sheen travelling along the
//! slant; the tint does not move. Only iced's wgpu renderer has primitives: anywhere else the
//! still is drawn.

pub mod art;
pub mod compose;
pub mod raster;
pub mod wave;

use iced::advanced::image::{self as advanced_image, Renderer as _};
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::Tree;
use iced::advanced::{Layout, Widget, layout};
use iced::widget::shader::Shader;
use iced::{Color, Element as IcedElement, Length, Rectangle, Size, mouse};

pub use fluxer_proto::models::FlagCode;
pub use raster::{Banner, Cache, Lookup, Tones, texture_size};

use crate::theme::Theme;
use crate::widgets::nameplate;

/// The raster's resolution over the drawn size: twice, for sharpness on any monitor up to 2x.
pub const TEXTURE_SCALE: f32 = 2.0;
/// The share of the member banners' scrim alpha a flag row's scrim has in the dark themes
/// (the flag is muted dark there); the light theme keeps the banners' whole scrim (dark text
/// over a dark square of Maryland's needs it).
pub const SCRIM_SHARE: f32 = 0.6;

/// The texture size a row of `row`'s size draws its banner at: the whole row.
#[must_use]
pub fn texture_for_row(row: Size) -> (u32, u32) {
    texture_size(row)
}

/// How the flag is drawn this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    /// The still banner.
    Still,
    /// Waving, `since` seconds after the wave began (the shader's time and ramp).
    Waving { since: f32 },
}

/// The flag layer of a row of `row`'s size: `banner` (its picture, [`Cache::lookup`]) over the
/// whole row, under the scrim behind the row's text, which reaches `text_width` from the row's
/// left edge. In `theme`'s colours at `opacity`, its corners cut in the member list's surface.
/// Put it under the row's content (`stack(..).push_under(..)`).
#[must_use]
pub fn layer<'a, Message: 'a>(
    banner: &Banner,
    row: Size,
    text_width: f32,
    theme: &Theme,
    opacity: f32,
    motion: Motion,
) -> IcedElement<'a, Message, Theme, iced::Renderer> {
    layer_on(
        banner,
        row,
        text_width,
        theme,
        opacity,
        motion,
        theme.colors().background_secondary,
    )
}

/// [`layer`] on a row lying on `around` (the picker's sample rows).
#[must_use]
pub fn layer_on<'a, Message: 'a>(
    banner: &Banner,
    row: Size,
    text_width: f32,
    theme: &Theme,
    opacity: f32,
    motion: Motion,
    around: Color,
) -> IcedElement<'a, Message, Theme, iced::Renderer> {
    let finite = |value: f32, default: f32| if value.is_finite() { value } else { default };
    IcedElement::new(FlagLayer {
        banner: banner.clone(),
        row,
        text_width: finite(text_width, 0.0).max(0.0),
        background: theme.colors().background_secondary,
        scrim_alpha: if crate::theme::palette::is_light(theme) {
            nameplate::scrim_alpha(theme)
        } else {
            nameplate::scrim_alpha(theme) * SCRIM_SHARE
        },
        radius: nameplate::corner_radius(theme),
        around,
        opacity: finite(opacity, 1.0).clamp(0.0, 1.0),
        motion,
    })
}

/// See [`layer`].
struct FlagLayer {
    banner: Banner,
    row: Size,
    text_width: f32,
    background: Color,
    scrim_alpha: f32,
    radius: f32,
    around: Color,
    opacity: f32,
    motion: Motion,
}

/// Whether `renderer` draws wgpu primitives (the shader): only iced's wgpu renderer.
#[must_use]
pub fn draws_primitives(renderer: &iced::Renderer) -> bool {
    matches!(renderer, iced::Renderer::Primary(_))
}

impl<Message> Widget<Message, Theme, iced::Renderer> for FlagLayer {
    fn size(&self) -> Size<Length> {
        Size::new(
            Length::Fixed(self.row.width.max(0.0)),
            Length::Fixed(self.row.height.max(0.0)),
        )
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = <Self as Widget<Message, Theme, iced::Renderer>>::size(self);
        layout::Node::new(limits.resolve(size.width, size.height, Size::ZERO))
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.width <= 0.0 || bounds.height <= 0.0 {
            return;
        }
        // Clipped to the part of the row in the viewport (iced does not clip a new layer to
        // its parent's clip), as the banner layer is.
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        // The wave only where it can be drawn (the wgpu renderer, its objects not failed, not
        // turned off): anywhere else the still.
        wave::note_renderer(draws_primitives(renderer));
        renderer.with_layer(clip, |renderer| match self.motion {
            Motion::Waving { since } if draws_primitives(renderer) && wave::available() => {
                draw_wave(
                    renderer,
                    theme,
                    style,
                    &self.banner,
                    bounds,
                    clip,
                    since,
                    self.opacity,
                );
            }
            Motion::Waving { .. } | Motion::Still => {
                let mut image = advanced_image::Image::new(self.banner.handle.clone());
                image.opacity = self.opacity;
                renderer.draw_image(image, bounds, clip);
            }
        });
        // Above the banner: the scrim behind the text, then the corners outside the rounded
        // box.
        renderer.with_layer(clip, |renderer| {
            nameplate::draw_scrim(
                renderer,
                bounds,
                self.text_width,
                self.scrim_alpha,
                self.background,
            );
            renderer.fill_quad(
                nameplate::corner_ring(bounds, self.radius, self.around),
                Color::TRANSPARENT,
            );
        });
    }
}

/// The waving banner: the shader widget is the one public way to hand iced_wgpu a primitive
/// (as `window_corners` and the video widget do), drawn at `target`.
fn draw_wave(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    style: &renderer::Style,
    banner: &Banner,
    target: Rectangle,
    clip: Rectangle,
    since: f32,
    opacity: f32,
) {
    let program = wave::Program {
        handle: banner.handle.clone(),
        uniform: wave::uniform(since, opacity, banner.geometry),
    };
    let shader: Shader<(), wave::Program> = Shader::new(program)
        .width(Length::Fixed(target.width))
        .height(Length::Fixed(target.height));
    let tree = Tree {
        tag: <Shader<(), wave::Program> as Widget<(), Theme, iced::Renderer>>::tag(&shader),
        state: <Shader<(), wave::Program> as Widget<(), Theme, iced::Renderer>>::state(&shader),
        children: Vec::new(),
    };
    let node = layout::Node::new(target.size()).move_to(target.position());
    <Shader<(), wave::Program> as Widget<(), Theme, iced::Renderer>>::draw(
        &shader,
        &tree,
        renderer,
        theme,
        style,
        Layout::new(&node),
        mouse::Cursor::Unavailable,
        &clip,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_banner_covers_the_whole_row_at_twice_its_size() {
        assert_eq!(texture_for_row(Size::new(232.0, 40.0)), (464, 80));
        // A tall row within the byte cap.
        let (width, height) = texture_for_row(Size::new(232.0, 92.0));
        assert!((width * height * 4) as usize <= raster::MAX_TEXTURE_BYTES);
    }
}
