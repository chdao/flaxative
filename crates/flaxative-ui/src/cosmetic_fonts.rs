//! The member name fonts loaded this run (member cosmetics plan Task 29; spec §5.9, §5.10).
//!
//! A member who wears a name font has it on their member-list row (`RowFont`: the family the
//! payload names, the file's URL on the account's media host). The member list asks for the
//! fonts of its rows near the viewport only ([`LoadedFonts::want`], through
//! `media::wanted_fonts` and `Images::request_restricted`); the image loader fetches the file
//! from an allowed host and checks it against the font rules (`flaxative_platform::cosmetic_fonts`)
//! off the UI thread, and the bytes come back with what the check measured
//! ([`FontBytes::metrics`]). [`LoadedFonts::loaded`] then decides, and on a yes hands the bytes
//! to iced (`iced::font::load`):
//!
//! - the face's family must be the payload's, and neither may be a bundled family ("Fluxer
//!   Sans", "Fluxer Mono", compared without case or runs of spaces);
//! - neither the payload's family nor any family the face registers under may be one that
//!   cosmic-text's glyph fallback looks for by name ([`FALLBACK_FAMILIES`]: every platform's
//!   script and common fallback lists, and iced's own faces) or one installed on this machine:
//!   iced has one font system for every text, so such a face would draw the glyphs other texts'
//!   fonts lack (messages, mentions, popouts), and `Font::with_name` would pick the system's face
//!   over it;
//! - the same bytes (by SHA-256) are loaded once, whichever instance or URL they came from;
//! - a family already loaded with other bytes is refused (possible across instances).
//!
//! There is no cap on how many fonts load, nor on their bytes (Charles, 2026-11-27: the client
//! loads every font the server offers, for every account): each file is at most 1 MiB (the
//! loader's cap), and how many come from one instance is bounded only by the safety ceiling
//! `flaxative_core::cosmetics::NAME_FONTS_PER_INSTANCE_CEILING` (512; the catalogue keeps at
//! most that many, the loader tries at most that many URLs per media origin), which no real
//! instance reaches. Fonts are asked for a few at a time ([`FONT_LOADS_IN_FLIGHT`], through
//! `media::fonts_to_request`), those shown first.
//!
//! A refusal is for the run. Until iced says the font is registered ([`Message::Registered`])
//! and whenever it is refused, [`LoadedFonts::font_for`] is `None` and the name is drawn in
//! `FONT_SANS_MEDIUM`. A registered font draws a name only once the loader has shaped and
//! rasterised that very name in it off the UI thread ([`LoadedFonts::name_to_check`],
//! `ImageLoader::check_font_text`, [`Message::NameChecked`]; hostile-server review, finding 2):
//! [`LoadedFonts::font_for_name`] is `None` until then, and for good for a name that fails,
//! which is drawn in the default font while the font's other names keep it. A server font is applied to the member-list name only (Q6), and to
//! the user's own name in the cosmetics picker that previews it (`cosmetics_picker`, Task 30,
//! spec §5.8): nothing else is handed a [`LoadedFonts`]. Nor does a name font draw another
//! text's missing glyph: before it is handed to iced, every family name of its face is left out
//! of cosmic-text's last-resort fallback, which otherwise tries every face it holds
//! (`cosmic_text::exclude_from_last_resort_fallback`, the vendored crate's patch b; #1484).
//!
//! The registry is machine-wide (`Local::fonts`), deduplicated across accounts. No I/O: the
//! bytes arrive through the sanctioned image path.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use flaxative_core::selectors::cosmetics::RowFont;
use iced::advanced::graphics::text::cosmic_text::{self, fontdb};
use iced::advanced::graphics::text::font_system;
use iced::{Font, Task};
use url::Url;

use crate::images::{FontBytes, FontMetrics};

/// How many name font loads are on their way at a time (`media::fonts_to_request`): twice
/// the loader's validations at a time (`flaxative_platform::cosmetic_fonts::MAX_RUNNING_VALIDATIONS`,
/// 2), so a download overlaps each validation and a long list loads at the validation gate's
/// pace, without a pile of loads waiting at the gate for a place (a load that waits too long
/// is refused as busy and retried later) or crowding out the name checks that share it.
pub const FONT_LOADS_IN_FLIGHT: usize = 4;
/// At most this many names are checked in the name fonts per run
/// ([`LoadedFonts::name_to_check`]); past it a name is drawn in the default font.
pub const MAX_NAME_CHECKS: usize = 2048;
/// How many times a name check that could not run (the loader's validations were busy) is
/// asked for again before the name is drawn in the default font for the run.
const NAME_CHECK_TRIES: u8 = 3;
/// The most monitor factors a run remembers (second re-check, should-fix 6); past it, the
/// oldest goes.
pub const MAX_MONITOR_FACTORS: usize = 8;
/// The most window scales one name's checks are kept for.
const MAX_SCALES_PER_NAME: usize = 16;

