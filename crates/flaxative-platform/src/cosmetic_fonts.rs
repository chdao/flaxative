//! Validation of member name fonts before they are loaded (member cosmetics plan, Task 28;
//! spec §5.3 and §6.1).
//!
//! A name font comes from the instance's media host, which only the instance admin can fill, and
//! the server has checked it already (`FontValidator.ts` of the fork). The client checks it again
//! anyway, because a server is not trusted to keep the client up: [`validate`] applies the same
//! rules to the bytes (static TrueType or CFF, the table directory, required and forbidden
//! tables, the glyph count, the embedding bit, the family), then loads the face the way iced will
//! (fontdb through cosmic-text), shapes and rasterises a fixed string in it, measures it, and
//! rasterises every glyph id (at most 20,000) at four common sizes ([`RASTER_SCALES`]). A
//! name is then checked in the font at the exact size the window draws it before it is drawn in
//! it ([`check_text_gated`]), and again when that size changes.
//! All of that runs inside `catch_unwind` on its own thread under [`VALIDATION_BUDGET`]: a panic,
//! or a font that takes longer, is a refusal like any broken rule.
//!
//! The reasons ([`FontRefusal`]) carry the server's reason codes (`FONT_*` of the fork's
//! `ValidationErrorCodes`) where a rule is shared, and client-only codes for what only the client
//! checks.

use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use cosmic_text::fontdb::{Database, Source};
use cosmic_text::{
    Attrs, Buffer, CacheKey, CacheKeyFlags, Family, FontSystem, Metrics, Shaping, SwashCache,
};
use fluxer_proto::models::FontFamily;

/// The longest one validation may take; past it the font is refused.
pub const VALIDATION_BUDGET: Duration = Duration::from_secs(2);

/// Largest font accepted: [`crate::images::FONT_MAX_BYTES`] (the server's, 1 MiB).
const FONT_MAX_BYTES: usize = 1_048_576;

/// What [`validate`] shapes in the font, with the expected family after it.
pub const SAMPLE_TEXT: &str = "The quick brown fox 0123456789";

/// The size the usability rules measure at: the member list's name size.
pub const MEASURE_PX: f32 = 16.0;
/// Four common window scales (the monitor's factor times the zoom): every glyph of a font is
/// rasterised at [`MEASURE_PX`] times each of them before it is accepted, so outline and hinting
/// code (the font's own `fpgm`/`prep` programs, which can branch on the size) runs off the UI
/// thread, under [`VALIDATION_BUDGET`]. These are not every size the renderer can ask for (the
/// zoom has 16 steps and a monitor's factor is the system's: about 8 to 96 px and any fraction
/// between; cosmetics re-check, finding 5): the glyphs of each name are checked again at the
/// window's own scale by [`check_text_gated`] before the name is drawn in the font.
pub const RASTER_SCALES: [f32; 4] = [1.0, 1.25, 1.5, 2.0];

/// A "W" narrower than this at [`MEASURE_PX`] makes the font unusable.
pub const MIN_W_ADVANCE_PX: f32 = 6.0;
/// An x-height under this fraction of the em makes the font unusable.
pub const MIN_X_HEIGHT_RATIO: f32 = 0.30;

const MAGIC_TRUETYPE: u32 = 0x0001_0000;
const MAGIC_CFF: u32 = 0x4f54_544f; // 'OTTO'
const HEADER_SIZE: usize = 12;
const RECORD_SIZE: usize = 16;
const MIN_TABLES: usize = 6;
const MAX_TABLES: usize = 48;
const MAX_GLYPHS: u16 = 20_000;
const FS_TYPE_RESTRICTED: u16 = 0x0002;

const REQUIRED_TABLES: [&[u8; 4]; 8] = [
    b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"post", b"OS/2",
];
const REQUIRED_TRUETYPE: [&[u8; 4]; 2] = [b"glyf", b"loca"];
const REQUIRED_CFF: [&[u8; 4]; 1] = [b"CFF "];
/// Variable fonts, colour and bitmap glyphs, Graphite.
pub const FORBIDDEN_TABLES: [&[u8; 4]; 20] = [
    b"fvar", b"gvar", b"avar", b"HVAR", b"VVAR", b"MVAR", b"CFF2", b"STAT", b"COLR", b"CPAL",
    b"SVG ", b"sbix", b"CBDT", b"CBLC", b"EBDT", b"EBLC", b"Silf", b"Glat", b"Gloc", b"Feat",
];
/// The families the client bundles (`flaxative_ui::theme::fonts`), compared case-insensitively.
pub const RESERVED_FAMILIES: [&str; 17] = flaxative_ui::theme::fonts::FAMILIES;

/// What a font that passed [`validate`] measures: the family the face registers under (the
/// payload's, for [`validate`]), the advance of "W" at 16 px, the x-height as a fraction of the
/// em. Defined beside `flaxative_ui::images::FontBytes`, which carries it to the font registry
/// (member cosmetics Task 29).
pub use flaxative_ui::images::FontMetrics;

/// Why [`validate`] refused a font: the rule it broke.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FontRefusal {
    /// Not static TrueType (`0x00010000`) or CFF (`OTTO`): WOFF, WOFF2, a collection, anything.
    BadMagic,
    /// Over 1 MiB ([`crate::images::FONT_MAX_BYTES`]).
    TooLarge,
    /// Fewer than 6 or more than 48 tables.
    TableCount,
    /// A table, or the directory, reaches past the end of the file (or a table read is short).
    TableBounds,
    /// Two tables share bytes or a tag, or a table starts inside the directory.
    TableOverlap,
    /// One of the required tables is missing.
    MissingTable,
    /// One of [`FORBIDDEN_TABLES`] is present.
    ForbiddenTable,
    /// More than 20,000 glyphs.
    TooManyGlyphs,
    /// No family name, or one that is not printable, empty, padded or over 64 characters.
    BadFamily,
    /// A family of the face is one of [`RESERVED_FAMILIES`].
    ReservedFamily,
    /// `OS/2.fsType` has the restricted-licence embedding bit (`0x0002`).
    EmbeddingRestricted,
    /// No readable PostScript name (fontdb would not load the face).
    MissingPostscriptName,
    /// Client only: the face does not register under the family the payload named.
    FamilyMismatch,
    /// Client only: the face did not load, shape or rasterise.
    Unloadable,
    /// Client only: "W" narrower than 6 px at 16 px, or an x-height under 30 % of the em.
    Unusable,
    /// Client only: validating the font panicked (caught).
    Panicked,
    /// Client only: validating the font took longer than [`VALIDATION_BUDGET`].
    OverBudget,
    /// Client only: runs ended without a clean exit while this font (by SHA-256), or fonts of
    /// its media origin, were in use ([`FontSentinel`]); it is not used this run.
    CrashedLastRun,
    /// Client only: the account's media host named more than
    /// [`crate::images::NAME_FONTS_PER_INSTANCE_CEILING`] distinct font files this run (a
    /// safety ceiling only a hostile or broken instance reaches); nothing was requested.
    TooManyFonts,
    /// Client only: [`MAX_RUNNING_VALIDATIONS`] validations were running (or running away)
    /// for the whole budget. Not final: it may be tried again later.
    Busy,
    /// Client only: the font (or a name in it) ran over the budget once, which a busy machine
    /// can cause (cosmetics re-check, finding 4). Not final: it is tried again later; the same
    /// bytes over the budget a second time are [`FontRefusal::OverBudget`].
    Slow,
    /// Client only: [`MAX_OVER_BUDGET`] fonts of this media origin ran over the budget this run,
    /// so no more of its fonts are validated (or used) until the next run.
    ServerFontsStopped,
}

impl FontRefusal {
    /// Whether the same font is refused the same way whenever it is tried again this run (all
    /// of the font rules): the loader remembers it and the UI does not retry it.
    #[must_use]
    pub fn is_final(self) -> bool {
        !matches!(self, Self::Busy | Self::Slow)
    }

