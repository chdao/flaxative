//! The text ledger (i18n spec §10, plan Task 4): the screenshot suite in text mode, an exact
//! record of the texts of every scene.
//!
//! With `FLUXER_TEXT_LEDGER=1` an [`Offscreen::wgpu`](crate::offscreen::Offscreen::wgpu) (and
//! so [`render`](crate::testing::render)) is iced's software renderer that lays each frame out,
//! collects the texts it shows (every `text` widget, the visible text of every text input,
//! then what floats over the frame, in layout order) and returns a blank image standing for
//! them; [`assert_matches_golden`](crate::testing::assert_matches_golden) then compares those
//! texts with `fixtures/golden-text/<name>.txt`, exactly, and never reads or writes a PNG. No
//! GPU is needed. With `UPDATE_TEXT_LEDGER=1` as well, the files are written instead.
//!
//! With `FLAXATIVE_I18N_PSEUDO=1` (honoured only when `flaxative-i18n` has its `pseudo`
//! feature, which only test builds enable) the pseudo-locale is the process's language, the
//! frames are collected as in text mode, and each scene's texts are written to
//! [`pseudo_dir`] for `cargo xtask i18n coverage`; nothing is compared.
//!
//! A screenshot test that cannot run in text mode (it reads the frame's pixels) is listed in
//! `tools/i18n/ledger-skip.toml` with its reason; the ledger's runner skips it.

use std::collections::HashMap;
use std::env;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{LazyLock, Mutex, Once, OnceLock, PoisonError};

use iced::Rectangle;
use iced::advanced::widget::{Id, Operation, operation};
use image::{Rgba, RgbaImage};

/// When this is `1`, the screenshot suite runs in text mode.
pub const TEXT_ENV: &str = "FLUXER_TEXT_LEDGER";
/// When this is `1` (with [`TEXT_ENV`]), the ledger files are written instead of compared.
pub const UPDATE_ENV: &str = "UPDATE_TEXT_LEDGER";
/// When this is `1`, the suite runs in the pseudo-locale and writes its texts to
/// [`pseudo_dir`].
pub const PSEUDO_ENV: &str = "FLAXATIVE_I18N_PSEUDO";
/// Where the pseudo-locale's texts go instead of [`pseudo_dir`]'s default.
pub const PSEUDO_OUT_ENV: &str = "FLAXATIVE_I18N_PSEUDO_OUT";
/// With [`PSEUDO_ENV`], a language code to write the texts in instead of the pseudo-locale
/// (`fr`: the French walk of i18n plan Task 28 step 4, `session-tools`'s `i18n-walk.py`).
pub const WALK_ENV: &str = "FLAXATIVE_I18N_WALK";
/// The pseudo-locale's code (`flaxative_i18n::PSEUDO`, which exists only with its `pseudo`
/// feature).
const PSEUDO_CODE: &str = "x-pseudo";

/// How the screenshot suite runs, from the environment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Frames are drawn and compared with the golden images.
    Pixels,
    /// Frames are laid out and their texts compared with the ledger (`update`: written).
    Text {
        /// [`UPDATE_ENV`] is `1`.
        update: bool,
    },
    /// Frames are laid out in the pseudo-locale and their texts written to [`pseudo_dir`].
    Pseudo,
}

impl Mode {
    /// Whether frames are laid out for their texts instead of drawn.
    #[must_use]
    pub fn collects_texts(self) -> bool {
        self != Mode::Pixels
    }
}

fn switch(name: &str) -> bool {
    env::var_os(name).is_some_and(|value| value == "1")
}

/// The mode of this process, read once from [`TEXT_ENV`], [`UPDATE_ENV`] and [`PSEUDO_ENV`].
#[must_use]
pub fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| {
        if switch(PSEUDO_ENV) {
            Mode::Pseudo
        } else if switch(TEXT_ENV) {
            Mode::Text {
                update: switch(UPDATE_ENV),
            }
        } else {
            Mode::Pixels
        }
    })
}

/// In [`Mode::Pseudo`], makes the pseudo-locale the process's language, once; else nothing.
/// The test entry points call it ([`crate::testing::load_fonts`], `render`, `Offscreen::wgpu`),
/// so the views built after the first of them read it.
///
/// # Panics
///
/// In [`Mode::Pseudo`] when `flaxative-i18n` was built without its `pseudo` feature.
pub fn enter() {
    static ENTERED: Once = Once::new();
    if mode() != Mode::Pseudo {
        return;
    }
    ENTERED.call_once(|| {
        // The one place outside the application that sets the process's language: a test
        // switch, honoured only in test builds (plan, Decision 4). [`WALK_ENV`] names a real
        // language instead, to read the suite's texts in it (i18n plan Task 28 step 4).
        let code = std::env::var(WALK_ENV).unwrap_or_else(|_| PSEUDO_CODE.to_owned());
        flaxative_i18n::set_language(&code);
        assert!(
            code != PSEUDO_CODE || flaxative_i18n::language() == PSEUDO_CODE,
            "{PSEUDO_ENV}=1 needs flaxative-i18n's `pseudo` feature (a test build)"
        );
    });
}

