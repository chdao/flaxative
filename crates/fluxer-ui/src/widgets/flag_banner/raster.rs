//! A flag's art rasterised once per size (flag banners, #1528), and the bounded cache of those
//! rasters.
//!
//! [`rasterise`] composes the SVG with resvg at exactly the texture's size ([`super::compose`]):
//! it finds the art's opaque flag (a probe at 256 px; the bundled flags are full bleed, but an
//! art with a margin or rounded corners is cropped past them), and composes the banner from it.
//! Whatever the bytes, it never panics: a broken SVG is no art.
//!
//! [`Cache`] never rasterises on the UI thread: each request pass ([`Cache::prepare`]) hands
//! back at most [`MAX_IN_FLIGHT`] [`Job`]s for the shell to run off it ([`Job::task`]); their
//! results come back as [`Done`] ([`Cache::finish`]). It keeps the [`MAX_TEXTURES`] rasters
//! the screen wants nearest first (the rows on screen, then outward), and up to [`SLACK`] more
//! it drew recently, so scrolling back costs nothing; at most [`MAX_CACHE_BYTES`]. Art that
//! did not rasterise is remembered with its identity ([`ArtId`]) and not tried again until it
//! changes (at most [`MAX_FAILED`] codes remembered). Until a row's raster is there, the row
//! draws its banner. The art is the client's own ([`art::art_for`]): no request is made.

use std::collections::{HashMap, HashSet};

use fluxer_proto::models::FlagCode;
use iced::widget::image::Handle;
use resvg::{tiny_skia, usvg};

use super::art;

/// The most rasters the screen asks for at once: the rows in and near the member list's
/// viewport (its banners ask for at most 40, `media::MAX_STILL_BANNERS`) and the picker's
/// sample rows. A row whose raster is past it draws its banner.
pub const MAX_TEXTURES: usize = 48;
/// How many rasters drawn recently are kept beyond those wanted (scrolling back is free).
pub const SLACK: usize = 48;
/// How many rasterisations may be on their way at once.
pub const MAX_IN_FLIGHT: usize = 3;
/// How many codes whose art failed are remembered.
pub const MAX_FAILED: usize = 256;
/// The largest texture side: far above any banner area at 2x (a row is 232 px wide).
pub const MAX_SIDE: u32 = 1024;
/// The bytes of the largest banner: a 232 px row at 2x, 120 px tall at most (a row of three
/// lines is 92 px: its banner is scaled to fit), RGBA. [`texture_size`] and [`rasterise`] hold
/// every raster to it.
pub const MAX_TEXTURE_BYTES: usize = 464 * 120 * 4;
/// The most bytes of pixels the cache holds: every raster wanted and its slack at the cap.
pub const MAX_CACHE_BYTES: usize = (MAX_TEXTURES + SLACK) * MAX_TEXTURE_BYTES;
/// The probe's longer side, in pixels, to find the art's opaque flag.
const PROBE: f32 = 256.0;
/// An opaque pixel, for the probe.
const OPAQUE: u8 = 250;

/// A raster's key: the code, the texture's size in pixels, and whether it is for the light
/// theme (the banner's tint and muting follow the theme).
pub type Key = (FlagCode, u32, u32, bool);

/// The tones of the dark and light banners ([`super::compose::Tone`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tones {
    pub dark: super::compose::Tone,
    pub light: super::compose::Tone,
}

impl Tones {
    /// The tones of `theme` and of its opposite (the picker's samples show both).
    #[must_use]
    pub fn of(theme: &crate::theme::Theme) -> Self {
        let tone = |theme: &crate::theme::Theme| {
            let background = theme.colors().background_secondary;
            super::compose::Tone {
                light: crate::theme::palette::is_light(theme),
                background: [background.r, background.g, background.b],
            }
        };
        let (current, other) = (tone(theme), tone(&crate::theme::palette::opposite(theme)));
        if current.light {
            Self {
                dark: other,
                light: current,
            }
        } else {
            Self {
                dark: current,
                light: other,
            }
        }
    }

    fn get(self, light: bool) -> super::compose::Tone {
        if light { self.light } else { self.dark }
    }
}

/// The stable hash a code's lean follows (the same in every run and on every machine).
#[must_use]
pub fn code_hash(code: &FlagCode) -> u64 {
    // FNV-1a: stable, unlike the standard library's randomised hashers.
    code.as_str()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
}

/// Which art a raster or a failure was made from (the bundled SVG's bytes), so a failure is
/// tried again only once the art changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ArtId(u64);

/// What a row can draw for a flag.
#[derive(Clone, Debug, PartialEq)]
pub enum Lookup {
    /// The banner.
    Ready(Banner),
    /// Not yet: the raster is on its way, or the row is past the cap. The row draws its banner
    /// meanwhile.
    Pending,
    /// No art for the code, or it failed: the row draws the member's banner.
    NoArt,
}

#[derive(Clone, Debug)]
struct Entry {
    banner: Banner,
    /// The pass it was last wanted in.
    used: u64,
}

/// One rasterisation for the shell to run off the UI thread ([`Job::task`]).
#[derive(Clone)]
pub struct Job {
    pub key: Key,
    pub art: ArtId,
    svg: &'static [u8],
    look: Look,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job")
            .field("size", &(self.key.1, self.key.2))
            .field("svg_len", &self.svg.len())
            .finish_non_exhaustive()
    }
}

