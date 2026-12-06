//! Fixture images: avatars, guild icons and banners drawn in code, so they are small,
//! reproducible and free of any licence. Nothing is downloaded or read from disk.
//!
//! The media proxy of a real instance answers `{media}/avatars/{user}/{hash}.webp?size=N`
//! (and `icons/`, `banners/`, `guilds/{guild}/users/{user}/avatars/`) with a still WebP, and
//! the same path with the `a_` hash and `animated=true` with an animated WebP
//! (`fluxer_media_proxy/src/server/stored/mod.rs`, `format_policy.rs`). The devserver serves
//! the same shapes from what [`asset`] draws; tests that show images without a server use
//! [`frames`] for the pixels.
//!
//! The `image` crate cannot write an animated WebP, so [`animated_webp`] wraps lossless
//! frames from its encoder in the container by hand (`VP8X`, `ANIM`, one `ANMF` per frame;
//! the WebP container specification, RFC 9649 §2.7).

use std::io::Cursor;

use fluxer_proto::Snowflake;
use image::{ImageFormat, Rgba, RgbaImage};

/// Edge of the generated avatars and icons. The proxy would scale to `size`; the client
/// draws whatever it gets at the size of the view, so one size serves every request.
pub const ICON_EDGE: u32 = 64;
/// Size of the generated banners (16:9, as the web app assumes without dimensions).
pub const BANNER_SIZE: (u32, u32) = (192, 108);
/// Frames of the generated animations, and how long each is shown.
pub const ANIMATION_FRAMES: usize = 4;
pub const FRAME_DELAY_MS: u32 = 250;

/// Edge of the generated custom emoji and stickers (the proxy's sizes are ignored).
pub const EMOJI_EDGE: u32 = 64;
pub const STICKER_EDGE: u32 = 160;
/// Longest side of a drawn attachment or embed picture; the attachment's own aspect ratio is
/// kept.
pub const PICTURE_MAX: u32 = 480;

/// What kind of picture a media path asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Avatar,
    Icon,
    Banner,
    /// A custom emoji (`emojis/{id}.webp`).
    Emoji,
    /// A sticker (`stickers/{id}.webp`).
    Sticker,
}

/// The frames of the picture for `kind` and `seed` (an owner id and hash): one when still,
/// [`ANIMATION_FRAMES`] when animated. Each owner gets its own colours.
#[must_use]
pub fn frames(kind: Kind, seed: &str, animated: bool) -> Vec<RgbaImage> {
    let hue = seed.bytes().fold(0u32, |sum, b| {
        sum.wrapping_mul(31).wrapping_add(u32::from(b))
    });
    let count = if animated { ANIMATION_FRAMES } else { 1 };
    (0..count)
        .map(|frame| draw(kind, hue, u32::try_from(frame).unwrap_or(0)))
        .collect()
}

fn draw(kind: Kind, hue: u32, frame: u32) -> RgbaImage {
    let (width, height) = match kind {
        Kind::Avatar | Kind::Icon => (ICON_EDGE, ICON_EDGE),
        Kind::Banner => BANNER_SIZE,
        Kind::Emoji => (EMOJI_EDGE, EMOJI_EDGE),
        Kind::Sticker => (STICKER_EDGE, STICKER_EDGE),
    };
    if kind == Kind::Sticker {
        return draw_sticker(hue, frame);
    }
    draw_sized(width, height, hue, frame)
}

/// A sticker: the band of [`draw_sized`], moving inside the middle square only, so that each
/// frame after the first differs from the one before in that square alone and
/// [`optimised_gif`] writes it as that rectangle (#1513). The first frame is the still
/// picture.
fn draw_sticker(hue: u32, frame: u32) -> RgbaImage {
    let edge = STICKER_EDGE;
    let first = draw_sized(edge, edge, hue, 0);
    let moving = draw_sized(edge, edge, hue, frame);
    let inside = |at: u32| (edge / 4..edge * 3 / 4).contains(&at);
    RgbaImage::from_fn(edge, edge, |x, y| {
        if inside(x) && inside(y) {
            *moving.get_pixel(x, y)
        } else {
            *first.get_pixel(x, y)
        }
    })
}