/// `fixtures/golden-text` of the checkout the test runs in (as
/// [`golden_dir`](crate::testing::golden_dir)).
#[must_use]
pub fn ledger_dir() -> PathBuf {
    crate::testing::golden_dir().join("../golden-text")
}

/// Where [`Mode::Pseudo`] writes the scenes' texts: [`PSEUDO_OUT_ENV`] when set, else
/// `i18n-pseudo` in the target directory (`CARGO_TARGET_DIR`, else the one the test binary
/// was built in: the parent of its profile directory).
#[must_use]
pub fn pseudo_dir() -> PathBuf {
    if let Some(dir) = env::var_os(PSEUDO_OUT_ENV) {
        return PathBuf::from(dir);
    }
    let target = env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            // <target>/<profile>/deps/<binary>
            let exe = env::current_exe().ok()?;
            Some(exe.parent()?.parent()?.parent()?.to_path_buf())
        })
        .unwrap_or_else(|| env::temp_dir().join("flaxative-target"));
    target.join("i18n-pseudo")
}

/// The texts of the frames laid out in text mode, by serial (see [`text_frame`]).
static FRAMES: LazyLock<Mutex<HashMap<u32, Vec<String>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
/// The next serial; 0 is never given, so a blank image of another origin names no frame.
static NEXT: AtomicU32 = AtomicU32::new(1);
/// Serials fit the three colour channels of the first pixel.
const SERIALS: u32 = 1 << 24;

/// The image standing for a frame of `width` × `height` pixels laid out in text mode, whose
/// texts were `texts`: transparent, with a serial in the first pixel's colour (alpha 0) that
/// [`texts_of`] reads back.
#[must_use]
pub fn text_frame(width: u32, height: u32, texts: Vec<String>) -> RgbaImage {
    let serial = NEXT.fetch_add(1, Ordering::Relaxed) % SERIALS;
    let serial = if serial == 0 {
        NEXT.fetch_add(1, Ordering::Relaxed) % SERIALS
    } else {
        serial
    };
    FRAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(serial, texts);
    let mut image = RgbaImage::new(width.max(1), height.max(1));
    let [_, r, g, b] = serial.to_be_bytes();
    image.put_pixel(0, 0, Rgba([r, g, b, 0]));
    image
}

/// The texts of a frame laid out in text mode, from the image [`text_frame`] made for it;
/// `None` for an image that is not one (a frame drawn by a renderer, a test picture).
#[must_use]
pub fn texts_of(image: &RgbaImage) -> Option<Vec<String>> {
    let [r, g, b, a] = image.get_pixel_checked(0, 0)?.0;
    if a != 0 {
        return None;
    }
    let serial = u32::from_be_bytes([0, r, g, b]);
    FRAMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&serial)
        .cloned()
}

/// Collects the texts a frame shows, in layout order: each `text` widget's content and each
/// text input's visible text (its value, or its placeholder when empty).
#[derive(Default)]
pub struct Collect {
    /// What was found so far.
    pub texts: Vec<String>,
}

impl Operation for Collect {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn text(&mut self, _id: Option<&Id>, _bounds: Rectangle, text: &str) {
        self.texts.push(text.to_owned());
    }

    fn text_input(
        &mut self,
        _id: Option<&Id>,
        _bounds: Rectangle,
        state: &mut dyn operation::TextInput,
    ) {
        self.texts.push(state.text().to_owned());
    }
}

/// One text as one line of a ledger file: `\` `\\`, a line feed `\n`, a carriage return `\r`,
/// a tab `\t` and any other control character `\u{…}`.
#[must_use]
pub fn escape(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => line.push_str("\\\\"),
            '\n' => line.push_str("\\n"),
            '\r' => line.push_str("\\r"),
            '\t' => line.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(line, "\\u{{{:x}}}", u32::from(c));
            }
            c => line.push(c),
        }
    }
    line
}

/// A ledger file's contents: one [`escape`]d text per line, each line ended by a line feed.
#[must_use]
pub fn encode(texts: &[String]) -> String {
    texts.iter().fold(String::new(), |mut file, text| {
        file.push_str(&escape(text));
        file.push('\n');
        file
    })
}

/// Asserts that `image`, a frame laid out in text mode, shows the texts of
/// `fixtures/golden-text/<name>.txt`, exactly; with `update` writes them there instead.
///
/// # Panics
///
/// As [`assert_matches_ledger_in`].
pub fn assert_matches_ledger(name: &str, image: &RgbaImage, update: bool) {
    assert_matches_ledger_in(&ledger_dir(), name, &frame_texts(name, image), update);
}

