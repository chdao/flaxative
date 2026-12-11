//! Compiles the catalogues (spec §5.4): for each locale with a PO file, `locales/own/<code>.po`
//! then `locales/upstream/<code>.po` (the first translation wins, empty ones are dropped),
//! written as a zstd-compressed table into `OUT_DIR` and listed in `catalogues.rs`, which
//! `src/catalogue.rs` includes. A PO file that does not parse fails the build.
//!
//! Every translation is validated against its source (`src/message.rs`: it parses, and it has
//! the source's arguments and tags). One that fails is left out of the table, with a build
//! warning naming it, so that the English source is shown; `cargo xtask i18n check` reports
//! the same translations as errors. A translation from `own` that fails gives way to
//! `upstream`'s.

#[allow(dead_code)]
#[path = "src/po.rs"]
mod po;

#[allow(dead_code)]
#[path = "src/message.rs"]
mod message;

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::{env, fs};

/// zstd's level for the embedded tables: built once, read once per run.
const LEVEL: i32 = 19;

fn main() {
    let manifest = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let locales = manifest.join("locales");
    println!("cargo::rerun-if-changed=locales");
    println!("cargo::rerun-if-changed=src/po.rs");
    println!("cargo::rerun-if-changed=src/message.rs");

    let own = locales.join("own");
    let upstream = locales.join("upstream");
    let mut codes = BTreeSet::new();
    for dir in [&own, &upstream] {
        codes.extend(po_files(dir));
    }

    let mut list =
        String::from("/// The embedded tables by locale code (written by `build.rs`).\n");
    list.push_str("static TABLES: &[(&str, &[u8])] = &[\n");
    for code in &codes {
        let own_entries = entries(&own, "own", code);
        let upstream_entries = entries(&upstream, "upstream", code);
        let table = po::encode_table(&po::merge(&[&own_entries, &upstream_entries]));
        let compressed = zstd::bulk::compress(&table, LEVEL)
            .unwrap_or_else(|error| panic!("compress the catalogue of {code}: {error}"));
        let path = out.join(format!("{code}.catalogue.zst"));
        fs::write(&path, compressed)
            .unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
        let path = path.to_str().expect("OUT_DIR is UTF-8");
        writeln!(list, "    ({code:?}, include_bytes!({path:?})),").expect("write to a String");
    }
    list.push_str("];\n");
    let path = out.join("catalogues.rs");
    fs::write(&path, list).unwrap_or_else(|error| panic!("write {}: {error}", path.display()));
}

/// The locale codes of the `.po` files in `dir` (none when it does not exist).
fn po_files(dir: &Path) -> Vec<String> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    read.filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            name.strip_suffix(".po").map(str::to_owned)
        })
        .collect()
}

/// The valid entries of `<dir>/<code>.po` (none when it does not exist). A file that does not
/// parse fails the build; a translation that does not match its source is dropped with a
/// warning.
fn entries(dir: &Path, layer: &str, code: &str) -> Vec<po::Entry> {
    let Some(text) = read(dir, code) else {
        return Vec::new();
    };
    let entries =
        po::parse(&text).unwrap_or_else(|error| panic!("locales/{layer}/{code}.po: {error}"));
    entries
        .into_iter()
        .filter(|entry| {
            if entry.translation.is_empty() {
                return true;
            }
            let checked = message::parse(&entry.source).and_then(|source| {
                message::check(&source, &message::parse(&entry.translation)?)
            });
            match checked {
                Ok(()) => true,
                Err(error) => {
                    let context = entry
                        .context
                        .as_deref()
                        .map(|c| format!(" ({c})"))
                        .unwrap_or_default();
                    println!(
                        "cargo::warning=locales/{layer}/{code}.po: the translation of {:?}{context} is not used: {error}",
                        entry.source
                    );
                    false
                }
            }
        })
        .collect()
}

fn read(dir: &Path, code: &str) -> Option<String> {
    let path = dir.join(format!("{code}.po"));
    match fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => panic!("read {}: {error}", path.display()),
    }
}
