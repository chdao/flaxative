//! The original client's mask (spec §3.3): shaping of the model's output and the edge
//! refinement at output resolution.
//!
//! [`MaskState::shape`] is `writeShapedMask` (effects `WebSelfieSegmenter.ts:241-305`) and
//! gives the original's bytes exactly: it computes in `f64`, as JavaScript does, keeps the
//! previous mask in `f32`, as the original's `Float32Array` does, and rounds as `Math.round`.
//! `tests/mask.rs` checks it byte for byte against the original's code run under node
//! (`tools/camera-fx/mask-fixtures.mjs`). It reads the 3 × 3 neighbourhood from per-row sums
//! and maxima of three instead of nine reads per texel (camera backgrounds spike §3); where a
//! mean lands within a hair of a threshold the nine samples are summed again in the
//! original's order, so the different rounding of the sum can never change a decision.
//!
//! [`refined_alpha`] is the refiner's fragment shader (effects
//! `WebCameraEffectWebGLMaskRefiner.ts:28-71`) for one luma pixel; [`crate::composite`] runs
//! the same arithmetic for every pixel, skipping those whose four coarse texels are all 0 or
//! all 255.

use crate::{EDGE, MASK_LEN, PixelError};

/// `WEB_CAMERA_EFFECT_MASK_VOID_MAX`, effects `WebCameraEffectMask.ts:3`.
pub const VOID_MAX: f64 = 0.3;
/// `WEB_CAMERA_EFFECT_MASK_CORE_MIN`, `WebCameraEffectMask.ts:4`.
pub const CORE_MIN: f64 = 0.7;
/// `WEB_CAMERA_EFFECT_MASK_BAND_WIDTH`, `WebCameraEffectMask.ts:5`.
pub const BAND_WIDTH: f64 = 0.4;
/// `WEB_CAMERA_EFFECT_MASK_SPECKLE_NEIGHBOUR_MAX`, `WebCameraEffectMask.ts:6`.
pub const SPECKLE_NEIGHBOUR_MAX: f64 = 0.28;
/// `WEB_CAMERA_EFFECT_MASK_HOLE_NEIGHBOUR_MIN`, `WebCameraEffectMask.ts:7`.
pub const HOLE_NEIGHBOUR_MIN: f64 = 0.72;
/// `WEB_CAMERA_EFFECT_MASK_CORE_GROW_MIN`, `WebCameraEffectMask.ts:8`.
pub const CORE_GROW_MIN: f64 = 0.45;
/// `WEB_CAMERA_EFFECT_MASK_TEMPORAL_KEEP_STILL`, `WebCameraEffectMask.ts:9`.
pub const TEMPORAL_KEEP_STILL: f64 = 0.55;
/// `WEB_CAMERA_EFFECT_MASK_TEMPORAL_MOTION_LOW`, `WebCameraEffectMask.ts:10`.
pub const TEMPORAL_MOTION_LOW: f64 = 0.1;
/// `WEB_CAMERA_EFFECT_MASK_TEMPORAL_MOTION_HIGH`, `WebCameraEffectMask.ts:11`.
pub const TEMPORAL_MOTION_HIGH: f64 = 0.35;
/// `WEB_CAMERA_EFFECT_MASK_BAND_EPSILON`, `WebCameraEffectMask.ts:12`.
pub const BAND_EPSILON: f32 = 0.004;
/// `WEB_CAMERA_EFFECT_MASK_EDGE_SOFTNESS`, `WebCameraEffectMask.ts:13`.
pub const EDGE_SOFTNESS: f32 = 0.25;
/// `WEB_CAMERA_EFFECT_MASK_GUIDE_SPATIAL_FALLOFF`, `WebCameraEffectMask.ts:14`.
pub const GUIDE_SPATIAL_FALLOFF: f32 = 1.5;
/// `WEB_CAMERA_EFFECT_MASK_GUIDE_RANGE_FALLOFF`, `WebCameraEffectMask.ts:15`.
pub const GUIDE_RANGE_FALLOFF: f32 = 18.0;

/// A mean this close to a threshold is summed again in the original's order. The fast sum
/// differs from it by a few units in the last place (about 1e-15 for nine values ≤ 1).
const MEAN_RECHECK: f64 = 1e-9;

