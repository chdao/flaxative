//! The painter (preset banners spec §5.2): one function draws every [`Recipe`], pure
//! computation, the same bytes on every run.
//!
//! - **Colour.** Stops and inks are sRGB hex, mixed in OKLab (a gradient between two hues stays
//!   clean instead of passing through grey), drawn in linear light, written as sRGB bytes. The
//!   OKLab matrices are the published definition of the space; nothing else is taken from
//!   anywhere.
//! - **Overlays** are distance functions smoothed over one texture pixel, analytically (no
//!   supersampling), or smooth fields. Every overlay fades in over `u` [`QUIET_FROM`] to
//!   [`QUIET_TO`]: the left of a row lies under the name.
//! - **Randomness** is an integer hash of a seed in the recipe (a multiplicative hash with the
//!   golden ratio's constant and xor-shifts, after Knuth), and value noise is bilinear
//!   interpolation of hashed lattice values with the cubic smoothstep: both written here from
//!   their textbook definitions, so every machine draws the same stars.
//! - **Dither.** A fixed 8 × 8 ordered dither of ±0.5/255 before rounding, so smooth dark
//!   gradients do not band at 8 bits. Its matrix holds 0 to 63 once each, and every row and
//!   column of it holds the eight coarse levels once each, in a scattered order, so that along
//!   any line the thresholds are spread evenly and follow no ramp.

use super::catalogue::{Base, Finish, MAX_CORNER, MAX_OVERLAYS, MAX_SATIN, Pattern, Recipe, Stop};

/// The largest side [`render`] draws (a row's texture is at most 464 × 120).
pub const MAX_SIDE: u32 = 1024;
/// The texture pixel [`shade`] smooths edges over, in row heights: one pixel of a 40 px row's
/// texture at twice its size.
pub const DEFAULT_PIXEL: f32 = 1.0 / 80.0;
/// Where overlays start to fade in, as a fraction of the row's width.
pub const QUIET_FROM: f32 = 0.22;
/// Where overlays are whole.
pub const QUIET_TO: f32 = 0.50;

/// A colour in OKLab: lightness, then the two opponent axes.
pub type Lab = [f32; 3];

/// The colour of `recipe` at `(u, v)` of a row `aspect` times wider than tall, in linear light
/// (each channel 0 to 1), its edges smoothed over [`DEFAULT_PIXEL`].
#[must_use]
pub fn shade(recipe: &Recipe, u: f32, v: f32, aspect: f32) -> [f32; 3] {
    shade_px(recipe, u, v, aspect, DEFAULT_PIXEL)
}

/// [`shade`] with edges smoothed over `pixel` row heights (one texture pixel: `1 / height`).
#[must_use]
pub fn shade_px(recipe: &Recipe, u: f32, v: f32, aspect: f32, pixel: f32) -> [f32; 3] {
    let mut lab = base(&recipe.base, u, v, aspect);
    let quiet = smoothstep(QUIET_FROM, QUIET_TO, u);
    for overlay in recipe.overlays.iter().take(MAX_OVERLAYS) {
        let alpha =
            overlay.alpha.clamp(0.0, 1.0) * coverage(&overlay.pattern, u, v, aspect, pixel) * quiet;
        lab = mix(lab, hex_to_oklab(overlay.ink), alpha);
    }
    let factor = finish(&recipe.finish, u, v);
    oklab_to_linear(lab).map(|channel| (channel * factor).clamp(0.0, 1.0))
}

/// `recipe` drawn `width` × `height` as RGBA bytes, opaque. `None` when a side is 0 or above
/// [`MAX_SIDE`], or when a pixel is not a number (a broken recipe of a later build).
#[must_use]
pub fn render(recipe: &Recipe, width: u32, height: u32) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return None;
    }
    let aspect = width as f32 / height as f32;
    let pixel = 1.0 / height as f32;
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        let v = (y as f32 + 0.5) / height as f32;
        for x in 0..width {
            let u = (x as f32 + 0.5) / width as f32;
            let offset = dither(x, y);
            for channel in shade_px(recipe, u, v, aspect, pixel) {
                if !channel.is_finite() {
                    return None;
                }
                let value = (linear_to_srgb(channel) * 255.0 + offset)
                    .round()
                    .clamp(0.0, 255.0);
                // 0 to 255 after the clamp: the cast is exact.
                out.push(value as u8);
            }
            out.push(u8::MAX);
        }
    }
    Some(out)
}

