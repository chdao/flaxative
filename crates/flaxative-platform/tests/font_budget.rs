//! How long the font rules take on real fonts (hostile-server review, finding 2: every glyph is
//! rasterised at every size the client draws, inside `VALIDATION_BUDGET`). Ignored: it needs
//! fonts from the machine it runs on, named in `FLUXER_FONT_BUDGET_FONTS` (paths separated by
//! `:`), and prints what it measures:
//!
//! ```text
//! FLUXER_FONT_BUDGET_FONTS=/path/a.ttf:/path/b.otf \
//!   cargo test -p flaxative-platform --test font_budget -- --ignored --nocapture
//! ```

use std::time::Instant;

use flaxative_platform::cosmetic_fonts::{self, RASTER_SCALES, VALIDATION_BUDGET};

#[test]
#[ignore = "measures fonts named in FLUXER_FONT_BUDGET_FONTS"]
fn validation_time_of_real_fonts() {
    let Ok(list) = std::env::var("FLUXER_FONT_BUDGET_FONTS") else {
        eprintln!("FLUXER_FONT_BUDGET_FONTS is not set: nothing measured");
        return;
    };
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    println!(
        "profile {profile}, budget {} ms, {} scales",
        VALIDATION_BUDGET.as_millis(),
        RASTER_SCALES.len()
    );
    println!(
        "{:>9} {:>7} {:>10}  verdict  font",
        "bytes", "glyphs", "validate"
    );
    for path in list.split(':').filter(|path| !path.is_empty()) {
        let Ok(bytes) = std::fs::read(path) else {
            println!("unreadable: {path}");
            continue;
        };
        let glyphs = ttf_parser::Face::parse(&bytes, 0).map_or(0, |face| face.number_of_glyphs());
        let started = Instant::now();
        let verdict = cosmetic_fonts::validate_any_family(&bytes);
        let took = started.elapsed();
        let name = std::path::Path::new(path)
            .file_name()
            .map_or_else(|| path.into(), |name| name.to_string_lossy());
        let verdict = match verdict {
            Ok(_) => "ok".to_owned(),
            Err(refusal) => refusal.code().to_owned(),
        };
        println!(
            "{:>9} {glyphs:>7} {:>7} ms  {verdict}  {name}",
            bytes.len(),
            took.as_millis(),
        );
    }
}