fn draw_sized(width: u32, height: u32, hue: u32, frame: u32) -> RgbaImage {
    let base = colour(hue);
    let accent = colour(hue.wrapping_add(97));
    // A diagonal band that moves with the frame, so an animation visibly changes.
    let shift = frame * width / u32::try_from(ANIMATION_FRAMES).unwrap_or(1);
    RgbaImage::from_fn(width, height, |x, y| {
        let band = (x + y + shift) % width < width / 3;
        if band { accent } else { base }
    })
}

fn colour(hue: u32) -> Rgba<u8> {
    let channel = |shift: u32| {
        let value = (hue >> shift) & 0x7f;
        u8::try_from(value + 64).unwrap_or(u8::MAX)
    };
    Rgba([channel(0), channel(7), channel(14), 255])
}

/// Size of a generated name banner: what the server stores (spec §5.2, exactly 640×128).
pub const NAMEPLATE_SIZE: (u32, u32) = (640, 128);
/// Frames of an animated name banner, and how long each is shown.
pub const NAMEPLATE_FRAMES: usize = 12;
pub const NAMEPLATE_FRAME_DELAY_MS: u32 = 100;

/// The frames of name banner `id` (member cosmetics): one when still, [`NAMEPLATE_FRAMES`]
/// when animated, each [`NAMEPLATE_SIZE`]. A horizontal gradient in the banner's own colours
/// with a diagonal band that moves across the banner over the animation; the first frame of
/// the animation is the still picture. Each banner gets its own colours, so two rows with two
/// banners look different.
#[must_use]
pub fn nameplate_frames(id: Snowflake, animated: bool) -> Vec<RgbaImage> {
    let seed = id.to_string();
    let hue = seed.bytes().fold(0u32, |sum, b| {
        sum.wrapping_mul(31).wrapping_add(u32::from(b))
    });
    let count = if animated { NAMEPLATE_FRAMES } else { 1 };
    (0..count)
        .map(|frame| draw_nameplate(hue, u32::try_from(frame).unwrap_or(0)))
        .collect()
}

/// The frames of a member's own banner `id` with the picture `still` (its hash without
/// `a_`; personal name banners): [`nameplate_frames`]' drawing in colours of the id and the
/// picture together, so a replaced picture looks different and the still and the animation
/// of one picture match.
#[must_use]
pub fn personal_nameplate_frames(id: Snowflake, still: &str, animated: bool) -> Vec<RgbaImage> {
    let seed = format!("{id}/{still}");
    let hue = seed.bytes().fold(0u32, |sum, b| {
        sum.wrapping_mul(31).wrapping_add(u32::from(b))
    });
    let count = if animated { NAMEPLATE_FRAMES } else { 1 };
    (0..count)
        .map(|frame| draw_nameplate(hue, u32::try_from(frame).unwrap_or(0)))
        .collect()
}

fn draw_nameplate(hue: u32, frame: u32) -> RgbaImage {
    let (width, height) = NAMEPLATE_SIZE;
    let left = colour(hue);
    let right = colour(hue.wrapping_add(53));
    let band = colour(hue.wrapping_add(97));
    let frames = u32::try_from(NAMEPLATE_FRAMES).unwrap_or(1);
    let shift = frame * width / frames;
    RgbaImage::from_fn(width, height, |x, y| {
        if (x + y + width - shift) % width < width / 8 {
            return band;
        }
        let mix = |a: u8, b: u8| {
            let a = u32::from(a) * (width - 1 - x);
            let b = u32::from(b) * x;
            u8::try_from((a + b) / (width - 1)).unwrap_or(u8::MAX)
        };
        Rgba([
            mix(left[0], right[0]),
            mix(left[1], right[1]),
            mix(left[2], right[2]),
            255,
        ])
    })
}

