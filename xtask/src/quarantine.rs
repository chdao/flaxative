//! Quarantined tests (`tools/ci/quarantine.toml`): known-flaky tests that `ci` keeps out of
//! its verdict without hiding them.
//!
//! A quarantined test is left out of the step that would run it (`--skip <test> --exact` on
//! its binary's command line) and run on its own afterwards, in the same environment; whatever
//! it does then, the step's verdict does not change. Every quarantined test's result is kept
//! in [`record`]'s list, which `ci` prints at the end of its log, after the last step, as the
//! section "quarantined tests (non-blocking)" (also when a step failed).
//!
//! The list is read on every run. `tests::every_quarantined_test_exists` fails when an entry
//! names a test its binary's sources no longer have.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Mutex;

use anyhow::{Context, Result, bail, ensure};

/// The list, relative to the workspace root.
pub const LIST: &str = "tools/ci/quarantine.toml";

/// One quarantined test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// `<package>/<test target>` (`<package>/lib` for a library's unit tests), as the test step
    /// names binaries (`TestBinary::key`).
    pub binary: String,
    /// The test's full libtest name (`module::name` inside a module).
    pub test: String,
    pub issue: u32,
    /// `YYYY-MM-DD`.
    pub since: String,
    pub reason: String,
}

impl Entry {
    /// `<binary>::<test> (#<issue>, since <since>)`.
    pub fn label(&self) -> String {
        format!(
            "{}::{} (#{}, since {})",
            self.binary, self.test, self.issue, self.since
        )
    }
}

/// The list in `root`.
pub fn load(root: &Path) -> Result<Vec<Entry>> {
    let path = root.join(LIST);
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    parse(&text).with_context(|| format!("parse {}", path.display()))
}

/// The `[[test]]` tables of the list, checked: every field present, `binary` is
/// `<package>/<target>`, `since` a date, no test twice, nothing else in the file.
pub fn parse(text: &str) -> Result<Vec<Entry>> {
    let table: toml::Table = text.parse().context("not TOML")?;
    for key in table.keys() {
        ensure!(
            key == "test",
            "unknown key `{key}` (only `[[test]]` tables)"
        );
    }
    let Some(tests) = table.get("test") else {
        return Ok(Vec::new());
    };
    let tests = tests
        .as_array()
        .context("`test` is not an array of tables")?;
    let mut entries: Vec<Entry> = Vec::new();
    for (index, test) in tests.iter().enumerate() {
        let test = test
            .as_table()
            .with_context(|| format!("test {index} is not a table"))?;
        for key in test.keys() {
            ensure!(
                matches!(
                    key.as_str(),
                    "binary" | "test" | "issue" | "since" | "reason"
                ),
                "test {index}: unknown key `{key}`"
            );
        }
        let string = |key: &str| -> Result<String> {
            let value = test
                .get(key)
                .and_then(toml::Value::as_str)
                .map(str::trim)
                .with_context(|| format!("test {index}: `{key}` is missing or not a string"))?;
            ensure!(!value.is_empty(), "test {index}: `{key}` is empty");
            Ok(value.to_owned())
        };
        let binary = string("binary")?;
        let Some((package, target)) = binary.split_once('/') else {
            bail!("test {index}: binary `{binary}` is not `<package>/<target>`");
        };
        ensure!(
            !package.is_empty() && !target.is_empty() && !target.contains('/'),
            "test {index}: binary `{binary}` is not `<package>/<target>`"
        );
        let name = string("test")?;
        ensure!(
            !name.contains(char::is_whitespace),
            "test {index}: `{name}` is not a test name"
        );
        let issue = test
            .get("issue")
            .and_then(toml::Value::as_integer)
            .and_then(|issue| u32::try_from(issue).ok())
            .filter(|issue| *issue > 0)
            .with_context(|| format!("test {index}: `issue` is not an issue number"))?;
        let since = string("since")?;
        ensure!(
            is_date(&since),
            "test {index}: since `{since}` is not YYYY-MM-DD"
        );
        let entry = Entry {
            binary,
            test: name,
            issue,
            since,
            reason: string("reason")?,
        };
        ensure!(
            !entries
                .iter()
                .any(|seen| seen.binary == entry.binary && seen.test == entry.test),
            "{}::{} is listed twice",
            entry.binary,
            entry.test
        );
        entries.push(entry);
    }
    Ok(entries)
}