/// A finished [`Job`]: its banner, or `None` when the art does not rasterise.
#[derive(Clone, Debug)]
pub struct Done {
    pub key: Key,
    pub art: ArtId,
    pub banner: Option<Banner>,
}

impl Job {
    /// Rasterises here (tests, screenshots; the shell uses [`Job::task`]).
    #[must_use]
    pub fn run(self) -> Done {
        Done {
            key: self.key,
            art: self.art,
            banner: rasterise(self.svg, self.key.1, self.key.2, self.look),
        }
    }

    /// Rasterises on a short-lived thread of its own and answers on the UI's executor: the UI
    /// thread never waits for resvg. A thread that dies answers "no art".
    pub fn task(self) -> iced::Task<Done> {
        let (key, art) = (self.key, self.art);
        let (sender, receiver) = iced::futures::channel::oneshot::channel();
        let spawned = std::thread::Builder::new()
            .name("fluxer-flag-raster".to_owned())
            .spawn(move || {
                let _ = sender.send(self.run());
            });
        if spawned.is_err() {
            return iced::Task::done(Done {
                key,
                art,
                banner: None,
            });
        }
        iced::Task::perform(receiver, move |done| {
            done.unwrap_or(Done {
                key,
                art,
                banner: None,
            })
        })
    }
}

/// The rasters of the flags shown, those on their way, and the codes without art.
#[derive(Clone, Debug, Default)]
pub struct Cache {
    rasters: HashMap<Key, Entry>,
    /// Codes without bundled art, and when.
    no_art: HashMap<FlagCode, u64>,
    /// Codes whose art did not rasterise: which art, and when.
    failed: HashMap<FlagCode, (ArtId, u64)>,
    in_flight: HashSet<Key>,
    /// The keys wanted on the last pass, nearest first, at most [`MAX_TEXTURES`].
    wanted: Vec<Key>,
    pass: u64,
    /// Rasterisations handed out so far (tests).
    started: u64,
}

impl Cache {
    /// What a row drawing `code` with a texture of `size` gets.
    #[must_use]
    pub fn lookup(&self, code: &FlagCode, size: (u32, u32), light: bool) -> Lookup {
        if let Some(entry) = self.rasters.get(&(*code, size.0, size.1, light)) {
            return Lookup::Ready(entry.banner.clone());
        }
        if self.no_art.contains_key(code) || self.failed.contains_key(code) {
            Lookup::NoArt
        } else {
            Lookup::Pending
        }
    }

    /// How many rasters are held.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rasters.len()
    }

    /// Whether none is.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rasters.is_empty()
    }

    /// The bytes of pixels held.
    #[must_use]
    pub fn bytes(&self) -> usize {
        self.rasters.keys().map(key_bytes).sum()
    }

    /// How many rasterisations are on their way.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }

    /// How many rasterisations were handed out since the cache was made.
    #[must_use]
    pub fn started(&self) -> u64 {
        self.started
    }

    /// One request pass: the rasters `wanted` asks for (nearest the viewport first; only the
    /// first [`MAX_TEXTURES`]), the jobs to start for those missing (at most
    /// [`MAX_IN_FLIGHT`] on their way in all), and the eviction of what is neither wanted nor
    /// among the [`SLACK`] drawn most recently. Nothing is rasterised here.
    pub fn prepare(&mut self, wanted: &[Key], tones: Tones) -> Vec<Job> {
        self.pass += 1;
        let pass = self.pass;
        self.wanted = wanted.iter().copied().take(MAX_TEXTURES).collect();
        let mut jobs = Vec::new();
        for key in self.wanted.clone() {
            if let Some(entry) = self.rasters.get_mut(&key) {
                entry.used = pass;
                continue;
            }
            let code = key.0;
            let source = art::art_for(&code).map(|svg| (art_id_of(svg), svg));
            let Some((art_id, svg)) = source else {
                self.no_art.insert(code, pass);
                continue;
            };
            self.no_art.remove(&code);
            match self.failed.get_mut(&code) {
                // The same art failed before: not tried again.
                Some((failed, when)) if *failed == art_id => {
                    *when = pass;
                    continue;
                }
                Some(_) => {
                    self.failed.remove(&code);
                }
                None => {}
            }
            if self.in_flight.contains(&key) || self.in_flight.len() >= MAX_IN_FLIGHT {
                continue;
            }
            self.in_flight.insert(key);
            self.started += 1;
            jobs.push(Job {
                key,
                art: art_id,
                svg,
                look: Look {
                    focus: art::focus(&code),
                    tone: tones.get(key.3),
                    hash: code_hash(&code),
                },
            });
        }
        self.evict();
        trim(&mut self.no_art, MAX_FAILED, |when| *when);
        trim(&mut self.failed, MAX_FAILED, |(_, when)| *when);
        jobs
    }

    /// A job's result: its raster is kept (and drawn from the next frame), or its art is
    /// remembered as not rasterising.
    pub fn finish(&mut self, done: Done) {
        self.in_flight.remove(&done.key);
        match done.banner {
            Some(banner) => {
                self.failed.remove(&done.key.0);
                self.rasters.insert(
                    done.key,
                    Entry {
                        banner,
                        used: self.pass,
                    },
                );
                self.evict();
            }
            None => {
                self.failed.insert(done.key.0, (done.art, self.pass));
            }
        }
    }

    /// [`Cache::prepare`], then every job run here, as the shell would deliver them: for tests
    /// and screenshots, which have no executor.
    pub fn prepare_now(&mut self, wanted: &[Key], tones: Tones) {
        loop {
            let jobs = self.prepare(wanted, tones);
            if jobs.is_empty() {
                break;
            }
            for job in jobs {
                self.finish(job.run());
            }
        }
    }

    /// Puts the raster of `svg` for `key` in, as a finished job would (tests and
    /// screenshots); `false` when it does not rasterise.
    pub fn insert_svg(&mut self, key: Key, svg: &[u8], tones: Tones) -> bool {
        let look = Look {
            focus: art::focus(&key.0),
            tone: tones.get(key.3),
            hash: code_hash(&key.0),
        };
        let banner = rasterise(svg, key.1, key.2, look);
        let made = banner.is_some();
        self.finish(Done {
            key,
            art: ArtId(0),
            banner,
        });
        made
    }

    /// Keeps the rasters wanted, then the [`SLACK`] drawn most recently, within
    /// [`MAX_CACHE_BYTES`].
    fn evict(&mut self) {
        let mut others: Vec<(Key, u64)> = self
            .rasters
            .iter()
            .filter(|(key, _)| !self.wanted.contains(key))
            .map(|(key, entry)| (*key, entry.used))
            .collect();
        others.sort_by_key(|entry| std::cmp::Reverse(entry.1));
        let mut bytes: usize = self
            .wanted
            .iter()
            .filter(|key| self.rasters.contains_key(key))
            .map(key_bytes)
            .sum();
        let mut keep = 0;
        for (key, _) in others {
            let size = key_bytes(&key);
            if keep < SLACK && bytes + size <= MAX_CACHE_BYTES {
                keep += 1;
                bytes += size;
            } else {
                self.rasters.remove(&key);
            }
        }
    }
}

