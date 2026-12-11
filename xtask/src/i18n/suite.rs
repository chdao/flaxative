//! `cargo xtask i18n ledger` and `coverage`: `flaxative-ui`'s screenshot suite in text mode
//! (i18n plan, Decision 4; the text mode is Task 4's).
//!
//! Both run `cargo test -p flaxative-ui --test screenshots -- --ignored --exact --skip <test>…`,
//! one `--skip` per key of `tools/i18n/ledger-skip.toml` (the tests that cannot run in text
//! mode; `crates/flaxative-ui/src/testing/ledger.rs`).
//!
//! - `ledger` runs the suite with `FLUXER_TEXT_LEDGER=1`: each scene's texts are compared,
//!   exactly, with `fixtures/golden-text/<scene>.txt`.
//! - `coverage [-- <prefix>…]` runs it with `FLUXER_TEXT_LEDGER=1`,
//!   `FLAXATIVE_I18N_PSEUDO=1` and `FLAXATIVE_I18N_PSEUDO_OUT=<target dir>/i18n-pseudo`, which
//!   make the pseudo-locale the language and write each scene's texts to
//!   `<target dir>/i18n-pseudo/<scene>.txt` (one text per line, escaped as in the ledger)
//!   instead of comparing them. A line that is a message of `source.pot` and is not wrapped
//!   in `⟦ ⟧` was marked but displayed without `t`: it is listed, and the command fails. The
//!   prefixes select the scenes' files afterwards (scene names are not test names).
//!   A message wrapped twice (`⟦⟦text⟧⟧`: translated, then translated again) is listed too.
//!   `tools/i18n/coverage-allow.toml` names the lines that are data equal to a message (a
//!   scene's channel named "Announcement", a language's own name), by scene or scene prefix.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, Result, bail, ensure};
use flaxative_i18n::po;

use super::LOCALES_DIR;

/// The text ledger's files, from the root.
pub(super) const GOLDEN_TEXT_DIR: &str = "fixtures/golden-text";
/// Where the pseudo-locale texts go, in the target directory.
const PSEUDO_DIR: &str = "i18n-pseudo";
const LEDGER_ENV: &str = "FLUXER_TEXT_LEDGER";
const PSEUDO_ENV: &str = "FLAXATIVE_I18N_PSEUDO";
const PSEUDO_OUT_ENV: &str = "FLAXATIVE_I18N_PSEUDO_OUT";
const UPDATE_ENV: &str = "UPDATE_TEXT_LEDGER";
/// The screenshot tests the text mode cannot run, from the root.
const SKIP_FILE: &str = "tools/i18n/ledger-skip.toml";
/// The coverage findings that are data, not untranslated text, from the root.
const ALLOW_FILE: &str = "tools/i18n/coverage-allow.toml";

/// The test functions of [`SKIP_FILE`] (`<test> = "<reason>"`), sorted; none without it.
pub(super) fn skipped(root: &Path) -> Result<Vec<String>> {
    let text = match fs::read_to_string(root.join(SKIP_FILE)) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("read {SKIP_FILE}")),
    };
    let table: toml::Table = text.parse().with_context(|| format!("parse {SKIP_FILE}"))?;
    table
        .into_iter()
        .map(|(test, reason)| match reason {
            toml::Value::String(_) => Ok(test),
            other => bail!("{SKIP_FILE}: {test} = {other} must be a reason (a string)"),
        })
        .collect()
}

/// The arguments after `--`: `--ignored --exact`, then `--skip <test>` for each skipped test.
pub(super) fn harness_args(skipped: &[String]) -> Vec<String> {
    let mut args = vec!["--ignored".to_owned(), "--exact".to_owned()];
    for test in skipped {
        args.push("--skip".to_owned());
        args.push(test.clone());
    }
    args
}

/// `cargo test -p flaxative-ui --test screenshots -- <harness_args>` in text mode.
fn suite(root: &Path, cargo: &dyn Fn() -> Command) -> Result<Command> {
    let mut cmd = cargo();
    cmd.current_dir(root)
        .args(["test", "-p", "flaxative-ui", "--test", "screenshots", "--"])
        .args(harness_args(&skipped(root)?))
        .env(LEDGER_ENV, "1")
        .env_remove(UPDATE_ENV);
    Ok(cmd)
}

fn run(mut cmd: Command) -> Result<()> {
    let display = format!("{cmd:?}");
    let status = cmd.status().with_context(|| format!("spawn {display}"))?;
    ensure!(status.success(), "{display} exited with {status}");
    Ok(())
}

pub(super) fn ledger(root: &Path, cargo: &dyn Fn() -> Command) -> Result<()> {
    let mut cmd = suite(root, cargo)?;
    cmd.env_remove(PSEUDO_ENV).env_remove(PSEUDO_OUT_ENV);
    run(cmd)
}