fn is_date(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    let number = |part: &str, len: usize| {
        (part.len() == len && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<u32>().ok())
            .flatten()
    };
    match parts.as_slice() {
        [year, month, day] => {
            number(year, 4).is_some()
                && number(month, 2).is_some_and(|month| (1..=12).contains(&month))
                && number(day, 2).is_some_and(|day| (1..=31).contains(&day))
        }
        _ => false,
    }
}

/// The harness arguments that leave `binary`'s quarantined tests out: `--skip <test>` for each,
/// then `--exact` (so a skip names one test, not every test whose name contains it). Empty when
/// `binary` has none.
pub fn skip_args(entries: &[Entry], binary: &str) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    for entry in entries.iter().filter(|entry| entry.binary == binary) {
        args.push("--skip".to_owned());
        args.push(entry.test.clone());
    }
    if !args.is_empty() {
        args.push("--exact".to_owned());
    }
    args
}

/// What a quarantined test did when it ran on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Passed,
    Failed(String),
    /// Its binary ran but has no such test in this build (a test compiled out on this
    /// platform, `#[cfg(not(windows))]`).
    NotInThisBuild,
    /// Not run: its binary or its step did not run (a step that is off, a binary not built).
    NotRun(String),
}

/// One line of the report.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub entry: Entry,
    pub verdict: Verdict,
}

static OUTCOMES: Mutex<Vec<Outcome>> = Mutex::new(Vec::new());

/// Keeps a quarantined test's result for [`report`] and prints it at once.
pub fn record(entry: &Entry, verdict: Verdict) {
    eprintln!("    quarantined {}: {}", entry.label(), describe(&verdict));
    let mut outcomes = OUTCOMES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // A later step that does not have the test (the screenshot pass for a test of the LiveKit
    // step, say) does not hide what an earlier one saw.
    if verdict == Verdict::NotInThisBuild
        && outcomes.iter().any(|outcome| {
            outcome.entry == *entry
                && matches!(outcome.verdict, Verdict::Passed | Verdict::Failed(_))
        })
    {
        return;
    }
    outcomes.retain(|outcome| outcome.entry != *entry);
    outcomes.push(Outcome {
        entry: entry.clone(),
        verdict,
    });
}

/// What libtest's output says of a run of one test (`--exact <test>`), given that the process
/// ended with `success`.
pub fn verdict_of(output: &str, success: bool) -> Verdict {
    let ran = output.lines().any(|line| {
        line.starts_with("test ") && (line.ends_with(" ... ok") || line.ends_with(" ... FAILED"))
    });
    match (success, ran) {
        (true, true) => Verdict::Passed,
        (true, false) => Verdict::NotInThisBuild,
        (false, _) => Verdict::Failed(
            output
                .lines()
                .find(|line| line.contains("panicked at") || line.starts_with("error"))
                .map_or_else(|| "exited with a failure".to_owned(), str::to_owned),
        ),
    }
}

fn describe(verdict: &Verdict) -> String {
    match verdict {
        Verdict::Passed => "passed".to_owned(),
        Verdict::Failed(why) => format!("FAILED ({why})"),
        Verdict::NotInThisBuild => {
            "no such test ran here (compiled out on this platform, or #[ignore]d and its step is off)"
                .to_owned()
        }
        Verdict::NotRun(why) => format!("not run ({why})"),
    }
}

/// The section `ci` ends its log with: every entry of `entries`, with what it did (`not run`
/// for one no step ran). Empty when the list is empty.
pub fn report(entries: &[Entry]) -> String {
    let outcomes = OUTCOMES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    render(entries, &outcomes)
}