/// The families the client bundles (`theme::fonts`), the script fonts' among them (the glyph
/// fallback looks for those by name): no name font may take them.
const BUNDLED_FAMILIES: [&str; 17] = crate::theme::fonts::FAMILIES;

/// The families cosmic-text 0.15's glyph fallback (`FontFallbackIter`) looks for by name, on
/// any platform (a font loaded on one platform is the same file on the others): the script and
/// common lists of its `PlatformFallback` for Unix, Windows and macOS, and the faces iced
/// itself loads. No name font may take them.
pub const FALLBACK_FAMILIES: &[&str] = &[
    // Unix.
    "Noto Sans",
    "DejaVu Sans",
    "FreeSans",
    "Noto Sans Mono",
    "DejaVu Sans Mono",
    "FreeMono",
    "Noto Sans Symbols",
    "Noto Sans Symbols2",
    "Noto Color Emoji",
    "Noto Sans CJK JP",
    "Noto Sans CJK KR",
    "Noto Sans CJK HK",
    "Noto Sans CJK TC",
    "Noto Sans CJK SC",
    "Noto Sans Adlam",
    "Noto Sans Adlam Unjoined",
    "Noto Sans Arabic",
    "Noto Sans Armenian",
    "Noto Sans Bengali",
    "Noto Sans Buhid",
    "Noto Sans Chakma",
    "Noto Sans Cherokee",
    "Noto Sans Deseret",
    "Noto Sans Devanagari",
    "Noto Sans Ethiopic",
    "Noto Sans Georgian",
    "Noto Sans Gothic",
    "Noto Sans Grantha",
    "Noto Sans Gujarati",
    "Noto Sans Gurmukhi",
    "Noto Sans Hanunoo",
    "Noto Sans Hebrew",
    "Noto Sans Javanese",
    "Noto Sans Kannada",
    "Noto Sans Khmer",
    "Noto Sans Lao",
    "Noto Sans Malayalam",
    "Noto Sans Mongolian",
    "Noto Sans Myanmar",
    "Noto Sans Oriya",
    "Noto Sans Runic",
    "Noto Sans Sinhala",
    "Noto Sans Syriac",
    "Noto Sans Tagalog",
    "Noto Sans Tagbanwa",
    "Noto Sans Tai Le",
    "Noto Sans Tai Tham",
    "Noto Sans Tai Viet",
    "Noto Sans Tamil",
    "Noto Sans Telugu",
    "Noto Sans Thaana",
    "Noto Sans Thai",
    "Noto Serif Tibetan",
    "Noto Sans Tifinagh",
    "Noto Sans Vai",
    "Noto Sans Yi",
    // Windows.
    "Segoe UI",
    "Segoe UI Emoji",
    "Segoe UI Symbol",
    "Segoe UI Historic",
    "Ebrima",
    "Gadugi",
    "Javanese Text",
    "Leelawadee UI",
    "Malgun Gothic",
    "Microsoft Himalaya",
    "Microsoft JhengHei UI",
    "Microsoft YaHei UI",
    "Microsoft Yi Baiti",
    "MingLiU_HKSCS",
    "Mongolian Baiti",
    "MV Boli",
    "Myanmar Text",
    "Nirmala UI",
    "Yu Gothic",
    // macOS.
    ".SF NS",
    "Menlo",
    "Geneva",
    "Arial",
    "Arial Unicode MS",
    "Apple Color Emoji",
    "Apple SD Gothic Neo",
    "Ayuthaya",
    "Bangla Sangam MN",
    "Devanagari Sangam MN",
    "Euphemia UCAS",
    "Geeza Pro",
    "Grantha Sangam MN",
    "Gujarati Sangam MN",
    "Gurmukhi Sangam MN",
    "Hiragino Sans",
    "InaiMathi",
    "Kailasa",
    "Kefa",
    "Khmer Sangam MN",
    "Lao Sangam MN",
    ".LastResort",
    "Malayalam Sangam MN",
    "PingFang HK",
    "PingFang SC",
    "PingFang TC",
    "Sinhala Sangam MN",
    "Telugu Sangam MN",
    // iced's own faces.
    "Iced-Icons",
    "Fira Sans",
    // What fontdb and cosmic-text map the generic families (serif, sans-serif, cursive,
    // fantasy, monospace) to on each platform (hostile-server review, nit 11): nothing asks
    // for a generic family today, but a name font must not become one if that changes.
    "Open Sans",
    "DejaVu Serif",
    "Times New Roman",
    "Comic Sans MS",
    "Impact",
    "Courier New",
];