/// The bytes of a raster of `key`'s size.
fn key_bytes(key: &Key) -> usize {
    (key.1 as usize) * (key.2 as usize) * 4
}

/// The identity of the art `svg` (where its bytes are compiled in, and how many).
fn art_id_of(svg: &'static [u8]) -> ArtId {
    ArtId((svg.as_ptr().addr() as u64) ^ ((svg.len() as u64) << 48))
}

/// Drops the oldest entries of `map` (by `when`) beyond `max`.
fn trim<V>(map: &mut HashMap<FlagCode, V>, max: usize, when: impl Fn(&V) -> u64) {
    if map.len() <= max {
        return;
    }
    let mut entries: Vec<(FlagCode, u64)> = map
        .iter()
        .map(|(code, value)| (*code, when(value)))
        .collect();
    entries.sort_by_key(|(_, when)| *when);
    for (code, _) in entries.into_iter().take(map.len() - max) {
        map.remove(&code);
    }
}

/// The texture size of a banner area of `area` logical pixels: twice it, rounded up, at least
/// one pixel and at most [`MAX_SIDE`] each way, scaled down to fit [`MAX_TEXTURE_BYTES`].
#[must_use]
pub fn texture_size(area: iced::Size) -> (u32, u32) {
    let side = |value: f32| {
        let value = (value * super::TEXTURE_SCALE).ceil();
        if value.is_finite() {
            // Clamped to 1..=MAX_SIDE first, so the cast is exact.
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let pixels = value.clamp(1.0, MAX_SIDE as f32) as u32;
            pixels
        } else {
            1
        }
    };
    let (mut width, mut height) = (side(area.width), side(area.height));
    // Within the byte cap whatever the area: both sides scaled down alike.
    while (width as usize) * (height as usize) * 4 > MAX_TEXTURE_BYTES {
        width = (width * 9 / 10).max(1);
        height = (height * 9 / 10).max(1);
    }
    (width, height)
}

/// The opaque flag of `tree`: a probe raster at [`PROBE`] px, scanned along its middle row
/// and column for the first and last opaque pixel, then shrunk (a pixel at a time) until its
/// four corners are opaque too (past rounded corners). The probe, the flag's bounds in its
/// pixels, and in the tree's own units.
fn opaque_bounds(
    tree: &usvg::Tree,
) -> Option<(tiny_skia::Pixmap, super::compose::Bounds, tiny_skia::Rect)> {
    let size = tree.size();
    let scale = PROBE / size.width().max(size.height());
    if !(scale.is_finite() && scale > 0.0) {
        return None;
    }
    // The probe's sides are at most `PROBE` pixels.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (width, height) = (
        (size.width() * scale).ceil().max(1.0) as u32,
        (size.height() * scale).ceil().max(1.0) as u32,
    );
    let mut pixmap = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let alpha = |x: u32, y: u32| pixmap.pixel(x, y).map_or(0, |pixel| pixel.alpha());
    let (middle_x, middle_y) = (width / 2, height / 2);
    let left = (0..width).find(|&x| alpha(x, middle_y) >= OPAQUE)?;
    let right = (0..width).rev().find(|&x| alpha(x, middle_y) >= OPAQUE)?;
    let top = (0..height).find(|&y| alpha(middle_x, y) >= OPAQUE)?;
    let bottom = (0..height).rev().find(|&y| alpha(middle_x, y) >= OPAQUE)?;
    let mut inset = 0;
    loop {
        let (l, r, t, b) = (
            left + inset,
            right.checked_sub(inset)?,
            top + inset,
            bottom.checked_sub(inset)?,
        );
        if l + 1 >= r || t + 1 >= b {
            return None;
        }
        if [(l, t), (r, t), (l, b), (r, b)]
            .iter()
            .all(|&(x, y)| alpha(x, y) >= OPAQUE)
        {
            // One more pixel in, so the edge's antialiasing stays out.
            #[expect(clippy::cast_precision_loss, reason = "probe pixels")]
            let rect = tiny_skia::Rect::from_ltrb(
                (l + 1) as f32 / scale,
                (t + 1) as f32 / scale,
                r as f32 / scale,
                b as f32 / scale,
            )?;
            return Some((pixmap, (l + 1, t + 1, r, b), rect));
        }
        inset += 1;
    }
}