    /// The reason code: the server's (`FONT_*`) for a shared rule, a client one otherwise.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::BadMagic => "FONT_BAD_MAGIC",
            Self::TooLarge => "FONT_TOO_LARGE",
            Self::TableCount => "FONT_TABLE_COUNT",
            Self::TableBounds => "FONT_TABLE_BOUNDS",
            Self::TableOverlap => "FONT_TABLE_OVERLAP",
            Self::MissingTable => "FONT_MISSING_TABLE",
            Self::ForbiddenTable => "FONT_FORBIDDEN_TABLE",
            Self::TooManyGlyphs => "FONT_TOO_MANY_GLYPHS",
            Self::BadFamily => "FONT_BAD_FAMILY",
            Self::ReservedFamily => "FONT_RESERVED_FAMILY",
            Self::EmbeddingRestricted => "FONT_EMBEDDING_RESTRICTED",
            Self::MissingPostscriptName => "FONT_MISSING_POSTSCRIPT_NAME",
            Self::FamilyMismatch => "FONT_FAMILY_MISMATCH",
            Self::Unloadable => "FONT_UNLOADABLE",
            Self::Unusable => "FONT_UNUSABLE",
            Self::Panicked => "FONT_PANICKED",
            Self::OverBudget => "FONT_OVER_BUDGET",
            Self::CrashedLastRun => "FONT_CRASHED_LAST_RUN",
            Self::TooManyFonts => "FONT_TOO_MANY_FONTS",
            Self::Busy => "FONT_BUSY",
            Self::Slow => "FONT_SLOW",
            Self::ServerFontsStopped => "FONT_SERVER_FONTS_STOPPED",
        }
    }
}

impl fmt::Display for FontRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for FontRefusal {}

/// The crash sentinel of the name fonts (hostile-server review, finding 2; cosmetics re-check,
/// finding 3; second re-check, should-fix 5): a font that passes every check here could still
/// crash or hang the client when iced draws a name in it, and it would do so again at every
/// start (the member list is drawn at startup, the font is on disk).
///
/// Before the loader hands a font to the UI, which registers it with `iced::font::load`, it
/// records the font's SHA-256 **and its media origin** (as a SHA-256 of the origin's ASCII
/// serialisation) in [`FontSentinel::FILE_NAME`] in the cache directory, and syncs the file;
/// the loader does so before it even validates the font (`ImageCache::check_font`), so a font
/// that ends the process while it is validated (a stack overflow, an aborted allocation, which
/// no `catch_unwind` sees) is counted too (cosmetics re-check 3, finding 4).
/// Each of those keys carries a count: the unclean ends of runs that had it in use, this one
/// included, since it was last forgotten; and a clean streak: the clean runs with it in use
/// since its last unclean one. Counting is done when the key is first used in a run (what is
/// written already includes this run, as if it were to end badly: count + 1, streak 0); a clean
/// end ([`FontSentinel::end_cleanly`]: the window closed without an error, which the tray's
/// Quit, a closed window, SIGINT, SIGTERM and SIGHUP all reach, and the Windows session end,
/// `session_end`) takes back what it should not have counted: count − 1, streak + 1. A key is
/// forgotten only after [`FontSentinel::FORGET_AFTER`] (3) clean runs in a row with it in use.
///
/// The rules, for one key (a font's hash, or a media origin), count `c`, streak `s`:
///
/// | At the start of a run the key has | This run | At the end of the run |
/// |---|---|---|
/// | no entry | uses it | `c` 1, `s` 0 (written when it is used); a clean end: `c` 0, `s` 1 |
/// | `c` < 2, `s` | uses it | `c` + 1, `s` 0 (written when it is used); a clean end: `c`, `s` + 1, and the entry removed when `s` + 1 reaches [`FontSentinel::FORGET_AFTER`] (3) |
/// | `c` < 2, not held | does not use it | unchanged, whatever the end |
/// | `c` ≥ [`FontSentinel::STRIKES`] (2) | **held back** ([`FontRefusal::CrashedLastRun`]) | an unclean end: unchanged; a clean end: one more clean run held back |
/// | held back for [`FontSentinel::release_after`]`(level)` clean runs | | released on probation: `c` 1, `s` 0, `level` + 1 |
///
/// So a clean run never erases a key's history (cosmetics re-check 3, finding 4: it used to
/// remove the key, level and all, and a server alternating a crashing session and a clean one,
/// with a new font each time or with a crashing name text one session and a harmless one the
/// next, crashed the client at every other start forever). Each unclean end with the key in
/// use adds one that only [`FontSentinel::FORGET_AFTER`] clean runs in a row with it in use
/// take away, so two unclean ends fewer than that many clean runs apart hold it back,
/// whatever comes between: crash, clean, crash holds it back at the fourth start, and any
/// alternation of unclean and clean runs reaches the threshold; at most one start in
/// [`FontSentinel::FORGET_AFTER`] + 1 can crash for long. The cost: after one unrelated bad
/// exit, a second one within the next three clean runs with the font in use holds it back.
///
/// A font is held back when its own key or its origin's key is held back: so an instance
/// that serves one changed byte under a new URL every session (a new hash every run) has its
/// origin counted at every unclean end, and all its name fonts held back after the second.
/// Counts are not reset by a run that does not use the key, clean or not, so a font served
/// only every other session is caught too. A key held back is not released by the clean runs it
/// was held back in alone (they say nothing of the font): after
/// `release_after(level)` = 4 × 2^level such clean runs (4, 8, 16, ... 256) it is tried again
/// with a count of 1, so a single further unclean end with it in use holds it back again, for
/// twice as long. A font that crashes the client at every start therefore crashes it at starts
/// 1, 2, 7, 16, 33, 66, ...: ever more rarely, never every third start. The cost of that rule
/// is that a font held back after two unrelated bad exits (two power cuts) stays out for four
/// clean runs before it is tried again.
///
/// The file holds at most [`FontSentinel::MAX_ENTRIES`] fonts and
/// [`FontSentinel::MAX_ORIGINS`] origins (the UI loads every font of its accounts' catalogues,
/// far fewer than that for real instances; only hostile ones, up to
/// `NAME_FONTS_PER_INSTANCE_CEILING` each, pass it); past that, the
/// oldest entry not held back is dropped (the oldest held back one when every entry is), and
/// only that key loses its protection. Every write holds the sentinel's lock from the list to
/// the rename, through a temporary file named after the process and a counter, so the file on
/// disk always holds every font handed out. Lines: `<64 hex digits> <count> [<clean runs held>
/// <level> [<clean streak>]]` for a font, `origin <64 hex digits> <count> [<clean runs held>
/// <level> [<clean streak>]]` for an origin; an older client's `<hex> <count>` and a bare hash
/// (count 1) are read as fonts, with a clean streak of 0.
///
/// The file is machine-wide (in the cache directory, like the fonts themselves) and holds
/// content hashes of public font files and hashes of media origins only: no URL, account or
/// name in the clear (an origin's hash can be checked against a guessed origin, nothing more).
#[derive(Debug)]
pub struct FontSentinel {
    path: std::path::PathBuf,
    /// Held back this run: counted [`Self::STRIKES`] times or more, fonts and origins.
    quarantined: std::collections::HashSet<Key>,
    state: std::sync::Mutex<Recorded>,
}

/// What the sentinel counts: a font by its content hash, or a media origin by the hash of its
/// serialisation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    Font([u8; 32]),
    Origin([u8; 32]),
}

impl Key {
    fn origin(origin: &str) -> Self {
        use sha2::Digest as _;
        Self::Origin(sha2::Sha256::digest(origin.as_bytes()).into())
    }

    fn is_origin(self) -> bool {
        matches!(self, Self::Origin(_))
    }
}

/// One key's line of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    key: Key,
    /// Unclean ends with it in use since it was last forgotten (or released on probation).
    strikes: u32,
    /// Clean runs in a row with it in use (0 while a run with it in use has not ended).
    clean_streak: u32,
    /// Clean runs ended while it was held back, since it was last held back.
    held_runs: u32,
    /// How many times it was released on probation.
    level: u32,
}

/// What a [`FontSentinel`] writes: its entries oldest first, the keys used this run (each with
/// its clean streak before this run, which a clean end gives back plus one), and whether the
/// run has ended.
#[derive(Debug, Default)]
struct Recorded {
    entries: std::collections::VecDeque<Entry>,
    used: std::collections::HashMap<Key, u32>,
    ended: bool,
    /// Names this process's temporary files.
    writes: u64,
}