/// A font handed to iced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedFont {
    /// The family it registers under: `Font::with_name` needs a `'static` name, and a loaded
    /// font is never unloaded (interned once per family per run).
    pub family: &'static str,
    /// Its size in bytes (at most 1 MiB, the loader's cap), counted in
    /// [`LoadedFonts::bytes_total`].
    pub len: usize,
    /// Whether iced has registered it ([`Message::Registered`]): until then it draws nothing.
    pub state: Registration,
}

/// Where a [`LoadedFont`] is in iced's font system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registration {
    /// Handed to `iced::font::load`, no answer yet.
    Pending,
    /// Registered: names are drawn in it.
    Ready,
    /// iced could not load it: the default font is used.
    Failed,
}

/// Why a name font is not used this run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refusal {
    /// The payload's or the face's family is a bundled family.
    BundledFamily,
    /// The payload's family, or a family of the face, is one of [`FALLBACK_FAMILIES`].
    FallbackFamily,
    /// The payload's family, or a family of the face, is installed on this machine.
    SystemFamily,
    /// The face does not register under the payload's family.
    FamilyMismatch,
    /// Another font with this family, other bytes, is loaded.
    FamilyTaken,
}

/// What became of a font URL this run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    /// Its bytes are the loaded font with this hash.
    Loaded([u8; 32]),
    Refused(Refusal),
}

/// iced's answer to a [`LoadedFonts::loaded`] task, and the loader's to a name check
/// (`Images::check_font_text`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Registered {
        hash: [u8; 32],
        ok: bool,
    },
    /// The name `name` was checked in the font `hash` at the window scale whose bits are
    /// `scale_bits`: drawn in it on `ok` while the window keeps that scale; on a failure that
    /// may pass later (`retry`, the loader was busy) asked again, a few times.
    NameChecked {
        hash: [u8; 32],
        name: String,
        scale_bits: u32,
        ok: bool,
        retry: bool,
    },
}

/// A name's check in a font: at which window scale (its bits), and where it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NameEntry {
    scale_bits: u32,
    check: NameCheck,
}

/// Where a name's check in a font is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NameCheck {
    /// Asked for; the number of the try.
    Pending(u8),
    /// It could not run: to ask again, after this many tries.
    Again(u8),
    Passed,
    Failed,
}

/// The name fonts of this run, by content hash, and what became of each URL asked for.
#[derive(Clone, Debug, Default)]
pub struct LoadedFonts {
    pub by_hash: HashMap<[u8; 32], LoadedFont>,
    /// The bytes of every font in [`LoadedFonts::by_hash`] (what they hold; not capped).
    pub bytes_total: usize,
    by_url: HashMap<Url, Outcome>,
    /// The rows whose fonts were asked for and have not arrived, by URL: what
    /// [`LoadedFonts::arrived`] matches the bytes with.
    asked: HashMap<Url, RowFont>,
    /// The bytes of every font in [`LoadedFonts::by_hash`], for the name checks.
    sources: HashMap<[u8; 32], FontBytes>,
    /// The names checked in each font (at most [`MAX_NAME_CHECKS`]), by font and name: one
    /// check per window scale asked (at most [`MAX_SCALES_PER_NAME`]).
    names: HashMap<([u8; 32], String), Vec<NameEntry>>,
    /// The zoom (the application's scale factor), as bits ([`LoadedFonts::set_window_scale`]).
    zoom_bits: Option<u32>,
    /// The monitor factors iced reported this run, as bits, oldest first, the current one
    /// last (at most [`MAX_MONITOR_FACTORS`]); empty until the window says.
    factors: Vec<u32>,
    /// The user was told this run that fonts are held back after crashes
    /// ([`LoadedFonts::first_held_back`]).
    held_back_said: bool,
}

