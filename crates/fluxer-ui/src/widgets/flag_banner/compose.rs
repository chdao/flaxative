//! The flag banner's picture (flag banners, #1528; restyled after Charles, 2026-11-29: "The
//! flags aren't stylized very well … I'd prefer if they were like... angled (z axis) and not
//! that bright?", "ours fades to completely black on the left which I do not like"), composed
//! once per size and theme from the flag's art, never per frame.
//!
//! A banner the whole width of the row, as Discord's flag nameplates are built (one tint
//! colour whose alpha ramps across the row, the art in its right part):
//!
//! - **Tint** ([`tint_of`]): one colour per flag, the average of its hoist (the art's left
//!   eighth); a hoist that is near white, near black or grey (Japan's field) gives way to the
//!   flag's most saturated dominant colour. Darkened to at most [`TINT_VALUE`] (Dark) or mixed
//!   [`LIGHT_TINT_MIX`] towards the row's background (Light). It covers the whole row at the
//!   alpha of [`TINT_ALPHA`] (0 at the left edge, a faint cast by 20 %, 22 % at half the
//!   width, all from 80 %): over the row's own background, so its hover and selection still
//!   show at the left, and never a black band.
//! - **Flag** ([`classify`], [`Geometry`]): drawn in the right [`FLAG_PART`] of the row behind
//!   a slanted edge with a soft ramp, the art leaned (sheared) and, for a flag of horizontal
//!   bands, turned a little, scaled just enough to cover its part with no gap. How much by its
//!   structure, read from the art: bands across ([`Class::Vertical`]: France, Mexico) lean
//!   hard, [`VERTICAL_SHEAR`]; bands along ([`Class::Horizontal`]: Germany) lean less and turn
//!   [`HORIZONTAL_TURN`]; crosses and emblems ([`Class::Emblem`]: Norway, Canada, Japan, the
//!   United States, Quebec, Maryland) lean a little, [`EMBLEM_SHEAR`], so the emblem stays
//!   readable. The lean's direction follows a stable hash of the code, so neighbouring rows do
//!   not look stamped.
//! - **Muting** ([`mute`]): each flag by its content: its mean luma over its part is brought
//!   down to at most [`MEAN_LUMA_DARK`] (Light: [`MEAN_LUMA_LIGHT`]), its highlights
//!   compressed above [`KNEE`] (a large white field is pulled down hard, small white details
//!   stay brightest), [`DESATURATE`] of its saturation taken off; in Light it is then mixed
//!   [`LIGHT_FLAG_MIX`] towards the row's background.
//! - **Satin** ([`satin`]): a soft lighter band along the slant and a little darkening at the
//!   part's lower left, as factors of the flag's own colours.
//!
//! Every colour comes from the art or the theme: the only numbers are factors.

use resvg::{tiny_skia, usvg};

/// The part of the row the flag covers, from its right edge (at the slant's middle).
pub const FLAG_PART: f32 = 0.32;
/// The width of the soft ramp along the flag's slanted left edge, as a part of the row.
pub const EDGE_SOFT: f32 = 0.05;
/// The tint's alpha at 0, 10, …, 100 % of the row's width (of 255): the curve of a real
/// nameplate's tint (Charles's file, measured by the orchestrator).
pub const TINT_ALPHA: [f32; 11] = [
    0.0, 5.0, 13.0, 28.0, 57.0, 102.0, 162.0, 222.0, 255.0, 255.0, 255.0,
];
/// The tint's largest channel in the dark themes (a nameplate's teal is about 0.49).
pub const TINT_VALUE: f32 = 0.50;
/// How far the tint is mixed towards the row's background in the light theme.
pub const LIGHT_TINT_MIX: f32 = 0.55;
/// The shear (horizontal shift per unit of height) of a flag of bands across it.
pub const VERTICAL_SHEAR: f32 = 0.75;
/// The shear of a flag of bands along it, and its turn in radians.
pub const HORIZONTAL_SHEAR: f32 = 0.30;
pub const HORIZONTAL_TURN: f32 = 0.30;
/// The shear of a flag with a cross or an emblem.
pub const EMBLEM_SHEAR: f32 = 0.18;
/// The flag's mean luma over its part, at most, in the dark and light themes.
pub const MEAN_LUMA_DARK: f32 = 0.21;
pub const MEAN_LUMA_LIGHT: f32 = 0.55;
/// Luma above which highlights are compressed, and how much of what is above it stays.
pub const KNEE: f32 = 0.32;
pub const KNEE_KEEP: f32 = 0.22;
/// The saturation taken off the flag (Dark).
pub const DESATURATE: f32 = 0.15;
/// How far the flag is mixed towards the row's background in the light theme: a little, so
/// it keeps its colours at medium saturation over the pale tint (a coloured band, not a fade
/// to white).
pub const LIGHT_FLAG_MIX: f32 = 0.12;
/// The saturation taken off the flag in Light.
pub const LIGHT_DESATURATE: f32 = 0.30;
/// Light: luma above which highlights are compressed towards the background (a white field
/// stays a soft off-white, not a hole to the page).
pub const LIGHT_KNEE: f32 = 0.80;
/// How much more the dominant colours of a line (a column for bands across, a row for bands
/// along) must hold than the other way for a flag to count as banded.
pub const BAND_MARGIN: f32 = 0.22;

