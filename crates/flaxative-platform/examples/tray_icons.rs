//! Writes the tray icon as the back ends draw it to PNG files, to look at offscreen (#1538):
//! the coloured icon and every monochrome glyph design ([`MonoGlyph`]) in white and black,
//! without and with the unread dot, at each size of [`icon::SIZES`], as `icon::render` draws
//! it (the Windows notification area) and as a Linux panel gets it (`tray::linux::linux_icon`,
//! with the monochrome margin).
//!
//! ```text
//! cargo run -p flaxative-platform --example tray_icons -- <out dir>
//! ```
//!
//! Files are `<render|linux>-<colored|white|black>[-<glyph>]-<plain|dot>-<size>.png`, the glyph
//! (`mark`, `outline`, `ring`) only for a monochrome icon. Nothing is shown on screen.

use std::path::{Path, PathBuf};

use flaxative_platform::tray::icon::{self, Appearance, MonoGlyph};
use image::RgbaImage;

fn main() {
    let Some(dir) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("usage: tray_icons <out dir>");
        std::process::exit(64);
    };
    if let Err(error) = std::fs::create_dir_all(&dir) {
        eprintln!("cannot create {}: {error}", dir.display());
        std::process::exit(1);
    }
    for (name, appearance) in [
        ("colored", Appearance::Colored),
        ("white", Appearance::White),
        ("black", Appearance::Black),
    ] {
        let glyphs: &[MonoGlyph] = if appearance == Appearance::Colored {
            &[icon::MONO_GLYPH]
        } else {
            &MonoGlyph::ALL
        };
        for &glyph in glyphs {
            let stem = if appearance == Appearance::Colored {
                name.to_owned()
            } else {
                format!("{name}-{}", format!("{glyph:?}").to_lowercase())
            };
            for (dot_name, dot) in [("plain", false), ("dot", true)] {
                for size in icon::SIZES {
                    let file = format!("{stem}-{dot_name}-{size}.png");
                    save(
                        &dir,
                        &format!("render-{file}"),
                        &icon::render_with(glyph, appearance, dot, size),
                    );
                    #[cfg(all(unix, not(target_os = "macos")))]
                    save(
                        &dir,
                        &format!("linux-{file}"),
                        &flaxative_platform::tray::linux::linux_icon_with(
                            glyph, appearance, dot, size,
                        ),
                    );
                }
            }
        }
    }
    println!("written to {}", dir.display());
}

fn save(dir: &Path, file: &str, image: &RgbaImage) {
    let path = dir.join(file);
    if let Err(error) = image.save(&path) {
        eprintln!("cannot write {}: {error}", path.display());
        std::process::exit(1);
    }
}
