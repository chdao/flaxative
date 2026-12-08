//! The blurred background (spec §3.4, §9.4).
//!
//! The original blurs the whole frame with CSS `blur(<px>px)`, a Gaussian of that deviation
//! in the frame's pixels (effects `WebCameraEffectCanvasRenderer.ts:170-181`). Here each plane
//! is scaled down by 4 (by 2 below 720 rows) with a box average, blurred with three box passes
//! whose widths approximate a Gaussian of deviation `blur_pixels / scale` (Kovesi's widths,
//! less the spread the scaling adds, the remainder made up by small 3-tap passes), and scaled
//! back up bilinearly. The arithmetic is integer: 4 fractional bits through the
//! passes, a 16-bit reciprocal of the box width instead of a division per pixel, the scale-up
//! horizontal on the small rows first and vertical at full size in `u16` (camera backgrounds
//! spike §3: 0.77 ms at 720p where a straight transcription took 2.67 ms). Edges repeat the
//! border pixel, so borders do not darken.

use flaxative_video::{FrameError, VideoFrame};
use std::sync::Arc;

use crate::{I420Ref, Planes, half, writable, zeroed};

/// `round(4 + strength / 100 × 16)` pixels: 4 at 0, 12 at 50, 20 at 100; strength is clamped
/// to 100 (effects `WebCameraEffectProtocol.ts:42-66`).
pub fn blur_pixels(strength: u8) -> u32 {
    let s = u32::from(strength.min(100));
    // round(4 + s × 16 / 100) in integers: (400 + 16 s + 50) / 100.
    (400 + 16 * s + 50) / 100
}

/// The downscale of a frame `height` rows high: 4 from 720 rows, else 2 (spec §9.4).
pub fn scale_for(height: u32) -> usize {
    if height >= 720 { 4 } else { 2 }
}

/// The passes that blur the small image: three boxes (Kovesi, "Fast almost-Gaussian
/// filtering", with the count of narrower boxes rounded up so the boxes never overshoot)
/// and up to two 3-tap kernels `[a, 256 − 2a, a] / 256` that make up the variance the
/// boxes' odd widths cannot reach (at most 0.5 small pixels² each). Without them a 4 px blur
/// at a quarter of the size (σ 1 small pixel) jumps between box variances of 2/3 and 4/3 and
/// a point spreads 13 % too little or 19 % too much.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Passes {
    boxes: [usize; 3],
    taps: [u32; 2],
}

/// The variance, in small pixels², that the scale-down and the bilinear scale-up add on
/// average (`s² / 6` frame pixels²: about 1.3 to 4.5 at a quarter, by the point's phase).
const RESAMPLING_VARIANCE: f32 = 1.0 / 6.0;

fn passes(sigma: f32) -> Passes {
    let target = (sigma * sigma - RESAMPLING_VARIANCE).max(0.0);
    let mut out = Passes {
        boxes: [1; 3],
        taps: [0; 2],
    };
    if target <= 0.0 {
        return out;
    }
    let n = 3.0f32;
    let ideal = (12.0 * target / n + 1.0).sqrt().floor();
    let lower = if ideal as i64 % 2 == 0 {
        ideal - 1.0
    } else {
        ideal
    }
    .max(1.0);
    let upper = lower + 2.0;
    // Boxes of the lower width; the variance is target exactly at the real-valued count.
    let m = ((12.0 * target - n * lower * lower - 4.0 * n * lower - 3.0 * n)
        / (-4.0 * lower - 4.0))
        .ceil()
        .clamp(0.0, n);
    let mut variance = 0.0;
    for (i, w) in out.boxes.iter_mut().enumerate() {
        let width = if (i as f32) < m { lower } else { upper };
        *w = width as usize;
        variance += (width * width - 1.0) / 12.0;
    }
    let mut rest = (target - variance).clamp(0.0, 1.0);
    let each = if rest > 0.5 { rest / 2.0 } else { rest };
    for a in &mut out.taps {
        let v = each.min(rest);
        // A 3-tap kernel [α, 1 − 2α, α] has variance 2α.
        *a = ((v / 2.0) * 256.0).round().clamp(0.0, 64.0) as u32;
        rest -= v;
    }
    out
}

/// `(acc × m + 2¹⁵) >> 16` divides by the box width `2r + 1`, rounded.
fn reciprocal(r: usize) -> u32 {
    let div = (2 * r + 1) as u32;
    (65_536 + div / 2) / div
}

/// One plane's scratch: the small image (4 fractional bits), the passes' buffers, the
/// scale-up's horizontal pass and its taps.
#[derive(Default)]
struct PlaneBlur {
    /// Source size and scale the scratch was made for.
    size: (usize, usize, usize),
    sw: usize,
    sh: usize,
    a: Vec<u16>,
    b: Vec<u16>,
    column_sums: Vec<u32>,
    row_pad: Vec<u16>,
    vertical: Vec<u32>,
    /// `sh` rows of `w` pixels: the small rows scaled up horizontally.
    wide: Vec<u8>,
    /// Per output column: the two small columns and the weight of the second (of 256).
    xs: Vec<(usize, usize, u32)>,
}