pub(super) fn coverage(
    root: &Path,
    texts: Option<&Path>,
    prefixes: &[String],
    cargo: &dyn Fn() -> Command,
) -> Result<()> {
    let dir = match texts {
        Some(dir) => dir.to_path_buf(),
        None => {
            let dir = target_dir(root, cargo)?.join(PSEUDO_DIR);
            if dir.exists() {
                fs::remove_dir_all(&dir).with_context(|| format!("clear {}", dir.display()))?;
            }
            let mut cmd = suite(root, cargo)?;
            cmd.env(PSEUDO_ENV, "1").env(PSEUDO_OUT_ENV, &dir);
            run(cmd)?;
            dir
        }
    };
    let findings = unwrapped(root, &dir, prefixes)?;
    for (scene, text) in &findings {
        println!("{scene}: {text:?}");
    }
    if !findings.is_empty() {
        bail!(
            "{} text(s) marked as messages are shown without `t` (above, by scene)",
            findings.len()
        );
    }
    eprintln!("    every message shown went through `t`");
    Ok(())
}

/// The target directory `cargo metadata` reports.
fn target_dir(root: &Path, cargo: &dyn Fn() -> Command) -> Result<PathBuf> {
    let output = cargo()
        .current_dir(root)
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .output()
        .context("run `cargo metadata`")?;
    ensure!(
        output.status.success(),
        "`cargo metadata` failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).context("parse `cargo metadata` output")?;
    metadata["target_directory"]
        .as_str()
        .map(PathBuf::from)
        .context("`cargo metadata` names no target directory")
}

/// (scene, text) for each line of the scenes' texts in `dir` that is a message of
/// `source.pot` and is not wrapped by the pseudo-locale.
fn unwrapped(root: &Path, dir: &Path, prefixes: &[String]) -> Result<Vec<(String, String)>> {
    let pot = root.join(LOCALES_DIR).join("source.pot");
    let text = fs::read_to_string(&pot).with_context(|| format!("read {}", pot.display()))?;
    let messages: BTreeSet<String> = po::parse(&text)
        .map_err(|error| anyhow::anyhow!("{}: {error}", pot.display()))?
        .into_iter()
        .map(|entry| entry.source)
        .collect();
    let mut scenes: Vec<(String, PathBuf)> = fs::read_dir(dir)
        .with_context(|| format!("read {}", dir.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter_map(|path| {
            let scene = path.file_name()?.to_str()?.strip_suffix(".txt")?.to_owned();
            Some((scene, path))
        })
        .filter(|(scene, _)| prefixes.is_empty() || prefixes.iter().any(|p| scene.starts_with(p)))
        .collect();
    scenes.sort();
    let allowed = allowed(root)?;
    let mut findings = Vec::new();
    for (scene, path) in scenes {
        let text = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
        for line in text.lines() {
            let shown = unescape(line);
            if messages.contains(shown.trim()) && !allowed.allows(&scene, shown.trim()) {
                findings.push((scene.clone(), shown.clone()));
            }
            for twice in wrapped_twice(&shown, &messages) {
                findings.push((scene.clone(), format!("translated twice: {twice}")));
            }
        }
    }
    Ok(findings)
}

/// The messages of `line` wrapped twice by the pseudo-locale (`⟦⟦text⟧⟧`, `text` a message of
/// `messages`): a text translated, then translated again. A message whose argument is
/// itself translated (`⟦⟦1 hour⟧ ahead of you⟧`) is not one.
fn wrapped_twice<'a>(line: &'a str, messages: &BTreeSet<String>) -> Vec<&'a str> {
    let mut found = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find("⟦⟦") {
        let inner = &rest[start + "⟦⟦".len()..];
        match inner.find("⟧⟧") {
            Some(end) if !inner[..end].contains(['⟦', '⟧']) => {
                if messages.contains(&inner[..end]) {
                    found.push(&inner[..end]);
                }
                rest = &inner[end + "⟧⟧".len()..];
            }
            _ => rest = inner,
        }
    }
    found
}

/// [`ALLOW_FILE`]: per scene (or scene prefix ending in `*`), the texts that are data equal
/// to a message, each with a one-word reason; the text `*` allows every line of the scene.
#[derive(Debug, Default)]
struct Allowed(Vec<(String, BTreeSet<String>)>);

impl Allowed {
    fn allows(&self, scene: &str, text: &str) -> bool {
        self.0.iter().any(|(key, texts)| {
            let matches = match key.strip_suffix('*') {
                Some(prefix) => scene.starts_with(prefix),
                None => scene == key,
            };
            matches && (texts.contains(text) || texts.contains("*"))
        })
    }
}

fn allowed(root: &Path) -> Result<Allowed> {
    let text = match fs::read_to_string(root.join(ALLOW_FILE)) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Allowed::default());
        }
        Err(error) => return Err(error).with_context(|| format!("read {ALLOW_FILE}")),
    };
    parse_allowed(&text)
}

