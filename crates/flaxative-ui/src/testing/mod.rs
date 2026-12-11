//! Test support: offscreen rendering and golden images (Foundation spec §5.4).
//!
//! [`render`] draws an element into an image without opening a window and
//! [`assert_matches_golden`] compares that image with `fixtures/golden/<name>.png`. The
//! screenshot tests in `tests/screenshots.rs` are built from the two. [`Offscreen`] keeps one
//! renderer and widget tree across frames, for tests of what a widget does between frames
//! (the video widget's uploads), on either renderer. They live in [`crate::offscreen`], which
//! the in-game overlay also draws with, and are re-exported here.
//!
//! In text mode ([`ledger`], `FLUXER_TEXT_LEDGER=1`) the same tests record the texts of each
//! scene instead and compare them with `fixtures/golden-text/<name>.txt`: the text ledger.
//!
//! This is the one module of the crate that touches the file system (it reads and writes
//! golden images and the text ledger), and only tests call it; nothing the application runs
//! reaches it.

use std::env;
use std::fmt;
use std::path::{Path, PathBuf};

use image::{Rgba, RgbaImage};

pub mod ledger;

pub use crate::offscreen::{Offscreen, render, render_with_cursor};

/// Registers the bundled fonts with iced's font system, once per process
/// ([`crate::offscreen::load_fonts`]); a test calls it before it builds a view. In the
/// pseudo-locale run of the text ledger ([`ledger::enter`]) it also makes the pseudo-locale
/// the process's language, so the views built after it are in that language.
pub fn load_fonts() {
    ledger::enter();
    crate::offscreen::load_fonts();
}

/// Loads a member name font as a running client would (member cosmetics plan Task 29):
/// [`LoadedFonts::loaded`](crate::cosmetic_fonts::LoadedFonts::loaded) for `row`, then, where
/// that hands the font to iced, registers the bytes with iced's font system at once (a test has
/// no runtime to run the task) and records iced's yes. Returns whether the font is used.
pub fn load_name_font(
    fonts: &mut crate::cosmetic_fonts::LoadedFonts,
    row: &flaxative_core::selectors::cosmetics::RowFont,
    bytes: crate::images::FontBytes,
) -> bool {
    let metrics = bytes.metrics.clone();
    let (hash, data) = (bytes.hash, bytes.bytes.clone());
    if fonts.loaded(row, bytes, metrics).is_some() {
        iced::advanced::graphics::text::font_system()
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .load_font(std::borrow::Cow::Owned(data.to_vec()));
        fonts.update(crate::cosmetic_fonts::Message::Registered { hash, ok: true });
    }
    fonts.font_for(row).is_some()
}

/// The loader's check of the name `name` in `row`'s font answers `ok`, as a running client
/// asks it (`LoadedFonts::name_to_check`, hostile-server review finding 2) once the font is
/// registered ([`load_name_font`]). Returns whether the name is now drawn in the font.
pub fn check_name(
    fonts: &mut crate::cosmetic_fonts::LoadedFonts,
    row: &flaxative_core::selectors::cosmetics::RowFont,
    name: &str,
    ok: bool,
) -> bool {
    // The window has said its monitor's factor (1, the headless harness's) when none is known.
    if fonts.scales().is_empty() {
        fonts.set_window_scale(1.0, Some(1.0));
    }
    while let Some((font, name, scale)) = fonts.name_to_check(row, name) {
        fonts.update(crate::cosmetic_fonts::Message::NameChecked {
            hash: font.hash,
            name,
            scale_bits: scale.to_bits(),
            ok,
            retry: false,
        });
    }
    fonts.font_for_name(row, name).is_some()
}

/// Every name the screen would have the loader check now (the member list's rows near its
/// viewport, the user's own name in the open cosmetics picker) passes, as with a loader that
/// accepts them all: what a running client reaches once its checks have answered.
pub fn pass_wanted_names(app: &flaxative_core::App, local: &mut crate::app::Local) {
    // The window has said its monitor's factor (1 unless the test set one), at the app's zoom.
    local.fonts.set_window_scale(
        crate::app::scale_factor(app),
        Some(local.media.monitor_scale.unwrap_or(1.0)),
    );
    let model = crate::screens::main::model_with(app, &local.member_list);
    let mut names = crate::screens::main::media::wanted_names(&model, local);
    names.extend(crate::screens::main::media::picker_wanted_names(app, local));
    for (font, name) in names {
        check_name(&mut local.fonts, &font, &name, true);
    }
}

