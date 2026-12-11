//! `cargo xtask i18n`: the interface language's catalogues and checks (i18n plan, Task 3;
//! spec §5.4, §10).
//!
//! - `extract` writes `crates/flaxative-i18n/locales/source.pot` from the `msg!` and `tf!`
//!   marks of non-test code ([`extract`]).
//! - `sync --from <fork>` copies the original's translations of those messages into
//!   `locales/upstream/` ([`sync`]).
//! - `check` runs the source ratchet, the `set_language` rule, the catalogue validation and the
//!   `not-text.toml` check ([`check`]).
//! - `ledger` and `coverage` run `flaxative-ui`'s screenshot suite in text mode ([`suite`]).
//!
//! Every command takes `--root <dir>` (hidden; default the workspace root), which the tests
//! point at a fixture tree.

mod check;
mod extract;
mod scan;
mod suite;
mod sync;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result};
use clap::Subcommand;

/// Where the catalogues live, from the root.
const LOCALES_DIR: &str = "crates/flaxative-i18n/locales";
/// The packages whose code is held to the source ratchet: the ones that show text. The other
/// crates (protocol, media, servers for tests) hold no interface text.
const RATCHET_PACKAGES: [&str; 4] = [
    "crates/flaxative-core",
    "crates/flaxative-ui",
    "crates/flaxative-platform",
    "apps/flaxative",
];
/// The package that alone may set the process language (spec §5.2).
const LANGUAGE_SETTER: &str = "apps/flaxative";
/// The other files that may set it: the text ledger's pseudo mode makes the pseudo-locale the
/// language of the screenshot test process (i18n Task 4, Decision 4), a test-support module.
const LANGUAGE_SETTER_EXCEPTIONS: [&str; 1] = ["crates/flaxative-ui/src/testing/ledger.rs"];
/// Module names that hold test support, not interface code (`flaxative-ui`'s `testing`).
const TEST_SUPPORT_MODULES: [&str; 2] = ["testing", "test_support"];

#[derive(Subcommand, Clone, Debug)]
pub enum Action {
    /// Write `crates/flaxative-i18n/locales/source.pot` from the `msg!` and `tf!` marks of
    /// the non-test code of `crates/` and `apps/`.
    Extract,
    /// For each of the 43 non-source locales, copy the fork's translations of the messages in
    /// `source.pot` into `locales/upstream/<locale>.po`, and write the messages the fork does
    /// not have (the client's own) to `locales/own/TODO.pot`.
    Sync {
        /// The fork's checkout (the directory containing `fluxer_app/`).
        #[arg(long)]
        from: PathBuf,
        /// Read the catalogues at this commit of the checkout (`git show`) instead of its
        /// working tree.
        #[arg(long)]
        rev: Option<String>,
    },
    /// The source ratchet (`tools/i18n/unmigrated.toml`), `set_language` outside
    /// `apps/flaxative`, every vendored translation against its source, and every entry of
    /// `tools/i18n/not-text.toml` still in use.
    Check {
        /// Record the current counts in `unmigrated.toml` (a count may only go down; without
        /// the file, write it from scratch).
        #[arg(long)]
        update: bool,
        /// Also print every literal the ratchet counts, by file, in the files whose path
        /// starts with this (all of them without a value).
        #[arg(long, value_name = "PREFIX", num_args = 0..=1, default_missing_value = "")]
        list: Option<String>,
    },
    /// Run the screenshot suite in text mode against `fixtures/golden-text/`.
    Ledger,
    /// Run the screenshot suite under the pseudo-locale and list the texts that are a message
    /// of `source.pot` shown without `t`.
    Coverage {
        /// Read the pseudo-locale texts from this directory instead of running the suite.
        #[arg(long)]
        texts: Option<PathBuf>,
        /// Only the scenes whose name starts with one of these.
        #[arg(last = true)]
        prefixes: Vec<String>,
    },
}

/// Runs `action` on the tree at `root`; `cargo` makes a `cargo` command for the suite.
pub fn run(root: &Path, action: Action, cargo: &dyn Fn() -> Command) -> Result<()> {
    match action {
        Action::Extract => extract::run(root),
        Action::Sync { from, rev } => sync::run(root, &from, rev.as_deref()),
        Action::Check { update, list } => check::run(root, update, list.as_deref()),
        Action::Ledger => suite::ledger(root, cargo),
        Action::Coverage { texts, prefixes } => {
            suite::coverage(root, texts.as_deref(), &prefixes, cargo)
        }
    }
}

/// `ci`'s step: `check`.
pub fn ci_check(root: &Path) -> Result<()> {
    check::run(root, false, None)
}