/// A still lossless WebP.
#[must_use]
pub fn still_webp(image: &RgbaImage) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    // Writing to memory with a fixed, valid image cannot fail; an empty body would only
    // make the client show a placeholder.
    let _ = image.write_to(&mut bytes, ImageFormat::WebP);
    bytes.into_inner()
}

/// An animated WebP of `frames` (all of the same size), each shown `delay_ms`, looping
/// forever. `None` when the frames are empty or of different sizes.
#[must_use]
pub fn animated_webp(frames: &[RgbaImage], delay_ms: u32) -> Option<Vec<u8>> {
    let (width, height) = frames.first()?.dimensions();
    if frames.iter().any(|f| f.dimensions() != (width, height)) || width == 0 || height == 0 {
        return None;
    }
    let mut body = Vec::new();
    body.extend_from_slice(b"WEBP");

    // VP8X: animation (0x02) and alpha (0x10) flags, canvas size minus one.
    let mut vp8x = vec![0x02 | 0x10, 0, 0, 0];
    vp8x.extend_from_slice(&u24(width - 1));
    vp8x.extend_from_slice(&u24(height - 1));
    chunk(&mut body, b"VP8X", &vp8x);

    // ANIM: background colour (transparent), loop count 0 = forever.
    chunk(&mut body, b"ANIM", &[0, 0, 0, 0, 0, 0]);

    for frame in frames {
        let still = still_webp(frame);
        let image_chunk = find_chunk(&still, b"VP8L")?;
        let mut anmf = Vec::new();
        anmf.extend_from_slice(&u24(0)); // x offset / 2
        anmf.extend_from_slice(&u24(0)); // y offset / 2
        anmf.extend_from_slice(&u24(width - 1));
        anmf.extend_from_slice(&u24(height - 1));
        anmf.extend_from_slice(&u24(delay_ms));
        anmf.push(0x02); // do not blend, do not dispose
        anmf.extend_from_slice(image_chunk);
        chunk(&mut body, b"ANMF", &anmf);
    }

    let mut file = Vec::with_capacity(body.len() + 8);
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&u32::try_from(body.len()).ok()?.to_le_bytes());
    file.extend_from_slice(&body);
    Some(file)
}

/// A GIF of `frames` (all of the same size), each shown `delay_ms`, looping forever, written
/// as most GIF encoders write one: the first frame whole, each later one as the smallest
/// rectangle holding the pixels that changed since the frame before (kept, not disposed). What
/// the media proxy answers an animated sticker's `.webp?animated=true` with when the original
/// is a GIF (`format_policy.rs`, `effective_animated_image_output_format`). `None` when the
/// frames are empty or of different sizes.
#[must_use]
pub fn optimised_gif(frames: &[RgbaImage], delay_ms: u32) -> Option<Vec<u8>> {
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, Frame};

    let (width, height) = frames.first()?.dimensions();
    if frames.iter().any(|f| f.dimensions() != (width, height)) || width == 0 || height == 0 {
        return None;
    }
    let delay = Delay::from_numer_denom_ms(delay_ms, 1);
    let mut parts = vec![Frame::from_parts(frames[0].clone(), 0, 0, delay)];
    let mut offsets = vec![(0, 0)];
    for pair in frames.windows(2) {
        let (before, now) = (&pair[0], &pair[1]);
        let changed = now
            .enumerate_pixels()
            .filter(|(x, y, pixel)| before.get_pixel(*x, *y) != *pixel)
            .map(|(x, y, _)| (x, y));
        let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
        for (x, y) in changed {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
        // An unchanged frame is one pixel of itself.
        if left >= right {
            (left, top, right, bottom) = (0, 0, 1, 1);
        }
        let rect = image::imageops::crop_imm(now, left, top, right - left, bottom - top);
        parts.push(Frame::from_parts(rect.to_image(), left, top, delay));
        offsets.push((u16::try_from(left).ok()?, u16::try_from(top).ok()?));
    }
    let mut bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut bytes);
        encoder.set_repeat(Repeat::Infinite).ok()?;
        encoder.encode_frames(parts).ok()?;
    }
    // The `image` encoder writes every frame at the top left corner, disposed of to the
    // background: each is moved to its place in its image descriptor, and kept.
    let (controls, descriptors) = gif_blocks(&bytes)?;
    if descriptors.len() != offsets.len() {
        return None;
    }
    for (at, (left, top)) in descriptors.into_iter().zip(offsets) {
        bytes
            .get_mut(at + 1..at + 5)?
            .copy_from_slice(&[left.to_le_bytes(), top.to_le_bytes()].concat());
    }
    for at in controls {
        let packed = bytes.get_mut(at + 3)?;
        // Disposal method (bits 2-4): 1, do not dispose.
        *packed = (*packed & !0x1c) | (1 << 2);
    }
    Some(bytes)
}