impl LoadedFonts {
    /// Whether the font load that failed with `error` is the run's first held back by the
    /// loader's crash sentinel (cosmetics re-check, finding 3), which the user is told about
    /// once.
    pub fn first_held_back(&mut self, error: &crate::images::ImageError) -> bool {
        if self.held_back_said || !error.is_held_back_after_crashes() {
            return false;
        }
        self.held_back_said = true;
        true
    }

    /// `row`'s font once it is registered: `Font::with_name` of its family; `None` before,
    /// or when it was refused. A name is drawn in it only through
    /// [`LoadedFonts::font_for_name`], once that name passed its check.
    #[must_use]
    pub fn font_for(&self, row: &RowFont) -> Option<Font> {
        self.ready(row).map(|(_, family)| Font::with_name(family))
    }

    /// The hash and family of `row`'s font, once it is registered.
    fn ready(&self, row: &RowFont) -> Option<([u8; 32], &'static str)> {
        let Some(Outcome::Loaded(hash)) = self.by_url.get(&row.url) else {
            return None;
        };
        let font = self.by_hash.get(hash)?;
        (font.state == Registration::Ready && font.family == row.family)
            .then_some((*hash, font.family))
    }

    /// The font to draw the name `name` in, wearing `row`'s font (hostile-server review,
    /// finding 2): [`LoadedFonts::font_for`] once the loader checked that name in that font
    /// and it passed at every scale of [`LoadedFonts::scales`]; `None` (draw the default)
    /// before, when the monitor's factor is not known yet, or when it failed, for this name
    /// only.
    ///
    /// Hinting depends on the size a glyph is drawn at, 16 px times the zoom times the
    /// monitor's factor (cosmetics re-check, finding 5). iced redraws the window at a new
    /// monitor factor before the `Rescaled` message reaches the application (second
    /// re-check, should-fix 6), so a name must already have passed at every factor the window
    /// may be redrawn at: the zoom times each factor reported this run, the current one
    /// included. A change of zoom (the application's own state) or a factor not seen before
    /// draws the name in the default font until it passed at the new sizes.
    #[must_use]
    pub fn font_for_name(&self, row: &RowFont, name: &str) -> Option<Font> {
        let (hash, family) = self.ready(row)?;
        let scales = self.scales();
        let entries = self.names.get(&(hash, name.to_owned()))?;
        let passed = |scale: &u32| {
            entries
                .iter()
                .any(|entry| entry.scale_bits == *scale && entry.check == NameCheck::Passed)
        };
        (!scales.is_empty() && scales.iter().all(passed)).then(|| Font::with_name(family))
    }

    /// The window scales a name must pass at before it is drawn in its font, as bits: the zoom
    /// times each monitor factor reported this run (the zoom times the factor, the `f32` iced
    /// computes), the current factor's first. Empty until the window says its factor.
    #[must_use]
    pub fn scales(&self) -> Vec<u32> {
        let zoom = f32::from_bits(self.zoom_bits.unwrap_or(1.0_f32.to_bits()));
        let mut scales = Vec::with_capacity(self.factors.len());
        for factor in self.factors.iter().rev() {
            let scale = (f32::from_bits(*factor) * zoom).to_bits();
            if !scales.contains(&scale) {
                scales.push(scale);
            }
        }
        scales
    }

    /// The window's current scale: the zoom times the current monitor factor (1 until the
    /// window says).
    #[must_use]
    pub fn name_scale(&self) -> f32 {
        let zoom = f32::from_bits(self.zoom_bits.unwrap_or(1.0_f32.to_bits()));
        let monitor = self
            .factors
            .last()
            .map_or(1.0, |factor| f32::from_bits(*factor));
        monitor * zoom
    }

    /// The window's zoom is now `zoom` (the application's scale factor) and, when known, its
    /// monitor's factor `monitor` (iced's `Rescaled`, or `window::scale_factor` at open): a
    /// new factor is added to the ones a name must pass at ([`LoadedFonts::scales`]). A value
    /// that is not finite or not positive is ignored.
    pub fn set_window_scale(&mut self, zoom: f32, monitor: Option<f32>) {
        let valid = |value: f32| value.is_finite() && value > 0.0;
        if valid(zoom) {
            self.zoom_bits = Some(zoom.to_bits());
        }
        if let Some(monitor) = monitor.filter(|monitor| valid(*monitor)) {
            let bits = monitor.to_bits();
            self.factors.retain(|factor| *factor != bits);
            if self.factors.len() >= MAX_MONITOR_FACTORS {
                self.factors.remove(0);
            }
            self.factors.push(bits);
        }
    }

