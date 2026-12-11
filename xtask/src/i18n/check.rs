//! `cargo xtask i18n check` (spec §10):
//!
//! - **(a) the source ratchet.** Per file of the packages that show text
//!   ([`super::RATCHET_PACKAGES`]), the text-like string literals of non-test code outside
//!   `msg!`/`tf!`, comments, logs, asserts, panics, `.expect`, attributes and
//!   `tools/i18n/not-text.toml`, against `tools/i18n/unmigrated.toml`. A count above the
//!   recorded one, or a file not recorded that has one, fails; so does a count below it, until
//!   `--update` records it, so the record only goes down.
//! - **(b)** `set_language` called outside `apps/flaxative` (spec §5.2), tests included; the
//!   text ledger's pseudo mode (`flaxative-ui`'s `testing/ledger.rs`) is the one exception.
//! - **(c)** every vendored translation (`locales/{own,upstream}/<locale>.po`) parses and has
//!   its source's arguments and tags (`flaxative_i18n::validate`). `build.rs` only warns and
//!   drops such a translation; here it is an error.
//! - **(d)** every entry of `not-text.toml` still names a file and a literal that exist.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use anyhow::{Context as _, Result, bail};
use flaxative_i18n::po;

use super::{
    LANGUAGE_SETTER, LANGUAGE_SETTER_EXCEPTIONS, LOCALES_DIR, RATCHET_PACKAGES, Scanned,
    all_rust_files, packages, relative, scan, scan_package,
};

/// The ratchet's record, from the root.
pub(super) const UNMIGRATED: &str = "tools/i18n/unmigrated.toml";
/// The literals that are not shown to the user, from the root.
pub(super) const NOT_TEXT: &str = "tools/i18n/not-text.toml";
/// The key of `not-text.toml` that covers a whole file.
const WHOLE_FILE: &str = "*";

const UNMIGRATED_HEADER: &str = "\
# The source ratchet (i18n plan, Task 3; spec §10): per file, the number of text-like string
# literals in non-test code that are neither marked (`msg!`, `tf!`) nor listed in
# `not-text.toml`. Counts only go down; a migration task ends with its files gone from here.
# Written by `cargo xtask i18n check --update`; checked by `cargo xtask i18n check`.
";

pub(super) fn run(root: &Path, update: bool, list: Option<&str>) -> Result<()> {
    let mut problems = Vec::new();

    let scanned = ratchet_files(root)?;
    let not_text = load_not_text(root)?;
    check_not_text(root, &scanned, &not_text, &mut problems);
    let counts = unmarked(&scanned, &not_text);
    if let Some(prefix) = list {
        for (file, literals) in counts.iter().filter(|(file, _)| file.starts_with(prefix)) {
            println!("{file}");
            for literal in literals {
                println!("  {}: {:?}", literal.line, literal.value);
            }
        }
    }
    ratchet(root, &counts, update, &mut problems)?;
    set_language_calls(root, &mut problems)?;
    catalogues(root, &mut problems)?;

    print_totals(&counts);
    if !problems.is_empty() {
        bail!(
            "{} problem(s):\n  {}",
            problems.len(),
            problems.join("\n  ").replace('\n', "\n  ")
        );
    }
    Ok(())
}

/// The scanned non-test files of the ratchet's packages.
fn ratchet_files(root: &Path) -> Result<Vec<Scanned>> {
    let mut files = Vec::new();
    for package in RATCHET_PACKAGES {
        files.extend(scan_package(root, package)?);
    }
    Ok(files)
}

/// `not-text.toml`: per file, literal (or `*`) → reason.
type NotText = BTreeMap<String, BTreeMap<String, String>>;

fn load_not_text(root: &Path) -> Result<NotText> {
    let path = root.join(NOT_TEXT);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(NotText::new()),
        Err(error) => return Err(error).with_context(|| format!("read {NOT_TEXT}")),
    };
    let table: toml::Table = text.parse().with_context(|| format!("parse {NOT_TEXT}"))?;
    let mut out = NotText::new();
    for (file, entries) in table {
        let toml::Value::Table(entries) = entries else {
            bail!("{NOT_TEXT}: `{file}` must be a table of literal = \"reason\"");
        };
        let mut literals = BTreeMap::new();
        for (literal, reason) in entries {
            let toml::Value::String(reason) = reason else {
                bail!("{NOT_TEXT}: [{file:?}] {literal:?} must have a reason (a string)");
            };
            literals.insert(literal, reason);
        }
        out.insert(file, literals);
    }
    Ok(out)
}

