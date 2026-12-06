//! The real clipboard and file dialog of the desktop this runs on. Only with
//! `FLUXER_DESKTOP_TESTS=1` (a desktop session; not part of `cargo xtask ci`):
//!
//! ```text
//! FLUXER_DESKTOP_TESTS=1 cargo test -p flaxative-platform --test desktop_real -- --nocapture --test-threads 1
//! ```
//!
//! `pick_and_paste_round_trip` opens the system's open dialog: pick any PNG or JPEG image
//! within two minutes (it then goes to the clipboard and is pasted back), or cancel it to
//! test the clipboard with a generated image only.

use std::io::Cursor;
use std::time::Duration;

use flaxative_platform::clipboard::ArboardClipboard;
use flaxative_platform::dialogs::RfdDialogs;
use flaxative_ui::files::{ClipboardImages, Dialogs};
use image::{ImageFormat, Rgba, RgbaImage};

fn enabled() -> bool {
    std::env::var_os("FLUXER_DESKTOP_TESTS").is_some_and(|value| value == "1")
}

fn png(image: &RgbaImage) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image
        .write_to(&mut bytes, ImageFormat::Png)
        .expect("encode png");
    bytes.into_inner()
}

fn pixels(png: &[u8]) -> RgbaImage {
    image::load_from_memory(png)
        .expect("the clipboard gave an image")
        .into_rgba8()
}

/// Writes `image` to the clipboard and reads it back, pixel for pixel.
async fn round_trip(clipboard: &ArboardClipboard, image: &RgbaImage) {
    clipboard
        .write_image(png(image))
        .await
        .expect("write the image to the clipboard");
    let pasted = clipboard
        .read_image()
        .await
        .expect("an image on the clipboard");
    assert_eq!(
        pixels(&pasted),
        *image,
        "the pasted image is the copied one"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn clipboard_image_round_trip() {
    if !enabled() {
        eprintln!("skipped: set FLUXER_DESKTOP_TESTS=1 to use the real clipboard");
        return;
    }
    let clipboard = ArboardClipboard::new();
    #[allow(clippy::cast_possible_truncation)]
    let image = RgbaImage::from_fn(37, 23, |x, y| {
        Rgba([(x * 6) as u8, (y * 11) as u8, 90, 255])
    });
    round_trip(&clipboard, &image).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pick_and_paste_round_trip() {
    if !enabled() {
        eprintln!("skipped: set FLUXER_DESKTOP_TESTS=1 to use the real file dialog");
        return;
    }
    let dialogs = RfdDialogs::new();
    let picked = tokio::time::timeout(Duration::from_secs(120), dialogs.pick_files(false))
        .await
        .unwrap_or_default();
    let clipboard = ArboardClipboard::new();
    let Some(file) = picked.first() else {
        eprintln!("no file picked: clipboard round trip with a generated image only");
        let image = RgbaImage::from_pixel(8, 8, Rgba([200, 30, 60, 255]));
        round_trip(&clipboard, &image).await;
        return;
    };
    assert!(picked.len() == 1, "one file at most without `multiple`");
    assert!(file.size > 0);
    eprintln!("picked a {} of {} bytes", file.content_type, file.size);
    let bytes = std::fs::read(&file.path).expect("read the picked file");
    assert_eq!(bytes.len() as u64, file.size);
    let image = image::load_from_memory(&bytes)
        .expect("pick an image")
        .into_rgba8();
    round_trip(&clipboard, &image).await;
}