    /// Whether the name `name` in `row`'s font is still to be checked: the font is
    /// registered, the name was not asked for at the window's scale (or is to be asked again),
    /// and the per-run cap on name checks ([`MAX_NAME_CHECKS`]) leaves room.
    #[must_use]
    pub fn wants_name(&self, row: &RowFont, name: &str) -> bool {
        let Some((hash, _)) = self.ready(row) else {
            return false;
        };
        let scales = self.scales();
        match self.names.get(&(hash, name.to_owned())) {
            None => !scales.is_empty() && self.names.len() < MAX_NAME_CHECKS,
            Some(entries) => Self::next_scale(entries, &scales).is_some(),
        }
    }

    /// The first of `scales` (in order) whose check is still to ask: never asked, or to be
    /// asked again; with the try it would be. `None` once a check failed at one of them (the
    /// name is never drawn in the font at that zoom), or when each is passed or pending.
    fn next_scale(entries: &[NameEntry], scales: &[u32]) -> Option<(u32, u8)> {
        let at = |scale: u32| entries.iter().find(|entry| entry.scale_bits == scale);
        if scales
            .iter()
            .any(|scale| at(*scale).is_some_and(|entry| entry.check == NameCheck::Failed))
        {
            return None;
        }
        scales.iter().find_map(|scale| match at(*scale) {
            None => Some((*scale, 1)),
            Some(NameEntry {
                check: NameCheck::Again(tries),
                ..
            }) => Some((*scale, tries.saturating_add(1))),
            Some(_) => None,
        })
    }

    /// The font, name and window scale to hand the loader's name check
    /// (`Images::check_font_text`), when [`LoadedFonts::wants_name`]: the first scale of
    /// [`LoadedFonts::scales`] still to check. The check is then pending, and its answer is a
    /// [`Message::NameChecked`] for that scale.
    pub fn name_to_check(&mut self, row: &RowFont, name: &str) -> Option<(FontBytes, String, f32)> {
        if !self.wants_name(row, name) {
            return None;
        }
        let (hash, _) = self.ready(row)?;
        let source = self.sources.get(&hash)?.clone();
        let scales = self.scales();
        let entries = self.names.entry((hash, name.to_owned())).or_default();
        let (scale_bits, tries) = Self::next_scale(entries, &scales)?;
        entries.retain(|entry| entry.scale_bits != scale_bits);
        if entries.len() >= MAX_SCALES_PER_NAME {
            // The oldest check of a scale no longer asked for goes.
            if let Some(stale) = entries
                .iter()
                .position(|entry| !scales.contains(&entry.scale_bits))
            {
                entries.remove(stale);
            }
        }
        entries.push(NameEntry {
            scale_bits,
            check: NameCheck::Pending(tries),
        });
        Some((source, name.to_owned(), f32::from_bits(scale_bits)))
    }

    /// Whether `row`'s font should be fetched: nothing is known of its URL yet, and its family
    /// is not a bundled, fallback or installed one. Every other font is (no per-run cap).
    #[must_use]
    pub fn want(&self, row: &RowFont) -> bool {
        !self.by_url.contains_key(&row.url)
            && !is_bundled(&row.family)
            && reserved(std::iter::once(row.family.as_str())).is_none()
    }

    /// The URLs of the fonts asked for ([`LoadedFonts::asked`]) whose bytes have not arrived:
    /// on their way, or failed and to be asked again.
    pub fn asked_urls(&self) -> impl Iterator<Item = &Url> {
        self.asked.keys()
    }

    /// `row`'s font is being fetched (`Images::request_restricted`): its bytes are matched
    /// with it when they arrive ([`LoadedFonts::arrived`]).
    pub fn asked(&mut self, row: &RowFont) {
        if !self.by_url.contains_key(&row.url) {
            self.asked
                .entry(row.url.clone())
                .or_insert_with(|| row.clone());
        }
    }