impl FontSentinel {
    /// The file's name in the cache directory.
    pub const FILE_NAME: &'static str = "name-fonts-in-use";
    /// The most fonts the file holds (the UI loads at most 12 a run); past it, the oldest goes.
    pub const MAX_ENTRIES: usize = 256;
    /// The most media origins the file holds.
    pub const MAX_ORIGINS: usize = 64;
    /// Unclean ends with a font (or an origin's fonts) in use before it is held back.
    pub const STRIKES: u32 = 2;
    /// Clean runs a key is held back for the first time; doubled at each later release.
    pub const FIRST_HOLD_RUNS: u32 = 4;
    /// The most doublings of [`Self::FIRST_HOLD_RUNS`] (4 × 2^6 = 256 clean runs).
    pub const MAX_LEVEL: u32 = 6;
    /// Clean runs in a row with a key in use after which it is forgotten. At least 2, so a
    /// crash and a clean run in turn reach [`Self::STRIKES`].
    pub const FORGET_AFTER: u32 = 3;

    /// How many clean runs a key released `level` times is held back before it is tried again.
    #[must_use]
    pub fn release_after(level: u32) -> u32 {
        Self::FIRST_HOLD_RUNS << level.min(Self::MAX_LEVEL)
    }

    /// Reads what the last runs left in `cache_dir`. Lines that are not an entry are ignored
    /// (a bare hash, an older client's line, counts once); an unreadable or unwritable file
    /// only loses the protection (logged), never the fonts.
    #[must_use]
    pub fn open(cache_dir: &std::path::Path) -> Self {
        let path = cache_dir.join(Self::FILE_NAME);
        let mut fonts = 0;
        let mut origins = 0;
        let entries: std::collections::VecDeque<Entry> = std::fs::metadata(&path)
            .ok()
            .filter(|metadata| metadata.len() <= Self::MAX_FILE_BYTES)
            .and_then(|_| std::fs::read(&path).ok())
            .map(|bytes| {
                let mut seen = std::collections::HashSet::new();
                String::from_utf8_lossy(&bytes)
                    .lines()
                    .filter_map(parse_entry)
                    .filter(|entry| seen.insert(entry.key))
                    .filter(|entry| {
                        let (count, max) = if entry.key.is_origin() {
                            (&mut origins, Self::MAX_ORIGINS)
                        } else {
                            (&mut fonts, Self::MAX_ENTRIES)
                        };
                        *count += 1;
                        *count <= max
                    })
                    .collect()
            })
            .unwrap_or_default();
        let quarantined: std::collections::HashSet<Key> = entries
            .iter()
            .filter(|entry| entry.strikes >= Self::STRIKES)
            .map(|entry| entry.key)
            .collect();
        if !quarantined.is_empty() {
            tracing::warn!(
                held = quarantined.len(),
                "runs ended badly while these name fonts (or their origins' fonts) were in use: not using them this run"
            );
        }
        let sentinel = Self {
            path,
            quarantined,
            state: std::sync::Mutex::new(Recorded {
                entries,
                ..Recorded::default()
            }),
        };
        let state = sentinel.lock();
        if state.entries.is_empty() {
            let _ = std::fs::remove_file(&sentinel.path);
            drop(state);
        } else {
            sentinel.write_locked(state);
        }
        sentinel
    }

    /// Largest sentinel file read (each line is at most 100 bytes).
    const MAX_FILE_BYTES: u64 = 64 * 1024;

    /// Whether the font `hash` of the media origin `origin` (`Url::origin`'s ASCII
    /// serialisation) is held back this run: unclean ends with it, or with fonts of its
    /// origin, in use reached [`Self::STRIKES`].
    #[must_use]
    pub fn is_quarantined(&self, hash: &[u8; 32], origin: &str) -> bool {
        self.quarantined.contains(&Key::Font(*hash))
            || self.quarantined.contains(&Key::origin(origin))
    }

    /// Whether the font `hash` itself is held back this run, whatever its origin.
    #[must_use]
    pub fn is_font_quarantined(&self, hash: &[u8; 32]) -> bool {
        self.quarantined.contains(&Key::Font(*hash))
    }

    /// Whether every font of the media origin `origin` is held back this run.
    #[must_use]
    pub fn is_origin_quarantined(&self, origin: &str) -> bool {
        self.quarantined.contains(&Key::origin(origin))
    }

    /// How many keys are held back this run: fonts, and origins whose fonts all are.
    #[must_use]
    pub fn held_back(&self) -> usize {
        self.quarantined.len()
    }

    /// Records that the font `hash` of the media origin `origin` is about to be used, before
    /// the UI registers it: the file is rewritten and synced before this returns, under the
    /// lock. The font and its origin are each counted once a run.
    pub fn record(&self, hash: &[u8; 32], origin: &str) {
        let mut state = self.lock();
        if state.ended {
            return;
        }
        let mut changed = false;
        for key in [Key::Font(*hash), Key::origin(origin)] {
            if state.used.contains_key(&key) {
                continue;
            }
            changed = true;
            if let Some(entry) = state.entries.iter_mut().find(|entry| entry.key == key) {
                // As if this run were to end badly: counted, its clean streak broken.
                entry.strikes = entry.strikes.saturating_add(1);
                let streak = std::mem::take(&mut entry.clean_streak);
                state.used.insert(key, streak);
                continue;
            }
            state.used.insert(key, 0);
            let max = if key.is_origin() {
                Self::MAX_ORIGINS
            } else {
                Self::MAX_ENTRIES
            };
            let same_kind = |entry: &Entry| entry.key.is_origin() == key.is_origin();
            if state
                .entries
                .iter()
                .filter(|entry| same_kind(entry))
                .count()
                >= max
            {
                // The oldest not held back goes; when every one is, the oldest.
                let victim = state
                    .entries
                    .iter()
                    .position(|entry| same_kind(entry) && entry.strikes < Self::STRIKES)
                    .or_else(|| state.entries.iter().position(same_kind));
                if let Some(victim) = victim {
                    state.entries.remove(victim);
                }
            }
            state.entries.push_back(Entry {
                key,
                strikes: 1,
                clean_streak: 0,
                held_runs: 0,
                level: 0,
            });
        }
        if changed {
            self.write_locked(state);
        }
    }

    /// The run ends cleanly: each key used this run gets back the count it was given when it
    /// was used and one more clean run in a row, and is forgotten after
    /// [`Self::FORGET_AFTER`] of them; each key held back counts one clean run held back (and
    /// is released on probation after [`Self::release_after`] of them); the others stay as they
    /// are. Nothing is recorded any more. The file is removed when nothing is left.
    pub fn end_cleanly(&self) {
        let mut state = self.lock();
        if state.ended {
            return;
        }
        state.ended = true;
        let used = std::mem::take(&mut state.used);
        for entry in &mut state.entries {
            if let Some(streak) = used.get(&entry.key) {
                entry.strikes = entry.strikes.saturating_sub(1);
                entry.clean_streak = streak.saturating_add(1);
            }
        }
        state
            .entries
            .retain(|entry| entry.clean_streak < Self::FORGET_AFTER);
        for entry in &mut state.entries {
            if used.contains_key(&entry.key) || entry.strikes < Self::STRIKES {
                continue;
            }
            entry.held_runs = entry.held_runs.saturating_add(1);
            if entry.held_runs >= Self::release_after(entry.level) {
                entry.strikes = Self::STRIKES - 1;
                entry.clean_streak = 0;
                entry.held_runs = 0;
                entry.level = (entry.level + 1).min(Self::MAX_LEVEL);
            }
        }
        if state.entries.is_empty() {
            match std::fs::remove_file(&self.path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    tracing::warn!(%error, "the name fonts' crash sentinel was not removed");
                }
            }
            drop(state);
        } else {
            self.write_locked(state);
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Recorded> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Writes every entry, through a temporary file of this process's own, and syncs it; the
    /// lock is held until the file is in place.
    fn write_locked(&self, mut state: std::sync::MutexGuard<'_, Recorded>) {
        use std::io::Write as _;

        let text: String = state.entries.iter().map(entry_line).collect();
        state.writes += 1;
        let temporary =
            self.path
                .with_extension(format!("{}-{}.tmp", std::process::id(), state.writes));
        let written = self
            .path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                let mut file = std::fs::File::create(&temporary)?;
                file.write_all(text.as_bytes())?;
                file.sync_all()
            })
            .and_then(|()| std::fs::rename(&temporary, &self.path));
        if let Err(error) = written {
            let _ = std::fs::remove_file(&temporary);
            tracing::warn!(%error, "the name fonts' crash sentinel was not written");
        }
        drop(state);
    }
}

