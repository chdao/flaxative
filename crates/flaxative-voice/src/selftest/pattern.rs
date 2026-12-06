//! The self-test's picture (#888): screen-like content that is hard to encode, so that a
//! bitrate that is not applied or a rate control that starves the picture shows as a low
//! PSNR — unlike `flaxative_video`'s colour bars, which compress to almost nothing and passed
//! the old self-test on a blocky stream.
//!
//! A page of "text" (pseudo-random 5×9 glyphs in 8×16 cells, dark on light, some lines
//! coloured) scrolls up 3 px per frame, like a document being read; a "video" window in the
//! lower right shows smooth gradients with grain moving diagonally 5 px per frame. Both are
//! made once per size and copied per frame, so frames are cheap at 1440p. Deterministic: the
//! same frame index gives the same picture, on every machine.

use std::sync::Arc;

use flaxative_video::{FrameData, VideoFrame};

/// Rows the page scrolls per frame.
const SCROLL: usize = 3;
/// Pixels the video window's content moves per frame, both ways.
const DRIFT: usize = 5;
/// Frames the page and the window have content for before they repeat.
const PERIOD: usize = 256;

/// A small deterministic hash (SplitMix64's finaliser).
fn hash(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// One 4:2:0 picture: Y, then U and V at half size.
#[derive(Clone)]
struct Planes {
    width: usize,
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
}

impl Planes {
    fn new(width: usize, height: usize) -> Self {
        let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
        Self {
            width,
            y: vec![0; width * height],
            u: vec![128; cw * ch],
            v: vec![128; cw * ch],
        }
    }
}

/// The pattern for one frame size.
#[derive(Clone)]
pub struct DetailPattern {
    width: usize,
    height: usize,
    /// The page, `height + SCROLL * PERIOD` rows.
    page: Planes,
    /// The window's texture, its size plus `DRIFT * PERIOD` both ways.
    window: Planes,
    /// The window's place and size in the frame: x, y, width, height (even).
    rect: (usize, usize, usize, usize),
}

impl DetailPattern {
    /// The pattern at `width` × `height` (even).
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let (width, height) = (width as usize, height as usize);
        let page = page(width, height + SCROLL * PERIOD);
        let rect_w = (width / 3) & !1;
        let rect_h = (height / 3) & !1;
        let rect = (
            (width - rect_w - width / 16) & !1,
            (height - rect_h - height / 16) & !1,
            rect_w,
            rect_h,
        );
        let window = window(rect_w + DRIFT * PERIOD, rect_h + DRIFT * PERIOD);
        Self {
            width,
            height,
            page,
            window,
            rect,
        }
    }

    /// Frame `n`, I420, at `timestamp_us`.
    #[must_use]
    pub fn frame(&self, n: usize, timestamp_us: i64) -> VideoFrame {
        let (w, h) = (self.width, self.height);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let scroll = (n % PERIOD) * SCROLL;
        let drift = (n % PERIOD) * DRIFT;
        let (rx, ry, rw, rh) = self.rect;
        let mut y = vec![0u8; w * h];
        let mut u = vec![0u8; cw * ch];
        let mut v = vec![0u8; cw * ch];
        for row in 0..h {
            let source = (row + scroll) * w;
            y[row * w..row * w + w].copy_from_slice(&self.page.y[source..source + w]);
        }
        let scroll_c = scroll / 2;
        for row in 0..ch {
            let source = (row + scroll_c) * cw;
            u[row * cw..row * cw + cw].copy_from_slice(&self.page.u[source..source + cw]);
            v[row * cw..row * cw + cw].copy_from_slice(&self.page.v[source..source + cw]);
        }
        let ww = self.window.width;
        for row in 0..rh {
            let source = (row + drift) * ww + drift;
            let target = (ry + row) * w + rx;
            y[target..target + rw].copy_from_slice(&self.window.y[source..source + rw]);
        }
        let wcw = ww.div_ceil(2);
        for row in 0..rh / 2 {
            let source = (row + drift / 2) * wcw + drift / 2;
            let target = (ry / 2 + row) * cw + rx / 2;
            u[target..target + rw / 2].copy_from_slice(&self.window.u[source..source + rw / 2]);
            v[target..target + rw / 2].copy_from_slice(&self.window.v[source..source + rw / 2]);
        }
        VideoFrame {
            width: w as u32,
            height: h as u32,
            timestamp_us,
            data: FrameData::I420 {
                y: Arc::from(y),
                u: Arc::from(u),
                v: Arc::from(v),
                strides: [w as u32, cw as u32, cw as u32],
            },
        }
    }
}