/// The dither's offset at pixel `(x, y)`, in 1/255ths: -0.49 to +0.49.
#[must_use]
pub fn dither(x: u32, y: u32) -> f32 {
    /// 0 to 7 in bit-reversed order: neighbours far apart, so that no ramp along a line of
    /// pixels can follow the dither and hold one byte.
    const SCATTER: [u32; 8] = [0, 4, 2, 6, 1, 5, 3, 7];
    let (x, y) = ((x % 8) as usize, (y % 8) as usize);
    let level = 8 * SCATTER[(x + 3 * y) % 8] + SCATTER[y];
    (level as f32 + 0.5) / 64.0 - 0.5
}

// Colour.

/// An sRGB-encoded channel (0 to 1) in linear light.
#[must_use]
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// A linear channel (0 to 1) sRGB-encoded.
#[must_use]
pub fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// `0xRRGGBB` in linear light.
#[must_use]
pub fn hex_to_linear(hex: u32) -> [f32; 3] {
    [16, 8, 0].map(|shift| srgb_to_linear(((hex >> shift) & 0xff) as f32 / 255.0))
}

/// Linear sRGB in OKLab.
#[must_use]
pub fn linear_to_oklab([r, g, b]: [f32; 3]) -> Lab {
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// OKLab in linear sRGB (out of gamut where the colour is: the caller clamps).
#[must_use]
pub fn oklab_to_linear([lightness, a, b]: Lab) -> [f32; 3] {
    let l = lightness + 0.396_337_78 * a + 0.215_803_76 * b;
    let m = lightness - 0.105_561_346 * a - 0.063_854_17 * b;
    let s = lightness - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l, m, s) = (l * l * l, m * m * m, s * s * s);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
        -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
}

/// `0xRRGGBB` in OKLab.
#[must_use]
pub fn hex_to_oklab(hex: u32) -> Lab {
    linear_to_oklab(hex_to_linear(hex))
}

/// The OKLCH chroma of `0xRRGGBB`.
#[must_use]
pub fn chroma(hex: u32) -> f32 {
    let [_, a, b] = hex_to_oklab(hex);
    a.hypot(b)
}

/// The OKLCH hue of `0xRRGGBB`, in degrees (0 to 360).
#[must_use]
pub fn hue(hex: u32) -> f32 {
    let [_, a, b] = hex_to_oklab(hex);
    b.atan2(a).to_degrees().rem_euclid(360.0)
}

/// `from` mixed towards `to` by `t` (0 to 1), in OKLab.
#[must_use]
pub fn mix(from: Lab, to: Lab, t: f32) -> Lab {
    let t = t.clamp(0.0, 1.0);
    [0, 1, 2].map(|i| from[i] + (to[i] - from[i]) * t)
}

// The base.

fn base(base: &Base, u: f32, v: f32, aspect: f32) -> Lab {
    match *base {
        Base::Linear { angle, stops } => {
            let (dy, dx) = angle.to_radians().sin_cos();
            // The gradient line of the row's box: its corners at 0 and 1.
            let half = 0.5 * (dx.abs() + dy.abs());
            let along = (u - 0.5) * dx + (0.5 - v) * dy;
            let t = if half > 0.0 {
                along / (2.0 * half) + 0.5
            } else {
                0.5
            };
            gradient(stops, t)
        }
        Base::Radial {
            centre: (cu, cv),
            radius,
            stops,
        } => {
            let distance = ((u - cu) * aspect).hypot(v - cv);
            gradient(stops, distance / radius.max(f32::EPSILON))
        }
    }
}

/// `stops` at `t`, mixed in OKLab between the two stops around it.
fn gradient(stops: &[Stop], t: f32) -> Lab {
    let Some(first) = stops.first() else {
        return [0.0; 3];
    };
    let t = t.clamp(0.0, 1.0);
    if t <= first.at {
        return hex_to_oklab(first.color);
    }
    for pair in stops.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        if t <= to.at {
            let span = to.at - from.at;
            let k = if span > 0.0 {
                (t - from.at) / span
            } else {
                1.0
            };
            return mix(hex_to_oklab(from.color), hex_to_oklab(to.color), k);
        }
    }
    hex_to_oklab(stops[stops.len() - 1].color)
}