/// The flag of `tree`: its opaque rectangle ([`opaque_bounds`]) when that is most of the art,
/// else (a shaped flag: Nepal's pennant) the whole view box, `shaped`.
fn flag_bounds(
    tree: &usvg::Tree,
) -> Option<(
    tiny_skia::Pixmap,
    super::compose::Bounds,
    tiny_skia::Rect,
    bool,
)> {
    if let Some((probe, bounds, rect)) = opaque_bounds(tree) {
        let (width, height) = (probe.width(), probe.height());
        let covered = (bounds.2 - bounds.0 + 1) * (bounds.3 - bounds.1 + 1);
        if covered * 10 >= width * height * 8 {
            return Some((probe, bounds, rect, false));
        }
    }
    let size = tree.size();
    let scale = PROBE / size.width().max(size.height());
    if !(scale.is_finite() && scale > 0.0) {
        return None;
    }
    // The probe's sides are at most `PROBE` pixels.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (width, height) = (
        (size.width() * scale).ceil().max(1.0) as u32,
        (size.height() * scale).ceil().max(1.0) as u32,
    );
    let mut probe = tiny_skia::Pixmap::new(width, height)?;
    resvg::render(
        tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut probe.as_mut(),
    );
    // Something drawn, at least a tenth of it.
    let drawn = probe
        .pixels()
        .iter()
        .filter(|pixel| pixel.alpha() >= OPAQUE)
        .count();
    if drawn * 10 < (width as usize) * (height as usize) {
        return None;
    }
    let rect = tiny_skia::Rect::from_xywh(0.0, 0.0, size.width(), size.height())?;
    Some((probe, (0, 0, width - 1, height - 1), rect, true))
}

/// What a banner is composed for: the emblem's focus ([`art::focus`]), the theme
/// ([`super::compose::Tone`]) and the hash its lean follows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub focus: (f32, f32),
    pub tone: super::compose::Tone,
    pub hash: u64,
}

/// A composed banner: its picture and where its flag is.
#[derive(Clone, Debug, PartialEq)]
pub struct Banner {
    pub handle: Handle,
    pub geometry: super::compose::Geometry,
}

/// `svg` composed as a `width` × `height` banner ([`super::compose`]). `None` when it does
/// not parse, has no opaque flag, cannot cover its part, or a side is 0 or above
/// [`MAX_SIDE`] (or the raster above [`MAX_TEXTURE_BYTES`]).
#[must_use]
pub fn rasterise(svg: &[u8], width: u32, height: u32, look: Look) -> Option<Banner> {
    let (pixels, geometry) = rasterise_rgba(svg, width, height, look)?;
    Some(Banner {
        handle: Handle::from_rgba(width, height, pixels),
        geometry,
    })
}

/// [`rasterise`]'s pixels (straight RGBA) and geometry. Panic-free whatever the bytes: a
/// panic inside the SVG parser or renderer is caught here and is no art.
#[must_use]
pub fn rasterise_rgba(
    svg: &[u8],
    width: u32,
    height: u32,
    look: Look,
) -> Option<(Vec<u8>, super::compose::Geometry)> {
    std::panic::catch_unwind(|| rasterise_unguarded(svg, width, height, look))
        .ok()
        .flatten()
}

/// The largest SVG source a flag's art may be, checked before parsing (the bundled flags are
/// at most 50 KB compressed; Serbia's, the largest, is 178 KB plain).
pub const MAX_SVG_BYTES: usize = 256 * 1024;
/// The most nodes a flag's tree may have (Serbia's coat of arms, the most detailed, has about
/// NODES_SERBIA).
const MAX_NODES: usize = 16_384;
/// The largest side a flag's tree may declare, in its own units.
const MAX_TREE_SIDE: f32 = 100_000.0;

/// The parse options for flag art: no external or embedded pictures (every `href` to an
/// image resolves to nothing), no fonts (the renderer is built without text).
fn options() -> usvg::Options<'static> {
    usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    }
}

/// How many nodes `group` holds, counting at most `limit`.
fn nodes(group: &usvg::Group, limit: usize) -> usize {
    let mut count = 0;
    for node in group.children() {
        count += 1;
        if count >= limit {
            return count;
        }
        if let usvg::Node::Group(inner) = node {
            count += nodes(inner, limit - count);
        }
    }
    count
}

