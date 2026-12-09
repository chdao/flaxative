//! A built-in banner painted once per size (preset banners spec §6.2), and the bounded cache of
//! those rasters.
//!
//! [`rasterise`] paints a recipe ([`super::paint::render`]) at exactly the texture's size, at the
//! row's own aspect (no cover-scaling). It never panics and never hands out a picture with a
//! number that is not one: a panic or a NaN in a recipe of a later build is no raster, and the
//! row draws its picture banner.
//!
//! [`Cache`] never paints on the UI thread: each request pass ([`Cache::prepare`]) hands back at
//! most [`MAX_IN_FLIGHT`] [`Job`]s for the shell to run off it ([`Job::task`]); their results come
//! back as [`Done`] ([`Cache::finish`]). It keeps the [`MAX_TEXTURES`] rasters the screen wants
//! nearest first, and up to [`SLACK`] more it drew recently, so scrolling back costs nothing; at
//! most [`MAX_CACHE_BYTES`]. The theme is not in the key: one art for both themes, the layer
//! adapts (spec §5.4). Every member wearing `ocean` on rows of one height shares one raster.
//!
//! The only server value is the code, which is looked up in the client's own catalogue
//! ([`super::catalogue::get`]): a code without a recipe is [`Lookup::Unknown`], no job is made
//! for it, and the row draws its picture banner. Until a raster is there ([`Lookup::Pending`]),
//! likewise.

use std::collections::{HashMap, HashSet};

use fluxer_proto::models::PresetCode;
use iced::widget::image::Handle;

use super::catalogue::{self, Recipe};
use super::paint;

/// The most rasters the screen asks for at once: the rows in and near the member list's
/// viewport that wear a preset, and the picker's. A row past it draws its picture banner.
pub const MAX_TEXTURES: usize = 32;
/// How many rasters drawn recently are kept beyond those wanted.
pub const SLACK: usize = 16;
/// How many paintings may be on their way at once.
pub const MAX_IN_FLIGHT: usize = 3;
/// How many codes whose recipe did not paint are remembered.
pub const MAX_FAILED: usize = 64;
/// The bytes of the largest raster: a 232 px row at 2x, at most 120 px tall, RGBA (the flags'
/// cap, `flag_banner::raster::MAX_TEXTURE_BYTES`; `flag_banner::texture_for_row` keeps every
/// size within it).
pub const MAX_TEXTURE_BYTES: usize = crate::widgets::flag_banner::raster::MAX_TEXTURE_BYTES;
/// The most bytes of pixels the cache holds: every raster wanted and its slack at the cap
/// (48 rasters, 10.7 MB).
pub const MAX_CACHE_BYTES: usize = (MAX_TEXTURES + SLACK) * MAX_TEXTURE_BYTES;

/// A raster's key: the code and the texture's size in pixels.
pub type Key = (PresetCode, u32, u32);

/// A painted banner: its picture and the recipe it was painted from.
#[derive(Clone)]
pub struct Banner {
    pub handle: Handle,
    pub recipe: &'static Recipe,
}

impl std::fmt::Debug for Banner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // No code: a banner is drawn for a member's row (the privacy rule of `PresetCode`).
        f.debug_struct("Banner")
            .field("handle", &self.handle)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Banner {
    fn eq(&self, other: &Self) -> bool {
        self.handle == other.handle && std::ptr::eq(self.recipe, other.recipe)
    }
}

/// What a row can draw for a preset.
#[derive(Clone, Debug, PartialEq)]
pub enum Lookup {
    /// The banner.
    Ready(Banner),
    /// Not yet: the raster is on its way, or the row is past the cap. The row draws its picture
    /// banner meanwhile.
    Pending,
    /// No recipe for the code in this build, or its recipe did not paint: the row draws its
    /// picture banner.
    Unknown,
}

#[derive(Clone, Debug)]
struct Entry {
    banner: Banner,
    /// The pass it was last wanted in.
    used: u64,
}

/// One painting for the shell to run off the UI thread ([`Job::task`]).
#[derive(Clone)]
pub struct Job {
    pub key: Key,
    recipe: &'static Recipe,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // No code: a job is made for a member's row (the privacy rule of `PresetCode`).
        f.debug_struct("Job")
            .field("size", &(self.key.1, self.key.2))
            .finish_non_exhaustive()
    }
}

/// A finished [`Job`]: its banner, or `None` when the recipe does not paint.
#[derive(Clone, Debug)]
pub struct Done {
    pub key: Key,
    pub banner: Option<Banner>,
}

impl Job {
    /// Paints here (tests, screenshots; the shell uses [`Job::task`]).
    #[must_use]
    pub fn run(self) -> Done {
        Done {
            key: self.key,
            banner: rasterise(self.recipe, self.key.1, self.key.2),
        }
    }

    /// Paints on a short-lived thread of its own and answers on the UI's executor: the UI
    /// thread never waits for the painter. A thread that dies answers "no raster".
    pub fn task(self) -> iced::Task<Done> {
        let key = self.key;
        let (sender, receiver) = iced::futures::channel::oneshot::channel();
        let spawned = std::thread::Builder::new()
            .name("fluxer-preset-raster".to_owned())
            .spawn(move || {
                let _ = sender.send(self.run());
            });
        if spawned.is_err() {
            return iced::Task::done(Done { key, banner: None });
        }
        iced::Task::perform(receiver, move |done| {
            done.unwrap_or(Done { key, banner: None })
        })
    }
}