/// Where each graphic control extension (`0x21 0xF9`) and each image descriptor (a frame's
/// `0x2C` block) of a GIF starts.
fn gif_blocks(gif: &[u8]) -> Option<(Vec<usize>, Vec<usize>)> {
    let table = |flags: u8| {
        if flags & 0x80 == 0 {
            0
        } else {
            3usize << ((flags & 7) + 1)
        }
    };
    // Data sub-blocks from `at` to their terminator; the position after it.
    let skip_blocks = |mut at: usize| -> Option<usize> {
        while *gif.get(at)? != 0 {
            at += usize::from(gif[at]) + 1;
        }
        Some(at + 1)
    };
    if gif.get(..3)? != b"GIF" {
        return None;
    }
    let mut at = 13 + table(*gif.get(10)?);
    let mut controls = Vec::new();
    let mut descriptors = Vec::new();
    loop {
        match *gif.get(at)? {
            0x21 => {
                if *gif.get(at + 1)? == 0xf9 {
                    controls.push(at);
                }
                at = skip_blocks(at + 2)?;
            }
            0x2c => {
                descriptors.push(at);
                at = skip_blocks(at + 10 + table(*gif.get(at + 9)?) + 1)?;
            }
            0x3b => return Some((controls, descriptors)),
            _ => return None,
        }
    }
}

fn u24(value: u32) -> [u8; 3] {
    let [a, b, c, _] = value.to_le_bytes();
    [a, b, c]
}

/// Appends a RIFF chunk: tag, little-endian size, payload, a pad byte to an even size.
fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(tag);
    out.extend_from_slice(&u32::try_from(payload.len()).unwrap_or(0).to_le_bytes());
    out.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        out.push(0);
    }
}

/// The whole chunk (header, payload, padding) tagged `tag` in a WebP file.
fn find_chunk<'a>(file: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    let mut at = 12;
    while at + 8 <= file.len() {
        let size =
            usize::try_from(u32::from_le_bytes(file[at + 4..at + 8].try_into().ok()?)).ok()?;
        let end = (at + 8).checked_add(size)?.checked_add(size % 2)?;
        if &file[at..at + 4] == tag {
            return file.get(at..end.min(file.len()));
        }
        at = end;
    }
    None
}

/// The frames the media proxy would answer a media path with (below the media endpoint):
/// `avatars/{user}/{hash}.webp`, `icons/{id}/{hash}.webp`, `banners/{id}/{hash}.webp` (guild
/// and user banners) and `guilds/{guild}/users/{user}/{avatars,banners}/{hash}.webp`. `animated` is the `animated` query
/// parameter (the proxy's default is whether the hash has the `a_` marker). The image is
/// animated when the hash is marked and animation is asked for, as on the real proxy.
/// `None` for any other path.
#[must_use]
pub fn asset_frames(path: &str, animated: Option<bool>) -> Option<Vec<RgbaImage>> {
    let asset = AssetPath::parse(path)?;
    let marked = asset.hash.starts_with("a_");
    let digest = asset.hash.strip_prefix("a_").unwrap_or(asset.hash);
    let seed = format!("{}/{digest}", asset.owner);
    Some(frames(
        asset.kind,
        &seed,
        marked && animated.unwrap_or(true),
    ))
}