// The overlays.

/// How much of `pattern`'s ink covers `(u, v)`: 0 to 1.
fn coverage(pattern: &Pattern, u: f32, v: f32, aspect: f32, pixel: f32) -> f32 {
    let (x, y) = (u * aspect, v);
    let pixel = pixel.max(1e-4);
    match *pattern {
        Pattern::Stripes {
            angle,
            period,
            duty,
        } => stripes(x, y, angle, period, duty, pixel),
        Pattern::Grid { pitch, major_every } => grid(x, y, pitch, major_every, pixel),
        Pattern::Dots { pitch, grow } => dots(x, y, aspect, pitch, grow, pixel),
        Pattern::Weave { pitch } => {
            let pitch = pitch.max(1e-3);
            let (p, q) = ((x + y) / pitch, (x - y) / pitch);
            0.5 + 0.5 * (std::f32::consts::PI * p).sin() * (std::f32::consts::PI * q).sin()
        }
        Pattern::Lines {
            count,
            amplitude,
            wavelength,
            band,
        } => lines(x, y, count, amplitude, wavelength, band, pixel),
        Pattern::Stars { seed, count } => stars(x, y, aspect, seed, count, pixel),
        Pattern::Cloud { seed, scale } => {
            let n = fbm(x / scale.0.max(1e-3), y / scale.1.max(1e-3), seed);
            smoothstep(0.35, 0.8, n)
        }
        Pattern::Rays { origin, count } => rays(x, y, aspect, origin, count, pixel),
        Pattern::Brush { seed } => {
            // Long and thin: stretched 30 times along the row; the finest streak about two
            // pixels of a 40 px row.
            let n = 0.6 * value_noise(x * 0.6, y * 11.0, seed)
                + 0.4 * value_noise(x * 0.9, y * 20.0, seed.wrapping_add(1));
            smoothstep(0.35, 0.85, n)
        }
        Pattern::Glow {
            centre: (cu, cv),
            radius,
        } => {
            let distance = (x - cu * aspect).hypot(y - cv) / radius.max(1e-3);
            (-2.5 * distance * distance).exp()
        }
    }
}

/// The coverage of a shape whose edge lies `inside` row heights inward from the point
/// (negative outside), smoothed over one `pixel`.
fn edge(inside: f32, pixel: f32) -> f32 {
    (0.5 + inside / pixel).clamp(0.0, 1.0)
}

fn stripes(x: f32, y: f32, angle: f32, period: f32, duty: f32, pixel: f32) -> f32 {
    let period = period.max(1e-3);
    let duty = duty.clamp(0.0, 1.0);
    let (sin, cos) = angle.to_radians().sin_cos();
    let f = ((x * cos + y * sin) / period).rem_euclid(1.0);
    if f < duty {
        edge(f.min(duty - f) * period, pixel)
    } else {
        edge(-(f - duty).min(1.0 - f) * period, pixel)
    }
}

/// A grid line's half width, in row heights (1.6 px across at a 40 px row), and a major one's.
const GRID_HALF: f32 = 0.02;
const GRID_MAJOR_HALF: f32 = 0.03;
/// How strong a minor line is beside a major one.
const GRID_MINOR: f32 = 0.55;

fn grid(x: f32, y: f32, pitch: f32, major_every: u32, pixel: f32) -> f32 {
    let pitch = pitch.max(1e-3);
    let every = i64::from(major_every.max(1));
    let line = |at: f32| {
        let index = (at / pitch).round();
        let distance = (at - index * pitch).abs();
        if (index as i64).rem_euclid(every) == 0 {
            edge(GRID_MAJOR_HALF - distance, pixel)
        } else {
            GRID_MINOR * edge(GRID_HALF - distance, pixel)
        }
    };
    line(x).max(line(y))
}