/// (d): every entry names a scanned file and, unless it is `*`, a text-like literal of it;
/// every reason is one word.
fn check_not_text(
    root: &Path,
    scanned: &[Scanned],
    not_text: &NotText,
    problems: &mut Vec<String>,
) {
    let by_path: BTreeMap<&str, &Scanned> = scanned
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect();
    for (file, literals) in not_text {
        let Some(scanned) = by_path.get(file.as_str()) else {
            let why = if root.join(file).is_file() {
                "is not non-test code of a package the ratchet covers"
            } else {
                "does not exist"
            };
            problems.push(format!("{NOT_TEXT}: [{file:?}] {why}"));
            continue;
        };
        let present: BTreeSet<&str> = scanned
            .scan
            .literals
            .iter()
            .map(|literal| literal.value.as_str())
            .collect();
        for (literal, reason) in literals {
            if reason.is_empty() || reason.contains(char::is_whitespace) {
                problems.push(format!(
                    "{NOT_TEXT}: [{file:?}] {literal:?}: the reason must be one word, not {reason:?}"
                ));
            }
            if literal != WHOLE_FILE && !present.contains(literal.as_str()) {
                problems.push(format!(
                    "{NOT_TEXT}: [{file:?}] {literal:?} is no longer an unmarked literal of the file; remove the entry"
                ));
            }
        }
    }
}

/// Per file, the unmarked literals the ratchet counts (files without any left out).
fn unmarked<'a>(
    scanned: &'a [Scanned],
    not_text: &NotText,
) -> BTreeMap<String, Vec<&'a scan::Literal>> {
    let mut out = BTreeMap::new();
    for file in scanned {
        let listed = not_text.get(&file.path);
        if listed.is_some_and(|literals| literals.contains_key(WHOLE_FILE)) {
            continue;
        }
        let literals: Vec<&scan::Literal> = file
            .scan
            .literals
            .iter()
            .filter(|literal| !listed.is_some_and(|l| l.contains_key(&literal.value)))
            .collect();
        if !literals.is_empty() {
            out.insert(file.path.clone(), literals);
        }
    }
    out
}

/// (a): the counts against `unmigrated.toml`, or written to it with `update`.
fn ratchet(
    root: &Path,
    counts: &BTreeMap<String, Vec<&scan::Literal>>,
    update: bool,
    problems: &mut Vec<String>,
) -> Result<()> {
    let path = root.join(UNMIGRATED);
    let recorded = match fs::read_to_string(&path) {
        Ok(text) => Some(parse_unmigrated(&text)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error).with_context(|| format!("read {UNMIGRATED}")),
    };
    let Some(recorded) = recorded else {
        if update {
            return write_unmigrated(root, counts);
        }
        problems.push(format!(
            "{UNMIGRATED} does not exist; `cargo xtask i18n check --update` writes it"
        ));
        return Ok(());
    };
    let mut rose = false;
    let mut fell = Vec::new();
    for (file, literals) in counts {
        let now = literals.len() as u64;
        match recorded.get(file) {
            Some(&was) if now <= was => {
                if now < was {
                    fell.push(format!("{file}: {was} → {now}"));
                }
            }
            was => {
                rose = true;
                let mut message = match was {
                    Some(was) => format!(
                        "{file}: {now} unmarked text-like literals, {was} recorded in {UNMIGRATED}; mark them with `msg!` (and display them with `t`), or list what is not shown to the user in {NOT_TEXT}:"
                    ),
                    None => format!(
                        "{file}: {now} unmarked text-like literals in a file without any recorded; mark them with `msg!` (and display them with `t`), or list what is not shown to the user in {NOT_TEXT}:"
                    ),
                };
                for literal in literals {
                    let _ = write!(message, "\n  line {}: {:?}", literal.line, literal.value);
                }
                problems.push(message);
            }
        }
    }
    for (file, was) in &recorded {
        if !counts.contains_key(file) {
            fell.push(format!("{file}: {was} → 0"));
        }
    }
    if update {
        if !rose {
            write_unmigrated(root, counts)?;
        }
    } else if !fell.is_empty() {
        problems.push(format!(
            "fewer unmarked literals than {UNMIGRATED} records; record them with `cargo xtask i18n check --update`:\n  {}",
            fell.join("\n  ")
        ));
    }
    Ok(())
}