/// A picture's media path taken apart: what it is, whose it is and its hash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssetPath<'a> {
    pub kind: Kind,
    /// The user or guild the picture belongs to (decimal digits).
    pub owner: &'a str,
    /// The hash, with its `a_` marker when there is one.
    pub hash: &'a str,
    /// The path is below `guilds/{guild}/users/` (a per-guild picture).
    pub per_guild: bool,
}

impl<'a> AssetPath<'a> {
    /// The parts of one of the paths [`asset_frames`] serves; `None` for any other path.
    #[must_use]
    pub fn parse(path: &'a str) -> Option<Self> {
        let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let (kind, owner, file, per_guild) = match segments.as_slice() {
            ["avatars", owner, file] => (Kind::Avatar, *owner, *file, false),
            ["icons", owner, file] => (Kind::Icon, *owner, *file, false),
            ["banners", owner, file] => (Kind::Banner, *owner, *file, false),
            ["guilds", _guild, "users", owner, "avatars", file] => {
                (Kind::Avatar, *owner, *file, true)
            }
            ["guilds", _guild, "users", owner, "banners", file] => {
                (Kind::Banner, *owner, *file, true)
            }
            _ => return None,
        };
        if owner.is_empty() || !owner.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let hash = file.strip_suffix(".webp")?;
        if hash.is_empty() || !hash.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return None;
        }
        Some(Self {
            kind,
            owner,
            hash,
            per_guild,
        })
    }
}

/// A picture of `width` × `height` for `seed` (an attachment or embed URL), scaled down so
/// that its longest side is at most [`PICTURE_MAX`], with the same aspect ratio.
#[must_use]
pub fn picture(seed: &str, width: u32, height: u32) -> RgbaImage {
    let (width, height) = fitted(width.max(1), height.max(1));
    let hue = seed.bytes().fold(0u32, |sum, b| {
        sum.wrapping_mul(31).wrapping_add(u32::from(b))
    });
    draw_sized(width, height, hue, 0)
}

/// `width` × `height` scaled to fit [`PICTURE_MAX`], at least one pixel each way.
fn fitted(width: u32, height: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest <= PICTURE_MAX {
        return (width, height);
    }
    let scale = |side: u32| {
        u32::try_from(u64::from(side) * u64::from(PICTURE_MAX) / u64::from(longest))
            .unwrap_or(1)
            .max(1)
    };
    (scale(width), scale(height))
}

/// `image` in the format a content type names (PNG, JPEG, GIF or WebP; anything else is PNG),
/// with the content type actually written.
#[must_use]
pub fn encode(image: &RgbaImage, content_type: &str) -> (&'static str, Vec<u8>) {
    let (format, written) = match content_type {
        "image/jpeg" => (ImageFormat::Jpeg, "image/jpeg"),
        "image/gif" => (ImageFormat::Gif, "image/gif"),
        "image/webp" => (ImageFormat::WebP, "image/webp"),
        _ => (ImageFormat::Png, "image/png"),
    };
    let mut bytes = Cursor::new(Vec::new());
    // JPEG has no alpha channel.
    let result = if format == ImageFormat::Jpeg {
        image::DynamicImage::ImageRgba8(image.clone())
            .to_rgb8()
            .write_to(&mut bytes, format)
    } else {
        image.write_to(&mut bytes, format)
    };
    // Writing a fixed, valid image to memory cannot fail; an empty body only shows a
    // placeholder in the client.
    let _ = result;
    (written, bytes.into_inner())
}

/// Edge of the fixture game icons, Steam's own icon size (game icons spec §3.3).
pub const GAME_ICON_EDGE: u32 = 32;

/// Rows of a 5×7 bitmap glyph for the letters the fixture game icons carry; `None` for any
/// other letter.
fn glyph(letter: char) -> Option<[u8; 7]> {
    Some(match letter {
        'B' => [0x1e, 0x11, 0x11, 0x1e, 0x11, 0x11, 0x1e],
        'G' => [0x0e, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0f],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'Q' => [0x0e, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0d],
        'R' => [0x1e, 0x11, 0x11, 0x1e, 0x14, 0x12, 0x11],
        'T' => [0x1f, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1b, 0x11],
        _ => return None,
    })
}