/// The page of text.
fn page(width: usize, height: usize) -> Planes {
    const CELL_W: usize = 8;
    const CELL_H: usize = 16;
    let mut planes = Planes::new(width, height);
    planes.y.fill(226);
    let (cw, _) = (width.div_ceil(2), height.div_ceil(2));
    for line in 0..height / CELL_H {
        let line_hash = hash(line as u64);
        // Some lines blank (paragraph breaks), some coloured (links, highlights).
        if line_hash.is_multiple_of(7) {
            continue;
        }
        let colour = match line_hash % 5 {
            0 => Some((170u8, 100u8)),
            1 => Some((100, 170)),
            _ => None,
        };
        // Lines of different lengths, indented now and then.
        let indent = (line_hash >> 8) as usize % 4 * 2;
        let length = width / CELL_W * (60 + (line_hash >> 16) as usize % 40) / 100;
        for cell in indent..length.min(width / CELL_W) {
            let glyph = hash(line_hash ^ (cell as u64).wrapping_mul(0x1000_0001));
            if glyph.is_multiple_of(9) {
                continue; // a space
            }
            let x0 = cell * CELL_W + 1;
            let y0 = line * CELL_H + 3;
            for gy in 0..9 {
                for gx in 0..5 {
                    if (glyph >> (gy * 5 + gx)) & 1 == 0 {
                        continue;
                    }
                    let (x, y) = (x0 + gx, y0 + gy);
                    planes.y[y * width + x] = 40;
                    if let Some((cu, cv)) = colour {
                        planes.u[(y / 2) * cw + x / 2] = cu;
                        planes.v[(y / 2) * cw + x / 2] = cv;
                    }
                }
            }
        }
    }
    planes
}

/// The video window's texture: smooth gradients with grain.
fn window(width: usize, height: usize) -> Planes {
    let mut planes = Planes::new(width, height);
    let cw = width.div_ceil(2);
    for y in 0..height {
        for x in 0..width {
            let smooth = 128.0
                + 60.0 * ((x as f64) / 37.0).sin() * ((y as f64) / 53.0).cos()
                + 30.0 * ((x + y) as f64 / 91.0).sin();
            let grain = (hash((y * width + x) as u64) % 25) as f64 - 12.0;
            planes.y[y * width + x] = (smooth + grain).clamp(16.0, 235.0) as u8;
        }
    }
    for y in 0..height.div_ceil(2) {
        for x in 0..cw {
            planes.u[y * cw + x] = (128.0 + 40.0 * ((x as f64) / 29.0).sin()) as u8;
            planes.v[y * cw + x] = (128.0 + 40.0 * ((y as f64) / 31.0).cos()) as u8;
        }
    }
    planes
}

/// The PSNR of the luma of `picture` against `original`, dB (99 for identical planes):
/// `10 log10(255² / MSE)`. `None` when the sizes differ or a plane is short.
#[must_use]
pub fn luma_psnr(picture: &VideoFrame, original: &VideoFrame) -> Option<f64> {
    if (picture.width, picture.height) != (original.width, original.height) {
        return None;
    }
    let (
        FrameData::I420 {
            y: a, strides: sa, ..
        },
        FrameData::I420 {
            y: b, strides: sb, ..
        },
    ) = (&picture.data, &original.data)
    else {
        return None;
    };
    let (w, h) = (picture.width as usize, picture.height as usize);
    let (sa, sb) = (sa[0] as usize, sb[0] as usize);
    let mut total = 0u64;
    for row in 0..h {
        let a = a.get(row * sa..row * sa + w)?;
        let b = b.get(row * sb..row * sb + w)?;
        total += a
            .iter()
            .zip(b)
            .map(|(x, y)| {
                let d = u64::from(x.abs_diff(*y));
                d * d
            })
            .sum::<u64>();
    }
    let mse = total as f64 / (w * h).max(1) as f64;
    if mse == 0.0 {
        return Some(99.0);
    }
    Some((10.0 * (255.0f64 * 255.0 / mse).log10()).min(99.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_deterministic_and_move() {
        let pattern = DetailPattern::new(320, 180);
        let a = pattern.frame(5, 0);
        assert_eq!(a, DetailPattern::new(320, 180).frame(5, 0));
        assert_eq!(luma_psnr(&a, &a), Some(99.0));
        let b = pattern.frame(6, 0);
        // Consecutive frames differ a lot (scrolling text): an encoder has work to do.
        let psnr = luma_psnr(&a, &b).unwrap();
        assert!(psnr < 15.0, "{psnr}");
        assert_eq!(a.width, 320);
    }

    #[test]
    fn psnr_needs_the_same_size() {
        let a = DetailPattern::new(64, 32).frame(0, 0);
        let b = DetailPattern::new(64, 34).frame(0, 0);
        assert_eq!(luma_psnr(&a, &b), None);
    }
}