impl PlaneBlur {
    fn prepare(&mut self, w: usize, h: usize, s: usize) {
        if self.size == (w, h, s) {
            return;
        }
        let (sw, sh) = (w.div_ceil(s), h.div_ceil(s));
        *self = PlaneBlur {
            size: (w, h, s),
            sw,
            sh,
            a: vec![0; sw * sh],
            b: vec![0; sw * sh],
            column_sums: vec![0; w],
            row_pad: Vec::new(),
            vertical: vec![0; sw],
            wide: vec![0; sh * w],
            xs: (0..w)
                .map(|x| {
                    let f = ((x as f32 + 0.5) / s as f32 - 0.5).max(0.0);
                    let i0 = (f as usize).min(sw - 1);
                    let t = (((f - i0 as f32) * 256.0) as u32).min(256);
                    (i0, (i0 + 1).min(sw - 1), t)
                })
                .collect(),
        };
    }

    /// Blurs `rows` (a plane of `w × h` read through `row(r)`) into `out` (`w × h`, tight).
    fn run<'a>(
        &mut self,
        row: impl Fn(usize) -> &'a [u8],
        (w, h): (usize, usize),
        s: usize,
        sigma: f32,
        out: &mut [u8],
    ) {
        self.prepare(w, h, s);
        let (sw, sh) = (self.sw, self.sh);
        // Box average down by s, with 4 fractional bits.
        for by in 0..sh {
            self.column_sums.fill(0);
            let y1 = ((by + 1) * s).min(h);
            for r in by * s..y1 {
                for (acc, &p) in self.column_sums.iter_mut().zip(row(r)) {
                    *acc += u32::from(p);
                }
            }
            let rows = (y1 - by * s) as u32;
            let dst = &mut self.a[by * sw..(by + 1) * sw];
            for (d, block) in dst.iter_mut().zip(self.column_sums.chunks(s)) {
                let n = rows * block.len() as u32;
                *d = (block.iter().sum::<u32>() * 16 / n) as u16;
            }
        }
        let plan = passes(sigma);
        for width in plan.boxes {
            let r = (width - 1) / 2;
            if r == 0 {
                continue;
            }
            box_horizontal(&self.a, &mut self.b, sw, r, &mut self.row_pad);
            box_vertical(&self.b, &mut self.a, sw, sh, r, &mut self.vertical);
        }
        for a in plan.taps {
            if a == 0 {
                continue;
            }
            taps_horizontal(&self.a, &mut self.b, sw, a);
            taps_vertical(&self.b, &mut self.a, sw, sh, a);
        }
        // Up: horizontally on the small rows, then vertically at full size.
        for j in 0..sh {
            let small = &self.a[j * sw..(j + 1) * sw];
            let wide = &mut self.wide[j * w..(j + 1) * w];
            for (o, &(i0, i1, t)) in wide.iter_mut().zip(&self.xs) {
                let v = (u32::from(small[i0]) * (256 - t) + u32::from(small[i1]) * t) >> 8;
                *o = ((v + 8) >> 4).min(255) as u8;
            }
        }
        for (y, dst) in out.chunks_exact_mut(w).take(h).enumerate() {
            let f = ((y as f32 + 0.5) / s as f32 - 0.5).max(0.0);
            let j0 = (f as usize).min(sh - 1);
            let j1 = (j0 + 1).min(sh - 1);
            let t = (((f - j0 as f32) * 256.0) as u16).min(256);
            let (r0, r1) = (
                &self.wide[j0 * w..(j0 + 1) * w],
                &self.wide[j1 * w..(j1 + 1) * w],
            );
            for ((o, &a), &b) in dst.iter_mut().zip(r0).zip(r1) {
                *o = ((u16::from(a) * (256 - t) + u16::from(b) * t + 128) >> 8) as u8;
            }
        }
    }
}

/// A horizontal box of radius `r` on every row, the border repeated.
fn box_horizontal(src: &[u16], dst: &mut [u16], w: usize, r: usize, pad: &mut Vec<u16>) {
    let m = reciprocal(r);
    pad.resize(w + 2 * r + 1, 0);
    for (row, out) in src.chunks_exact(w).zip(dst.chunks_exact_mut(w)) {
        let (first, last) = (row[0], row[w - 1]);
        pad[..r].fill(first);
        pad[r..r + w].copy_from_slice(row);
        pad[r + w..].fill(last);
        let mut acc: u32 = pad[..=2 * r].iter().map(|&v| u32::from(v)).sum();
        for (x, o) in out.iter_mut().enumerate() {
            *o = ((acc * m + 32_768) >> 16) as u16;
            acc += u32::from(pad[x + 2 * r + 1]);
            acc -= u32::from(pad[x]);
        }
    }
}

/// `[a, 256 − 2a, a] / 256` along every row, the border repeated. The weights sum to 256,
/// so a flat row stays exactly flat.
fn taps_horizontal(src: &[u16], dst: &mut [u16], w: usize, a: u32) {
    let c = 256 - 2 * a;
    for (row, out) in src.chunks_exact(w).zip(dst.chunks_exact_mut(w)) {
        for (x, o) in out.iter_mut().enumerate() {
            let l = u32::from(row[x.saturating_sub(1)]);
            let r = u32::from(row[(x + 1).min(w - 1)]);
            *o = ((a * (l + r) + c * u32::from(row[x]) + 128) >> 8) as u16;
        }
    }
}

