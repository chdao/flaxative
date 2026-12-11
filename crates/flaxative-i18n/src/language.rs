//! The active language (spec §5.2).
//!
//! One language per process, set only by `apps/flaxative` ([`set_language`]), at start and
//! when the machine's language changes; `flaxative-core` and `flaxative-ui` only read it. A
//! thread-scoped override ([`with_language`], [`with_catalogue`]) takes precedence, for tests:
//! a test thread that sets nothing reads the process's language, which no test sets, so
//! English.

use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::catalogue::{self, Catalogue};
use crate::locale::{Direction, LOCALES, SOURCE_INDEX, direction_of, index_of, normalize_locale};

/// The process's language: an index in `LOCALES`, or [`PSEUDO_SLOT`].
static PROCESS: AtomicUsize = AtomicUsize::new(SOURCE_INDEX);

/// The process value that stands for the pseudo-locale.
#[cfg(feature = "pseudo")]
const PSEUDO_SLOT: usize = usize::MAX;

thread_local! {
    static OVERRIDE: Cell<Option<Active>> = const { Cell::new(None) };
}

/// What `t` reads.
#[derive(Clone, Copy)]
enum Active {
    /// A listed locale and its embedded catalogue (`LOCALES[i]`).
    Locale(usize),
    /// A listed locale with a catalogue given by the caller (thread only).
    Custom(usize, &'static Catalogue),
    #[cfg(feature = "pseudo")]
    Pseudo,
}

impl Active {
    fn code(self) -> &'static str {
        match self {
            Active::Locale(index) | Active::Custom(index, _) => LOCALES[index].code,
            #[cfg(feature = "pseudo")]
            Active::Pseudo => crate::PSEUDO,
        }
    }
}

/// The language a code names: a listed locale by [`normalize_locale`] (anything else is the
/// source, `en-US`), or the pseudo-locale when that is compiled in.
fn named(code: &str) -> Active {
    #[cfg(feature = "pseudo")]
    if code == crate::PSEUDO {
        return Active::Pseudo;
    }
    Active::Locale(index_of(normalize_locale(Some(code))).unwrap_or(SOURCE_INDEX))
}

fn active() -> Active {
    if let Some(active) = OVERRIDE.with(Cell::get) {
        return active;
    }
    match PROCESS.load(Ordering::Relaxed) {
        #[cfg(feature = "pseudo")]
        PSEUDO_SLOT => Active::Pseudo,
        index => Active::Locale(index),
    }
}

/// Sets the process's language, for every thread without an override. Only `apps/flaxative`
/// calls it (`cargo xtask i18n check` refuses a call anywhere else); a test uses
/// [`with_language`]. `code` is resolved as [`normalize_locale`] does.
pub fn set_language(code: &str) {
    let slot = match named(code) {
        Active::Locale(index) | Active::Custom(index, _) => index,
        #[cfg(feature = "pseudo")]
        Active::Pseudo => PSEUDO_SLOT,
    };
    PROCESS.store(slot, Ordering::Relaxed);
}

/// The code of the current language: this thread's override, else the process's.
pub fn language() -> &'static str {
    active().code()
}

/// The direction of the current language's text.
pub fn direction() -> Direction {
    direction_of(language())
}

/// Runs `f` with this thread's language set to `code` (resolved as [`set_language`] does), and
/// restores the thread's previous language afterwards, also when `f` panics. Other threads are
/// not affected.
pub fn with_language<R>(code: &str, f: impl FnOnce() -> R) -> R {
    scoped(named(code), f)
}

/// [`with_language`] with the translations of `catalogue` instead of the embedded ones: for
/// tests that need a known catalogue (one built from a PO file of their own).
pub fn with_catalogue<R>(code: &str, catalogue: &'static Catalogue, f: impl FnOnce() -> R) -> R {
    let index = index_of(normalize_locale(Some(code))).unwrap_or(SOURCE_INDEX);
    scoped(Active::Custom(index, catalogue), f)
}

fn scoped<R>(active: Active, f: impl FnOnce() -> R) -> R {
    /// Puts the previous override back when dropped, on return or unwind.
    struct Restore(Option<Active>);
    impl Drop for Restore {
        fn drop(&mut self) {
            OVERRIDE.with(|cell| cell.set(self.0));
        }
    }
    let _restore = Restore(OVERRIDE.with(|cell| cell.replace(Some(active))));
    f()
}

/// The translation of (context, source) in the current language, or `None` in English and
/// when the catalogue lacks it.
pub(crate) fn translate(context: Option<&str>, source: &str) -> Option<&'static str> {
    match active() {
        Active::Locale(SOURCE_INDEX) => None,
        Active::Locale(index) => catalogue::embedded(index)?.get(context, source),
        Active::Custom(_, catalogue) => catalogue.get(context, source),
        #[cfg(feature = "pseudo")]
        Active::Pseudo => Some(crate::pseudo::wrap(source)),
    }
}