fn render(entries: &[Entry], outcomes: &[Outcome]) -> String {
    let mut out = String::new();
    if entries.is_empty() {
        return out;
    }
    let _ = writeln!(
        out,
        "==> ======== quarantined tests (non-blocking; {LIST}) ========"
    );
    let mut failed = 0;
    for entry in entries {
        let verdict = outcomes
            .iter()
            .find(|outcome| outcome.entry == *entry)
            .map_or_else(
                || Verdict::NotRun("its step did not run it".to_owned()),
                |outcome| outcome.verdict.clone(),
            );
        if matches!(verdict, Verdict::Failed(_)) {
            failed += 1;
        }
        let mark = match verdict {
            Verdict::Passed => "PASS",
            Verdict::Failed(_) => "FAIL",
            Verdict::NotInThisBuild | Verdict::NotRun(_) => "SKIP",
        };
        let _ = writeln!(
            out,
            "    {mark}  {}: {}\n          {}",
            entry.label(),
            describe(&verdict),
            entry.reason
        );
    }
    let _ = writeln!(
        out,
        "==> ======== {} quarantined, {failed} failed (not counted in the verdict) ========",
        entries.len()
    );
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process::Command;

    use super::*;

    const SAMPLE: &str = r#"
[[test]]
binary = "flaxative-ui/overlay_content"
test = "any_frame_renders"
issue = 1363
since = "2026-11-28"
reason = "cosmic-text"

[[test]]
binary = "flaxative/lib"
test = "voice::tests::a_test"
issue = 1
since = "2026-01-31"
reason = "r"
"#;

    #[test]
    fn the_list_parses_and_skips_exactly() {
        let entries = parse(SAMPLE).expect("parse");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].binary, "flaxative-ui/overlay_content");
        assert_eq!(entries[1].test, "voice::tests::a_test");
        assert_eq!(
            skip_args(&entries, "flaxative-ui/overlay_content"),
            ["--skip", "any_frame_renders", "--exact"]
        );
        assert!(skip_args(&entries, "flaxative-ui/calls").is_empty());
        assert_eq!(parse("").expect("empty"), Vec::new());
    }

    #[test]
    fn a_bad_entry_is_refused() {
        let entry = |fields: &str| format!("[[test]]\n{fields}\n");
        let good =
            "binary = \"a/b\"\ntest = \"t\"\nissue = 1\nsince = \"2026-11-28\"\nreason = \"r\"";
        assert!(parse(&entry(good)).is_ok());
        for bad in [
            good.replace("\"a/b\"", "\"ab\""),
            good.replace("\"a/b\"", "\"a/b/c\""),
            good.replace("issue = 1", "issue = 0"),
            good.replace("issue = 1", "issue = \"#1\""),
            good.replace("2026-11-28", "2026-13-01"),
            good.replace("2026-11-28", "2026-11-1"),
            good.replace("2026-11-28", "28.11.2026"),
            good.replace("reason = \"r\"", "reason = \"\""),
            good.replace("reason = \"r\"", ""),
            format!("{good}\nowner = \"x\""),
        ] {
            assert!(parse(&entry(&bad)).is_err(), "{bad}");
        }
        assert!(
            parse(&format!("{}{}", entry(good), entry(good))).is_err(),
            "twice"
        );
        assert!(parse("[other]\nx = 1\n").is_err());
    }

    #[test]
    fn a_single_test_run_is_judged_from_its_output() {
        let ok = "running 1 test\ntest any_frame_renders ... ok\n\ntest result: ok. 1 passed;";
        assert_eq!(verdict_of(ok, true), Verdict::Passed);
        let none = "running 0 tests\n\ntest result: ok. 0 passed; 0 failed;";
        assert_eq!(verdict_of(none, true), Verdict::NotInThisBuild);
        let failed = "test t ... FAILED\nthread 't' panicked at a.rs:1:2:\nboom";
        assert_eq!(
            verdict_of(failed, false),
            Verdict::Failed("thread 't' panicked at a.rs:1:2:".to_owned())
        );
    }

    #[test]
    fn the_report_names_every_entry_and_counts_failures() {
        let entries = parse(SAMPLE).expect("parse");
        let outcomes = [Outcome {
            entry: entries[0].clone(),
            verdict: Verdict::Failed("boom".to_owned()),
        }];
        let text = render(&entries, &outcomes);
        assert!(text.contains("quarantined tests (non-blocking"), "{text}");
        assert!(
            text.contains("FAIL  flaxative-ui/overlay_content::any_frame_renders (#1363, since 2026-11-28): FAILED (boom)"),
            "{text}"
        );
        assert!(
            text.contains("SKIP  flaxative/lib::voice::tests::a_test"),
            "{text}"
        );
        assert!(text.contains("2 quarantined, 1 failed"), "{text}");
        assert!(render(&[], &outcomes).is_empty());
    }

    /// `text` has `what` as whole words (`fn name` not followed or preceded by more of a name).
    fn defines(text: &str, what: &str) -> bool {
        let word = |c: char| c.is_alphanumeric() || c == '_';
        text.match_indices(what).any(|(at, _)| {
            !text[at + what.len()..].chars().next().is_some_and(word)
                && !text[..at].chars().next_back().is_some_and(word)
        })
    }

    /// The workspace root (this crate is `<root>/xtask`).
    fn root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("the workspace root")
            .to_path_buf()
    }

    /// The `.rs` files a target's tests can be in: its root file, and every file under the
    /// directory of a library or binary root (`src/`), or under `tests/<name>/` for a test
    /// target `tests/<name>.rs` (its modules), plus the target directory's shared modules.
    fn sources(src_path: &Path, kind: &str) -> Vec<PathBuf> {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    out.push(path);
                }
            }
        }
        let mut files = vec![src_path.to_path_buf()];
        let dir = src_path.parent().expect("a target file has a directory");
        if kind == "lib" || kind == "bin" {
            walk(dir, &mut files);
        } else if let Some(stem) = src_path.file_stem() {
            walk(&dir.join(stem), &mut files);
        }
        files
    }

    /// `tools/ci/quarantine.toml` names only tests that exist: each entry's binary is a test
    /// target of a workspace package (`cargo metadata`), and its sources define the test's
    /// function (`fn <name>`) inside the modules its name gives (`mod <module>`). A test that
    /// was renamed or removed must leave the list in the same change.
    #[test]
    fn every_quarantined_test_exists() {
        let root = root();
        let entries = load(&root).expect("the quarantine list");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let output = Command::new(cargo)
            .current_dir(&root)
            .args(["metadata", "--no-deps", "--format-version", "1"])
            .output()
            .expect("run cargo metadata");
        assert!(output.status.success(), "cargo metadata failed");
        let metadata: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("cargo metadata's JSON");
        for entry in &entries {
            let (package, target) = entry.binary.split_once('/').expect("checked by parse");
            let package_json = metadata["packages"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|candidate| candidate["name"] == package)
                .unwrap_or_else(|| panic!("{}: no workspace package `{package}`", entry.label()));
            let found = package_json["targets"]
                .as_array()
                .into_iter()
                .flatten()
                .find_map(|candidate| {
                    let kinds: Vec<&str> = candidate["kind"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(serde_json::Value::as_str)
                        .collect();
                    let is_lib = kinds
                        .iter()
                        .any(|kind| kind.ends_with("lib") || *kind == "proc-macro");
                    let kind = if is_lib {
                        "lib"
                    } else {
                        kinds.first().copied()?
                    };
                    let matches = if target == "lib" {
                        is_lib
                    } else {
                        !is_lib && candidate["name"] == target
                    };
                    matches.then(|| {
                        (
                            PathBuf::from(candidate["src_path"].as_str().unwrap_or_default()),
                            kind.to_owned(),
                        )
                    })
                })
                .unwrap_or_else(|| {
                    panic!("{}: `{package}` has no target `{target}`", entry.label())
                });
            let text: String = sources(&found.0, &found.1)
                .iter()
                .filter_map(|file| std::fs::read_to_string(file).ok())
                .collect::<Vec<_>>()
                .join("\n");
            let mut segments: Vec<&str> = entry.test.split("::").collect();
            let name = segments.pop().expect("a test name");
            let defines = |what: &str| defines(&text, what);
            assert!(
                defines(&format!("fn {name}")),
                "{}: no `fn {name}` in the sources of {} ({}); take it off {LIST} if the test is gone",
                entry.label(),
                entry.binary,
                found.0.display()
            );
            for module in segments {
                assert!(
                    defines(&format!("mod {module}")),
                    "{}: no `mod {module}` in the sources of {}",
                    entry.label(),
                    entry.binary
                );
            }
        }
    }

    #[test]
    fn the_existence_check_matches_whole_names() {
        let text = "fn any_frame_renders_too() {}\nasync fn other() {}\nmod tests {}";
        assert!(!defines(text, "fn any_frame_renders"));
        assert!(!defines(text, "fn ther"));
        assert!(defines(text, "fn other"));
        assert!(defines(text, "mod tests"));
    }
}