/// `ci`'s step: `ledger`, skipped until the text ledger exists (`fixtures/golden-text/`,
/// i18n Task 4), and off Linux: the ledger is recorded on Linux, and the settings scenes show
/// each platform's own texts (Windows' overlay and desktop options), so another platform's
/// frames differ by design.
pub fn ci_ledger(root: &Path, cargo: &dyn Fn() -> Command) -> Result<()> {
    if !cfg!(target_os = "linux") {
        eprintln!("    skipped (the text ledger is recorded on Linux)");
        return Ok(());
    }
    if !root.join(suite::GOLDEN_TEXT_DIR).is_dir() {
        eprintln!(
            "    skipped ({} does not exist yet)",
            suite::GOLDEN_TEXT_DIR
        );
        return Ok(());
    }
    suite::ledger(root, cargo)
}

/// One non-test Rust file of a package and what [`scan::scan`] found in it.
struct Scanned {
    /// From the root, with `/`.
    path: String,
    scan: scan::FileScan,
}

/// The packages under `crates/` and `apps/`, from the root, sorted.
fn packages(root: &Path) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for parent in ["crates", "apps"] {
        let dir = root.join(parent);
        if !dir.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&dir).with_context(|| format!("read {}", dir.display()))? {
            let entry = entry?;
            if entry.path().join("Cargo.toml").is_file() || entry.path().join("src").is_dir() {
                found.push(format!("{parent}/{}", entry.file_name().to_string_lossy()));
            }
        }
    }
    found.sort();
    Ok(found)
}

/// The non-test Rust files of `package` (its `src/`, without test modules declared
/// `#[cfg(test)] mod name;` and without test-support modules), scanned.
fn scan_package(root: &Path, package: &str) -> Result<Vec<Scanned>> {
    let src = root.join(package).join("src");
    let mut files = Vec::new();
    rust_files(&src, &mut files)?;
    files.sort();
    let mut scanned = Vec::new();
    let mut excluded: BTreeSet<PathBuf> = BTreeSet::new();
    for file in &files {
        let text = fs::read_to_string(file).with_context(|| format!("read {}", file.display()))?;
        let rel = relative(root, file);
        let scan = scan::scan(&text).map_err(|error| anyhow::anyhow!("{rel}: {error}"))?;
        let dir = module_dir(file);
        for name in &scan.test_modules {
            excluded.insert(dir.join(format!("{name}.rs")));
            excluded.insert(dir.join(name));
        }
        for name in TEST_SUPPORT_MODULES {
            excluded.insert(dir.join(format!("{name}.rs")));
            excluded.insert(dir.join(name));
        }
        scanned.push((file.clone(), Scanned { path: rel, scan }));
    }
    Ok(scanned
        .into_iter()
        .filter(|(file, _)| !excluded.iter().any(|ex| file.starts_with(ex)))
        .map(|(_, scanned)| scanned)
        .collect())
}

/// The directory a file's child modules live in: its own for `lib.rs`, `main.rs` and
/// `mod.rs`, else `<dir>/<stem>/`.
fn module_dir(file: &Path) -> PathBuf {
    let parent = file.parent().unwrap_or(Path::new(""));
    match file.file_name().and_then(|name| name.to_str()) {
        Some("lib.rs" | "main.rs" | "mod.rs") => parent.to_path_buf(),
        _ => parent.join(file.file_stem().unwrap_or_default()),
    }
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            rust_files(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// Every Rust file of `dir`, tests included (for the `set_language` rule).
fn all_rust_files(root: &Path, package: &str) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    rust_files(&root.join(package), &mut files)?;
    files.sort();
    Ok(files)
}

/// `file` from `root`, with `/`.
fn relative(root: &Path, file: &Path) -> String {
    let rel = file.strip_prefix(root).unwrap_or(file);
    rel.components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// A PO string: quoted, with gettext's escapes.
fn po_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// A PO entry's lines (`msgctxt`, `msgid`, `msgstr`), ending in a blank line.
fn po_entry(out: &mut String, context: Option<&str>, source: &str, translation: &str) {
    if let Some(context) = context {
        out.push_str(&format!("msgctxt {}\n", po_quote(context)));
    }
    out.push_str(&format!("msgid {}\n", po_quote(source)));
    out.push_str(&format!("msgstr {}\n\n", po_quote(translation)));
}

/// A PO header with these extra fields (`Name: value`).
fn po_header(fields: &[(&str, &str)]) -> String {
    let mut out = String::from("msgid \"\"\nmsgstr \"\"\n");
    out.push_str("\"Content-Type: text/plain; charset=UTF-8\\n\"\n");
    out.push_str("\"Content-Transfer-Encoding: 8bit\\n\"\n");
    for (name, value) in fields {
        out.push_str(&po_quote(&format!("{name}: {value}\n")));
        out.push('\n');
    }
    out.push('\n');
    out
}

/// A (context, source) pair, the identity of a message.
type Key = (Option<String>, String);