/// `shapeWebCameraEffectMaskAlpha` (`WebCameraEffectMask.ts:17-23`): the band, smoothstepped.
#[inline]
fn shape_alpha(value: f64) -> f64 {
    let normalized = ((value - VOID_MAX) / BAND_WIDTH).clamp(0.0, 1.0);
    normalized * normalized * (3.0 - 2.0 * normalized)
}

/// `Math.max(0, Math.min(1, x))`, with NaN taken as 0 (the original would carry it on).
#[inline]
fn clamp01(x: f32) -> f64 {
    let x = f64::from(x);
    if x >= 0.0 { x.min(1.0) } else { 0.0 }
}

/// Side of the edge-padded copy of the model's output.
const P: usize = EDGE + 2;

/// The segmenter's mask state: the previous mask and whether there is one
/// (`WebSelfieSegmenter.ts:196-197`), plus scratch for the neighbourhoods.
pub struct MaskState {
    previous: Box<[f32]>,
    primed: bool,
    /// The clamped output with its edge texels repeated around it, `P × P`.
    pad: Box<[f64]>,
    /// Per padded row, the sum and the maximum of three neighbouring columns, `P × EDGE`.
    sums: Box<[f64]>,
    maxima: Box<[f64]>,
}

impl std::fmt::Debug for MaskState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MaskState")
            .field("primed", &self.primed)
            .finish_non_exhaustive()
    }
}

impl Default for MaskState {
    fn default() -> Self {
        Self::new()
    }
}

impl MaskState {
    pub fn new() -> Self {
        MaskState {
            previous: vec![0.0; MASK_LEN].into_boxed_slice(),
            primed: false,
            pad: vec![0.0; P * P].into_boxed_slice(),
            sums: vec![0.0; P * EDGE].into_boxed_slice(),
            maxima: vec![0.0; P * EDGE].into_boxed_slice(),
        }
    }

    /// Forgets the previous mask (`reset`, `WebSelfieSegmenter.ts:342-345`): on a change of
    /// frame size and when an effect is switched on from "none".
    pub fn reset(&mut self) {
        self.previous.fill(0.0);
        self.primed = false;
    }

    /// `writeShapedMask`: `alphas` (`EDGE²`, the model's output) → `mask` (`EDGE²` bytes,
    /// the alpha the original writes), updating the previous mask. Both must be
    /// [`MASK_LEN`] long; otherwise nothing is written and the state is unchanged.
    pub fn shape(&mut self, alphas: &[f32], mask: &mut [u8]) -> Result<(), PixelError> {
        let alphas: &[f32; MASK_LEN] = alphas
            .try_into()
            .map_err(|_| PixelError::MaskLength { len: alphas.len() })?;
        let len = mask.len();
        let mask: &mut [u8; MASK_LEN] = mask
            .try_into()
            .map_err(|_| PixelError::MaskLength { len })?;
        self.fill_neighbourhoods(alphas);
        let primed = self.primed;
        for y in 0..EDGE {
            let above = &self.sums[y * EDGE..(y + 1) * EDGE];
            let middle = &self.sums[(y + 1) * EDGE..(y + 2) * EDGE];
            let below = &self.sums[(y + 2) * EDGE..(y + 3) * EDGE];
            let max_above = &self.maxima[y * EDGE..(y + 1) * EDGE];
            let max_below = &self.maxima[(y + 2) * EDGE..(y + 3) * EDGE];
            let row = &self.pad[(y + 1) * P..(y + 2) * P];
            let previous = &mut self.previous[y * EDGE..(y + 1) * EDGE];
            let out = &mut mask[y * EDGE..(y + 1) * EDGE];
            for x in 0..EDGE {
                let centre = row[x + 1];
                let mut clean = centre;
                if centre >= CORE_MIN || centre <= VOID_MAX {
                    let mut mean = (above[x] + middle[x] + below[x]) / 9.0;
                    if (mean - SPECKLE_NEIGHBOUR_MAX).abs() < MEAN_RECHECK
                        || (mean - HOLE_NEIGHBOUR_MIN).abs() < MEAN_RECHECK
                    {
                        mean = ordered_sum(&self.pad, x, y) / 9.0;
                    }
                    if centre >= CORE_MIN && mean < SPECKLE_NEIGHBOUR_MAX {
                        clean = 0.0;
                    }
                    if centre <= VOID_MAX && mean > HOLE_NEIGHBOUR_MIN {
                        clean = 1.0;
                    }
                }
                if centre >= CORE_GROW_MIN {
                    let max_neighbour = max_above[x].max(max_below[x]).max(row[x]).max(row[x + 2]);
                    if max_neighbour >= CORE_MIN {
                        clean = 1.0;
                    }
                }
                let next = if clean >= CORE_MIN {
                    1.0
                } else if clean <= VOID_MAX {
                    0.0
                } else {
                    let shaped = shape_alpha(clean);
                    let prev = f64::from(previous[x]);
                    let delta = (shaped - prev).abs();
                    let raw_motion = ((delta - TEMPORAL_MOTION_LOW)
                        / (TEMPORAL_MOTION_HIGH - TEMPORAL_MOTION_LOW))
                        .clamp(0.0, 1.0);
                    let motion = raw_motion * raw_motion * (3.0 - 2.0 * raw_motion);
                    let keep = if primed {
                        TEMPORAL_KEEP_STILL * (1.0 - motion)
                    } else {
                        0.0
                    };
                    keep * prev + (1.0 - keep) * shaped
                };
                previous[x] = next as f32;
                out[x] = (next * 255.0).round() as u8;
            }
        }
        self.primed = true;
        Ok(())
    }