/// A made-up game icon (game icons spec §7.5, §8): a [`GAME_ICON_EDGE`]-square of `rgb` with
/// `letter` in white, drawn 3× from a 5×7 glyph. Never Steam's art.
#[must_use]
pub fn game_icon_picture(letter: char, rgb: [u8; 3]) -> RgbaImage {
    game_icon_sized(letter, rgb, GAME_ICON_EDGE, GAME_ICON_EDGE)
}

fn game_icon_sized(letter: char, [r, g, b]: [u8; 3], width: u32, height: u32) -> RgbaImage {
    let image = RgbaImage::from_pixel(width, height, Rgba([r, g, b, 255]));
    with_letter(image, letter, 3)
}

/// Edge of the fixture cover pictures (#1523): the 128 px square the server cuts from a
/// game's Steam cover.
pub const GAME_COVER_EDGE: u32 = 128;

/// A made-up cover picture (#1523): a [`GAME_COVER_EDGE`]-square, `rgb` at the top darkening
/// towards the bottom with a lighter diagonal band, and `letter` in white drawn 12× from its
/// 5×7 glyph, so a golden tells it from the 32 px icon of the same game at a glance. Never
/// Steam's art.
#[must_use]
pub fn game_cover_picture(letter: char, [r, g, b]: [u8; 3]) -> RgbaImage {
    let edge = GAME_COVER_EDGE;
    let image = RgbaImage::from_fn(edge, edge, |x, y| {
        // 100 % at the top to 45 % at the bottom; the band adds a quarter of white.
        let shade = 100 - y * 55 / (edge - 1);
        let band = (x + y).abs_diff(edge) < 18;
        let channel = |value: u8| {
            let dark = u32::from(value) * shade / 100;
            let lit = if band { dark + (255 - dark) / 4 } else { dark };
            u8::try_from(lit).unwrap_or(u8::MAX)
        };
        Rgba([channel(r), channel(g), channel(b), 255])
    });
    with_letter(image, letter, 12)
}

/// `image` with `letter` in white at its centre, each glyph pixel `scale` pixels wide.
fn with_letter(mut image: RgbaImage, letter: char, scale: u32) -> RgbaImage {
    let scale = scale.max(1);
    let (width, height) = image.dimensions();
    let Some(rows) = glyph(letter) else {
        return image;
    };
    if width < 5 * scale || height < 7 * scale {
        return image;
    }
    let left = (width - 5 * scale) / 2;
    let top = (height - 7 * scale) / 2;
    for (row, bits) in (0u32..).zip(rows) {
        for column in 0..5u32 {
            if bits & (0x10 >> column) == 0 {
                continue;
            }
            for dy in 0..scale {
                for dx in 0..scale {
                    image.put_pixel(
                        left + column * scale + dx,
                        top + row * scale + dy,
                        Rgba([255, 255, 255, 255]),
                    );
                }
            }
        }
    }
    image
}

/// "Example Quest"'s blue (its icon `q.webp` and its cover `q-cover.webp`).
pub const QUEST_RGB: [u8; 3] = [0x3b, 0x82, 0xf6];
/// "Example Glider"'s teal (its icon `g.webp`).
pub const GLIDER_RGB: [u8; 3] = [0x0e, 0xa5, 0xb4];

/// Bytes past which a game icon is refused while it streams (the client's
/// `GAME_ICON_MAX_BYTES`); `big.webp` is larger.
const GAME_ICON_CAP: usize = 131_072;

