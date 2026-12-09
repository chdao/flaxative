//! Built-in name banners (preset banners spec, 2026-12-08; Charles: "can we add more
//! 'generic' name banners?"): twenty gradients, patterns and plain tones a member can wear
//! behind their member-list row, drawn by the client from a recipe it ships.
//!
//! A preset banner is not a picture file: the server sends a code, and the client draws the
//! banner from [`catalogue`]'s recipe of that code with [`paint`], pure computation, the same
//! bytes on every machine. No bitmap, no SVG, nothing downloaded. All the art is original to
//! this project (`crates/flaxative-ui/README.md`, "Preset banners").
//!
//! The drawn raster is the picture of the picture-banner layer (`nameplate`): its dimming
//! towards the left, the scrim behind the row's text and the rounded corners keep the name at
//! `nameplate::MIN_CONTRAST` whatever the art (spec §5.4).

//!
//! **Drawing** (spec §6.2, §6.3): [`raster`] paints a recipe once per texture size (twice the
//! row, `flag_banner::texture_for_row`) off the UI thread, and [`layer`] lays the raster under
//! a member row exactly as `nameplate::layer` lays a picture of the same pixels: the art clipped
//! to the row, the scrim behind the text and the dimming gradient, the corner ring, all at the
//! row's opacity. A preset row is a picture-banner row whose picture the client painted.
//!
//! **Still** (not hovered, before the banner dwell, reduced motion, the window not focused, a
//! recipe that does not move, the software renderer, a failed pipeline, `FLUXER_NO_FLAG_WAVE`):
//! the raster as an image.
//!
//! **Moving** ([`Motion::Moving`]: the hovered row after the banner dwell, or the picker's
//! samples; the gates of `media::member_banner_animates`): the GPU draws the same raster through
//! [`motion`]'s shader (a sheen, a flow or a twinkle, spec §5.3), growing in from the still.
//! Only iced's wgpu renderer has primitives: anywhere else the still is drawn.

pub mod catalogue;
pub mod motion;
pub mod paint;
pub mod raster;

use iced::advanced::image::{self as advanced_image, Renderer as _};
use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::Tree;
use iced::advanced::{Layout, Widget, layout};
use iced::widget::shader::Shader;
use iced::{Background, Color, Element as IcedElement, Length, Rectangle, Size, mouse};

pub use catalogue::{Group, MotionKind, Recipe};
pub use fluxer_proto::models::PresetCode;
pub use raster::{Banner, Cache, Lookup};

use crate::theme::Theme;
use crate::widgets::flag_banner::{draws_primitives, wave};
use crate::widgets::nameplate;

/// How a preset is drawn this frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    /// The still banner.
    Still,
    /// Moving, `since` seconds after the motion began (the shader's time and ramp); drawn as
    /// the still where motion cannot be drawn ([`motion::available`]) and for a recipe that
    /// does not move.
    Moving { since: f32 },
}

/// The texture size a row of `row`'s size paints its preset at: the whole row, at twice its
/// size (`flag_banner::texture_for_row`, within the flags' byte cap).
#[must_use]
pub fn texture_for_row(row: Size) -> (u32, u32) {
    crate::widgets::flag_banner::texture_for_row(row)
}

/// The preset layer of a row of `row`'s size: `banner` (its raster, [`Cache::lookup`]) over the
/// whole row, dimmed towards the left, under the scrim behind the row's text, which reaches
/// `text_width` from the row's left edge; in `theme`'s colours, the art at `opacity`, its
/// corners cut in the member list's surface. What `nameplate::layer` draws for a picture of the
/// same pixels (spec §6.3). Put it under the row's content (`stack(..).push_under(..)`).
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
    IcedElement::new(PresetLayer {
        banner: banner.clone(),
        row,
        text_width: finite(text_width, 0.0).max(0.0),
        background: theme.colors().background_secondary,
        dim_alpha: nameplate::dim_alpha(theme),
        scrim_alpha: nameplate::scrim_alpha(theme),
        radius: nameplate::corner_radius(theme),
        around,
        opacity: finite(opacity, 1.0).clamp(0.0, 1.0),
        motion,
    })
}

/// See [`layer`].
struct PresetLayer {
    banner: Banner,
    row: Size,
    text_width: f32,
    /// The row's background (the member list's surface).
    background: Color,
    /// The dimming gradient's alpha at the row's left edge (`nameplate::dim_alpha`).
    dim_alpha: f32,
    /// The scrim's alpha behind the text (`nameplate::scrim_alpha`).
    scrim_alpha: f32,
    radius: f32,
    around: Color,
    opacity: f32,
    motion: Motion,
}