/// The event a shell under test sent for an account (`ClientEvent::Account`); `None` for
/// what it sent about the accounts themselves.
#[must_use]
pub fn account_event(event: flaxative_core::ClientEvent) -> Option<flaxative_core::CoreEvent> {
    match event {
        flaxative_core::ClientEvent::Account(_, event) => Some(event),
        _ => None,
    }
}

/// A client of one account, `app`, in front under the first key: what the runtime publishes
/// for a client with one account, for a shell under test ([`crate::app::TestDaemon`]).
#[must_use]
pub fn solo(app: flaxative_core::App) -> std::sync::Arc<flaxative_core::ClientSnapshot> {
    use flaxative_core::{AccountKey, ClientSnapshot};
    use std::sync::Arc;
    let app = Arc::new(app);
    Arc::new(
        ClientSnapshot::from_parts(
            Arc::clone(&app.machine),
            vec![(AccountKey::FIRST, app)],
            Some(AccountKey::FIRST),
            None,
        )
        .expect("the snapshot has an account"),
    )
}

/// The tolerance the screenshot tests pass to [`assert_matches_golden`]: 0.5 % of the pixels
/// may differ.
pub const DEFAULT_TOLERANCE: f32 = 0.5;
/// Two pixels differ when one of their channels is further apart than this (of 255). It
/// absorbs the rounding of blending and anti-aliasing between driver versions; a wrong
/// colour, a moved edge or a missing glyph is far beyond it.
pub const CHANNEL_TOLERANCE: u8 = 8;
/// When this is `1`, [`assert_matches_golden`] writes the golden image instead of comparing.
pub const UPDATE_ENV: &str = "UPDATE_GOLDEN";
/// Directory for the rendered frame and the difference image of a failed comparison
/// (default: `fluxer-screenshots` in the system's temporary directory).
pub const OUT_ENV: &str = "FLUXER_SCREENSHOT_OUT";

/// How far an image is from its golden image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Diff {
    /// Pixels with a channel further apart than [`CHANNEL_TOLERANCE`].
    pub differing: u64,
    /// Pixels of the image.
    pub total: u64,
}

impl Diff {
    /// The differing pixels as a percentage of all of them (0 for an empty image).
    #[must_use]
    pub fn percent(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        // A percentage for a message and a threshold: the precision of `f32` is plenty.
        #[expect(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            reason = "a percentage with a few significant digits"
        )]
        let percent = (self.differing as f64 / self.total as f64 * 100.0) as f32;
        percent
    }

    /// Whether at most `tolerance` percent of the pixels differ.
    #[must_use]
    pub fn within(&self, tolerance: f32) -> bool {
        self.percent() <= tolerance
    }
}

/// The two images are not the same size, so there is nothing to compare pixel by pixel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SizeMismatch {
    /// Width and height of the golden image.
    pub golden: (u32, u32),
    /// Width and height of the image compared with it.
    pub image: (u32, u32),
}

impl fmt::Display for SizeMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the image is {}x{}, the golden image {}x{}",
            self.image.0, self.image.1, self.golden.0, self.golden.1
        )
    }
}

fn pixels_differ(a: Rgba<u8>, b: Rgba<u8>) -> bool {
    a.0.iter()
        .zip(b.0)
        .any(|(a, b)| a.abs_diff(b) > CHANNEL_TOLERANCE)
}

/// Counts the pixels of `image` that differ from `golden`.
///
/// # Errors
///
/// [`SizeMismatch`] when the images are not the same size.
pub fn diff(golden: &RgbaImage, image: &RgbaImage) -> Result<Diff, SizeMismatch> {
    if golden.dimensions() != image.dimensions() {
        return Err(SizeMismatch {
            golden: golden.dimensions(),
            image: image.dimensions(),
        });
    }
    let differing = golden
        .pixels()
        .zip(image.pixels())
        .filter(|(a, b)| pixels_differ(**a, **b))
        .count();
    Ok(Diff {
        differing: differing as u64,
        total: u64::from(golden.width()) * u64::from(golden.height()),
    })
}