fn rasterise_unguarded(
    svg: &[u8],
    width: u32,
    height: u32,
    look: Look,
) -> Option<(Vec<u8>, super::compose::Geometry)> {
    if width == 0
        || height == 0
        || width > MAX_SIDE
        || height > MAX_SIDE
        || (width as usize) * (height as usize) * 4 > MAX_TEXTURE_BYTES
        || svg.len() > MAX_SVG_BYTES
    {
        return None;
    }
    let tree = usvg::Tree::from_data(svg, &options()).ok()?;
    let size = tree.size();
    if !(size.width() <= MAX_TREE_SIDE && size.height() <= MAX_TREE_SIDE)
        || nodes(tree.root(), MAX_NODES) >= MAX_NODES
    {
        return None;
    }
    let (probe, probe_bounds, flag, shaped) = flag_bounds(&tree)?;
    let art = super::compose::Art {
        tree: &tree,
        probe: &probe,
        probe_bounds,
        flag,
        shaped,
    };
    super::compose::compose(&art, width, height, look.focus, look.tone, look.hash)
}

#[cfg(test)]
mod tests {
    use super::super::compose::{self, Tone};
    use super::*;

    fn code(text: &str) -> FlagCode {
        FlagCode::new(text).expect("code")
    }

    /// The dark theme's tone (Dark's row background, `#2b2d31`-like; derived in the app from
    /// the theme, written here as fractions).
    const DARK: Tone = Tone {
        light: false,
        background: [0.17, 0.176, 0.192],
    };
    const LIGHT: Tone = Tone {
        light: true,
        background: [0.95, 0.95, 0.96],
    };

    fn look(code_text: &str, tone: Tone) -> Look {
        let flag = code(code_text);
        Look {
            focus: art::focus(&flag),
            tone,
            hash: code_hash(&flag),
        }
    }

    const TONES: Tones = Tones {
        dark: DARK,
        light: LIGHT,
    };

    const MIDDLE: Look = Look {
        focus: (0.5, 0.5),
        tone: DARK,
        hash: 0,
    };

