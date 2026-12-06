//! Compiles the code-block grammars into one syntax dump (Daily use 10, #293).
//!
//! Syntect's default syntaxes cover 20 of the 30 languages the original highlights; the other
//! ten are Sublime syntaxes vendored in `assets/syntaxes/` (sources and licences in its
//! `README.md`). Linking them with the defaults here, once, means the application reads one
//! ready dump on first use (`widgets::rich_text::highlight`) instead of parsing YAML and
//! linking contexts at run time, and a grammar that fails to load fails the build, not a chat.
//!
//! It also lists the bundled flag set (`assets/flags/set/<CODE>.svgz`, flag banners #1528)
//! as one sorted table of `include_bytes!`, so adding or removing a file needs no code change.

use std::path::Path;

use syntect::dumps::dump_to_uncompressed_file;
use syntect::parsing::SyntaxSet;

fn main() {
    let manifest = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
    let out = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let syntaxes = Path::new(&manifest).join("assets").join("syntaxes");
    println!("cargo::rerun-if-changed=assets/syntaxes");
    println!("cargo::rerun-if-changed=build.rs");

    let mut builder = SyntaxSet::load_defaults_newlines().into_builder();
    builder
        .add_from_folder(&syntaxes, true)
        .unwrap_or_else(|error| panic!("a vendored grammar in {}: {error}", syntaxes.display()));
    let set = builder.build();
    dump_to_uncompressed_file(&set, Path::new(&out).join("syntaxes.packdump"))
        .expect("writing the syntax dump");

    flag_set(Path::new(&manifest), Path::new(&out));
}

/// Writes `flag_set.rs`: `FLAG_SET`, the bundled flags as (code, gzip-compressed SVG), sorted
/// by code.
fn flag_set(manifest: &Path, out: &Path) {
    println!("cargo::rerun-if-changed=assets/flags/set");
    let folder = manifest.join("assets").join("flags").join("set");
    let mut codes: Vec<String> = std::fs::read_dir(&folder)
        .unwrap_or_else(|error| panic!("the flag set in {}: {error}", folder.display()))
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            name.strip_suffix(".svgz").map(str::to_owned)
        })
        .collect();
    codes.sort();
    let mut table =
        String::from("/// The bundled flags (code, gzip-compressed SVG), sorted by code.\n");
    table.push_str("pub const FLAG_SET: &[(&str, &[u8])] = &[\n");
    for code in &codes {
        assert!(
            code.bytes().all(|b| b.is_ascii_uppercase() || b == b'-'),
            "a flag file named {code}.svgz"
        );
        table.push_str(&format!(
            "    (\"{code}\", include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/assets/flags/set/{code}.svgz\"))),\n"
        ));
    }
    table.push_str("];\n");
    std::fs::write(out.join("flag_set.rs"), table).expect("writing the flag set table");
}