/// `image` dimmed, with every pixel that differs from `golden` in red: where to look.
fn highlight(golden: &RgbaImage, image: &RgbaImage) -> RgbaImage {
    let mut out = image.clone();
    for (pixel, golden) in out.pixels_mut().zip(golden.pixels()) {
        *pixel = if pixels_differ(*pixel, *golden) {
            Rgba([255, 0, 0, 255])
        } else {
            let [r, g, b, _] = pixel.0;
            Rgba([r / 3, g / 3, b / 3, 255])
        };
    }
    out
}

/// `fixtures/golden` of the checkout the test runs in.
///
/// `cargo test` sets `CARGO_MANIFEST_DIR` at run time, so this follows the checkout even when
/// the test binary was built from another worktree; the compile-time value is the fallback
/// for running the binary directly.
#[must_use]
pub fn golden_dir() -> PathBuf {
    let manifest_dir = env::var_os("CARGO_MANIFEST_DIR")
        .map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")), PathBuf::from);
    manifest_dir.join("../../fixtures/golden")
}

fn out_dir() -> PathBuf {
    env::var_os(OUT_ENV).map_or_else(|| env::temp_dir().join("fluxer-screenshots"), PathBuf::from)
}

/// Saves `image` as `<dir>/<file>` and says where, or why not: a failed write must not hide
/// the comparison that is being reported.
fn save(image: &RgbaImage, dir: &Path, file: &str) -> String {
    let path = dir.join(file);
    match std::fs::create_dir_all(dir)
        .map_err(image::ImageError::IoError)
        .and_then(|()| image.save(&path))
    {
        Ok(()) => path.display().to_string(),
        Err(err) => format!("(not written to {}: {err})", path.display()),
    }
}

/// Asserts that `image` is the golden image `fixtures/golden/<name>.png`, give or take
/// `tolerance` percent of differing pixels (the tests use [`DEFAULT_TOLERANCE`]; a pixel
/// differs when a channel is off by more than [`CHANNEL_TOLERANCE`]).
///
/// With `UPDATE_GOLDEN=1` the image is written as the golden image instead, and the
/// assertion passes: look at the result before committing it.
///
/// In the text ledger's modes ([`ledger::mode`]) `image` is a frame laid out for its texts:
/// they are compared with (or, with `UPDATE_TEXT_LEDGER=1`, written to)
/// `fixtures/golden-text/<name>.txt` ([`ledger::assert_matches_ledger`]), or in the
/// pseudo-locale written for `cargo xtask i18n coverage` ([`ledger::write_pseudo`]); no PNG
/// is read or written and `tolerance` is unused.
///
/// # Panics
///
/// When the golden image is missing or unreadable, when the sizes differ, or when more than
/// `tolerance` percent of the pixels differ. For the last two the image and (same size
/// only) a difference image are written to `FLUXER_SCREENSHOT_OUT` and named in the message.
pub fn assert_matches_golden(name: &str, image: &RgbaImage, tolerance: f32) {
    match ledger::mode() {
        ledger::Mode::Pixels => {
            assert_matches_golden_in(&golden_dir(), name, image, tolerance, update_requested());
        }
        ledger::Mode::Text { update } => ledger::assert_matches_ledger(name, image, update),
        ledger::Mode::Pseudo => ledger::write_pseudo(name, image),
    }
}

fn update_requested() -> bool {
    env::var_os(UPDATE_ENV).is_some_and(|value| value == "1")
}