/// `[a, 256 − 2a, a] / 256` down every column, the border repeated.
fn taps_vertical(src: &[u16], dst: &mut [u16], w: usize, h: usize, a: u32) {
    let c = 256 - 2 * a;
    let row = |i: usize| &src[i * w..(i + 1) * w];
    for (y, out) in dst.chunks_exact_mut(w).take(h).enumerate() {
        let (up, mid, down) = (row(y.saturating_sub(1)), row(y), row((y + 1).min(h - 1)));
        for (((o, &u), &m), &d) in out.iter_mut().zip(up).zip(mid).zip(down) {
            *o = ((a * (u32::from(u) + u32::from(d)) + c * u32::from(m) + 128) >> 8) as u16;
        }
    }
}

/// A vertical box of radius `r` on every column, the border repeated.
fn box_vertical(src: &[u16], dst: &mut [u16], w: usize, h: usize, r: usize, acc: &mut [u32]) {
    let m = reciprocal(r);
    let row = |i: isize| {
        let i = i.clamp(0, h as isize - 1) as usize;
        &src[i * w..(i + 1) * w]
    };
    acc.fill(0);
    for i in -(r as isize)..=r as isize {
        for (a, &v) in acc.iter_mut().zip(row(i)) {
            *a += u32::from(v);
        }
    }
    for (y, out) in dst.chunks_exact_mut(w).take(h).enumerate() {
        for (o, &a) in out.iter_mut().zip(acc.iter()) {
            *o = ((a * m + 32_768) >> 16) as u16;
        }
        let add = row(y as isize + r as isize + 1);
        let sub = row(y as isize - r as isize);
        for ((a, &p), &q) in acc.iter_mut().zip(add).zip(sub) {
            *a = *a + u32::from(p) - u32::from(q);
        }
    }
}

/// The blur's scratch, kept from frame to frame: nothing is allocated for a frame of the
/// size of the previous one, except the output planes while the previous output is still
/// held elsewhere.
pub struct Blur {
    y: PlaneBlur,
    u: PlaneBlur,
    v: PlaneBlur,
    out: [Arc<[u8]>; 3],
}

impl std::fmt::Debug for Blur {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Blur").finish_non_exhaustive()
    }
}

impl Default for Blur {
    fn default() -> Self {
        Self::new()
    }
}

impl Blur {
    pub fn new() -> Self {
        Blur {
            y: PlaneBlur::default(),
            u: PlaneBlur::default(),
            v: PlaneBlur::default(),
            out: [zeroed(0), zeroed(0), zeroed(0)],
        }
    }

    /// The whole frame blurred by a Gaussian of about `sigma_px` frame pixels
    /// ([`blur_pixels`]), as tightly packed planes of the frame's size. A frame that is not
    /// I420 or whose planes are too small is an error.
    pub fn apply(&mut self, frame: &VideoFrame, sigma_px: u32) -> Result<Planes, FrameError> {
        let src = I420Ref::of(frame)?;
        let s = scale_for(frame.height);
        let sigma = sigma_px as f32 / s as f32;
        let (w, h, cw, ch) = (src.w, src.h, src.cw, src.ch);
        let [oy, ou, ov] = &mut self.out;
        self.y
            .run(|r| src.y_row(r), (w, h), s, sigma, writable(oy, w * h));
        self.u.run(
            |r| src.u_row(r),
            (cw, ch),
            s,
            sigma / 2.0,
            writable(ou, cw * ch),
        );
        self.v.run(
            |r| src.v_row(r),
            (cw, ch),
            s,
            sigma / 2.0,
            writable(ov, cw * ch),
        );
        debug_assert_eq!(half(frame.width) as usize, cw);
        Ok(Planes {
            width: frame.width,
            height: frame.height,
            y: Arc::clone(oy),
            u: Arc::clone(ou),
            v: Arc::clone(ov),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variance(p: Passes) -> f32 {
        let boxes: f32 = p.boxes.iter().map(|&w| ((w * w) as f32 - 1.0) / 12.0).sum();
        let taps: f32 = p.taps.iter().map(|&a| 2.0 * a as f32 / 256.0).sum();
        boxes + taps
    }

    #[test]
    fn passes_reach_the_target_variance() {
        for tenths in 5..=200 {
            let sigma = tenths as f32 / 10.0;
            let p = passes(sigma);
            let target = sigma * sigma - RESAMPLING_VARIANCE;
            let got = variance(p);
            assert!(got <= target + 0.01, "σ {sigma}: {p:?} overshoots");
            assert!(
                got >= target * 0.9 - 0.01,
                "σ {sigma}: {p:?} gives {got} for {target}"
            );
            assert!(p.boxes.iter().all(|w| w % 2 == 1));
        }
        assert_eq!(
            passes(0.0),
            Passes {
                boxes: [1; 3],
                taps: [0; 2]
            }
        );
    }
}