/// `fixtures/game-icons/*` as [`game_icon_picture`] draws them, by file name (the devserver
/// serves the checked-in files, so a change of the encoder never moves a golden; the
/// `regenerate_game_icon_fixtures` test rewrites them):
///
/// - `q.webp`, `r.webp`, `race.webp`: 32×32 lossless WebPs ("Example Quest", "Example
///   Racer", the race);
/// - `big.webp`: a 32×32 WebP in the extended container, padded past 128 KiB with an
///   unknown chunk (a reader skips it; a capped download is cut off first);
/// - `wide.webp`: 48×32, not square;
/// - `not-webp.webp`: a 32×32 PNG under a WebP name;
/// - `g.webp`: a 32×32 lossless WebP ("Example Glider", whose cover fails);
/// - `q-cover.webp`: a 128×128 lossless WebP, "Example Quest"'s cover picture (#1523).
#[must_use]
pub fn game_icon_fixture_files() -> Vec<(&'static str, Vec<u8>)> {
    let q = still_webp(&game_icon_picture('Q', QUEST_RGB));
    let r = still_webp(&game_icon_picture('R', [0xef, 0x44, 0x44]));
    let race = still_webp(&game_icon_picture('T', [0x10, 0xb9, 0x81]));
    let big = padded_webp(
        &game_icon_picture('B', [0x8b, 0x5c, 0xf6]),
        GAME_ICON_CAP + 1024,
    );
    let wide = still_webp(&game_icon_sized('W', [0xf5, 0x9e, 0x0b], 48, 32));
    let (_, not_webp) = encode(&game_icon_picture('N', [0x64, 0x74, 0x8b]), "image/png");
    vec![
        ("q.webp", q),
        ("r.webp", r),
        ("race.webp", race),
        ("big.webp", big),
        ("wide.webp", wide),
        ("not-webp.webp", not_webp),
        ("g.webp", still_webp(&game_icon_picture('G', GLIDER_RGB))),
        (
            "q-cover.webp",
            still_webp(&game_cover_picture('Q', QUEST_RGB)),
        ),
    ]
}

/// `image` as an extended-format WebP (`VP8X`, then its `VP8L`) followed by an unknown
/// `XPAD` chunk, so that the file is at least `at_least` bytes.
fn padded_webp(image: &RgbaImage, at_least: usize) -> Vec<u8> {
    let (width, height) = image.dimensions();
    let still = still_webp(image);
    let mut body = Vec::new();
    body.extend_from_slice(b"WEBP");
    let mut vp8x = vec![0x10, 0, 0, 0];
    vp8x.extend_from_slice(&u24(width - 1));
    vp8x.extend_from_slice(&u24(height - 1));
    chunk(&mut body, b"VP8X", &vp8x);
    // The whole chunk, header and padding included.
    if let Some(lossless) = find_chunk(&still, b"VP8L") {
        body.extend_from_slice(lossless);
    }
    chunk(&mut body, b"XPAD", &vec![0; at_least]);
    let mut file = Vec::with_capacity(body.len() + 8);
    file.extend_from_slice(b"RIFF");
    file.extend_from_slice(&u32::try_from(body.len()).unwrap_or(u32::MAX).to_le_bytes());
    file.extend_from_slice(&body);
    file
}

/// A Twemoji-sized SVG for an emoji's code points (`1f469-200d-1f4bb`, as
/// `{static_cdn}/emoji/{codepoints}.svg` names them): a disc in the code points' colours with
/// a smaller disc inside. `None` when the name is not lowercase hex code points joined by `-`.
#[must_use]
pub fn twemoji_svg(codepoints: &str) -> Option<String> {
    let valid = !codepoints.is_empty()
        && codepoints.split('-').all(|point| {
            (1..=6).contains(&point.len())
                && point
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        });
    if !valid {
        return None;
    }
    let hue = codepoints.bytes().fold(0u32, |sum, b| {
        sum.wrapping_mul(31).wrapping_add(u32::from(b))
    });
    let [r, g, b, _] = colour(hue).0;
    let [ar, ag, ab, _] = colour(hue.wrapping_add(97)).0;
    Some(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 36 36\">\
         <circle cx=\"18\" cy=\"18\" r=\"17\" fill=\"#{r:02x}{g:02x}{b:02x}\"/>\
         <circle cx=\"18\" cy=\"18\" r=\"8\" fill=\"#{ar:02x}{ag:02x}{ab:02x}\"/></svg>\n"
    ))
}