/// The size of the raster behind `banner`.
fn raster_size(banner: &Banner) -> Size {
    match &banner.handle {
        iced::widget::image::Handle::Rgba { width, height, .. } =>
        {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a raster's side is at most 1024"
            )]
            Size::new(*width as f32, *height as f32)
        }
        _ => Size::ZERO,
    }
}

impl<Message> Widget<Message, Theme, iced::Renderer> for PresetLayer {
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
        // its parent's clip), as the picture banner's layer is.
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        // The art is painted at the row's aspect, so this is the row itself up to the texture
        // size's rounding; placed as the picture banner places a picture, so that the two
        // layers draw the same pixels.
        let cover = nameplate::cover_rect(raster_size(&self.banner), bounds.size());
        let target = Rectangle {
            x: bounds.x + cover.x,
            y: bounds.y + cover.y,
            ..cover
        };
        // Motion only where it can be drawn (the wgpu renderer, the objects not failed, not
        // turned off) and for a recipe that moves: anywhere else the still.
        wave::note_renderer(draws_primitives(renderer));
        renderer.with_layer(clip, |renderer| match self.motion {
            Motion::Moving { since }
                if draws_primitives(renderer)
                    && motion::available()
                    && motion::moves(self.banner.recipe) =>
            {
                draw_moving(
                    renderer,
                    theme,
                    style,
                    &self.banner,
                    target,
                    clip,
                    since,
                    self.opacity,
                );
            }
            Motion::Still | Motion::Moving { .. } => {
                let mut image = advanced_image::Image::new(self.banner.handle.clone());
                image.opacity = self.opacity;
                renderer.draw_image(image, target, clip);
            }
        });
        // Above the art (a layer draws its quads under its images): the dimming, then the
        // corners outside the rounded box.
        renderer.with_layer(clip, |renderer| {
            self.draw_dimming(renderer, bounds);
            renderer.fill_quad(
                nameplate::corner_ring(bounds, self.radius, self.around),
                Color::TRANSPARENT,
            );
        });
    }
}

/// The moving preset: the shader widget is the one public way to hand iced_wgpu a primitive
/// (as the flags' wave does), drawn at `target`.
fn draw_moving(
    renderer: &mut iced::Renderer,
    theme: &Theme,
    style: &renderer::Style,
    banner: &Banner,
    target: Rectangle,
    clip: Rectangle,
    since: f32,
    opacity: f32,
) {
    let program = motion::Program {
        handle: banner.handle.clone(),
        uniform: motion::uniform(since, opacity, banner.recipe),
    };
    let shader: Shader<(), motion::Program> = Shader::new(program)
        .width(Length::Fixed(target.width))
        .height(Length::Fixed(target.height));
    let tree = Tree {
        tag: <Shader<(), motion::Program> as Widget<(), Theme, iced::Renderer>>::tag(&shader),
        state: <Shader<(), motion::Program> as Widget<(), Theme, iced::Renderer>>::state(&shader),
        children: Vec::new(),
    };
    let node = layout::Node::new(target.size()).move_to(target.position());
    <Shader<(), motion::Program> as Widget<(), Theme, iced::Renderer>>::draw(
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

impl PresetLayer {
    /// The scrim behind the text, then the gradient where it is the darker of the two: the
    /// background at `nameplate::dimming_at` over the art, as the picture banner's layer
    /// draws it.
    fn draw_dimming(&self, renderer: &mut iced::Renderer, bounds: Rectangle) {
        let width = bounds.width;
        let scrim = self.scrim_alpha;
        let end = (self.text_width + nameplate::SCRIM_PAD).min(width);
        nameplate::draw_scrim(renderer, bounds, self.text_width, scrim, self.background);
        // Over it, the gradient by as much as it is darker than the scrim: the background at
        // `g` over the scrim's `s` gives `g` when it is drawn at `(g - s) / (1 - s)`.
        let reach = width * nameplate::FADE_END;
        if reach <= 0.0 || self.dim_alpha <= 0.0 {
            return;
        }
        let excess = |fraction: f32| {
            let x = fraction * reach;
            let g = nameplate::gradient_alpha(self.dim_alpha, x / width);
            let s = nameplate::scrim_at(x, width, self.text_width, scrim);
            if s >= 1.0 {
                0.0
            } else {
                ((g - s) / (1.0 - s)).max(0.0)
            }
        };
        let kinks = [end / reach, (end + nameplate::SCRIM_FADE) / reach];
        let stops = nameplate::fit_stops(excess, &kinks);
        if stops.iter().all(|&(_, alpha)| alpha <= 0.0) {
            return;
        }
        renderer.fill_quad(
            Quad {
                bounds: Rectangle {
                    width: reach,
                    ..bounds
                },
                ..Quad::default()
            },
            Background::Gradient(nameplate::horizontal(&stops, self.background)),
        );
    }
}
