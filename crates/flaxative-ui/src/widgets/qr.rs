//! A QR code drawn as quads (Settings spec §8.5): the two-factor set-up's code, as the
//! original's `QRCodeCanvas` (`fork:fluxer_app/src/features/ui/components/QRCodeCanvas.tsx`)
//! draws it: the code 100 px wide with no quiet zone, black modules on a white plate with
//! 10 px of padding and rounded corners, error correction "M" (the default of the `qrcode`
//! package the original uses).
//!
//! The modules come from the `qrcode` crate each time the view is built and are drawn at draw
//! time, as a canvas would: the code never becomes an image handle, a file, a cache entry or
//! a clipboard image, and nothing of it outlives the view that drew it. The text it encodes
//! is a secret (an `otpauth://` link), so [`Modules`] and [`Qr`] debug as their name only.
//!
//! Black and white are not theme colours: a code must be dark on light in every theme to scan,
//! and the original paints `#000000` on `white` whatever the theme.

use std::fmt;

use iced::advanced::renderer::{self, Quad, Renderer as _};
use iced::advanced::widget::Tree;
use iced::advanced::{Layout, Widget, layout};
use iced::{Border, Color, Element as IcedElement, Length, Rectangle, Size, mouse};

use crate::theme::Theme;

/// `QRCodeCanvas`'s `size = 100`: the code's own width.
pub const CODE_SIZE: f32 = 100.0;
/// `const padding = 10`: the white plate around the code.
pub const PADDING: f32 = 10.0;
/// `borderRadius: remFromPx(10)`.
const RADIUS: f32 = 10.0;
/// `color: {dark: '#000000'}`: the same in every theme (see the module docs).
const DARK: Color = Color::BLACK;
/// `fillStyle = 'white'`.
const LIGHT: Color = Color::WHITE;

/// The modules of a code: `width × width`, row by row, `true` for dark.
#[derive(Clone, PartialEq, Eq)]
pub struct Modules {
    width: usize,
    dark: Vec<bool>,
}

impl fmt::Debug for Modules {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Modules")
    }
}

impl Modules {
    /// Encodes `text` at error correction "M"; `None` when it does not fit in a code.
    #[must_use]
    pub fn encode(text: &str) -> Option<Self> {
        let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
        Some(Self {
            width: code.width(),
            dark: code
                .to_colors()
                .into_iter()
                .map(|color| color == qrcode::Color::Dark)
                .collect(),
        })
    }

    /// The modules per side.
    #[must_use]
    pub fn width(&self) -> usize {
        self.width
    }

    /// Whether the module in column `x`, row `y` is dark (`false` outside the code).
    #[must_use]
    pub fn is_dark(&self, x: usize, y: usize) -> bool {
        x < self.width && self.dark.get(y * self.width + x).copied().unwrap_or(false)
    }

    /// The runs of dark modules of row `y`: `(first column, length)`.
    fn runs(&self, y: usize) -> Vec<(usize, usize)> {
        let mut runs = Vec::new();
        let mut x = 0;
        while x < self.width {
            if self.is_dark(x, y) {
                let start = x;
                while x < self.width && self.is_dark(x, y) {
                    x += 1;
                }
                runs.push((start, x - start));
            } else {
                x += 1;
            }
        }
        runs
    }
}

/// The widget: the white plate, `CODE_SIZE + 2 × PADDING` square, with the code on it.
pub struct Qr {
    modules: Modules,
}

impl fmt::Debug for Qr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Qr")
    }
}

impl Qr {
    /// The whole widget's side.
    pub const SIDE: f32 = CODE_SIZE + 2.0 * PADDING;
}

/// The code of `text`; `None` when it does not fit in one (the modal then shows the setup
/// key alone).
#[must_use]
pub fn qr<'a, Message: 'a>(text: &str) -> Option<IcedElement<'a, Message, Theme, iced::Renderer>> {
    Modules::encode(text).map(|modules| IcedElement::new(Qr { modules }))
}

/// Where module edge `index` of `count` falls in a code `size` wide, rounded to a whole
/// pixel so neighbouring modules meet without a seam.
#[expect(
    clippy::cast_precision_loss,
    reason = "a code has at most 177 modules per side"
)]
fn edge(index: usize, count: usize, size: f32) -> f32 {
    (index as f32 * size / count.max(1) as f32).round()
}

impl<Message> Widget<Message, Theme, iced::Renderer> for Qr {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(Self::SIDE), Length::Fixed(Self::SIDE))
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.resolve(
            Length::Fixed(Self::SIDE),
            Length::Fixed(Self::SIDE),
            Size::new(Self::SIDE, Self::SIDE),
        ))
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.intersection(viewport).is_none() {
            return;
        }
        renderer.fill_quad(
            Quad {
                bounds,
                border: Border::default().rounded(RADIUS),
                ..Quad::default()
            },
            LIGHT,
        );
        let (left, top) = ((bounds.x + PADDING).round(), (bounds.y + PADDING).round());
        let count = self.modules.width;
        for y in 0..count {
            let (y0, y1) = (edge(y, count, CODE_SIZE), edge(y + 1, count, CODE_SIZE));
            for (x, run) in self.modules.runs(y) {
                let (x0, x1) = (edge(x, count, CODE_SIZE), edge(x + run, count, CODE_SIZE));
                renderer.fill_quad(
                    Quad {
                        bounds: Rectangle {
                            x: left + x0,
                            y: top + y0,
                            width: x1 - x0,
                            height: y1 - y0,
                        },
                        ..Quad::default()
                    },
                    DARK,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_cover_the_code_without_gaps() {
        let count = 29;
        assert!(edge(0, count, CODE_SIZE).abs() < f32::EPSILON);
        assert!((edge(count, count, CODE_SIZE) - CODE_SIZE).abs() < f32::EPSILON);
        for index in 0..count {
            assert!(edge(index + 1, count, CODE_SIZE) > edge(index, count, CODE_SIZE));
        }
    }

    #[test]
    fn runs_join_neighbouring_dark_modules() {
        let modules = Modules {
            width: 5,
            dark: vec![
                true, true, false, true, false, //
                false, false, false, false, false, //
                true, true, true, true, true, //
                false, false, false, false, false, //
                false, false, false, false, false,
            ],
        };
        assert_eq!(modules.runs(0), vec![(0, 2), (3, 1)]);
        assert!(modules.runs(1).is_empty());
        assert_eq!(modules.runs(2), vec![(0, 5)]);
        assert!(!modules.is_dark(7, 0));
        assert_eq!(format!("{modules:?}"), "Modules");
    }
}