/// An entry's line: the short form when it was never held back.
fn entry_line(entry: &Entry) -> String {
    let (prefix, hash) = match &entry.key {
        Key::Font(hash) => ("", hash),
        Key::Origin(hash) => ("origin ", hash),
    };
    if entry.held_runs == 0 && entry.level == 0 && entry.clean_streak == 0 {
        format!("{prefix}{} {}\n", to_hex(hash), entry.strikes)
    } else if entry.clean_streak == 0 {
        format!(
            "{prefix}{} {} {} {}\n",
            to_hex(hash),
            entry.strikes,
            entry.held_runs,
            entry.level
        )
    } else {
        format!(
            "{prefix}{} {} {} {} {}\n",
            to_hex(hash),
            entry.strikes,
            entry.held_runs,
            entry.level,
            entry.clean_streak
        )
    }
}

/// A sentinel line (see [`FontSentinel`]); a bare font hash counts once.
fn parse_entry(line: &str) -> Option<Entry> {
    let mut parts = line.split_whitespace().peekable();
    let origin = parts.next_if_eq(&"origin").is_some();
    let hash = parse_hash(parts.next()?)?;
    let number = |part: Option<&str>| part.and_then(|part| part.parse::<u32>().ok());
    let rest: Vec<&str> = parts.collect();
    let (strikes, held_runs, level, clean_streak) = match rest.as_slice() {
        [] if !origin => (1, 0, 0, 0),
        [strikes] => (number(Some(strikes))?, 0, 0, 0),
        [strikes, held, level] => (
            number(Some(strikes))?,
            number(Some(held))?,
            number(Some(level))?.min(FontSentinel::MAX_LEVEL),
            0,
        ),
        [strikes, held, level, streak] => (
            number(Some(strikes))?,
            number(Some(held))?,
            number(Some(level))?.min(FontSentinel::MAX_LEVEL),
            number(Some(streak))?,
        ),
        _ => return None,
    };
    // A count of 0 is kept only with a clean streak (a key on its way to being forgotten).
    (strikes > 0 || clean_streak > 0).then_some(Entry {
        key: if origin {
            Key::Origin(hash)
        } else {
            Key::Font(hash)
        },
        strikes,
        clean_streak,
        held_runs,
        level,
    })
}

