//! The task bar badge's picture (Desktop shell 24, spec §9): what Windows shows as the overlay
//! icon on the window's task bar button, drawn at run time.
//!
//! The original ships pre-rendered icons (`D/WindowsBadge.ts` loads `badges/badge-{1..11}.ico`
//! and `badge-dark-*.ico`), drawn by the fork's `fluxer_desktop/scripts/generate-windows-badges.mjs`
//! (ba98441b4). [`render`] draws the same pictures with that script's values: a circle of
//! 87.5 % of the size in `#f35a5a` (`#26252d` for "Use dark taskbar badge"), and on it in white
//! the count 1–9, "9+" for 10 or more (shrunk to 70 % of the width), or a dot of 37.5 % of the
//! size for unread messages. The digits are Fluxer Sans SemiBold, as the script's `BadgeFont`:
//! their outlines are taken from `flaxative-ui/assets/fonts/FluxerSans-SemiBold.ttf` (SIL OFL 1.1,
//! see that folder's `README.md`) and sized so an "8" is 49 % of the size, as the script sizes
//! them. The picture is rasterised with `resvg` (the SVG renderer iced already brings) instead
//! of the script's 8× canvas and box filter.
//!
//! Pure and the same on every OS, so it is tested everywhere (`tests/badge_image.rs`).

use std::fmt::Write as _;

use flaxative_i18n::{msg, t, tf};
use image::RgbaImage;
use resvg::{tiny_skia, usvg};

use super::BadgeState;

/// The sizes the original renders (`FRAME_SIZES`); [`overlay_size`] picks one.
pub const FRAME_SIZES: [u32; 6] = [16, 20, 24, 32, 40, 48];

/// The circle's colour (`VARIANTS`: `badge`, `#f35a5a`).
pub const FILL_RGB: [u8; 3] = [0xf3, 0x5a, 0x5a];
/// The circle's colour with "Use dark taskbar badge" (`badge-dark`, `#26252d`).
pub const DARK_FILL_RGB: [u8; 3] = [0x26, 0x25, 0x2d];
/// The label's and the dot's colour (`GLYPH_COLOR`).
pub const GLYPH_RGB: [u8; 3] = [0xff, 0xff, 0xff];

/// The overlay's size before scaling (`OVERLAY_BASE_SIZE`).
const OVERLAY_BASE_SIZE: u32 = 16;
/// `CIRCLE_DIAMETER_RATIO`.
const CIRCLE_DIAMETER_RATIO: f32 = 0.875;
/// The height of an "8", a fraction of the size (`DIGIT_HEIGHT_RATIO`).
const DIGIT_HEIGHT_RATIO: f32 = 0.49;
/// The widest a label may be, a fraction of the size (`WIDE_LABEL_MAX_WIDTH_RATIO`).
const WIDE_LABEL_MAX_WIDTH_RATIO: f32 = 0.7;
/// `DOT_DIAMETER_RATIO`.
const DOT_DIAMETER_RATIO: f32 = 0.375;

/// The label of a count: "1" to "9", "9+" from 10 (`labelFor`, the original's
/// `Math.min(count, 10)`); `None` for the dot and for nothing to show.
#[must_use]
pub fn label(state: BadgeState) -> Option<&'static str> {
    const DIGITS: [&str; 9] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
    match state {
        BadgeState::Count(0) | BadgeState::None | BadgeState::Dot => None,
        BadgeState::Count(count @ 1..=9) => usize::try_from(count - 1)
            .ok()
            .and_then(|index| DIGITS.get(index).copied()),
        BadgeState::Count(_) => Some("9+"),
    }
}

/// Whether `state` shows anything: a count of at least 1 or the dot.
#[must_use]
pub fn shows(state: BadgeState) -> bool {
    matches!(state, BadgeState::Dot | BadgeState::Count(1..))
}

/// The overlay's description for screen readers (`getOverlayIconData`, with
/// `describeUnreadBadge`'s strings, `D/MainI18n.ts:116-117`): "Unread messages", "Unread
/// messages: {count}" (grouped by thousands, as the tray's tooltip), "No Notifications", in
/// the interface language.
#[must_use]
pub fn description(state: BadgeState) -> String {
    match state {
        BadgeState::Dot => t(msg!("Unread messages")).to_owned(),
        BadgeState::Count(count @ 1..) => {
            tf!("Unread messages: {count}", count = grouped(count))
        }
        BadgeState::Count(0) | BadgeState::None => t(msg!("No Notifications")).to_owned(),
    }
}

