//! `cargo xtask i18n extract`: every message marked in non-test code of `crates/` and `apps/`
//! (`msg!("…")`, `msg!(ctx: "…", "…")`, and the literal message of `tf!`) into
//! `crates/flaxative-i18n/locales/source.pot`, sorted by source then context, each entry with
//! the files that mark it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use anyhow::{Context as _, Result, bail};

use super::{Key, LOCALES_DIR, packages, po_entry, po_header, scan_package};

/// The messages of the tree at `root`, each with the files that mark it.
pub(super) fn messages(root: &Path) -> Result<BTreeMap<Key, BTreeSet<String>>> {
    let mut messages: BTreeMap<Key, BTreeSet<String>> = BTreeMap::new();
    let mut errors = Vec::new();
    for package in packages(root)? {
        for file in scan_package(root, &package)? {
            for error in &file.scan.errors {
                errors.push(format!("{}: {error}", file.path));
            }
            for marked in &file.scan.marked {
                messages
                    .entry((marked.context.clone(), marked.source.clone()))
                    .or_default()
                    .insert(file.path.clone());
            }
        }
    }
    if !errors.is_empty() {
        bail!(
            "marks the extractor cannot read:\n  {}",
            errors.join("\n  ")
        );
    }
    Ok(messages)
}

pub(super) fn run(root: &Path) -> Result<()> {
    let messages = messages(root)?;
    // Sorted by source, then context (none first), as `BTreeMap` would sort (source, context).
    let mut sorted: Vec<(&Key, &BTreeSet<String>)> = messages.iter().collect();
    sorted.sort_by(|(a, _), (b, _)| (&a.1, &a.0).cmp(&(&b.1, &b.0)));
    let mut out = po_header(&[("X-Generator", "cargo xtask i18n extract")]);
    for ((context, source), files) in sorted {
        for file in files {
            out.push_str(&format!("#: {file}\n"));
        }
        po_entry(&mut out, context.as_deref(), source, "");
    }
    let path = root.join(LOCALES_DIR).join("source.pot");
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    fs::write(&path, out.trim_end().to_owned() + "\n")
        .with_context(|| format!("write {}", path.display()))?;
    eprintln!(
        "    {} messages ({} with a context) in {}/source.pot",
        messages.len(),
        messages
            .keys()
            .filter(|(context, _)| context.is_some())
            .count(),
        LOCALES_DIR
    );
    Ok(())
}