    /// The clamped output into the padded copy, then the per-row sums and maxima of three.
    fn fill_neighbourhoods(&mut self, alphas: &[f32; MASK_LEN]) {
        for py in 0..P {
            let sy = py.saturating_sub(1).min(EDGE - 1);
            let src = &alphas[sy * EDGE..(sy + 1) * EDGE];
            let row = &mut self.pad[py * P..(py + 1) * P];
            for (d, &v) in row[1..=EDGE].iter_mut().zip(src) {
                *d = clamp01(v);
            }
            row[0] = row[1];
            row[P - 1] = row[P - 2];
        }
        for py in 0..P {
            let row = &self.pad[py * P..(py + 1) * P];
            let sums = &mut self.sums[py * EDGE..(py + 1) * EDGE];
            let maxima = &mut self.maxima[py * EDGE..(py + 1) * EDGE];
            for (x, (s, m)) in sums.iter_mut().zip(maxima.iter_mut()).enumerate() {
                let (a, b, c) = (row[x], row[x + 1], row[x + 2]);
                *s = a + b + c;
                *m = a.max(b).max(c);
            }
        }
    }
}

/// The nine samples around texel `(x, y)` of the padded copy, summed in the original's order
/// (row by row, left to right, from 0).
fn ordered_sum(pad: &[f64], x: usize, y: usize) -> f64 {
    let mut sum = 0.0;
    for dy in 0..3 {
        for dx in 0..3 {
            sum += pad[(y + dy) * P + x + dx];
        }
    }
    sum
}

// ---------------------------------------------------------------------------------------
// Edge refinement (effects `WebCameraEffectWebGLMaskRefiner.ts:28-71`)
// ---------------------------------------------------------------------------------------

/// The luma plane that guides the refinement: rows `stride` bytes apart.
#[derive(Clone, Copy, Debug)]
pub struct Guide<'a> {
    pub y: &'a [u8],
    pub stride: usize,
}

/// Where one output column (or row) falls on the mask: the bilinear pair for the coarse
/// value, the nearest texel (the shader's `round(maskPosition)`) and the 3 × 3 kernel's
/// texels, clamped to the mask as the shader's clamped coordinates are, with their spatial
/// weights from the unclamped distance.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Axis {
    pub i0: usize,
    pub i1: usize,
    pub frac: f32,
    pub taps: [usize; 3],
    pub weights: [f32; 3],
}

/// The mask axis of output column (or row) `i` of `n`: `maskPosition = coordinate × 256 −
/// 0.5`, the texture coordinate being the pixel's centre.
pub(crate) fn axis(i: usize, n: usize) -> Axis {
    let m = (i as f32 + 0.5) * EDGE as f32 / n.max(1) as f32 - 0.5;
    let clamped = m.clamp(0.0, (EDGE - 1) as f32);
    let i0 = clamped as usize;
    let base = m.round();
    let mut out = Axis {
        i0,
        i1: (i0 + 1).min(EDGE - 1),
        frac: clamped - i0 as f32,
        ..Axis::default()
    };
    for (k, offset) in [-1.0f32, 0.0, 1.0].into_iter().enumerate() {
        let t = base + offset;
        let d = m - t;
        out.taps[k] = t.clamp(0.0, (EDGE - 1) as f32) as usize;
        // exp(−falloff × dot(d, d)) of the shader, split into its x and y factors.
        out.weights[k] = (-GUIDE_SPATIAL_FALLOFF * d * d).exp();
    }
    out
}