/// `recipe` painted `width` × `height` ([`paint::render`]), as a banner. `None` when a side is
/// 0, above [`paint::MAX_SIDE`] or the raster above [`MAX_TEXTURE_BYTES`], when the painter
/// panics, or when a pixel is not a number.
#[must_use]
pub fn rasterise(recipe: &'static Recipe, width: u32, height: u32) -> Option<Banner> {
    if (width as usize) * (height as usize) * 4 > MAX_TEXTURE_BYTES {
        return None;
    }
    let pixels = std::panic::catch_unwind(|| paint::render(recipe, width, height))
        .ok()
        .flatten()?;
    (pixels.len() == (width as usize) * (height as usize) * 4).then(|| Banner {
        handle: Handle::from_rgba(width, height, pixels),
        recipe,
    })
}

/// The rasters of the presets shown, those on their way, and the codes that did not paint.
#[derive(Clone, Debug, Default)]
pub struct Cache {
    rasters: HashMap<Key, Entry>,
    /// Codes whose recipe did not paint, and when: not tried again (a recipe is compiled in,
    /// so it will not change in this run).
    failed: HashMap<PresetCode, u64>,
    in_flight: HashSet<Key>,
    /// The keys wanted on the last pass, nearest first, at most [`MAX_TEXTURES`].
    wanted: Vec<Key>,
    pass: u64,
    /// Paintings handed out so far (tests).
    started: u64,
}

impl Cache {
    /// What a row drawing `code` with a texture of `size` gets.
    #[must_use]
    pub fn lookup(&self, code: &PresetCode, size: (u32, u32)) -> Lookup {
        if let Some(entry) = self.rasters.get(&(*code, size.0, size.1)) {
            return Lookup::Ready(entry.banner.clone());
        }
        if catalogue::get(code.as_str()).is_none() || self.failed.contains_key(code) {
            Lookup::Unknown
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

    /// How many paintings are on their way.
    #[must_use]
    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }

    /// How many paintings were handed out since the cache was made.
    #[must_use]
    pub fn started(&self) -> u64 {
        self.started
    }

    /// One request pass: the rasters `wanted` asks for (nearest the viewport first; only the
    /// first [`MAX_TEXTURES`]), the jobs to start for those missing (at most [`MAX_IN_FLIGHT`]
    /// on their way in all), and the eviction of what is neither wanted nor among the
    /// [`SLACK`] drawn most recently. Nothing is painted here; a code without a recipe gets no
    /// job.
    pub fn prepare(&mut self, wanted: &[Key]) -> Vec<Job> {
        self.pass += 1;
        let pass = self.pass;
        self.wanted.clear();
        for key in wanted {
            if self.wanted.len() >= MAX_TEXTURES {
                break;
            }
            if !self.wanted.contains(key) {
                self.wanted.push(*key);
            }
        }
        let mut jobs = Vec::new();
        for key in self.wanted.clone() {
            if let Some(entry) = self.rasters.get_mut(&key) {
                entry.used = pass;
                continue;
            }
            let Some(recipe) = catalogue::get(key.0.as_str()) else {
                continue;
            };
            if let Some(when) = self.failed.get_mut(&key.0) {
                *when = pass;
                continue;
            }
            if self.in_flight.contains(&key) || self.in_flight.len() >= MAX_IN_FLIGHT {
                continue;
            }
            self.in_flight.insert(key);
            self.started += 1;
            jobs.push(Job { key, recipe });
        }
        self.evict();
        trim(&mut self.failed, MAX_FAILED);
        jobs
    }

    /// A job's result: its raster is kept (and drawn from the next frame), or its code is
    /// remembered as not painting.
    pub fn finish(&mut self, done: Done) {
        self.in_flight.remove(&done.key);
        match done.banner {
            Some(banner) => {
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
                self.failed.insert(done.key.0, self.pass);
            }
        }
    }

    /// [`Cache::prepare`], then every job run here, as the shell would deliver them: for tests
    /// and screenshots, which have no executor.
    pub fn prepare_now(&mut self, wanted: &[Key]) {
        loop {
            let jobs = self.prepare(wanted);
            if jobs.is_empty() {
                break;
            }
            for job in jobs {
                self.finish(job.run());
            }
        }
    }

    /// Puts the raster of `recipe` for `key` in, as a finished job would (tests: a recipe
    /// that is not the catalogue's); `false` when it does not paint, and the code is then
    /// remembered as not painting.
    pub fn insert_recipe(&mut self, key: Key, recipe: &'static Recipe) -> bool {
        let banner = rasterise(recipe, key.1, key.2);
        let made = banner.is_some();
        self.finish(Done { key, banner });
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

/// Drops the oldest entries of `map` beyond `max`.
fn trim(map: &mut HashMap<PresetCode, u64>, max: usize) {
    if map.len() <= max {
        return;
    }
    let mut entries: Vec<(PresetCode, u64)> =
        map.iter().map(|(code, when)| (*code, *when)).collect();
    entries.sort_by_key(|(_, when)| *when);
    for (code, _) in entries.into_iter().take(map.len() - max) {
        map.remove(&code);
    }
}