/// A short WAV clip (16-bit mono PCM, 8 kHz): a tone of `seconds`, for audio attachments.
#[must_use]
pub fn tone_wav(seconds: u32) -> Vec<u8> {
    const RATE: u32 = 8000;
    let samples = RATE * seconds.max(1);
    let data_len = samples * 2;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for n in 0..samples {
        // A 440 Hz triangle wave at a quarter of full scale.
        let phase = (n * 440 * 4 / RATE) % 4;
        let within = i32::try_from((n * 440 * 4 * 2048 / RATE) % 2048).unwrap_or(0);
        let value = match phase {
            0 => within,
            1 => 2048 - within,
            2 => -within,
            _ => within - 2048,
        } * 4;
        wav.extend_from_slice(&i16::try_from(value).unwrap_or(0).to_le_bytes());
    }
    wav
}

/// The body for a media path ([`asset_frames`]): a still or an animated WebP.
#[must_use]
pub fn asset(path: &str, animated: Option<bool>) -> Option<(&'static str, Vec<u8>)> {
    let frames = asset_frames(path, animated)?;
    let body = if frames.len() > 1 {
        animated_webp(&frames, FRAME_DELAY_MS)?
    } else {
        still_webp(frames.first()?)
    };
    Some(("image/webp", body))
}

#[cfg(test)]
mod tests {
    use image::AnimationDecoder;
    use image::codecs::webp::WebPDecoder;

    use super::*;

    #[test]
    fn animated_webp_decodes_with_its_frames_and_delays() {
        let frames = frames(Kind::Icon, "1/abc", true);
        let file = animated_webp(&frames, FRAME_DELAY_MS).expect("encode");
        let decoder = WebPDecoder::new(Cursor::new(&file)).expect("decoder");
        assert!(decoder.has_animation());
        let decoded: Vec<_> = decoder.into_frames().collect_frames().expect("frames");
        assert_eq!(decoded.len(), ANIMATION_FRAMES);
        for (frame, original) in decoded.iter().zip(&frames) {
            assert_eq!(frame.delay().numer_denom_ms(), (FRAME_DELAY_MS, 1));
            assert_eq!(frame.buffer(), original);
        }
    }

    #[test]
    fn nameplates_are_640_by_128_and_animate_from_the_still_frame() {
        let id = Snowflake(1_560_000_000_000_000_101);
        let still = nameplate_frames(id, false);
        assert_eq!(still.len(), 1);
        assert_eq!(still[0].dimensions(), NAMEPLATE_SIZE);
        let animated = nameplate_frames(id, true);
        assert_eq!(animated.len(), NAMEPLATE_FRAMES);
        assert_eq!(animated[0], still[0]);
        assert_ne!(animated[0], animated[1]);
        assert_ne!(nameplate_frames(Snowflake(7), false)[0], still[0]);
    }

    #[test]
    fn asset_paths_follow_the_media_proxy() {
        let still = asset("avatars/42/a_ff00.webp", Some(false)).expect("still");
        let decoder = WebPDecoder::new(Cursor::new(still.1)).expect("still webp");
        assert!(!decoder.has_animation());
        let animated = asset("icons/42/a_ff00.webp", Some(true)).expect("animated");
        let decoder = WebPDecoder::new(Cursor::new(animated.1)).expect("animated webp");
        assert!(decoder.has_animation());
        // A hash without the marker is never animated.
        let plain = asset("icons/42/ff00.webp", Some(true)).expect("plain");
        assert!(
            !WebPDecoder::new(Cursor::new(plain.1))
                .expect("webp")
                .has_animation()
        );
        assert!(asset("guilds/1/users/42/avatars/ff00.webp", None).is_some());
        assert!(asset("banners/42/ff00.webp", None).is_some());
        assert!(asset("guilds/1/users/42/banners/a_ff00.webp", Some(true)).is_some());
        for bad in [
            "emojis/1.webp",
            "avatars/x/ff.webp",
            "avatars/1/ff.png",
            "avatars/1/../x.webp",
        ] {
            assert!(asset(bad, None).is_none(), "{bad}");
        }
    }
}