/// The theme a banner is composed for: light or dark, and the row's background (straight
/// RGB, 0 to 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone {
    pub light: bool,
    pub background: [f32; 3],
}

/// How a flag is treated, by its structure ([`classify`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Bands across (vertical stripes): a strong lean.
    Vertical,
    /// Bands along (horizontal stripes): a lean and a turn.
    Horizontal,
    /// A cross, an emblem, or a mixture: a mild lean.
    Emblem,
}

/// Where the flag's part is and how it leans, in the banner's own coordinates (0 to 1 each
/// way), for the GPU wave: the slanted edge passes through `(edge + slant · (v − ½), v)`, its
/// ramp is `soft` wide, and `stripe` is the direction of the art's own vertical, the way the
/// wind moves it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub edge: f32,
    pub slant: f32,
    pub soft: f32,
    pub stripe: [f32; 2],
}

/// The tint's alpha at `t` of the row's width (0 to 1), from [`TINT_ALPHA`].
#[must_use]
pub fn tint_alpha(t: f32) -> f32 {
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let scaled = t * 10.0;
    // At most 10.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let index = (scaled.floor() as usize).min(9);
    #[expect(clippy::cast_precision_loss, reason = "an index of at most 9")]
    let within = scaled - index as f32;
    (TINT_ALPHA[index] + (TINT_ALPHA[index + 1] - TINT_ALPHA[index]) * within) / 255.0
}