    /// The font fetched from `url` arrived: [`LoadedFonts::loaded`] for the row it was asked
    /// for, with what the font rules measured. `None` for bytes nobody asked for.
    pub fn arrived(&mut self, url: &Url, bytes: FontBytes) -> Option<Task<Message>> {
        let row = self.asked.remove(url)?;
        let metrics = bytes.metrics.clone();
        self.loaded(&row, bytes, metrics)
    }

    /// Why `row`'s font is not used, when it was refused.
    #[must_use]
    pub fn refusal(&self, row: &RowFont) -> Option<Refusal> {
        match self.by_url.get(&row.url) {
            Some(Outcome::Refused(refusal)) => Some(*refusal),
            _ => None,
        }
    }

    /// `row`'s font arrived (`bytes`, checked against the font rules, which measured
    /// `metrics`): decides whether it is used and, for a font not loaded before, returns the
    /// task that hands it to iced. `None` when it is refused, already decided, or the same bytes
    /// are loaded already (then `row` uses that font).
    pub fn loaded(
        &mut self,
        row: &RowFont,
        bytes: FontBytes,
        metrics: FontMetrics,
    ) -> Option<Task<Message>> {
        if self.by_url.contains_key(&row.url) {
            return None;
        }
        let outcome = self.decide(row, &bytes, &metrics);
        self.by_url.insert(row.url.clone(), outcome);
        let Outcome::Loaded(hash) = outcome else {
            return None;
        };
        if self.by_hash.contains_key(&hash) {
            return None;
        }
        // Before iced holds it: every name the face registers under is left out of
        // cosmic-text's last-resort glyph fallback, so the font draws no character of any
        // other text (#1484); asked for by name, for the member list, it still draws.
        for family in [row.family.clone(), metrics.family.clone()]
            .into_iter()
            .chain(face_families(&bytes.bytes))
        {
            cosmic_text::exclude_from_last_resort_fallback(&family);
        }
        let len = bytes.bytes.len();
        self.sources.insert(hash, bytes.clone());
        self.by_hash.insert(
            hash,
            LoadedFont {
                family: intern(&row.family),
                len,
                state: Registration::Pending,
            },
        );
        self.bytes_total += len;
        Some(
            iced::font::load(bytes.bytes.to_vec()).map(move |result| Message::Registered {
                hash,
                ok: result.is_ok(),
            }),
        )
    }

    /// What `row` gets with `bytes`: a font loaded (or to load), or a refusal.
    fn decide(&self, row: &RowFont, bytes: &FontBytes, metrics: &FontMetrics) -> Outcome {
        if is_bundled(&row.family) || is_bundled(&metrics.family) {
            return Outcome::Refused(Refusal::BundledFamily);
        }
        if metrics.family != row.family {
            return Outcome::Refused(Refusal::FamilyMismatch);
        }
        let faces = face_families(&bytes.bytes);
        let names = [row.family.as_str(), metrics.family.as_str()]
            .into_iter()
            .chain(faces.iter().map(String::as_str));
        if let Some(refusal) = reserved(names) {
            return Outcome::Refused(refusal);
        }
        if let Some(font) = self.by_hash.get(&bytes.hash) {
            return if font.family == row.family {
                Outcome::Loaded(bytes.hash)
            } else {
                Outcome::Refused(Refusal::FamilyMismatch)
            };
        }
        if self
            .by_hash
            .values()
            .any(|font| fold(font.family) == fold(&row.family))
        {
            return Outcome::Refused(Refusal::FamilyTaken);
        }
        Outcome::Loaded(bytes.hash)
    }

    /// Records iced's answer to a [`LoadedFonts::loaded`] task.
    pub fn update(&mut self, message: Message) {
        match message {
            Message::Registered { hash, ok } => {
                if let Some(font) = self.by_hash.get_mut(&hash)
                    && font.state == Registration::Pending
                {
                    font.state = if ok {
                        Registration::Ready
                    } else {
                        Registration::Failed
                    };
                }
            }
            Message::NameChecked {
                hash,
                name,
                scale_bits,
                ok,
                retry,
            } => {
                if let Some(entry) = self
                    .names
                    .get_mut(&(hash, name))
                    .and_then(|entries| entries.iter_mut().find(|e| e.scale_bits == scale_bits))
                    && let NameCheck::Pending(tries) = entry.check
                {
                    entry.check = match (ok, retry) {
                        (true, _) => NameCheck::Passed,
                        (false, true) if tries < NAME_CHECK_TRIES => NameCheck::Again(tries),
                        (false, _) => NameCheck::Failed,
                    };
                }
            }
        }
    }
}