    /// The banner past its flag's slanted edge and ramp is opaque: the flag covers its part
    /// with no gap.
    fn part_covered(pixels: &[u8], width: u32, geometry: compose::Geometry) -> bool {
        let height = pixels.len() / 4 / width as usize;
        #[expect(clippy::cast_precision_loss, reason = "sizes of at most MAX_SIDE")]
        let (w, h) = (width as f32, height as f32);
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                #[expect(clippy::cast_precision_loss, reason = "sizes of at most MAX_SIDE")]
                let (x, y) = (
                    (index % width as usize) as f32 + 0.5,
                    (index / width as usize) as f32 + 0.5,
                );
                let edge = (geometry.edge + geometry.slant * (y / h - 0.5) + geometry.soft) * w;
                x > edge + 1.0
            })
            .all(|(_, pixel)| pixel[3] == 255)
    }

    /// The bundled art of `code`.
    fn art_of(code_text: &str) -> &'static [u8] {
        art::art_for(&code(code_text)).expect(code_text)
    }

    fn banner(code_text: &str, tone: Tone) -> Vec<u8> {
        rasterise_rgba(art_of(code_text), 464, 80, look(code_text, tone))
            .expect(code_text)
            .0
    }

    const FLAGS: [&str; 18] = [
        "FR", "NO", "MX", "CA", "JP", "US", "DE", "GB", "BR", "ES", "IT", "SE", "CH", "KR", "IN",
        "AU", "CA-QC", "US-MD",
    ];

    /// Every bundled flag composes a covering banner, in Dark and Light, at a plain row's size
    /// and a tall one's: a file that does not parse or render cannot ship.
    #[test]
    fn every_bundled_flag_composes() {
        let mut failures = Vec::new();
        for (flag, svg) in art::FLAG_SET.iter().chain(art::SUBDIVISIONS) {
            for (tone, (width, height)) in [(DARK, (464, 80)), (LIGHT, (464, 112))] {
                match rasterise_rgba(svg, width, height, look(flag, tone)) {
                    Some((pixels, geometry)) if part_covered(&pixels, width, geometry) => {}
                    Some(_) => failures.push(format!("{flag} {width}x{height}: a gap")),
                    None => failures.push(format!("{flag} {width}x{height}: no banner")),
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// The most nodes a bundled flag has, well under the cap.
    #[test]
    fn the_node_cap_fits_every_bundled_flag() {
        let most = art::FLAG_SET
            .iter()
            .map(|(_, svg)| {
                let tree = usvg::Tree::from_data(svg, &options()).expect("tree");
                nodes(tree.root(), usize::MAX)
            })
            .max()
            .unwrap_or(0);
        assert!(most * 2 <= MAX_NODES, "{most} nodes");
    }

    #[test]
    fn every_flag_composes_a_covering_banner() {
        for flag in FLAGS {
            for tone in [DARK, LIGHT] {
                for (width, height) in [(464, 80), (464, 112), (240, 80)] {
                    let (pixels, geometry) =
                        rasterise_rgba(art_of(flag), width, height, look(flag, tone)).expect(flag);
                    assert_eq!(pixels.len(), (width * height * 4) as usize);
                    assert!(
                        part_covered(&pixels, width, geometry),
                        "{flag} at {width}x{height}"
                    );
                    assert!((0.5..0.8).contains(&geometry.edge), "{flag}: {geometry:?}");
                }
            }
        }
    }

    /// The flag's left edge leans: on the top row and the bottom row it starts at columns
    /// that differ by the slant (restyle: "angled").
    #[test]
    fn the_flag_edge_is_slanted() {
        for flag in ["FR", "MX", "NO", "JP"] {
            let (pixels, geometry) =
                rasterise_rgba(art_of(flag), 464, 80, look(flag, DARK)).expect(flag);
            let start = |y: usize| {
                (0..464usize)
                    .find(|&x| pixels[(y * 464 + x) * 4 + 3] == 255)
                    .expect("an opaque column")
            };
            let (top, bottom) = (start(0), start(79));
            let expected = geometry.slant * 464.0 * (79.0 / 80.0);
            #[expect(clippy::cast_precision_loss, reason = "columns")]
            let measured = bottom as f32 - top as f32;
            assert!(
                (measured - expected).abs() < 6.0 && measured.abs() > 3.0,
                "{flag}: from {top} to {bottom}, the slant says {expected}"
            );
        }
    }

    fn luma_of(pixel: &[u8; 4]) -> f32 {
        (0.2126 * f32::from(pixel[0]) + 0.7152 * f32::from(pixel[1]) + 0.0722 * f32::from(pixel[2]))
            / 255.0
    }

    /// Muted in Dark: the flag's part has a mean luma below a bound and no highlight that
    /// glares, whatever the flag (Japan's, Korea's and Cyprus's white fields most of all).
    #[test]
    fn the_flag_is_muted_in_dark() {
        for flag in FLAGS.iter().chain(&["CY", "NP", "VA"]) {
            let pixels = banner(flag, DARK);
            let part: Vec<f32> = pixels
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter(|(index, _)| index % 464 >= 400)
                .map(|(_, pixel)| luma_of(pixel))
                .collect();
            #[expect(clippy::cast_precision_loss, reason = "a few thousand pixels")]
            let mean = part.iter().sum::<f32>() / part.len() as f32;
            let peak = part.iter().copied().fold(0.0f32, f32::max);
            assert!(mean <= 0.40, "{flag}: mean luma {mean:.2}");
            assert!(peak <= 0.58, "{flag}: a white that glares: {peak:.2}");
        }
    }

    /// Hue in degrees of a straight colour.
    fn hue(pixel: [u8; 4]) -> f32 {
        let (r, g, b) = (
            f32::from(pixel[0]),
            f32::from(pixel[1]),
            f32::from(pixel[2]),
        );
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        if max - min < 1.0 {
            return f32::NAN;
        }
        let h = if (max - r).abs() < f32::EPSILON {
            ((g - b) / (max - min)).rem_euclid(6.0)
        } else if (max - g).abs() < f32::EPSILON {
            (b - r) / (max - min) + 2.0
        } else {
            (r - g) / (max - min) + 4.0
        };
        h * 60.0
    }

    /// The row's left part carries the flag's tint: one colour, its alpha rising from almost
    /// nothing at the left edge, already a faint cast by a fifth of the row (the nameplate
    /// curve), its hue the flag's (red for Norway, Canada and Japan, whose white hoist gives
    /// way to its red; blue for France, the United States and Quebec; green for Mexico).
    #[test]
    fn the_row_is_tinted_with_the_flag() {
        let red = |h: f32| !(30.0..=330.0).contains(&h);
        let blue = |h: f32| (190.0..=260.0).contains(&h);
        let green = |h: f32| (90.0..=170.0).contains(&h);
        let cases: [(&str, &dyn Fn(f32) -> bool); 7] = [
            ("NO", &red),
            ("CA", &red),
            ("JP", &red),
            ("FR", &blue),
            ("US", &blue),
            ("CA-QC", &blue),
            ("MX", &green),
        ];
        for (flag, wanted) in cases {
            let pixels = banner(flag, DARK);
            let at = |x: usize| {
                let index = (40 * 464 + x) * 4;
                [
                    pixels[index],
                    pixels[index + 1],
                    pixels[index + 2],
                    pixels[index + 3],
                ]
            };
            assert!(at(0)[3] <= 6, "{flag}: the very left is almost clear");
            assert!(at(93)[3] >= 8, "{flag}: a faint cast by 20 %: {:?}", at(93));
            let mut last = 0;
            for x in (0..186).step_by(4) {
                let pixel = at(x);
                assert!(pixel[3] >= last, "{flag}: alpha falls at {x}");
                last = pixel[3];
            }
            for x in [93, 140, 185] {
                let h = hue(at(x));
                assert!(wanted(h), "{flag} at {x}: hue {h:.0} of {:?}", at(x));
            }
        }
    }

    #[test]
    fn the_tint_follows_the_nameplate_curve() {
        assert_eq!(compose::tint_alpha(0.0), 0.0);
        assert!((compose::tint_alpha(0.5) - 102.0 / 255.0).abs() < 1e-4);
        assert!((compose::tint_alpha(0.8) - 1.0).abs() < 1e-4);
        assert!((compose::tint_alpha(0.25) - 20.5 / 255.0).abs() < 1e-3);
    }

    /// Each flag lands in the class its structure says (the treatment's rule).
    #[test]
    fn flags_are_classified_by_their_structure() {
        use compose::Class;
        for (flag, class) in [
            ("FR", Class::Vertical),
            ("MX", Class::Vertical),
            ("IT", Class::Vertical),
            ("DE", Class::Horizontal),
            ("US", Class::Horizontal),
            ("ES", Class::Horizontal),
            ("IN", Class::Horizontal),
            ("NO", Class::Emblem),
            ("SE", Class::Emblem),
            ("CH", Class::Emblem),
            ("JP", Class::Emblem),
            ("KR", Class::Emblem),
            ("BR", Class::Emblem),
            ("GB", Class::Emblem),
            ("CA-QC", Class::Emblem),
        ] {
            let tree = usvg::Tree::from_data(art_of(flag), &options()).expect("tree");
            let (probe, bounds, _, _) = flag_bounds(&tree).expect("bounds");
            assert_eq!(compose::classify(&probe, bounds), class, "{flag}");
        }
    }

    /// Not a check: writes every bundled flag, plain, 256 px tall, as resvg draws it with the
    /// banner's options, to `$FLAG_ART_DIR/<CODE>.png` (to compare with another renderer).
    #[test]
    #[ignore = "writes pictures; needs FLAG_ART_DIR"]
    fn write_plain_flags() {
        let Ok(dir) = std::env::var("FLAG_ART_DIR") else {
            return;
        };
        for (flag, svg) in art::FLAG_SET.iter().chain(art::SUBDIVISIONS) {
            let tree = usvg::Tree::from_data(svg, &options()).expect(flag);
            let scale = 256.0 / tree.size().height();
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let width = (tree.size().width() * scale).round() as u32;
            let mut pixmap = tiny_skia::Pixmap::new(width, 256).expect("pixmap");
            resvg::render(
                &tree,
                tiny_skia::Transform::from_scale(scale, scale),
                &mut pixmap.as_mut(),
            );
            pixmap
                .save_png(std::path::Path::new(&dir).join(format!("{flag}.png")))
                .expect("write");
        }
    }

    /// Not a check: prints each flag's class and tint (for the docs). `--ignored --nocapture`.
    #[test]
    #[ignore = "prints the treatments"]
    fn print_treatments() {
        for flag in FLAGS {
            let tree = usvg::Tree::from_data(art_of(flag), &options()).expect("tree");
            let (probe, bounds, _, _) = flag_bounds(&tree).expect("bounds");
            let tint = compose::tint_of(&probe, bounds);
            let dark = compose::toned_tint(tint, DARK);
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let byte = |c: f32| (c * 255.0).round() as u8;
            println!(
                "{flag}: {:?}, lean {:?}, tint ({}, {}, {}) -> Dark ({}, {}, {})",
                compose::classify(&probe, bounds),
                compose::lean(compose::classify(&probe, bounds), code_hash(&code(flag))),
                byte(tint[0]),
                byte(tint[1]),
                byte(tint[2]),
                byte(dark[0]),
                byte(dark[1]),
                byte(dark[2])
            );
        }
    }

    /// Square art of every side from 1 to 1999 (a full-bleed square) and odd view boxes:
    /// never a panic, always a covering banner or no art (review finding 1).
    #[test]
    fn any_size_of_art_rasterises_or_has_no_art_without_panicking() {
        for side in 1..2000u32 {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{side}" height="{side}"><rect width="{side}" height="{side}" fill="red"/></svg>"#
            );
            for (width, height) in [(64, 12)] {
                if let Some((pixels, geometry)) =
                    rasterise_rgba(svg.as_bytes(), width, height, MIDDLE)
                {
                    assert!(
                        part_covered(&pixels, width, geometry),
                        "{side} at {width}x{height}"
                    );
                }
            }
        }
        for view_box in [
            "0 0 3 2",
            "-7 -3 13 9",
            "0 0 0.001 0.001",
            "0 0 1e9 1",
            "0 0 1 1e9",
        ] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{view_box}"><rect x="-1e10" y="-1e10" width="2e10" height="2e10" fill="red"/></svg>"#
            );
            let _ = rasterise_rgba(svg.as_bytes(), 464, 80, MIDDLE);
        }
    }

    /// A view box other than Twemoji's 36 × 36 composes (its origin moved, 3:2).
    #[test]
    fn a_view_box_other_than_36_rasterises() {
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-10 5 60 40"><rect x="-10" y="5" width="30" height="40" fill="blue"/><rect x="19" y="5" width="31" height="40" fill="red"/></svg>"#;
        let (pixels, geometry) = rasterise_rgba(svg, 464, 80, MIDDLE).expect("raster");
        assert!(part_covered(&pixels, 464, geometry));
    }

    /// Hostile art: over the source cap, a huge tree, an image by reference.
    #[test]
    fn hostile_art_has_no_art() {
        let big = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36"><rect width="36" height="36"/>{}</svg>"#,
            " ".repeat(MAX_SVG_BYTES)
        );
        assert_eq!(rasterise_rgba(big.as_bytes(), 64, 32, MIDDLE), None);
        let many: String = (0..=MAX_NODES)
            .map(|_| r#"<rect width="36" height="36"/>"#)
            .collect();
        let many =
            format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36">{many}</svg>"#);
        assert_eq!(rasterise_rgba(many.as_bytes(), 64, 32, MIDDLE), None);
        let image = br#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 36 36"><image width="36" height="36" xlink:href="/etc/passwd"/></svg>"#;
        assert_eq!(rasterise_rgba(image, 64, 32, MIDDLE), None);
    }

    #[test]
    fn garbage_has_no_art() {
        assert_eq!(rasterise_rgba(b"not an svg", 64, 32, MIDDLE), None);
        let empty = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 36 36"/>"#;
        assert_eq!(rasterise_rgba(empty, 64, 32, MIDDLE), None);
        assert_eq!(rasterise_rgba(art::SUBDIVISIONS[0].1, 0, 32, MIDDLE), None);
        assert_eq!(
            rasterise_rgba(art::SUBDIVISIONS[0].1, MAX_SIDE + 1, 32, MIDDLE),
            None
        );
    }

    /// A pass never rasterises: it hands out jobs, at most `MAX_IN_FLIGHT` at once; the
    /// rasters arrive with `finish`. Until then the row is `Pending` (it draws its banner).
    #[test]
    fn a_pass_never_rasterises_inline() {
        let mut cache = Cache::default();
        let qc = (code("CA-QC"), 464, 80, false);
        let md = (code("US-MD"), 464, 80, false);
        let jobs = cache.prepare(&[qc, md], TONES);
        assert_eq!(jobs.len(), 2);
        assert!(cache.is_empty(), "nothing made during the pass");
        assert_eq!(
            cache.lookup(&code("CA-QC"), (464, 80), false),
            Lookup::Pending
        );
        // The same pass again while they are on their way: nothing more is started.
        assert!(cache.prepare(&[qc, md], TONES).is_empty());
        for job in jobs {
            cache.finish(job.run());
        }
        assert!(matches!(
            cache.lookup(&code("CA-QC"), (464, 80), false),
            Lookup::Ready(_)
        ));
        // Many sizes at once: at most `MAX_IN_FLIGHT` on their way.
        let many: Vec<Key> = (0..40u32)
            .map(|i| (code("US-MD"), 200 + i, 40, false))
            .collect();
        assert_eq!(cache.prepare(&many, TONES).len(), MAX_IN_FLIGHT);
        assert_eq!(cache.in_flight(), MAX_IN_FLIGHT);
    }

    /// A code without bundled art: no art, the fallback, and no job. Wanted rasters stay; the
    /// others stay as slack, within its bound.
    #[test]
    fn the_cache_keeps_what_is_wanted_and_some_slack() {
        let mut cache = Cache::default();
        let md = (code("US-MD"), 464, 80, false);
        cache.prepare_now(&[md], TONES);
        assert_eq!(cache.len(), 1);
        let unknown = (code("CA-XX"), 464, 80, false);
        assert!(cache.prepare(&[unknown], TONES).is_empty(), "no job");
        assert_eq!(cache.lookup(&unknown.0, (464, 80), false), Lookup::NoArt);
        assert_eq!(
            cache.len(),
            1,
            "Maryland kept as slack: scrolling back is free"
        );
        let started = cache.started();
        cache.prepare_now(&[md], TONES);
        assert_eq!(cache.started(), started, "scrolling back hits the cache");
        // Never more than wanted plus slack, nor more bytes than the cap.
        for round in 0..3u32 {
            let many: Vec<Key> = (0..MAX_TEXTURES as u32)
                .map(|i| (code("US-MD"), 200 + round * 60 + i, 40, false))
                .collect();
            cache.prepare_now(&many, TONES);
            assert!(cache.len() <= MAX_TEXTURES + SLACK, "{}", cache.len());
            assert!(cache.bytes() <= MAX_CACHE_BYTES);
        }
        assert_eq!(cache.len(), MAX_TEXTURES + SLACK);
    }

    /// Art that does not rasterise is tried once, then remembered by its identity: the
    /// following passes start no job for it (review finding 2), and the row draws its banner.
    #[test]
    fn failed_art_is_not_rasterised_again() {
        let mut cache = Cache::default();
        let key = (code("US-MD"), 464, 80, false);
        let jobs = cache.prepare(&[key], TONES);
        let [job] = jobs.as_slice() else {
            panic!("{jobs:?}");
        };
        cache.finish(Done {
            key,
            art: job.art,
            banner: None,
        });
        assert_eq!(cache.lookup(&key.0, (464, 80), false), Lookup::NoArt);
        for _ in 0..10 {
            assert!(cache.prepare(&[key], TONES).is_empty());
        }
    }

    /// The remembered failures are bounded.
    #[test]
    fn remembered_failures_are_bounded() {
        let mut cache = Cache::default();
        // Codes without art (unknown subdivisions), more than are remembered.
        let codes: Vec<FlagCode> = (0..MAX_FAILED + 50)
            .map(|i| code(&format!("ZZ-{i}")))
            .collect();
        for chunk in codes.chunks(10) {
            let keys: Vec<Key> = chunk.iter().map(|c| (*c, 50, 20, false)).collect();
            cache.prepare(&keys, TONES);
        }
        assert!(cache.no_art.len() <= MAX_FAILED);
    }

    #[test]
    fn texture_size_is_twice_the_area() {
        assert_eq!(texture_size(iced::Size::new(111.4, 40.0)), (223, 80));
        assert_eq!(texture_size(iced::Size::new(0.0, f32::NAN)), (1, 1));
        // Never above the byte cap, whatever the area (review: enforced, not left to callers).
        for area in [(1e9, 40.0), (500.0, 500.0), (1e9, 1e9)] {
            let (width, height) = texture_size(iced::Size::new(area.0, area.1));
            assert!(
                (width * height * 4) as usize <= MAX_TEXTURE_BYTES,
                "{area:?}"
            );
            assert!(width <= MAX_SIDE && height <= MAX_SIDE);
        }
        // And the rasteriser refuses a size above it.
        assert_eq!(
            rasterise_rgba(art::SUBDIVISIONS[0].1, 1000, 1000, MIDDLE),
            None
        );
        const { assert!(223 * 80 * 4 <= MAX_TEXTURE_BYTES) };
    }
}