/// The frame to draw for a task bar whose small icons are `small_icon` pixels
/// (`pickBadgeFrameSize`: the smallest of [`FRAME_SIZES`] at least that big, else the
/// largest). The original computes the target as 16 × the display's scale factor; Windows'
/// small-icon size is that number.
#[must_use]
pub fn overlay_size(small_icon: u32) -> u32 {
    let target = small_icon.max(OVERLAY_BASE_SIZE);
    FRAME_SIZES
        .iter()
        .copied()
        .find(|&size| size >= target)
        .unwrap_or(FRAME_SIZES[FRAME_SIZES.len() - 1])
}

/// The badge at `size` × `size` pixels, straight (not premultiplied) RGBA. Nothing to show
/// ([`BadgeState::None`], a count of 0) is a clear picture; a size of 0 an empty one. Never
/// panics.
#[must_use]
pub fn render(state: BadgeState, dark: bool, size: u32) -> RgbaImage {
    if size == 0 || !shows(state) {
        return RgbaImage::new(size, size);
    }
    let Some(pixmap) = rasterise(&svg(state, dark, size), size) else {
        return RgbaImage::new(size, size);
    };
    let mut image = RgbaImage::new(size, size);
    for (out, pixel) in image.pixels_mut().zip(pixmap.pixels()) {
        let colour = pixel.demultiply();
        out.0 = [colour.red(), colour.green(), colour.blue(), colour.alpha()];
    }
    image
}

/// The badge as an SVG document of `size` × `size` user units.
fn svg(state: BadgeState, dark: bool, size: u32) -> String {
    let size_f = size as f32;
    let centre = size_f / 2.0;
    let fill = if dark { DARK_FILL_RGB } else { FILL_RGB };
    let mut doc = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{size}\" height=\"{size}\" \
         viewBox=\"0 0 {size} {size}\">\
         <circle cx=\"{centre}\" cy=\"{centre}\" r=\"{r}\" fill=\"{fill}\"/>",
        r = size_f * CIRCLE_DIAMETER_RATIO / 2.0,
        fill = hex(fill),
    );
    let glyph = hex(GLYPH_RGB);
    match label(state) {
        None => {
            let _ = write!(
                doc,
                "<circle cx=\"{centre}\" cy=\"{centre}\" r=\"{r}\" fill=\"{glyph}\"/>",
                r = size_f * DOT_DIAMETER_RATIO / 2.0,
            );
        }
        Some(text) => {
            let _ = write!(doc, "{}", label_paths(text, size_f, &glyph));
        }
    }
    doc.push_str("</svg>");
    doc
}

/// The label's glyphs, sized and centred as the script's `fillText` places them: the font
/// size makes an "8" [`DIGIT_HEIGHT_RATIO`] of the size, shrunk when the label is wider than
/// [`WIDE_LABEL_MAX_WIDTH_RATIO`]; the label's ink box is centred both ways.
fn label_paths(text: &str, size: f32, colour: &str) -> String {
    let glyphs: Vec<(f32, &Glyph)> = text
        .chars()
        .scan(0.0_f32, |pen, ch| {
            let glyph = glyph(ch)?;
            let at = *pen;
            *pen += glyph.advance;
            Some((at, glyph))
        })
        .collect();
    let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (at, glyph) in &glyphs {
        let [x0, y0, x1, y1] = glyph.bounds;
        left = left.min(at + x0);
        top = top.min(y0);
        right = right.max(at + x1);
        bottom = bottom.max(y1);
    }
    if glyphs.is_empty() {
        return String::new();
    }
    let reference = glyph('8').map_or(1.0, |eight| eight.bounds[3] - eight.bounds[1]);
    let mut scale = size * DIGIT_HEIGHT_RATIO / reference;
    let max_width = size * WIDE_LABEL_MAX_WIDTH_RATIO;
    if (right - left) * scale > max_width {
        scale *= max_width / ((right - left) * scale);
    }
    let x = (size - (right - left) * scale) / 2.0 - left * scale;
    let y = (size - (bottom - top) * scale) / 2.0 - top * scale;
    let mut out =
        format!("<g fill=\"{colour}\" transform=\"matrix({scale} 0 0 {scale} {x} {y})\">");
    for (at, glyph) in glyphs {
        let _ = write!(
            out,
            "<path transform=\"translate({at} 0)\" d=\"{}\"/>",
            glyph.path
        );
    }
    out.push_str("</g>");
    out
}

/// The document rasterised at `size`; `None` if it does not parse (the tests rule it out).
fn rasterise(svg: &str, size: u32) -> Option<tiny_skia::Pixmap> {
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).ok()?;
    let mut pixmap = tiny_skia::Pixmap::new(size, size)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    Some(pixmap)
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// `12345` → `12,345`, as the tray's tooltip groups the count.
fn grouped(count: u32) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// A glyph of Fluxer Sans SemiBold in font units (1000 per em), y downwards with the baseline
/// at 0: its advance, its ink box `[left, top, right, bottom]` and its outline as SVG path data.
struct Glyph {
    ch: char,
    advance: f32,
    bounds: [f32; 4],
    path: &'static str,
}