/// A SHA-256 as 64 lowercase hex digits.
fn to_hex(hash: &[u8; 32]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(64);
    for byte in hash {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// The SHA-256 a sentinel line holds, if it is one.
fn parse_hash(line: &str) -> Option<[u8; 32]> {
    let line = line.trim();
    if line.len() != 64 || !line.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut hash = [0_u8; 32];
    for (index, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(line.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(hash)
}

/// At most this many validations run at a time per [`ValidationGate`], counting those left
/// running past their budget (hostile-server review, finding 3).
pub const MAX_RUNNING_VALIDATIONS: usize = 2;
/// After this many fonts of one media origin ran over the budget for good, a [`ValidationGate`]
/// validates no more of that origin's fonts this run (cosmetics re-check, finding 4: per origin,
/// so one instance cannot stop the fonts of another account's).
pub const MAX_OVER_BUDGET: usize = 3;

/// Bounds the validation threads of a loader (hostile-server review, finding 3; cosmetics
/// re-check, finding 4): at most `max_running` at a time for the whole loader, a thread
/// holding its place until it really ends (so a font that never finishes keeps its place, and
/// threads cannot pile up); a caller waits for a place at most [`VALIDATION_BUDGET`], then gets
/// [`FontRefusal::Busy`]; each run has the gate's budget ([`VALIDATION_BUDGET`] unless
/// [`ValidationGate::with_budget`]). The loader counts a strike against a media origin
/// ([`ValidationGate::strike`]) when one of its fonts runs over the budget for good; after
/// `max_over_budget` strikes every validation for that origin is
/// [`FontRefusal::ServerFontsStopped`]. Name checks run with no origin: they are never stopped
/// and never strike. Cheap to clone; clones share the bounds.
#[derive(Clone, Debug)]
pub struct ValidationGate {
    inner: std::sync::Arc<GateInner>,
}

#[derive(Debug)]
struct GateInner {
    max_running: usize,
    max_over_budget: usize,
    /// How long a run may take.
    budget: Duration,
    /// How long a caller waits for a place.
    wait: Duration,
    state: std::sync::Mutex<GateState>,
    freed: std::sync::Condvar,
}

#[derive(Debug, Default)]
struct GateState {
    running: usize,
    started: usize,
    /// Fonts over the budget for good, by media origin (at most [`MAX_STRUCK_ORIGINS`]).
    strikes: std::collections::HashMap<String, usize>,
}

/// The most media origins a [`ValidationGate`] counts strikes for; past it the oldest counts
/// are not kept apart: the map is cleared, which only forgives strikes.
const MAX_STRUCK_ORIGINS: usize = 256;

impl Default for ValidationGate {
    fn default() -> Self {
        Self::new(MAX_RUNNING_VALIDATIONS, MAX_OVER_BUDGET)
    }
}

impl ValidationGate {
    #[must_use]
    pub fn new(max_running: usize, max_over_budget: usize) -> Self {
        Self::with_budget(max_running, max_over_budget, VALIDATION_BUDGET)
    }

    /// A gate whose runs have `budget` instead of [`VALIDATION_BUDGET`] (tests: a budget of
    /// zero stands for a slow machine).
    #[must_use]
    pub fn with_budget(max_running: usize, max_over_budget: usize, budget: Duration) -> Self {
        Self::with_limits(max_running, max_over_budget, budget, VALIDATION_BUDGET)
    }

    /// A gate whose runs have `budget` and whose callers wait at most `wait` for a place.
    #[must_use]
    pub fn with_limits(
        max_running: usize,
        max_over_budget: usize,
        budget: Duration,
        wait: Duration,
    ) -> Self {
        Self {
            inner: std::sync::Arc::new(GateInner {
                max_running: max_running.max(1),
                max_over_budget,
                budget,
                wait,
                state: std::sync::Mutex::new(GateState::default()),
                freed: std::sync::Condvar::new(),
            }),
        }
    }

    /// How many validations this gate has started.
    #[must_use]
    pub fn started(&self) -> usize {
        self.state().started
    }

    /// How many validation threads are running now.
    #[must_use]
    pub fn running(&self) -> usize {
        self.state().running
    }

    /// Takes a place for `hold` as a validation would (tests: the validations are busy).
    #[cfg(any(test, feature = "fake"))]
    pub fn hold_for_tests(&self, hold: Duration) {
        let _ = self.run(None, move |_| {
            std::thread::sleep(hold);
            Ok(())
        });
    }

    /// Counts a font of the media origin `origin` that ran over the budget for good.
    pub fn strike(&self, origin: &str) {
        let mut state = self.state();
        if state.strikes.len() >= MAX_STRUCK_ORIGINS && !state.strikes.contains_key(origin) {
            state.strikes.clear();
        }
        *state.strikes.entry(origin.to_owned()).or_default() += 1;
    }

    /// Whether `origin`'s fonts are no longer validated this run.
    #[must_use]
    pub fn is_stopped(&self, origin: &str) -> bool {
        self.state()
            .strikes
            .get(origin)
            .is_some_and(|strikes| *strikes >= self.inner.max_over_budget)
    }

    fn state(&self) -> std::sync::MutexGuard<'_, GateState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// [`guarded`] within the gate's bounds, for a font of `origin` (`None`: a name check).
    /// The work gets the deadline of its budget.
    fn run<T: Send + 'static>(
        &self,
        origin: Option<&str>,
        work: impl FnOnce(Instant) -> Result<T, FontRefusal> + Send + 'static,
    ) -> Result<T, FontRefusal> {
        let inner = &self.inner;
        {
            let waited_until = Instant::now() + inner.wait;
            let mut state = self.state();
            loop {
                let stopped = origin.is_some_and(|origin| {
                    state
                        .strikes
                        .get(origin)
                        .is_some_and(|strikes| *strikes >= inner.max_over_budget)
                });
                if stopped {
                    return Err(FontRefusal::ServerFontsStopped);
                }
                if state.running < inner.max_running {
                    break;
                }
                let left = waited_until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(FontRefusal::Busy);
                }
                state = inner
                    .freed
                    .wait_timeout(state, left)
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .0;
            }
            state.running += 1;
            state.started += 1;
        }
        // The thread holds the place until it really ends, past the budget if it runs away.
        let place = Place(std::sync::Arc::clone(inner));
        let budget = inner.budget;
        guarded(budget, move || {
            let _place = place;
            work(Instant::now() + budget)
        })
    }
}

/// A running validation's place in its [`ValidationGate`], given back when dropped.
struct Place(std::sync::Arc<GateInner>);

impl Drop for Place {
    fn drop(&mut self) {
        let mut state = self
            .0
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.running = state.running.saturating_sub(1);
        drop(state);
        self.0.freed.notify_all();
    }
}

/// [`validate_any_family`] within `gate`'s bounds, for a font of the media origin `origin`:
/// what the loader calls. A run over the budget is [`FontRefusal::OverBudget`]; whether that is
/// a strike against `origin` is the caller's ([`ValidationGate::strike`]).
///
/// # Errors
///
/// The first rule the font breaks, or [`FontRefusal::Busy`] / [`FontRefusal::ServerFontsStopped`].
pub fn validate_any_family_gated(
    bytes: &[u8],
    origin: &str,
    gate: &ValidationGate,
) -> Result<FontMetrics, FontRefusal> {
    if bytes.len() > FONT_MAX_BYTES {
        return Err(FontRefusal::TooLarge);
    }
    let bytes = bytes.to_vec();
    gate.run(Some(origin), move |deadline| check(bytes, None, deadline))
}

/// The longest name [`check_text_gated`] checks, in characters: longer is refused (a member's
/// name is at most 32; the picker draws the user's own).
pub const MAX_NAME_CHARS: usize = 256;

/// The largest window scale a name is checked at ([`check_text_gated`]): 16 px times it is
/// 256 px, past any zoom (at most 200 %) times any monitor's factor the client meets.
pub const MAX_NAME_SCALE: f32 = 16.0;

/// The subpixel offsets a name's glyphs are rasterised at: the renderer puts a glyph in one of
/// four bins across and four down (`cosmic_text::SubpixelBin`), by where the text lands.
const SUBPIXEL_OFFSETS: [f32; 4] = [0.0, 0.25, 0.5, 0.75];

/// Whether the name `text` can be drawn in the font `bytes` (already accepted by
/// [`validate_any_family_gated`]) in a window of scale `scale` (the zoom times the monitor's
/// factor): shapes it in the face as the member list does (16 px on a 20 px line), with both
/// shapings the renderer may use (`Basic` for an ASCII name, `Advanced` otherwise), then
/// rasterises every glyph shaped at the size the renderer does (`LayoutGlyph::physical` with
/// that scale: 16 px times `scale`, the same `f32`) at each subpixel offset (4 across; the 4
/// down give the same key, `LayoutGlyph::physical` truncates y, and are rasterised once), within
/// `gate`'s bounds (never a strike against an origin), inside `catch_unwind`, under the gate's
/// budget (hostile-server review, finding 2; cosmetics re-check, finding 5: hinting depends on
/// the size, so a name is checked at the size it is drawn, again whenever that changes). Glyphs
/// the face lacks are not a refusal: the renderer draws them in the bundled fonts. Blocking:
/// call it off the UI thread.
///
/// # Errors
///
/// [`FontRefusal::Unusable`] for an empty name, one over [`MAX_NAME_CHARS`], or a scale that
/// is not finite, not positive or over [`MAX_NAME_SCALE`]; [`FontRefusal::TooLarge`] for bytes
/// over the cap; [`FontRefusal::Unloadable`] for bytes that are no face; otherwise what
/// [`ValidationGate`] answers: [`FontRefusal::Panicked`], [`FontRefusal::OverBudget`],
/// [`FontRefusal::Busy`].
pub fn check_text_gated(
    bytes: &[u8],
    text: &str,
    scale: f32,
    gate: &ValidationGate,
) -> Result<(), FontRefusal> {
    if text.is_empty() || text.chars().count() > MAX_NAME_CHARS {
        return Err(FontRefusal::Unusable);
    }
    if !scale.is_finite() || scale <= 0.0 || scale > MAX_NAME_SCALE {
        return Err(FontRefusal::Unusable);
    }
    if bytes.len() > FONT_MAX_BYTES {
        return Err(FontRefusal::TooLarge);
    }
    let (bytes, text) = (bytes.to_vec(), text.to_owned());
    gate.run(None, move |deadline| {
        shape_and_rasterise(bytes, &text, scale, deadline)
    })
}

/// The member list's name line: 16 px on 20 px (`member_list::NAME_SIZE`).
const NAME_LINE_PX: f32 = 20.0;

/// A font system holding only the face of `bytes`, and that face's family.
fn name_system(bytes: Vec<u8>) -> Result<(FontSystem, String), FontRefusal> {
    let mut db = Database::new();
    let ids = db.load_font_source(Source::Binary(std::sync::Arc::new(bytes)));
    let family = ids
        .first()
        .and_then(|id| db.face(*id))
        .and_then(|info| info.families.first().map(|(name, _)| name.clone()))
        .ok_or(FontRefusal::Unloadable)?;
    Ok((
        FontSystem::new_with_locale_and_db("en-US".to_owned(), db),
        family,
    ))
}

/// The glyphs of the name `text` in `family`, shaped at the logical size as iced does (the
/// renderer scales each glyph to the window), with both of cosmic-text's shapings (second
/// re-check, should-fix 4): iced's default `Shaping::Auto` draws an ASCII name with `Basic` (a
/// cmap lookup per character, no GSUB or GPOS) and any other with `Advanced`
/// (`iced_graphics` 0.14 `text::to_shaping`), so a font whose GSUB swaps the letters for decoys
/// must have the cmap's glyphs checked too, and the substituted ones for a name with one
/// character outside ASCII.
fn shaped_name(system: &mut FontSystem, family: &str, text: &str) -> Vec<cosmic_text::LayoutGlyph> {
    let attrs = Attrs::new().family(Family::Name(family));
    let mut glyphs = Vec::new();
    for shaping in [Shaping::Basic, Shaping::Advanced] {
        let mut buffer = Buffer::new(system, Metrics::new(MEASURE_PX, NAME_LINE_PX));
        buffer.set_text(system, text, &attrs, shaping, None);
        buffer.shape_until_scroll(system, false);
        for run in buffer.layout_runs() {
            glyphs.extend(run.glyphs.iter().cloned());
        }
    }
    glyphs
}

/// [`check_text_gated`]'s work, on the validation thread.
fn shape_and_rasterise(
    bytes: Vec<u8>,
    text: &str,
    scale: f32,
    deadline: Instant,
) -> Result<(), FontRefusal> {
    let (mut system, family) = name_system(bytes)?;
    let mut swash = SwashCache::new();
    let mut done = std::collections::HashSet::new();
    for glyph in shaped_name(&mut system, &family, text) {
        for x in SUBPIXEL_OFFSETS {
            for y in SUBPIXEL_OFFSETS {
                if Instant::now() >= deadline {
                    return Err(FontRefusal::OverBudget);
                }
                let physical = glyph.physical((x, y), scale);
                if done.insert(physical.cache_key) {
                    let _ = swash.get_image_uncached(&mut system, physical.cache_key);
                }
            }
        }
    }
    if Instant::now() >= deadline {
        return Err(FontRefusal::OverBudget);
    }
    Ok(())
}

/// Checks `bytes` against the font rules and that the face registers under `expected_family`
/// (the payload's `family`), loads it as iced will, shapes [`SAMPLE_TEXT`] and the family in it,
/// and measures it. Runs on its own thread inside `catch_unwind`; a panic is
/// [`FontRefusal::Panicked`], a run over [`VALIDATION_BUDGET`] is [`FontRefusal::OverBudget`]
/// (the thread is left to finish on its own). Blocking: call it off the UI thread.
///
/// # Errors
///
/// The first rule the font breaks.
pub fn validate(bytes: &[u8], expected_family: &str) -> Result<FontMetrics, FontRefusal> {
    run_guarded(bytes, Some(expected_family))
}

/// [`validate`] without a family to match: every rule but [`FontRefusal::FamilyMismatch`], for
/// the loader, which knows the font's URL but not the payload that named it. The metrics' family
/// is the face's first (English, if it has one) family.
///
/// # Errors
///
/// The first rule the font breaks.
pub fn validate_any_family(bytes: &[u8]) -> Result<FontMetrics, FontRefusal> {
    run_guarded(bytes, None)
}

fn run_guarded(bytes: &[u8], expected: Option<&str>) -> Result<FontMetrics, FontRefusal> {
    // Before anything is copied.
    if bytes.len() > FONT_MAX_BYTES {
        return Err(FontRefusal::TooLarge);
    }
    let bytes = bytes.to_vec();
    let expected = expected.map(str::to_owned);
    guarded(VALIDATION_BUDGET, move || {
        let deadline = Instant::now() + VALIDATION_BUDGET;
        check(bytes, expected.as_deref(), deadline)
    })
}

/// Runs `work` on a thread of its own inside `catch_unwind` and waits at most `budget` for it.
fn guarded<T: Send + 'static>(
    budget: Duration,
    work: impl FnOnce() -> Result<T, FontRefusal> + Send + 'static,
) -> Result<T, FontRefusal> {
    let (sender, receiver) = mpsc::sync_channel(1);
    let spawned = std::thread::Builder::new()
        .name("font-validate".to_owned())
        .spawn(move || {
            let result = catch_unwind(AssertUnwindSafe(work)).unwrap_or(Err(FontRefusal::Panicked));
            let _ = sender.send(result);
        });
    if spawned.is_err() {
        return Err(FontRefusal::Unloadable);
    }
    match receiver.recv_timeout(budget) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Timeout) => Err(FontRefusal::OverBudget),
        // The thread ended without an answer: a panic `catch_unwind` could not hold.
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(FontRefusal::Panicked),
    }
}