fn parse_allowed(text: &str) -> Result<Allowed> {
    let table: toml::Table = text
        .parse()
        .with_context(|| format!("parse {ALLOW_FILE}"))?;
    let mut allowed = Vec::new();
    for (scene, texts) in table {
        let toml::Value::Table(texts) = texts else {
            bail!("{ALLOW_FILE}: [{scene:?}] must be a table of texts");
        };
        let mut set = BTreeSet::new();
        for (text, reason) in texts {
            match reason {
                toml::Value::String(reason)
                    if !reason.is_empty() && !reason.contains(char::is_whitespace) =>
                {
                    set.insert(text);
                }
                other => {
                    bail!("{ALLOW_FILE}: {scene:?} {text:?} = {other} must be a one-word reason")
                }
            }
        }
        allowed.push((scene, set));
    }
    Ok(Allowed(allowed))
}

/// A ledger line's text: `\n`, `\t`, `\r`, `\\` and `\u{…}` resolved (the escapes of
/// `flaxative_ui::testing::ledger::escape`).
fn unescape(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('u') => {
                let rest = chars.as_str();
                let code = rest
                    .strip_prefix('{')
                    .and_then(|rest| rest.split_once('}'))
                    .and_then(|(hex, _)| u32::from_str_radix(hex, 16).ok().map(|c| (hex.len(), c)));
                match code.and_then(|(len, c)| char::from_u32(c).map(|c| (len, c))) {
                    Some((len, c)) => {
                        out.push(c);
                        chars = rest[len + 2..].chars();
                    }
                    None => out.push('u'),
                }
            }
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unescape_reverses_the_ledger_escapes() {
        assert_eq!(
            unescape("a\\\\b\\nc\\td\\re\\u{7}f ⟦x⟧"),
            "a\\b\nc\td\re\u{7}f ⟦x⟧"
        );
        assert_eq!(unescape("bad \\u{zz}"), "bad u{zz}");
    }

    #[test]
    fn a_message_translated_twice_is_found() {
        let messages: BTreeSet<String> = ["Sounds", "{n} ahead of you", "1 hour"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert_eq!(wrapped_twice("⟦⟦Sounds⟧⟧", &messages), ["Sounds"]);
        assert_eq!(
            wrapped_twice("x ⟦⟦Sounds⟧⟧ ⟦⟦Sounds⟧⟧", &messages),
            ["Sounds", "Sounds"]
        );
        assert!(wrapped_twice("⟦⟦1 hour⟧ ahead of you⟧", &messages).is_empty());
        assert!(wrapped_twice("⟦Sounds⟧", &messages).is_empty());
        assert!(wrapped_twice("⟦⟦Not a message⟧⟧", &messages).is_empty());
    }

    #[test]
    fn allowed_texts_match_by_scene_or_prefix() {
        let allowed = parse_allowed(
            "[\"theme_swatch_*\"]\n\"Muted\" = \"data\"\n[forum_list]\n\"Announcement\" = \"data\"\n",
        )
        .expect("parses");
        assert!(allowed.allows("theme_swatch_dark", "Muted"));
        assert!(!allowed.allows("settings_sounds", "Muted"));
        assert!(allowed.allows("forum_list", "Announcement"));
        assert!(!allowed.allows("forum_list_reactions", "Announcement"));
        assert!(parse_allowed("[a]\n\"x\" = \"two words\"\n").is_err());
        let every = parse_allowed("[\"fr_*\"]\n\"*\" = \"localized\"\n").expect("parses");
        assert!(every.allows("fr_chat", "Notifications"));
        assert!(!every.allows("chat", "Notifications"));
    }

    #[test]
    fn the_allow_file_parses() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        allowed(&root).expect("tools/i18n/coverage-allow.toml parses");
    }

    #[test]
    fn the_skip_file_parses() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let skipped = skipped(&root).expect("tools/i18n/ledger-skip.toml parses");
        assert!(!skipped.is_empty());
    }

    #[test]
    fn every_skipped_test_is_skipped_exactly() {
        let args = harness_args(&["a_test".to_owned(), "b_test".to_owned()]);
        assert_eq!(
            args,
            [
                "--ignored",
                "--exact",
                "--skip",
                "a_test",
                "--skip",
                "b_test"
            ]
        );
    }
}