/// Writes the texts of `image`, a frame laid out in the pseudo-locale, to
/// `<`[`pseudo_dir`]`>/<name>.txt`. Nothing is compared.
///
/// # Panics
///
/// When `image` is not a frame laid out in text mode, or the file cannot be written.
pub fn write_pseudo(name: &str, image: &RgbaImage) {
    write_ledger(&pseudo_dir(), name, &frame_texts(name, image));
}

fn frame_texts(name: &str, image: &RgbaImage) -> Vec<String> {
    texts_of(image).unwrap_or_else(|| {
        panic!(
            "{name}: the image is not a frame laid out in text mode (made by \
             `Offscreen::wgpu`/`render` with {TEXT_ENV}=1); a test that draws or reads pixels \
             goes in tools/i18n/ledger-skip.toml with its reason"
        )
    })
}

fn write_ledger(dir: &Path, name: &str, texts: &[String]) {
    let path = dir.join(format!("{name}.txt"));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .unwrap_or_else(|err| panic!("cannot create {}: {err}", parent.display()));
    }
    std::fs::write(&path, encode(texts))
        .unwrap_or_else(|err| panic!("cannot write {}: {err}", path.display()));
}

/// Asserts that `texts` are those of `<dir>/<name>.txt`, line for line; with `update` writes
/// them there instead, and the assertion passes.
///
/// # Panics
///
/// When the file is missing or unreadable, or a line differs: the message shows each line
/// that differs, the ledger's with `-` and the frame's with `+`, with its line number.
pub fn assert_matches_ledger_in(dir: &Path, name: &str, texts: &[String], update: bool) {
    if update {
        write_ledger(dir, name, texts);
        return;
    }
    let path = dir.join(format!("{name}.txt"));
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|err| {
        panic!(
            "cannot read the text ledger {}: {err}\n\
             run the test with {TEXT_ENV}=1 {UPDATE_ENV}=1 to create it",
            path.display()
        )
    });
    let actual = encode(texts);
    if expected == actual {
        return;
    }
    let expected: Vec<&str> = expected.lines().collect();
    let actual: Vec<&str> = actual.lines().collect();
    panic!(
        "{name}: the texts differ from {}\n{}\
         if the change is intended, run the test with {TEXT_ENV}=1 {UPDATE_ENV}=1",
        path.display(),
        line_diff(&expected, &actual)
    );
}

/// The lines that differ between `expected` and `actual` (a longest common subsequence),
/// `-<n>: <line>` for a line only in `expected` and `+<n>: <line>` for one only in
/// `actual`, numbered from 1 in their own file.
fn line_diff(expected: &[&str], actual: &[&str]) -> String {
    let (n, m) = (expected.len(), actual.len());
    // common[i][j]: the longest common subsequence of expected[i..] and actual[j..].
    let mut common = vec![vec![0_usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            common[i][j] = if expected[i] == actual[j] {
                common[i + 1][j + 1] + 1
            } else {
                common[i + 1][j].max(common[i][j + 1])
            };
        }
    }
    let mut out = String::new();
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if i < n && j < m && expected[i] == actual[j] {
            i += 1;
            j += 1;
        } else if j < m && (i == n || common[i][j + 1] >= common[i + 1][j]) {
            let _ = writeln!(out, "+{}: {}", j + 1, actual[j]);
            j += 1;
        } else {
            let _ = writeln!(out, "-{}: {}", i + 1, expected[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_keeps_one_text_on_one_line() {
        assert_eq!(escape("a\\b\nc\td\re\u{7}"), "a\\\\b\\nc\\td\\re\\u{7}");
        assert_eq!(escape("Héllo ⟦x⟧"), "Héllo ⟦x⟧");
        assert_eq!(encode(&["a".into(), String::new(), "b".into()]), "a\n\nb\n");
    }

    #[test]
    fn a_frame_image_gives_back_its_texts() {
        let image = text_frame(3, 2, vec!["one".into(), "two".into()]);
        assert_eq!(image.dimensions(), (3, 2));
        assert_eq!(texts_of(&image), Some(vec!["one".into(), "two".into()]));
        assert_eq!(texts_of(&RgbaImage::new(3, 2)), None);
        assert_eq!(
            texts_of(&RgbaImage::from_pixel(3, 2, Rgba([0, 0, 1, 255]))),
            None
        );
    }

    #[test]
    fn the_diff_shows_only_the_changed_lines() {
        let diff = line_diff(&["a", "b", "c"], &["a", "x", "c", "d"]);
        assert_eq!(diff, "+2: x\n-2: b\n+4: d\n");
    }
}