fn check(
    bytes: Vec<u8>,
    expected: Option<&str>,
    deadline: Instant,
) -> Result<FontMetrics, FontRefusal> {
    check_tables(&bytes)?;
    load_and_measure(bytes, expected, deadline)
}

fn be_u16(bytes: &[u8], at: usize) -> Option<u16> {
    let end = at.checked_add(2)?;
    let slice = bytes.get(at..end)?;
    Some(u16::from_be_bytes([slice[0], slice[1]]))
}

fn be_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    let slice = bytes.get(at..end)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[derive(Clone, Copy)]
struct Table {
    offset: usize,
    length: usize,
}

/// The rules on the file and its table directory, as the server's `validateFont` reads them
/// (it never parses outlines; every read is bounds-checked).
fn check_tables(bytes: &[u8]) -> Result<(), FontRefusal> {
    if bytes.len() > FONT_MAX_BYTES {
        return Err(FontRefusal::TooLarge);
    }
    let magic = be_u32(bytes, 0).ok_or(FontRefusal::BadMagic)?;
    let truetype = match magic {
        MAGIC_TRUETYPE => true,
        MAGIC_CFF => false,
        _ => return Err(FontRefusal::BadMagic),
    };
    if bytes.len() < HEADER_SIZE {
        return Err(FontRefusal::TableBounds);
    }
    let count = usize::from(be_u16(bytes, 4).ok_or(FontRefusal::TableBounds)?);
    if !(MIN_TABLES..=MAX_TABLES).contains(&count) {
        return Err(FontRefusal::TableCount);
    }
    let directory_end = HEADER_SIZE + count * RECORD_SIZE;
    if directory_end > bytes.len() {
        return Err(FontRefusal::TableBounds);
    }

    let mut tables: Vec<([u8; 4], Table)> = Vec::with_capacity(count);
    let mut duplicate = false;
    for index in 0..count {
        let at = HEADER_SIZE + index * RECORD_SIZE;
        let mut tag = [0; 4];
        tag.copy_from_slice(&bytes[at..at + 4]);
        let offset = be_u32(bytes, at + 8).ok_or(FontRefusal::TableBounds)?;
        let length = be_u32(bytes, at + 12).ok_or(FontRefusal::TableBounds)?;
        let (Ok(offset), Ok(length)) = (usize::try_from(offset), usize::try_from(length)) else {
            return Err(FontRefusal::TableBounds);
        };
        if offset
            .checked_add(length)
            .is_none_or(|end| end > bytes.len())
        {
            return Err(FontRefusal::TableBounds);
        }
        if tables.iter().any(|(seen, _)| *seen == tag) {
            duplicate = true;
        } else {
            tables.push((tag, Table { offset, length }));
        }
    }
    if duplicate || overlaps(&tables, directory_end) {
        return Err(FontRefusal::TableOverlap);
    }
    if tables
        .iter()
        .any(|(tag, _)| FORBIDDEN_TABLES.contains(&tag))
    {
        return Err(FontRefusal::ForbiddenTable);
    }
    let outline: &[&[u8; 4]] = if truetype {
        &REQUIRED_TRUETYPE
    } else {
        &REQUIRED_CFF
    };
    let table = |name: &[u8; 4]| {
        tables
            .iter()
            .find(|(tag, _)| tag == name)
            .map(|(_, table)| *table)
    };
    if REQUIRED_TABLES
        .iter()
        .chain(outline)
        .any(|name| table(name).is_none())
    {
        return Err(FontRefusal::MissingTable);
    }

    let maxp = table(b"maxp").ok_or(FontRefusal::MissingTable)?;
    if maxp.length < 6 {
        return Err(FontRefusal::TableBounds);
    }
    let glyphs = be_u16(bytes, maxp.offset + 4).ok_or(FontRefusal::TableBounds)?;
    if glyphs > MAX_GLYPHS {
        return Err(FontRefusal::TooManyGlyphs);
    }
    let os2 = table(b"OS/2").ok_or(FontRefusal::MissingTable)?;
    if os2.length < 10 {
        return Err(FontRefusal::TableBounds);
    }
    let fs_type = be_u16(bytes, os2.offset + 8).ok_or(FontRefusal::TableBounds)?;
    if fs_type & FS_TYPE_RESTRICTED != 0 {
        return Err(FontRefusal::EmbeddingRestricted);
    }
    Ok(())
}

/// True when two non-empty tables share a byte, or one starts inside the header or directory.
fn overlaps(tables: &[([u8; 4], Table)], directory_end: usize) -> bool {
    let mut sorted: Vec<Table> = tables
        .iter()
        .map(|(_, table)| *table)
        .filter(|table| table.length > 0)
        .collect();
    sorted.sort_by_key(|table| table.offset);
    let mut end = directory_end;
    for table in sorted {
        if table.offset < end {
            return true;
        }
        end = table.offset + table.length;
    }
    false
}

/// Whether `family` is an acceptable family name: the rule of `fluxer_proto`'s `FontFamily`
/// (the server's `isPrintableFamily`): 1 to 64 characters, not padded, nothing unprintable.
fn printable_family(family: &str) -> bool {
    FontFamily::new(family).is_some()
}