fn dots(x: f32, y: f32, aspect: f32, pitch: f32, grow: f32, pixel: f32) -> f32 {
    let pitch = pitch.max(1e-3);
    let row = (y / pitch).floor();
    let shift = if (row as i64).rem_euclid(2) == 1 {
        pitch / 2.0
    } else {
        0.0
    };
    let cx = (((x - shift) / pitch).floor() + 0.5) * pitch + shift;
    let cy = (row + 0.5) * pitch;
    let along = (cx / aspect.max(1e-3)).clamp(0.0, 1.0);
    let radius = pitch * (0.1 + 0.32 * grow.clamp(0.0, 1.0) * along);
    edge(radius - (x - cx).hypot(y - cy), pixel)
}

/// A wavy line's half width, in row heights.
const LINE_HALF: f32 = 0.02;

fn lines(
    x: f32,
    y: f32,
    count: u32,
    amplitude: f32,
    wavelength: f32,
    (top, bottom): (f32, f32),
    pixel: f32,
) -> f32 {
    let k = std::f32::consts::TAU / wavelength.max(1e-3);
    let mut most: f32 = 0.0;
    for i in 0..count.min(32) {
        let i = i as f32;
        let middle = top + (bottom - top) * (i + 0.5) / count as f32;
        let (a, b) = (k * x + 0.45 * i, 2.3 * k * x + 1.7 + 0.6 * i);
        let wander = amplitude * (a.sin() + 0.5 * b.sin());
        let slope = amplitude * k * (a.cos() + 1.15 * b.cos());
        let distance = (y - middle - wander).abs() / (1.0 + slope * slope).sqrt();
        most = most.max(edge(LINE_HALF - distance, pixel));
    }
    most
}

/// The stars' three radii, in row heights (the smallest 1.6 px across at a 40 px row), and
/// their brightness.
const STAR_RADII: [f32; 3] = [0.02, 0.028, 0.04];
const STAR_LIGHT: [f32; 3] = [0.55, 0.8, 1.0];
/// How far a star's halo reaches, in its radii, and how bright it starts.
const HALO_REACH: f32 = 3.5;
const HALO: f32 = 0.3;

fn stars(x: f32, y: f32, aspect: f32, seed: u32, count: u32, pixel: f32) -> f32 {
    let mut most: f32 = 0.0;
    for n in 0..count.min(256) {
        let su = 0.3 + 0.7 * hash01(seed, n, 0);
        let sv = 0.06 + 0.88 * hash01(seed, n, 1);
        let size = (hash(seed, n, 2) % 3) as usize;
        let radius = STAR_RADII[size];
        let (dx, dy) = (x - su * aspect, y - sv);
        let reach = radius * HALO_REACH;
        if dx.abs() > reach || dy.abs() > reach {
            continue;
        }
        let distance = dx.hypot(dy);
        let core = edge(radius - distance, pixel);
        let halo = HALO * (1.0 - smoothstep(radius, reach, distance));
        most = most.max(core.max(halo) * STAR_LIGHT[size]);
    }
    most
}

/// The ground grid's ray spacing for one ray, its line spacing in depth, and its lines' half
/// width, in row heights.
const RAY_SPREAD: f32 = 6.0;
const RAY_DEPTH_STEP: f32 = 0.8;
const RAY_HALF: f32 = 0.018;

fn rays(x: f32, y: f32, aspect: f32, (ou, ov): (f32, f32), count: u32, pixel: f32) -> f32 {
    let depth = y - ov;
    if depth <= 0.0 {
        return 0.0;
    }
    let dx = x - ou * aspect;
    // Rays: the lines `dx = g * depth` for `g` a multiple of the spacing.
    let spacing = RAY_SPREAD / count.max(1) as f32;
    let g = (dx / depth / spacing).round() * spacing;
    let ray = edge(
        RAY_HALF - (dx - g * depth).abs() / (1.0 + g * g).sqrt(),
        pixel,
    );
    // Cross lines: the depths `1 / (m * step)`.
    let m = (1.0 / depth / RAY_DEPTH_STEP).round().max(1.0);
    let cross = edge(RAY_HALF - (depth - 1.0 / (m * RAY_DEPTH_STEP)).abs(), pixel);
    // Faded into the horizon, where the lines crowd.
    ray.max(cross) * smoothstep(0.0, 0.14, depth)
}

// The finish.

/// Where the satin band crosses the row's middle, how far it leans, and its half width.
const SATIN_AT: f32 = 0.62;
const SATIN_LEAN: f32 = 0.18;
const SATIN_WIDTH: f32 = 0.14;