fn parse_unmigrated(text: &str) -> Result<BTreeMap<String, u64>> {
    let table: toml::Table = text
        .parse()
        .with_context(|| format!("parse {UNMIGRATED}"))?;
    table
        .into_iter()
        .map(|(file, count)| match count {
            toml::Value::Integer(n) if n > 0 => Ok((file, n.unsigned_abs())),
            other => bail!("{UNMIGRATED}: {file:?} = {other} is not a positive count"),
        })
        .collect()
}

fn write_unmigrated(root: &Path, counts: &BTreeMap<String, Vec<&scan::Literal>>) -> Result<()> {
    let mut out = String::from(UNMIGRATED_HEADER);
    if !counts.is_empty() {
        out.push('\n');
    }
    for (file, literals) in counts {
        let _ = writeln!(out, "{} = {}", toml_key(file), literals.len());
    }
    let path = root.join(UNMIGRATED);
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    fs::write(&path, out).with_context(|| format!("write {UNMIGRATED}"))?;
    eprintln!("    wrote {UNMIGRATED}");
    Ok(())
}

/// A quoted TOML key.
fn toml_key(key: &str) -> String {
    toml::Value::String(key.to_owned()).to_string()
}

/// (b): no call of `set_language` outside `apps/flaxative`.
fn set_language_calls(root: &Path, problems: &mut Vec<String>) -> Result<()> {
    for package in packages(root)? {
        if package == LANGUAGE_SETTER {
            continue;
        }
        for file in all_rust_files(root, &package)? {
            let text =
                fs::read_to_string(&file).with_context(|| format!("read {}", file.display()))?;
            let rel = relative(root, &file);
            if LANGUAGE_SETTER_EXCEPTIONS.contains(&rel.as_str()) {
                continue;
            }
            let scan = scan::scan(&text).map_err(|error| anyhow::anyhow!("{rel}: {error}"))?;
            for line in scan.set_language_calls {
                problems.push(format!(
                    "{rel}:{line}: `set_language` is called outside {LANGUAGE_SETTER}; only the app sets the process language (tests use `with_language`)"
                ));
            }
        }
    }
    Ok(())
}

/// (c): every PO file of `own/` and `upstream/` parses, names a locale, and its translations
/// pass `flaxative_i18n::validate`; `source.pot` parses.
fn catalogues(root: &Path, problems: &mut Vec<String>) -> Result<()> {
    let locales = root.join(LOCALES_DIR);
    let pot = locales.join("source.pot");
    if let Ok(text) = fs::read_to_string(&pot)
        && let Err(error) = po::parse(&text)
    {
        problems.push(format!("{LOCALES_DIR}/source.pot: {error}"));
    }
    for layer in ["own", "upstream"] {
        let dir = locales.join(layer);
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<_> = read
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "po"))
            .collect();
        files.sort();
        for path in files {
            let code = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default();
            let name = format!("{LOCALES_DIR}/{layer}/{code}.po");
            if flaxative_i18n::find_locale(&code).is_none() || code == flaxative_i18n::SOURCE {
                problems.push(format!(
                    "{name}: `{code}` is not a locale that is translated"
                ));
                continue;
            }
            let text = fs::read_to_string(&path).with_context(|| format!("read {name}"))?;
            let entries = match po::parse(&text) {
                Ok(entries) => entries,
                Err(error) => {
                    problems.push(format!("{name}: {error}"));
                    continue;
                }
            };
            for entry in entries {
                if entry.translation.is_empty() {
                    continue;
                }
                if let Err(error) =
                    flaxative_i18n::validate(&entry.source, &entry.translation, &code)
                {
                    let context = entry
                        .context
                        .as_deref()
                        .map(|context| format!(" ({context})"))
                        .unwrap_or_default();
                    problems.push(format!(
                        "{name}: the translation of {:?}{context} is not valid: {error}",
                        entry.source
                    ));
                }
            }
        }
    }
    Ok(())
}

/// The ratchet's totals per package.
fn print_totals(counts: &BTreeMap<String, Vec<&scan::Literal>>) {
    for package in RATCHET_PACKAGES {
        let prefix = format!("{package}/");
        let (files, literals) = counts
            .iter()
            .filter(|(file, _)| file.starts_with(&prefix))
            .fold((0, 0), |(files, literals), (_, found)| {
                (files + 1, literals + found.len())
            });
        eprintln!("    {package}: {literals} unmarked literals in {files} files");
    }
}