/// Folds case and runs of whitespace, for comparing with the reserved families.
fn fold(family: &str) -> String {
    family
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Loads the face into a font database of its own (as iced's `font::load` does into its
/// own), checks its families, shapes and rasterises the sample in it, and measures it.
fn load_and_measure(
    bytes: Vec<u8>,
    expected: Option<&str>,
    deadline: Instant,
) -> Result<FontMetrics, FontRefusal> {
    let (x_height_ratio, has_w, has_postscript_name, glyph_count) = {
        let face = ttf_parser::Face::parse(&bytes, 0).map_err(|_| FontRefusal::Unloadable)?;
        let units = f32::from(face.units_per_em());
        if units <= 0.0 {
            return Err(FontRefusal::Unloadable);
        }
        // `OS/2.sxHeight` (version 2 on), else the top of the "x" glyph.
        let x_height = face.x_height().filter(|height| *height > 0).or_else(|| {
            let x = face.glyph_index('x')?;
            face.glyph_bounding_box(x).map(|rect| rect.y_max)
        });
        let ratio = x_height.map_or(0.0, |height| f32::from(height) / units);
        let postscript = face.names().into_iter().any(|name| {
            name.name_id == ttf_parser::name_id::POST_SCRIPT_NAME && name.to_string().is_some()
        });
        (
            ratio,
            face.glyph_index('W').is_some(),
            postscript,
            face.number_of_glyphs(),
        )
    };

    let mut db = Database::new();
    let ids = db.load_font_source(Source::Binary(std::sync::Arc::new(bytes)));
    let Some((font_id, info)) = ids
        .first()
        .and_then(|id| db.face(*id).map(|info| (*id, info)))
    else {
        // fontdb drops a face without a family or a PostScript name.
        return Err(if has_postscript_name {
            FontRefusal::BadFamily
        } else {
            FontRefusal::MissingPostscriptName
        });
    };
    let families: Vec<String> = info.families.iter().map(|(name, _)| name.clone()).collect();
    if families.is_empty() || !families.iter().all(|family| printable_family(family)) {
        return Err(FontRefusal::BadFamily);
    }
    let reserved: Vec<String> = RESERVED_FAMILIES.iter().map(|name| fold(name)).collect();
    if families
        .iter()
        .any(|family| reserved.contains(&fold(family)))
    {
        return Err(FontRefusal::ReservedFamily);
    }
    let family = match expected {
        Some(expected) if families.iter().any(|family| family == expected) => expected.to_owned(),
        Some(_) => return Err(FontRefusal::FamilyMismatch),
        None => families[0].clone(),
    };

    let mut system = FontSystem::new_with_locale_and_db("en-US".to_owned(), db);
    let attrs = Attrs::new().family(Family::Name(&family));
    let mut buffer = Buffer::new(&mut system, Metrics::new(MEASURE_PX, MEASURE_PX * 1.25));
    let sample = format!("{SAMPLE_TEXT} {family}\nW");
    buffer.set_text(&mut system, &sample, &attrs, Shaping::Advanced, None);
    buffer.shape_until_scroll(&mut system, false);
    let mut swash = SwashCache::new();
    let mut w_advance = None;
    let mut glyphs = 0_usize;
    for run in buffer.layout_runs() {
        for glyph in run.glyphs {
            glyphs += 1;
            // Rasterising runs the outline code the renderer will run.
            let physical = glyph.physical((0.0, 0.0), 1.0);
            let _ = swash.get_image_uncached(&mut system, physical.cache_key);
            if run.line_i == 1 && glyph.start == 0 {
                w_advance = Some(glyph.w);
            }
        }
    }
    if glyphs == 0 {
        return Err(FontRefusal::Unloadable);
    }
    // Every glyph a name could use, at four common sizes (hostile-server review, finding 2): a
    // glyph that panics or loops at one of them is caught here, not in the member list on the
    // UI thread; each name is checked again at the window's own size (`check_text_gated`).
    rasterise_every_glyph(&mut system, &mut swash, font_id, glyph_count, deadline)?;
    // A "W" the font lacks (a glyph from no font, or advance 0) is unusable as well.
    let w_advance_16px = w_advance.unwrap_or(0.0);
    if !has_w || w_advance_16px < MIN_W_ADVANCE_PX || x_height_ratio < MIN_X_HEIGHT_RATIO {
        return Err(FontRefusal::Unusable);
    }
    Ok(FontMetrics {
        family,
        w_advance_16px,
        x_height_ratio,
    })
}

/// Rasterises every glyph id below `glyphs` at [`MEASURE_PX`] times each of
/// [`RASTER_SCALES`], with hinting as the renderer does; [`FontRefusal::OverBudget`] once
/// `deadline` passes (checked between glyphs, so the thread ends soon after the budget unless
/// one glyph alone never finishes). Returns how many glyphs it rasterised.
fn rasterise_every_glyph(
    system: &mut FontSystem,
    swash: &mut SwashCache,
    font: cosmic_text::fontdb::ID,
    glyphs: u16,
    deadline: Instant,
) -> Result<usize, FontRefusal> {
    let mut done = 0_usize;
    for scale in RASTER_SCALES {
        let size = MEASURE_PX * scale;
        for glyph in 0..glyphs {
            if Instant::now() >= deadline {
                return Err(FontRefusal::OverBudget);
            }
            let (key, _, _) = CacheKey::new(
                font,
                glyph,
                size,
                (0.0, 0.0),
                cosmic_text::fontdb::Weight::NORMAL,
                CacheKeyFlags::empty(),
            );
            let _ = swash.get_image_uncached(system, key);
            done += 1;
        }
    }
    Ok(done)
}

#[cfg(test)]
#[path = "../tests/common/sfnt.rs"]
#[allow(dead_code, reason = "the integration tests use more of the helpers")]
mod test_sfnt;

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_TTF: &[u8] = include_bytes!("../tests/fonts/valid.ttf");
    use super::test_sfnt as sfnt;

    fn system_with(bytes: &[u8]) -> (FontSystem, cosmic_text::fontdb::ID, u16) {
        let glyphs = ttf_parser::Face::parse(bytes, 0)
            .expect("the fixture parses")
            .number_of_glyphs();
        let mut db = Database::new();
        let ids = db.load_font_source(Source::Binary(std::sync::Arc::new(bytes.to_vec())));
        let system = FontSystem::new_with_locale_and_db("en-US".to_owned(), db);
        (system, ids[0], glyphs)
    }

    #[test]
    fn every_glyph_is_rasterised_at_every_size_the_client_draws() {
        let (mut system, font, glyphs) = system_with(VALID_TTF);
        assert!(glyphs > 50, "{glyphs}");
        let far = Instant::now() + Duration::from_secs(600);
        let done = rasterise_every_glyph(&mut system, &mut SwashCache::new(), font, glyphs, far);
        assert_eq!(done, Ok(usize::from(glyphs) * RASTER_SCALES.len()));
    }

    #[test]
    fn rasterising_every_glyph_stops_at_the_deadline() {
        let (mut system, font, glyphs) = system_with(VALID_TTF);
        let past = Instant::now();
        let done = rasterise_every_glyph(&mut system, &mut SwashCache::new(), font, glyphs, past);
        assert_eq!(done, Err(FontRefusal::OverBudget));
    }

    #[test]
    fn codes_are_the_servers_for_shared_rules() {
        assert_eq!(FontRefusal::BadMagic.code(), "FONT_BAD_MAGIC");
        assert_eq!(
            FontRefusal::MissingPostscriptName.to_string(),
            "FONT_MISSING_POSTSCRIPT_NAME"
        );
    }

    #[test]
    fn printable_rule() {
        assert!(printable_family("Noto Sans"));
        assert!(!printable_family(""));
        assert!(!printable_family(" Noto"));
        assert!(!printable_family("No\u{202E}to"));
        assert!(!printable_family(&"x".repeat(65)));
        assert!(printable_family(&"\u{e9}".repeat(64)));
    }

    #[test]
    fn reserved_families_fold_case_and_spaces() {
        assert_eq!(fold("  FLUXER   sans "), "fluxer sans");
    }

    #[test]
    fn the_cap_is_the_loaders() {
        assert_eq!(
            u64::try_from(FONT_MAX_BYTES).ok(),
            Some(crate::images::FONT_MAX_BYTES)
        );
    }

    #[test]
    fn a_panic_is_a_refusal() {
        let result: Result<(), _> = guarded(VALIDATION_BUDGET, || panic!("a hostile font"));
        assert_eq!(result, Err(FontRefusal::Panicked));
    }

    #[test]
    fn running_over_the_budget_is_a_refusal() {
        let started = std::time::Instant::now();
        let result: Result<(), _> = guarded(Duration::from_millis(50), || {
            std::thread::sleep(Duration::from_millis(500));
            Ok(())
        });
        assert_eq!(result, Err(FontRefusal::OverBudget));
        assert!(started.elapsed() < Duration::from_millis(400));
    }

    /// A validation that sleeps `ms` (standing for a font that runs away), recording how many
    /// run at once.
    fn sleeper(
        ms: u64,
        now: &std::sync::Arc<std::sync::atomic::AtomicUsize>,
        most: &std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) -> impl FnOnce(Instant) -> Result<(), FontRefusal> + Send + 'static {
        use std::sync::atomic::Ordering;
        let (now, most) = (std::sync::Arc::clone(now), std::sync::Arc::clone(most));
        move |_| {
            let running = now.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(running, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(ms));
            now.fetch_sub(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[test]
    fn the_gate_runs_at_most_two_at_a_time_runaways_included() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let gate = ValidationGate::with_limits(
            2,
            100,
            Duration::from_millis(50),
            Duration::from_millis(50),
        );
        let now = std::sync::Arc::new(AtomicUsize::new(0));
        let most = std::sync::Arc::new(AtomicUsize::new(0));
        // Eight callers at once; each validation runs away (800 ms against 50 ms).
        let callers: Vec<_> = (0..8)
            .map(|_| {
                let gate = gate.clone();
                let work = sleeper(800, &now, &most);
                std::thread::spawn(move || gate.run(None, work))
            })
            .collect();
        let results: Vec<_> = callers
            .into_iter()
            .map(|caller| caller.join().expect("a caller"))
            .collect();
        assert!(most.load(Ordering::SeqCst) <= 2, "{most:?}");
        assert!(gate.running() <= 2);
        assert_eq!(
            results
                .iter()
                .filter(|result| **result == Err(FontRefusal::OverBudget))
                .count(),
            2,
            "{results:?}"
        );
        assert!(
            results
                .iter()
                .filter(|result| **result != Err(FontRefusal::OverBudget))
                .all(|result| *result == Err(FontRefusal::Busy)),
            "{results:?}"
        );
        assert_eq!(gate.started(), 2);
        // Once the runaways end, their places are free again.
        std::thread::sleep(Duration::from_millis(1000));
        assert_eq!(gate.running(), 0);
        assert_eq!(gate.run(None, |_| Ok(())), Ok(()));
    }

    #[test]
    fn strikes_stop_their_origin_only() {
        let gate = ValidationGate::new(8, 3);
        // A run over the budget is not a strike by itself: the caller decides (twice for the
        // same bytes, cosmetics re-check finding 4).
        let gate_fast = ValidationGate::with_budget(8, 3, Duration::from_millis(20));
        let now = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let most = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        for _ in 0..4 {
            let result = gate_fast.run(Some("https://a"), sleeper(100, &now, &most));
            assert_eq!(result, Err(FontRefusal::OverBudget));
        }
        assert!(!gate_fast.is_stopped("https://a"));
        for _ in 0..3 {
            gate.strike("https://a");
        }
        assert!(gate.is_stopped("https://a"));
        // Nothing more is run for that origin, even a quick one.
        assert_eq!(
            gate.run(Some("https://a"), |_| Ok(())),
            Err(FontRefusal::ServerFontsStopped)
        );
        // Another origin, and a name check (no origin), still run.
        assert_eq!(gate.run(Some("https://b"), |_| Ok(())), Ok(()));
        assert_eq!(gate.run(None, |_| Ok(())), Ok(()));
        assert_eq!(gate.started(), 2);
        assert!(FontRefusal::ServerFontsStopped.is_final());
        assert!(!FontRefusal::Busy.is_final());
        assert!(!FontRefusal::Slow.is_final());
    }

    #[test]
    fn a_name_is_shaped_and_rasterised_at_every_scale() {
        let gate = ValidationGate::default();
        assert_eq!(check_text_gated(VALID_TTF, "Alice", 1.0, &gate), Ok(()));
        // Glyphs the font lacks are not a refusal: the renderer falls back for them.
        assert_eq!(
            check_text_gated(VALID_TTF, "名前 ✨ Ünïcødé", 1.75, &gate),
            Ok(())
        );
        assert_eq!(gate.started(), 2, "each check runs within the gate");
    }

    #[test]
    fn a_name_check_refuses_what_is_not_a_name() {
        let gate = ValidationGate::default();
        assert_eq!(
            check_text_gated(VALID_TTF, "", 1.0, &gate),
            Err(FontRefusal::Unusable)
        );
        let long = "x".repeat(MAX_NAME_CHARS + 1);
        assert_eq!(
            check_text_gated(VALID_TTF, &long, 1.0, &gate),
            Err(FontRefusal::Unusable)
        );
        assert_eq!(
            check_text_gated(b"not a font at all", "Alice", 1.0, &gate),
            Err(FontRefusal::Unloadable)
        );
        assert_eq!(
            gate.started(),
            1,
            "only the bytes that are no font got as far as a thread"
        );
    }

    /// A GSUB with one always-on lookup (`ccmp`, for every script) that substitutes `from`
    /// with `to` (single substitution, format 1): what the renderer's two shaping paths draw
    /// differently.
    fn gsub_substituting(from: u16, to: u16) -> Vec<u8> {
        let mut table = Vec::new();
        let u16s = |out: &mut Vec<u8>, values: &[u16]| {
            for value in values {
                out.extend_from_slice(&value.to_be_bytes());
            }
        };
        // Header: version 1.0, then the script, feature and lookup lists.
        u16s(&mut table, &[1, 0, 10, 36, 50]);
        // ScriptList: DFLT and latn, both a Script whose default LangSys uses feature 0.
        u16s(&mut table, &[2]);
        table.extend_from_slice(b"DFLT");
        u16s(&mut table, &[14]);
        table.extend_from_slice(b"latn");
        u16s(&mut table, &[14]);
        u16s(&mut table, &[4, 0, 0, 0xFFFF, 1, 0]);
        // FeatureList: ccmp -> lookup 0.
        u16s(&mut table, &[1]);
        table.extend_from_slice(b"ccmp");
        u16s(&mut table, &[8, 0, 1, 0]);
        // LookupList: one single substitution, delta `to - from` over the coverage {from}.
        u16s(
            &mut table,
            &[1, 4, 1, 0, 1, 8, 1, 6, to.wrapping_sub(from), 1, 1, from],
        );
        assert_eq!(table.len(), 74);
        table
    }

    /// Second re-check, should-fix 4: iced draws an ASCII name with cosmic-text's `Basic`
    /// shaping (a cmap lookup per character, no GSUB) and any other with `Advanced`; a font
    /// whose GSUB swaps every letter for a decoy would pass a check shaped only one way. The
    /// check rasterises the glyphs of both.
    #[test]
    fn a_name_is_checked_with_both_shapings() {
        let mut probe = name_system(VALID_TTF.to_vec()).expect("face");
        let cmap = |system: &mut FontSystem, family: &str, text: &str| {
            let attrs = Attrs::new().family(Family::Name(family));
            let mut buffer = Buffer::new(system, Metrics::new(MEASURE_PX, NAME_LINE_PX));
            buffer.set_text(system, text, &attrs, Shaping::Basic, None);
            buffer.shape_until_scroll(system, false);
            buffer
                .layout_runs()
                .flat_map(|run| run.glyphs.iter().map(|glyph| glyph.glyph_id))
                .collect::<Vec<_>>()
        };
        let a = cmap(&mut probe.0, &probe.1, "A")[0];
        let b = cmap(&mut probe.0, &probe.1, "B")[0];
        assert_ne!(a, b);
        let bytes = sfnt::with_table_replaced(VALID_TTF, "GSUB", gsub_substituting(a, b));
        let (mut system, family) = name_system(bytes.clone()).expect("face");
        let ids: std::collections::HashSet<u16> = shaped_name(&mut system, &family, "A")
            .iter()
            .map(|glyph| glyph.glyph_id)
            .collect();
        assert!(ids.contains(&b), "the GSUB decoy (Advanced): {ids:?}");
        assert!(ids.contains(&a), "the cmap glyph (Basic): {ids:?}");
        let gate = ValidationGate::default();
        assert_eq!(check_text_gated(&bytes, "A", 1.375, &gate), Ok(()));
    }

    #[test]
    fn a_name_check_stops_at_the_deadline() {
        let past = Instant::now();
        assert_eq!(
            shape_and_rasterise(VALID_TTF.to_vec(), "Alice", 1.0, past),
            Err(FontRefusal::OverBudget)
        );
    }

    #[test]
    fn over_the_cap_is_refused_before_anything_runs() {
        let bytes = vec![0_u8; FONT_MAX_BYTES + 1];
        assert_eq!(validate(&bytes, "x"), Err(FontRefusal::TooLarge));
    }
}