/// [`assert_matches_golden`] with the directory and the update switch as arguments.
fn assert_matches_golden_in(
    dir: &Path,
    name: &str,
    image: &RgbaImage,
    tolerance: f32,
    update: bool,
) {
    let path = dir.join(format!("{name}.png"));
    if update {
        std::fs::create_dir_all(dir)
            .unwrap_or_else(|err| panic!("cannot create {}: {err}", dir.display()));
        image
            .save(&path)
            .unwrap_or_else(|err| panic!("cannot write {}: {err}", path.display()));
        return;
    }
    let golden = match image::open(&path) {
        Ok(golden) => golden.into_rgba8(),
        Err(err) => panic!(
            "cannot read the golden image {}: {err}\n\
             run the test with {UPDATE_ENV}=1 to create it",
            path.display()
        ),
    };
    let out = out_dir();
    match diff(&golden, image) {
        Ok(diff) if diff.within(tolerance) => {}
        Ok(diff) => {
            let actual = save(image, &out, &format!("{name}.actual.png"));
            let marked = save(
                &highlight(&golden, image),
                &out,
                &format!("{name}.diff.png"),
            );
            panic!(
                "{name}: {} of {} pixels ({:.2} %) differ from {}; at most {tolerance} % may\n\
                 rendered: {actual}\n\
                 differences in red: {marked}\n\
                 if the change is intended, run the test with {UPDATE_ENV}=1 on the reference \
                 renderer (docs/screenshots/README.md)",
                diff.differing,
                diff.total,
                diff.percent(),
                path.display()
            );
        }
        Err(mismatch) => {
            let actual = save(image, &out, &format!("{name}.actual.png"));
            panic!(
                "{name}: {mismatch} ({})\nrendered: {actual}",
                path.display()
            );
        }
    }
}

/// Asserts the window's rounded corners (#1500, `widgets::window_corners`) in `image`, a
/// frame of the whole window: every pixel of its four corner squares whose centre is more than
/// `radius` physical pixels (and a margin) outside the curve has alpha 0, every one well inside
/// it alpha 255 (the antialiased edge in between is left out), and the middle of each edge is
/// opaque. `what` names the frame in the messages.
///
/// # Panics
///
/// When a pixel is not as said.
pub fn assert_rounded_corners(image: &image::RgbaImage, radius: f32, what: &str) {
    let (width, height) = image.dimensions();
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "small"
    )]
    let side = radius.ceil() as u32 + 2;
    #[expect(clippy::cast_precision_loss, reason = "frame sizes are small integers")]
    let (w, h) = (width as f32, height as f32);
    let (mut outside, mut inside) = (0, 0);
    for y in (0..side).chain(height - side..height) {
        for x in (0..side).chain(width - side..width) {
            #[expect(clippy::cast_precision_loss, reason = "frame sizes are small integers")]
            let centre = (x as f32 + 0.5, y as f32 + 0.5);
            let nearest = (
                centre.0.clamp(radius, w - radius),
                centre.1.clamp(radius, h - radius),
            );
            let distance = (centre.0 - nearest.0).hypot(centre.1 - nearest.1);
            let alpha = image.get_pixel(x, y)[3];
            if distance > radius + 0.75 {
                assert_eq!(alpha, 0, "{what}: ({x}, {y}) outside the curve");
                outside += 1;
            } else if distance < radius - 0.75 {
                assert_eq!(alpha, 255, "{what}: ({x}, {y}) inside the curve");
                inside += 1;
            }
        }
    }
    assert!(
        outside >= 4 && inside > outside,
        "{what}: {outside} / {inside}"
    );
    // The middle of each edge is untouched.
    for (x, y) in [
        (width / 2, 0),
        (width / 2, height - 1),
        (0, height / 2),
        (width - 1, height / 2),
    ] {
        assert_eq!(image.get_pixel(x, y)[3], 255, "{what}: edge ({x}, {y})");
    }
}