fn glyph(ch: char) -> Option<&'static Glyph> {
    GLYPHS.iter().find(|glyph| glyph.ch == ch)
}

/// The outlines of "0"–"9" and "+" from `FluxerSans-SemiBold.ttf` (fontTools' `SVGPathPen`,
/// y flipped).
const GLYPHS: [Glyph; 11] = [
    Glyph {
        ch: '0',
        advance: 600.0,
        bounds: [40.0, -710.0, 560.0, 12.0],
        path: "M300 12Q233 12 184 -12.5Q135 -37 103 -83Q71 -129 55.5 -196Q40 -263 40 -349Q40 -434 55.5 -501.5Q71 -569 103 -615Q135 -661 184 -685.5Q233 -710 300 -710Q433 -710 496.5 -615Q560 -520 560 -349Q560 -178 496.5 -83Q433 12 300 12ZM300 -99Q367 -99 393.5 -149.5Q420 -200 420 -286V-412Q420 -498 393.5 -548.5Q367 -599 300 -599Q233 -599 206.5 -548.5Q180 -498 180 -412V-286Q180 -200 206.5 -149.5Q233 -99 300 -99Z",
    },
    Glyph {
        ch: '1',
        advance: 600.0,
        bounds: [40.0, -698.0, 572.0, 0.0],
        path: "M91 0V-107H283V-603H274L122 -423L40 -492L213 -698H412V-107H572V0Z",
    },
    Glyph {
        ch: '2',
        advance: 600.0,
        bounds: [50.0, -710.0, 546.0, 0.0],
        path: "M546 0H62V-122L281 -314Q337 -363 363 -402.5Q389 -442 389 -488V-501Q389 -547 359 -571.5Q329 -596 286 -596Q232 -596 204 -565.5Q176 -535 164 -492L50 -536Q61 -571 81 -602.5Q101 -634 131.5 -658Q162 -682 203 -696Q244 -710 297 -710Q352 -710 395 -694.5Q438 -679 467.5 -651Q497 -623 512.5 -585Q528 -547 528 -502Q528 -458 514 -422Q500 -386 476 -353.5Q452 -321 420 -291.5Q388 -262 352 -232L205 -111H546Z",
    },
    Glyph {
        ch: '3',
        advance: 600.0,
        bounds: [24.0, -710.0, 529.0, 12.0],
        path: "M262 -416Q322 -416 350.5 -440.5Q379 -465 379 -503V-510Q379 -553 351.5 -577.5Q324 -602 276 -602Q230 -602 194.5 -580Q159 -558 133 -518L49 -594Q67 -618 88.5 -639.5Q110 -661 138 -676.5Q166 -692 201 -701Q236 -710 280 -710Q333 -710 376.5 -697.5Q420 -685 451.5 -661Q483 -637 500 -603.5Q517 -570 517 -528Q517 -494 506.5 -467Q496 -440 477.5 -420Q459 -400 434.5 -387.5Q410 -375 383 -369V-363Q413 -357 440 -344Q467 -331 486.5 -309.5Q506 -288 517.5 -259Q529 -230 529 -193Q529 -147 510.5 -109Q492 -71 458 -44Q424 -17 377 -2.5Q330 12 272 12Q221 12 182 1.5Q143 -9 113.5 -27Q84 -45 62 -68.5Q40 -92 24 -118L121 -192Q133 -171 147 -153.5Q161 -136 179 -123Q197 -110 220 -103Q243 -96 272 -96Q330 -96 361 -124Q392 -152 392 -201V-208Q392 -256 358.5 -281Q325 -306 262 -306H193V-416Z",
    },
    Glyph {
        ch: '4',
        advance: 600.0,
        bounds: [32.0, -698.0, 564.0, 0.0],
        path: "M348 0V-135H32V-247L310 -698H473V-237H564V-135H473V0ZM140 -237H348V-570H340Z",
    },
    Glyph {
        ch: '5',
        advance: 600.0,
        bounds: [55.0, -698.0, 553.0, 12.0],
        path: "M515 -584H201L185 -350H192Q203 -372 216 -391Q229 -410 246 -423Q263 -436 285.5 -443.5Q308 -451 340 -451Q385 -451 424 -436Q463 -421 491.5 -392.5Q520 -364 536.5 -323Q553 -282 553 -230Q553 -177 536 -133Q519 -89 486 -56.5Q453 -24 405 -6Q357 12 295 12Q247 12 209 1.5Q171 -9 142 -27Q113 -45 92 -68.5Q71 -92 55 -118L151 -192Q163 -172 176 -154.5Q189 -137 206.5 -124Q224 -111 245.5 -103.5Q267 -96 296 -96Q355 -96 385.5 -129Q416 -162 416 -219V-227Q416 -281 385 -312Q354 -343 299 -343Q256 -343 229 -326.5Q202 -310 186 -291L78 -306L104 -698H515Z",
    },
    Glyph {
        ch: '6',
        advance: 600.0,
        bounds: [49.0, -698.0, 556.0, 12.0],
        path: "M303 12Q243 12 196 -7.5Q149 -27 116 -62.5Q83 -98 66 -148.5Q49 -199 49 -262Q49 -337 71.5 -403.5Q94 -470 130 -525.5Q166 -581 210.5 -624.5Q255 -668 299 -698H477Q415 -654 366.5 -613Q318 -572 281.5 -530Q245 -488 221.5 -442.5Q198 -397 186 -344L194 -342Q204 -362 217.5 -380.5Q231 -399 250 -413.5Q269 -428 294 -436.5Q319 -445 352 -445Q395 -445 432.5 -430Q470 -415 497.5 -386.5Q525 -358 540.5 -318Q556 -278 556 -229Q556 -176 538 -132Q520 -88 487 -56Q454 -24 407.5 -6Q361 12 303 12ZM303 -92Q358 -92 389.5 -122.5Q421 -153 421 -210V-225Q421 -282 389.5 -312.5Q358 -343 303 -343Q247 -343 216 -312.5Q185 -282 185 -225V-210Q185 -153 216 -122.5Q247 -92 303 -92Z",
    },
    Glyph {
        ch: '7',
        advance: 600.0,
        bounds: [59.0, -698.0, 543.0, 0.0],
        path: "M169 0 412 -591H171V-463H59V-698H543V-585L307 0Z",
    },
    Glyph {
        ch: '8',
        advance: 600.0,
        bounds: [45.0, -710.0, 555.0, 12.0],
        path: "M300 12Q239 12 191.5 -3.5Q144 -19 111.5 -46Q79 -73 62 -110Q45 -147 45 -191Q45 -259 82.5 -301.5Q120 -344 183 -361V-369Q131 -388 98.5 -428Q66 -468 66 -529Q66 -569 81.5 -602Q97 -635 127 -659Q157 -683 200.5 -696.5Q244 -710 300 -710Q356 -710 399.5 -696.5Q443 -683 473 -659Q503 -635 518.5 -602Q534 -569 534 -529Q534 -468 501.5 -428Q469 -388 417 -369V-361Q480 -344 517.5 -301.5Q555 -259 555 -191Q555 -147 538 -110Q521 -73 488.5 -46Q456 -19 408.5 -3.5Q361 12 300 12ZM300 -91Q357 -91 387.5 -117Q418 -143 418 -190V-211Q418 -258 387.5 -284Q357 -310 300 -310Q243 -310 212.5 -284Q182 -258 182 -211V-190Q182 -143 212.5 -117Q243 -91 300 -91ZM300 -408Q353 -408 381 -432Q409 -456 409 -500V-516Q409 -559 381 -583Q353 -607 300 -607Q247 -607 219 -583Q191 -559 191 -516V-500Q191 -456 219 -432Q247 -408 300 -408Z",
    },
    Glyph {
        ch: '9',
        advance: 600.0,
        bounds: [44.0, -710.0, 551.0, 0.0],
        path: "M551 -436Q551 -361 528.5 -294.5Q506 -228 470 -172.5Q434 -117 389.5 -73.5Q345 -30 301 0H123Q184 -44 233 -85Q282 -126 318.5 -168Q355 -210 378.5 -255.5Q402 -301 414 -354L406 -356Q396 -336 382.5 -317Q369 -298 350 -284Q331 -270 306 -261.5Q281 -253 248 -253Q204 -253 167 -268Q130 -283 102.5 -311.5Q75 -340 59.5 -379.5Q44 -419 44 -469Q44 -522 62 -566Q80 -610 113 -642Q146 -674 192.5 -692Q239 -710 297 -710Q357 -710 404 -690.5Q451 -671 484 -635.5Q517 -600 534 -549.5Q551 -499 551 -436ZM297 -355Q353 -355 384 -385.5Q415 -416 415 -473V-488Q415 -545 384 -575.5Q353 -606 297 -606Q242 -606 210.5 -575.5Q179 -545 179 -488V-473Q179 -416 210.5 -385.5Q242 -355 297 -355Z",
    },
    Glyph {
        ch: '+',
        advance: 600.0,
        bounds: [67.0, -549.0, 533.0, -63.0],
        path: "M244 -63V-254H67V-357H244V-549H356V-357H533V-254H356V-63Z",
    },
];