/// Folds case and runs of whitespace, so "fluxer  SANS" is "Fluxer Sans".
fn fold(family: &str) -> String {
    family
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Whether `family` is one of [`BUNDLED_FAMILIES`].
fn is_bundled(family: &str) -> bool {
    let family = fold(family);
    BUNDLED_FAMILIES
        .iter()
        .any(|bundled| fold(bundled) == family)
}

/// The refusal for the first of `families` that is a fallback or an installed family.
fn reserved<'a>(families: impl IntoIterator<Item = &'a str>) -> Option<Refusal> {
    let installed = installed_families();
    families.into_iter().find_map(|family| {
        let family = fold(family);
        if FALLBACK_FAMILIES.iter().any(|name| fold(name) == family) {
            Some(Refusal::FallbackFamily)
        } else if installed.contains(&family) {
            Some(Refusal::SystemFamily)
        } else {
            None
        }
    })
}

/// Every family of every face in `bytes` (fontdb's reading, as cosmic-text matches them:
/// localised names too). Empty for bytes that are not a font.
fn face_families(bytes: &Arc<[u8]>) -> Vec<String> {
    let mut db = fontdb::Database::new();
    db.load_font_source(fontdb::Source::Binary(Arc::new(Arc::clone(bytes))));
    db.faces()
        .flat_map(|face| face.families.iter().map(|(name, _)| name.clone()))
        .collect()
}

/// The families (folded) of the faces iced's font system loaded from the system, read once:
/// the faces handed to it from memory (the bundled fonts, name fonts) are not counted, and the
/// system's are not loaded again during the run.
fn installed_families() -> &'static HashSet<String> {
    static INSTALLED: OnceLock<HashSet<String>> = OnceLock::new();
    INSTALLED.get_or_init(|| {
        let mut system = font_system()
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        system
            .raw()
            .db()
            .faces()
            .filter(|face| !matches!(face.source, fontdb::Source::Binary(_)))
            .flat_map(|face| face.families.iter().map(|(name, _)| fold(name)))
            .collect()
    })
}

/// `family` as a `'static` name, leaked at most once per family name: a loaded font stays
/// for the run. How many are bounded by the instances' catalogues (each at most
/// `NAME_FONTS_PER_INSTANCE_CEILING` fonts, a family at most a few dozen bytes).
fn intern(family: &str) -> &'static str {
    static NAMES: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    let names = names.get_or_insert_with(HashSet::new);
    if let Some(name) = names.get(family) {
        return name;
    }
    let name: &'static str = Box::leak(family.to_owned().into_boxed_str());
    names.insert(name);
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_families_fold_case_and_spaces() {
        assert!(is_bundled("Fluxer Sans"));
        assert!(is_bundled("  fluxer   MONO "));
        assert!(!is_bundled("Fluxer Sans Display"));
        assert!(!is_bundled("Cosmetics Sans"));
    }

    #[test]
    fn fallback_families_cover_the_platform_lists() {
        use iced::advanced::graphics::text::cosmic_text::{Fallback, PlatformFallback};
        for family in PlatformFallback.common_fallback() {
            assert!(
                FALLBACK_FAMILIES.contains(family),
                "{family:?} is not in FALLBACK_FAMILIES"
            );
        }
        assert_eq!(
            reserved(["  noto SANS  arabic"]),
            Some(Refusal::FallbackFamily)
        );
        assert_eq!(reserved(["Cosmetics Sans"]), None);
    }

    /// Hostile-server review, nit 11: the families fontdb and cosmic-text map the generic
    /// families to (serif, sans-serif, cursive, fantasy, monospace) are reserved too.
    #[test]
    fn generic_family_targets_are_reserved() {
        for family in [
            "Open Sans",
            "DejaVu Serif",
            "Comic Sans MS",
            "Impact",
            "Times New Roman",
            "Courier New",
            "Arial",
        ] {
            assert!(FALLBACK_FAMILIES.contains(&family), "{family}");
            assert!(reserved([family]).is_some(), "{family}");
        }
    }

    #[test]
    fn interned_names_are_shared() {
        let a = intern("Cosmetics Interned");
        let b = intern(&String::from("Cosmetics Interned"));
        assert!(std::ptr::eq(a, b));
    }
}