/// The whole member list the screen shows for `app`, every row built, as groups: the model
/// at a viewport taller than any list (a community's model holds only the rows near its
/// viewport, member list ranges spec §5.6). For tests that walk the list's rows by index.
#[must_use]
pub fn whole_member_list(app: &flaxative_core::App) -> Vec<crate::screens::main::MemberGroupModel> {
    use crate::screens::main::{self, member_list};
    let mut list = member_list::State::default();
    list.scrolled(member_list::MemberViewport {
        offset_y: 0.0,
        height: 1.0e7,
    });
    main::model_with(app, &list)
        .members
        .map(|members| members.groups())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GREY: Rgba<u8> = Rgba([40, 40, 40, 255]);
    const WHITE: Rgba<u8> = Rgba([255, 255, 255, 255]);

    /// A 20x10 grey image with the first `changed` pixels white.
    fn image(changed: u32) -> RgbaImage {
        RgbaImage::from_fn(
            20,
            10,
            |x, y| {
                if y * 20 + x < changed { WHITE } else { GREY }
            },
        )
    }

    /// A directory of its own under the system's temporary directory.
    fn scratch(test: &str) -> PathBuf {
        let dir =
            env::temp_dir().join(format!("flaxative-ui-golden-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        dir
    }

    fn panic_message(run: impl FnOnce() + std::panic::UnwindSafe) -> String {
        let payload = std::panic::catch_unwind(run).expect_err("the assertion fails");
        payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .expect("a panic message")
    }

    #[test]
    fn identical_images_do_not_differ() {
        let diff = diff(&image(0), &image(0)).expect("same size");
        assert_eq!(
            diff,
            Diff {
                differing: 0,
                total: 200
            }
        );
        assert!(diff.within(0.0));
    }

    #[test]
    fn differing_pixels_are_counted_as_a_percentage() {
        let diff = diff(&image(0), &image(3)).expect("same size");
        assert_eq!(diff.differing, 3);
        assert!((diff.percent() - 1.5).abs() < 1e-4);
        assert!(diff.within(1.5));
        assert!(!diff.within(DEFAULT_TOLERANCE));
    }

    #[test]
    fn a_channel_within_the_channel_tolerance_is_the_same_pixel() {
        let golden = image(0);
        let mut close = golden.clone();
        close.put_pixel(0, 0, Rgba([40 + CHANNEL_TOLERANCE, 40, 40, 255]));
        assert_eq!(diff(&golden, &close).expect("same size").differing, 0);
        let mut off = golden.clone();
        off.put_pixel(0, 0, Rgba([40, 40 - CHANNEL_TOLERANCE - 1, 40, 255]));
        assert_eq!(diff(&golden, &off).expect("same size").differing, 1);
    }

    #[test]
    fn images_of_another_size_are_a_mismatch() {
        let other = RgbaImage::from_pixel(10, 20, GREY);
        assert_eq!(
            diff(&image(0), &other),
            Err(SizeMismatch {
                golden: (20, 10),
                image: (10, 20)
            })
        );
    }

    #[test]
    fn highlight_marks_exactly_the_differing_pixels() {
        let marked = highlight(&image(0), &image(2));
        let red = marked
            .pixels()
            .filter(|pixel| **pixel == Rgba([255, 0, 0, 255]))
            .count();
        assert_eq!(red, 2);
        assert_eq!(*marked.get_pixel(5, 5), Rgba([13, 13, 13, 255]));
    }

    #[test]
    fn update_writes_the_golden_and_the_same_image_then_matches() {
        let dir = scratch("update");
        assert_matches_golden_in(&dir, "frame", &image(0), DEFAULT_TOLERANCE, true);
        assert!(dir.join("frame.png").is_file());
        assert_matches_golden_in(&dir, "frame", &image(0), DEFAULT_TOLERANCE, false);
        // One pixel of 200 is 0.5 %: still within the tolerance.
        assert_matches_golden_in(&dir, "frame", &image(1), DEFAULT_TOLERANCE, false);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_golden_says_how_to_create_it() {
        let dir = scratch("missing");
        let message = panic_message(|| {
            assert_matches_golden_in(&dir, "absent", &image(0), DEFAULT_TOLERANCE, false);
        });
        assert!(message.contains("absent.png"), "{message}");
        assert!(message.contains("UPDATE_GOLDEN=1"), "{message}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn too_many_differing_pixels_fail_with_the_numbers() {
        let dir = scratch("differ");
        assert_matches_golden_in(&dir, "frame", &image(0), DEFAULT_TOLERANCE, true);
        let message = panic_message(|| {
            assert_matches_golden_in(&dir, "frame", &image(2), DEFAULT_TOLERANCE, false);
        });
        assert!(message.contains("2 of 200 pixels (1.00 %)"), "{message}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn another_size_fails_instead_of_comparing() {
        let dir = scratch("size");
        assert_matches_golden_in(&dir, "frame", &image(0), DEFAULT_TOLERANCE, true);
        let other = RgbaImage::from_pixel(10, 20, GREY);
        let message = panic_message(|| {
            assert_matches_golden_in(&dir, "frame", &other, DEFAULT_TOLERANCE, false);
        });
        assert!(message.contains("10x20"), "{message}");
        assert!(message.contains("20x10"), "{message}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