fn luma(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

/// Saturation and value of `rgb` (HSV).
fn sat_value(rgb: [f32; 3]) -> (f32, f32) {
    let max = rgb[0].max(rgb[1]).max(rgb[2]);
    let min = rgb[0].min(rgb[1]).min(rgb[2]);
    let saturation = if max > 0.0 { (max - min) / max } else { 0.0 };
    (saturation, max)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn scale(rgb: [f32; 3], factor: f32) -> [f32; 3] {
    [rgb[0] * factor, rgb[1] * factor, rgb[2] * factor]
}

/// The straight colour of the probe's pixel at `(x, y)`, and its alpha.
fn pixel(probe: &tiny_skia::Pixmap, x: u32, y: u32) -> ([f32; 3], f32) {
    let Some(pixel) = probe.pixel(x, y) else {
        return ([0.0; 3], 0.0);
    };
    let pixel = pixel.demultiply();
    (
        [
            f32::from(pixel.red()) / 255.0,
            f32::from(pixel.green()) / 255.0,
            f32::from(pixel.blue()) / 255.0,
        ],
        f32::from(pixel.alpha()) / 255.0,
    )
}

/// The probe's pixel bounds of the flag (`left, top, right, bottom`, inclusive).
pub type Bounds = (u32, u32, u32, u32);

/// The colours of `probe` within `left..=right`, `top..=bottom`, in bins of four levels per
/// channel: each bin's average colour and how many pixels it holds, the fullest first (bins
/// that hold as many pixels in the order of their levels, red then green then blue).
fn bins(probe: &tiny_skia::Pixmap, (left, top, right, bottom): Bounds) -> Vec<([f32; 3], f32)> {
    // The 4 x 4 x 4 bins in an array: hashing each pixel's bin took most of the time of a
    // rasterisation in unoptimised builds.
    let mut bins = [([0.0_f32; 3], 0.0_f32); 64];
    // Every other pixel each way.
    for y in (top..=bottom).step_by(2) {
        for x in (left..=right).step_by(2) {
            let (rgb, alpha) = pixel(probe, x, y);
            if alpha < 0.9 {
                continue;
            }
            // Four levels per channel (`pixel` gives channels in 0..=1).
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let bin = |c: f32| usize::from((c * 3.99) as u8).min(3);
            let entry = &mut bins[bin(rgb[0]) * 16 + bin(rgb[1]) * 4 + bin(rgb[2])];
            entry.0 = [
                entry.0[0] + rgb[0],
                entry.0[1] + rgb[1],
                entry.0[2] + rgb[2],
            ];
            entry.1 += 1.0;
        }
    }
    let mut bins: Vec<([f32; 3], f32)> = bins
        .into_iter()
        .filter(|(_, count)| *count > 0.0)
        .map(|(sum, count)| (scale(sum, 1.0 / count), count))
        .collect();
    bins.sort_by(|a, b| b.1.total_cmp(&a.1));
    bins
}

/// Whether `rgb` can tint a row: coloured, neither near white, near black nor grey.
fn tints(rgb: [f32; 3]) -> bool {
    let (saturation, value) = sat_value(rgb);
    saturation >= 0.3 && value >= 0.18
}

/// The flag's tint ([module docs](self)): the hoist's dominant colour (the commonest of its
/// left eighth); when that is white, black or grey (Japan's field, a black hoist), the flag's
/// most saturated colour among those covering at least 3 % of it; before the theme's
/// darkening.
#[must_use]
pub fn tint_of(probe: &tiny_skia::Pixmap, bounds: Bounds) -> [f32; 3] {
    let (left, top, right, bottom) = bounds;
    let hoist = (left, top, left + (right - left) / 8, bottom);
    let hoist_colour = bins(probe, hoist).first().map(|bin| bin.0);
    if let Some(colour) = hoist_colour.filter(|colour| tints(*colour)) {
        return colour;
    }
    let all = bins(probe, bounds);
    let total: f32 = all.iter().map(|bin| bin.1).sum();
    all.iter()
        .filter(|(rgb, count)| *count >= total * 0.03 && tints(*rgb))
        .map(|(rgb, _)| *rgb)
        .max_by(|a, b| {
            let weight = |rgb: &[f32; 3]| {
                let (saturation, value) = sat_value(*rgb);
                saturation * value
            };
            weight(a).total_cmp(&weight(b))
        })
        .or(hoist_colour)
        .unwrap_or([0.5; 3])
}

/// The tint as drawn in `tone`: darkened to [`TINT_VALUE`] (Dark), or mixed towards the
/// row's background (Light).
#[must_use]
pub fn toned_tint(tint: [f32; 3], tone: Tone) -> [f32; 3] {
    let (_, value) = sat_value(tint);
    let dark = if value > TINT_VALUE {
        scale(tint, TINT_VALUE / value)
    } else {
        tint
    };
    if tone.light {
        mix(tint, tone.background, LIGHT_TINT_MIX)
    } else {
        dark
    }
}

/// The four-level-per-channel bin of a colour (64 bins).
fn bin_of(rgb: [f32; 3]) -> usize {
    // 0 to 3 each.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let level = |c: f32| (c.clamp(0.0, 1.0) * 3.99) as usize;
    level(rgb[0]) * 16 + level(rgb[1]) * 4 + level(rgb[2])
}

/// How the flag of `probe` within `bounds` is treated: by how uniform its columns and its
/// rows are (the share of each line its commonest colour holds, averaged). Columns much more
/// uniform than rows: bands across; rows much more: bands along; else a cross, an emblem or a
/// mixture. Detailed emblems inside a band (Mexico's eagle, Spain's arms) dent their lines'
/// uniformity a little, not the band structure.
#[must_use]
pub fn classify(probe: &tiny_skia::Pixmap, bounds: Bounds) -> Class {
    let (left, top, right, bottom) = bounds;
    let uniformity = |lines: Vec<Vec<(u32, u32)>>| -> f32 {
        let mut total = 0.0f32;
        let mut counted = 0.0f32;
        for line in lines {
            let mut counts = [0u32; 64];
            let mut pixels = 0u32;
            for (x, y) in line {
                let (rgb, alpha) = pixel(probe, x, y);
                if alpha >= 0.9 {
                    counts[bin_of(rgb)] += 1;
                    pixels += 1;
                }
            }
            if pixels > 0 {
                let most = counts.iter().copied().max().unwrap_or(0);
                #[expect(clippy::cast_precision_loss, reason = "a few hundred pixels")]
                let share = most as f32 / pixels as f32;
                total += share;
                counted += 1.0;
            }
        }
        if counted > 0.0 { total / counted } else { 1.0 }
    };
    let columns: Vec<Vec<(u32, u32)>> = (left..=right)
        .step_by(2)
        .map(|x| (top..=bottom).step_by(2).map(|y| (x, y)).collect())
        .collect();
    let rows: Vec<Vec<(u32, u32)>> = (top..=bottom)
        .step_by(2)
        .map(|y| (left..=right).step_by(2).map(|x| (x, y)).collect())
        .collect();
    let (columns, rows) = (uniformity(columns), uniformity(rows));
    if columns - rows > BAND_MARGIN {
        Class::Vertical
    } else if rows - columns > BAND_MARGIN {
        Class::Horizontal
    } else {
        Class::Emblem
    }
}

/// The shear and turn of `class`, leaning one way or the other by `hash`.
#[must_use]
pub fn lean(class: Class, hash: u64) -> (f32, f32) {
    let sign = if hash.is_multiple_of(2) { 1.0 } else { -1.0 };
    match class {
        Class::Vertical => (sign * VERTICAL_SHEAR, 0.0),
        Class::Horizontal => (sign * HORIZONTAL_SHEAR, sign * HORIZONTAL_TURN),
        Class::Emblem => (sign * EMBLEM_SHEAR, 0.0),
    }
}

/// The flag's colour once muted: its gain (`gain`, from its mean), the knee, less saturation,
/// and in Light the mix towards the background.
#[must_use]
pub fn mute(rgb: [f32; 3], gain: f32, tone: Tone) -> [f32; 3] {
    let rgb = scale(rgb, gain);
    if tone.light {
        // Colours kept at medium saturation; only the lightest pulled to the background.
        let y = luma(rgb);
        let rgb = mix(rgb, [y, y, y], LIGHT_DESATURATE);
        let rgb = if y > LIGHT_KNEE {
            mix(
                rgb,
                tone.background,
                (y - LIGHT_KNEE) / (1.0 - LIGHT_KNEE) * 0.5,
            )
        } else {
            rgb
        };
        return mix(rgb, tone.background, LIGHT_FLAG_MIX);
    }
    let y = luma(rgb);
    let rgb = if y > KNEE {
        scale(rgb, (KNEE + (y - KNEE) * KNEE_KEEP) / y)
    } else {
        rgb
    };
    let y = luma(rgb);
    mix(rgb, [y, y, y], DESATURATE)
}

/// The satin's factor at `across` (0 at the flag's edge, 1 at the row's end) and `down` (0 at
/// the top, 1 at the bottom): a lighter band, a darker lower left.
#[must_use]
pub fn satin(across: f32, down: f32) -> f32 {
    let band = (-((across - 0.55) / 0.2).powi(2)).exp();
    (1.0 + 0.10 * band) * (1.0 - 0.14 * (1.0 - across).clamp(0.0, 1.0) * down.clamp(0.0, 1.0))
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The flag's affine placement: `output = M · (art − focus) + centre`, M = R(turn) ·
/// Shear(k) · s. The smallest `s` (and the focus nearest the one asked for) such that every
/// corner of the flag's part maps inside the art's flag. `None` when none does.
fn placement(
    corners: [(f32, f32); 4],
    centre: (f32, f32),
    flag: tiny_skia::Rect,
    focus: (f32, f32),
    shear: f32,
    turn: f32,
) -> Option<(tiny_skia::Transform, f32)> {
    let (sin, cos) = turn.sin_cos();
    // R · Sh, before the scale.
    let (a, b, c, d) = (cos, cos * shear - sin, sin, sin * shear + cos);
    let det = a * d - b * c;
    if det.abs() < 1e-6 {
        return None;
    }
    let inverse = |x: f32, y: f32| ((d * x - b * y) / det, (-c * x + a * y) / det);
    let wanted = (
        flag.x() + flag.width() * focus.0,
        flag.y() + flag.height() * focus.1,
    );
    let fits = |s: f32| -> Option<(f32, f32)> {
        let offsets: Vec<(f32, f32)> = corners
            .iter()
            .map(|&(x, y)| {
                let (u, v) = inverse(x - centre.0, y - centre.1);
                (u / s, v / s)
            })
            .collect();
        let min_u = offsets.iter().map(|o| o.0).fold(f32::INFINITY, f32::min);
        let max_u = offsets
            .iter()
            .map(|o| o.0)
            .fold(f32::NEG_INFINITY, f32::max);
        let min_v = offsets.iter().map(|o| o.1).fold(f32::INFINITY, f32::min);
        let max_v = offsets
            .iter()
            .map(|o| o.1)
            .fold(f32::NEG_INFINITY, f32::max);
        let (lo_x, hi_x) = (flag.left() - min_u, flag.right() - max_u);
        let (lo_y, hi_y) = (flag.top() - min_v, flag.bottom() - max_v);
        (lo_x <= hi_x && lo_y <= hi_y)
            .then(|| (wanted.0.clamp(lo_x, hi_x), wanted.1.clamp(lo_y, hi_y)))
    };
    // From a scale that surely fits, halving the gap to one that does not.
    let mut high = 1.0f32;
    while fits(high).is_none() {
        high *= 2.0;
        if !high.is_finite() || high > 1e6 {
            return None;
        }
    }
    let mut low = high / 2.0;
    while fits(low).is_some() && low > 1e-6 {
        high = low;
        low /= 2.0;
    }
    for _ in 0..24 {
        let middle = (low + high) / 2.0;
        if fits(middle).is_some() {
            high = middle;
        } else {
            low = middle;
        }
    }
    let s = high * 1.01;
    let origin = fits(s)?;
    let (ma, mb, mc, md) = (a * s, b * s, c * s, d * s);
    let tx = centre.0 - (ma * origin.0 + mb * origin.1);
    let ty = centre.1 - (mc * origin.0 + md * origin.1);
    Some((tiny_skia::Transform::from_row(ma, mc, mb, md, tx, ty), s))
}

/// What [`compose`] needs of the art besides its tree: the probe, its scale, the flag's
/// bounds in the probe's pixels and in the tree's units.
pub struct Art<'a> {
    pub tree: &'a usvg::Tree,
    pub probe: &'a tiny_skia::Pixmap,
    pub probe_bounds: Bounds,
    pub flag: tiny_skia::Rect,
    /// The art is not a full rectangle (Nepal's pennant): `flag` is its whole view box, and
    /// the flag is drawn on the row's own background.
    pub shaped: bool,
}

/// The banner of `art` at `width` × `height` pixels in `tone`, its emblem near `focus`,
/// leaning by `hash`: straight RGBA, and where its flag is ([`Geometry`]). `None` when the
/// flag cannot cover its part.
#[must_use]
pub fn compose(
    art: &Art<'_>,
    width: u32,
    height: u32,
    focus: (f32, f32),
    tone: Tone,
    hash: u64,
) -> Option<(Vec<u8>, Geometry)> {
    #[expect(clippy::cast_precision_loss, reason = "sides of at most MAX_SIDE")]
    let (w, h) = (width as f32, height as f32);
    let class = classify(art.probe, art.probe_bounds);
    let (shear, turn) = lean(class, hash);
    // The flag's slanted edge leans as the art does: x = edge + slant · (y − h / 2).
    let edge = w * (1.0 - FLAG_PART);
    let slant = shear;
    let soft = w * EDGE_SOFT;
    let edge_at = |y: f32| edge + slant * (y - h / 2.0);
    let left = edge_at(0.0).min(edge_at(h)) - soft;
    let corners = [(left, 0.0), (w, 0.0), (left, h), (w, h)];
    let centre = ((edge + w) / 2.0, h / 2.0);
    let (transform, _) = placement(corners, centre, art.flag, focus, shear, turn)?;
    // On the flag's own average colour: where two of the art's shapes meet at an angle their
    // antialiased edges leave a seam of partial coverage, which would let the tint through. A
    // shaped flag on the row's background, so its outline reads.
    let mut flag = tiny_skia::Pixmap::new(width, height)?;
    let average = bins(art.probe, art.probe_bounds).iter().fold(
        ([0.0f32; 3], 0.0f32),
        |(sum, total), (rgb, count)| {
            (
                [
                    sum[0] + rgb[0] * count,
                    sum[1] + rgb[1] * count,
                    sum[2] + rgb[2] * count,
                ],
                total + count,
            )
        },
    );
    let field = if art.shaped {
        Some(tone.background)
    } else {
        (average.1 > 0.0).then(|| scale(average.0, 1.0 / average.1))
    };
    if let Some(rgb) = field {
        let channel = |c: f32| {
            // 0 to 1.
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let value = (c.clamp(0.0, 1.0) * 255.0).round() as u8;
            value
        };
        // Opaque, so premultiplied and straight are the same bytes.
        let bytes = [channel(rgb[0]), channel(rgb[1]), channel(rgb[2]), 255];
        for pixel in flag.data_mut().as_chunks_mut::<4>().0 {
            *pixel = bytes;
        }
    }
    resvg::render(art.tree, transform, &mut flag.as_mut());
    // The flag's mean luma over its part: its gain.
    let (mut total, mut count) = (0.0f32, 0.0f32);
    for y in 0..height {
        #[expect(clippy::cast_precision_loss, reason = "a row of at most MAX_SIDE")]
        let fy = y as f32 + 0.5;
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let from = edge_at(fy).max(0.0) as u32;
        for x in from.min(width)..width {
            let (rgb, alpha) = pixel(&flag, x, y);
            if alpha > 0.5 {
                total += luma(rgb);
                count += 1.0;
            }
        }
    }
    let mean = if count > 0.0 { total / count } else { 0.0 };
    let target = if tone.light {
        MEAN_LUMA_LIGHT
    } else {
        MEAN_LUMA_DARK
    };
    let gain = if mean > target { target / mean } else { 1.0 };
    let tint = toned_tint(tint_of(art.probe, art.probe_bounds), tone);
    let mut out = vec![0u8; (width as usize) * (height as usize) * 4];
    for y in 0..height {
        #[expect(clippy::cast_precision_loss, reason = "a row of at most MAX_SIDE")]
        let fy = y as f32 + 0.5;
        let edge_here = edge_at(fy);
        for x in 0..width {
            #[expect(clippy::cast_precision_loss, reason = "a column of at most MAX_SIDE")]
            let fx = x as f32 + 0.5;
            let tint_alpha = tint_alpha(fx / w);
            let mask = smoothstep(edge_here - soft, edge_here + soft, fx);
            let (rgb, alpha) = pixel(&flag, x, y);
            let flag_rgb = if mask > 0.0 && alpha > 0.0 {
                let across = ((fx - edge_here) / (w - edge_here).max(1.0)).clamp(0.0, 1.0);
                scale(mute(rgb, gain, tone), satin(across, fy / h))
            } else {
                [0.0; 3]
            };
            let flag_alpha = mask * alpha;
            // The flag over the tint (straight colours, "over" composited).
            let alpha_out = flag_alpha + tint_alpha * (1.0 - flag_alpha);
            let rgb_out = if alpha_out > 0.0 {
                [
                    (flag_rgb[0] * flag_alpha + tint[0] * tint_alpha * (1.0 - flag_alpha))
                        / alpha_out,
                    (flag_rgb[1] * flag_alpha + tint[1] * tint_alpha * (1.0 - flag_alpha))
                        / alpha_out,
                    (flag_rgb[2] * flag_alpha + tint[2] * tint_alpha * (1.0 - flag_alpha))
                        / alpha_out,
                ]
            } else {
                [0.0; 3]
            };
            let index = ((y as usize) * (width as usize) + x as usize) * 4;
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
            out[index] = byte(rgb_out[0]);
            out[index + 1] = byte(rgb_out[1]);
            out[index + 2] = byte(rgb_out[2]);
            out[index + 3] = byte(alpha_out);
        }
    }
    // The art's own vertical, in the banner's units: the way its stripes run.
    let (sin, cos) = turn.sin_cos();
    let stripe = (cos * shear - sin, sin * shear + cos);
    let length = (stripe.0 * stripe.0 + stripe.1 * stripe.1).sqrt().max(1e-6);
    let geometry = Geometry {
        edge: edge / w,
        slant: slant * h / w,
        soft: soft / w,
        stripe: [stripe.0 / length / w * h, stripe.1 / length],
    };
    Some((out, geometry))
}