fn finish(finish: &Finish, u: f32, v: f32) -> f32 {
    let satin = finish.satin.clamp(0.0, MAX_SATIN);
    let corner = finish.corner.clamp(0.0, MAX_CORNER);
    let s = ((u - SATIN_AT) + (v - 0.5) * SATIN_LEAN) / SATIN_WIDTH;
    let band = (-s * s).exp();
    let reach = ((u - 0.5) * 1.5).hypot((v - 0.5) * 1.5);
    (1.0 + satin * band) * (1.0 - corner * smoothstep(0.55, 1.15, reach))
}

// Randomness.

/// An integer hash of a seed, an index and a lane (a multiplicative hash with the golden
/// ratio's constant, mixed by xor-shifts).
#[must_use]
pub fn hash(seed: u32, index: u32, lane: u32) -> u32 {
    const GOLDEN: u32 = 0x9e37_79b1;
    let mut h = seed
        .wrapping_mul(GOLDEN)
        .wrapping_add(index)
        .rotate_left(13)
        .wrapping_add(lane.wrapping_mul(0x0001_0001));
    for _ in 0..3 {
        h ^= h >> 16;
        h = h.wrapping_mul(GOLDEN);
        h ^= h >> 13;
    }
    h
}

/// [`hash`] as 0 to 1.
fn hash01(seed: u32, index: u32, lane: u32) -> f32 {
    (hash(seed, index, lane) >> 8) as f32 / (1u32 << 24) as f32
}

/// Value noise at `(x, y)`: hashed values on the integer lattice, interpolated with the cubic
/// smoothstep. 0 to 1.
#[must_use]
pub fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let (fx, fy) = (x.floor(), y.floor());
    let (tx, ty) = (x - fx, y - fy);
    // Wrapping: the lattice repeats every 2^32 cells, far beyond any row.
    let (ix, iy) = (fx as i64 as u32, fy as i64 as u32);
    let at = |dx: u32, dy: u32| {
        hash01(
            seed,
            ix.wrapping_add(dx),
            iy.wrapping_add(dy).wrapping_mul(0x0100_0193),
        )
    };
    let (sx, sy) = (tx * tx * (3.0 - 2.0 * tx), ty * ty * (3.0 - 2.0 * ty));
    let top = at(0, 0) + (at(1, 0) - at(0, 0)) * sx;
    let bottom = at(0, 1) + (at(1, 1) - at(0, 1)) * sx;
    top + (bottom - top) * sy
}

/// Two octaves of [`value_noise`].
fn fbm(x: f32, y: f32, seed: u32) -> f32 {
    0.65 * value_noise(x, y, seed)
        + 0.35 * value_noise(2.0 * x + 17.3, 2.0 * y + 5.1, seed ^ 0x5bd1)
}

/// 0 at `x` <= `from`, 1 at `x` >= `to`, eased between (flat at both ends).
fn smoothstep(from: f32, to: f32, x: f32) -> f32 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dither_holds_every_level_once() {
        let mut seen = [false; 64];
        for y in 0..8 {
            for x in 0..8 {
                let level = ((dither(x, y) + 0.5) * 64.0 - 0.5).round() as usize;
                assert!(!seen[level], "{level} twice");
                seen[level] = true;
            }
        }
        assert!(dither(3, 5).abs() < 0.5);
    }

    #[test]
    fn every_row_of_the_dither_spreads_its_thresholds() {
        for y in 0..8 {
            let mut coarse: Vec<u32> = (0..8)
                .map(|x| (((dither(x, y) + 0.5) * 64.0 - 0.5).round() as u32) / 8)
                .collect();
            coarse.sort_unstable();
            assert_eq!(coarse, (0..8).collect::<Vec<_>>(), "row {y}");
        }
    }

    #[test]
    fn value_noise_is_continuous_and_in_range() {
        for i in 0..400 {
            let x = i as f32 * 0.037 - 3.0;
            let n = value_noise(x, 0.4 * x, 9);
            assert!((0.0..=1.0).contains(&n));
            let next = value_noise(x + 1e-3, 0.4 * (x + 1e-3), 9);
            assert!((n - next).abs() < 0.02);
        }
    }
}
