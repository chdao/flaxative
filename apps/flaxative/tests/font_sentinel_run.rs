//! The end of `main` for the name fonts' crash sentinel (hostile-server review, finding 2):
//! the application's cache keeps the sentinel, and only a window that ended without an error
//! counts the run as clean in it.

use std::sync::Arc;

use flaxative_platform::cosmetic_fonts::FontSentinel;
use flaxative_platform::{DEFAULT_MAX_MEM_BYTES, ImageCache};
use flaxative_ui::images::ImageLoader;

/// A cache directory whose sentinel says the last two runs did not end cleanly with one font.
fn cache_left_by_a_crash() -> (tempfile::TempDir, std::path::PathBuf, Arc<dyn ImageLoader>) {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join(FontSentinel::FILE_NAME);
    std::fs::write(&file, format!("{} 2\n", "ab".repeat(32))).expect("sentinel written");
    let images: Arc<dyn ImageLoader> =
        Arc::new(ImageCache::new(dir.path(), DEFAULT_MAX_MEM_BYTES).with_font_sentinel());
    assert!(
        file.exists(),
        "the quarantined font is kept in the file for this run"
    );
    (dir, file, images)
}

#[test]
fn a_window_that_ended_cleanly_counts_a_clean_run() {
    let (_dir, file, images) = cache_left_by_a_crash();
    flaxative::runtime::end_name_fonts_run(images.as_ref(), true);
    // The font stays held back (second re-check, should-fix 5): one clean run held back.
    let written = std::fs::read_to_string(&file).expect("kept");
    assert_eq!(written, format!("{} 2 1 0\n", "ab".repeat(32)));
}

#[test]
fn a_window_that_ended_with_an_error_keeps_the_sentinel() {
    let (_dir, file, images) = cache_left_by_a_crash();
    flaxative::runtime::end_name_fonts_run(images.as_ref(), false);
    let written = std::fs::read_to_string(&file).expect("kept");
    assert_eq!(written, format!("{} 2\n", "ab".repeat(32)), "unchanged");
}