/// The guide's pixel under the centre of mask texel `t` of an axis of `n` pixels.
#[inline]
pub(crate) fn texel_centre(t: usize, n: usize) -> usize {
    ((2 * t + 1) * n / (2 * EDGE)).min(n.saturating_sub(1))
}

/// Range weights by the absolute luma difference: `exp(−18 × |Δ|)` with the luma in 0..=1
/// (the shader's luminance), a limited-range Y step of 219 being the whole range.
pub(crate) fn range_weights() -> [f32; 256] {
    let mut out = [0.0; 256];
    for (d, w) in out.iter_mut().enumerate() {
        *w = (-GUIDE_RANGE_FALLOFF * d as f32 / 219.0).exp();
    }
    out
}

/// The refined alpha of one pixel: `mask` is the shaped mask, `guide_at(k)` the guide's
/// luma under the centre of texel `k`, `g` the pixel's own luma.
#[inline]
pub(crate) fn refine(
    mask: &[u8; MASK_LEN],
    ax: &Axis,
    ay: &Axis,
    g: u8,
    guide_at: impl Fn(usize) -> u8,
    range: &[f32; 256],
) -> u8 {
    let (r0, r1) = (ay.i0 * EDGE, ay.i1 * EDGE);
    let (a, b) = (f32::from(mask[r0 + ax.i0]), f32::from(mask[r0 + ax.i1]));
    let (c, d) = (f32::from(mask[r1 + ax.i0]), f32::from(mask[r1 + ax.i1]));
    let top = a + (b - a) * ax.frac;
    let bottom = c + (d - c) * ax.frac;
    let coarse = (top + (bottom - top) * ay.frac) * (1.0 / 255.0);
    if !(coarse > BAND_EPSILON && coarse < 1.0 - BAND_EPSILON) {
        // `step(0.5, coarse)`.
        return if coarse >= 0.5 { 255 } else { 0 };
    }
    let mut mask_total = 0.0f32;
    let mut weight_total = 0.0f32;
    for (ty, wy) in ay.taps.iter().zip(ay.weights) {
        for (tx, wx) in ax.taps.iter().zip(ax.weights) {
            let k = ty * EDGE + tx;
            let diff = (i32::from(g) - i32::from(guide_at(k))).unsigned_abs() as usize;
            let weight = wy * wx * range[diff.min(255)];
            mask_total += f32::from(mask[k]) * weight;
            weight_total += weight;
        }
    }
    let refined = mask_total * (1.0 / 255.0) / weight_total.max(0.0001);
    let curve = ((refined - 0.5) / (2.0 * EDGE_SOFTNESS) + 0.5).clamp(0.0, 1.0);
    let alpha = curve * curve * (3.0 - 2.0 * curve);
    (alpha * 255.0).round() as u8
}

/// The refined alpha (0..=255) at luma position `(x, y)` of a `w × h` frame (the refiner
/// shader): inside the band (the bilinear coarse mask strictly between 0.004 and 0.996) a
/// joint bilateral filter over the 3 × 3 nearest texels guided by luma, smoothstepped with
/// the edge softness; elsewhere `step(0.5, coarse)`. The guide's sample is the luma under
/// each texel's centre.
///
/// A mask that is not [`MASK_LEN`] long, or a position or guide that does not hold the
/// pixel, gives 0 (never a panic).
pub fn refined_alpha(mask: &[u8], guide: &Guide<'_>, x: u32, y: u32, w: u32, h: u32) -> u8 {
    let Ok(mask) = <&[u8; MASK_LEN]>::try_from(mask) else {
        return 0;
    };
    let (x, y, w, h) = (x as usize, y as usize, w as usize, h as usize);
    if x >= w || y >= h {
        return 0;
    }
    let luma = |px: usize, py: usize| guide.y.get(py * guide.stride + px).copied().unwrap_or(0);
    let guide_at = |k: usize| luma(texel_centre(k % EDGE, w), texel_centre(k / EDGE, h));
    refine(
        mask,
        &axis(x, w),
        &axis(y, h),
        luma(x, y),
        guide_at,
        &range_weights(),
    )
}
