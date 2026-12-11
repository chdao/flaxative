//! Tests for `cargo xtask i18n` (i18n plan, Task 3): the real binary on a copy of the fixture
//! tree `tests/data/i18n/` (a stand-in for the workspace and for the fork's catalogues), so no
//! fork checkout and no network are needed.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use flaxative_i18n::po;

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/i18n")
}

/// A writable copy of the fixture tree.
fn tree() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("a temporary directory");
    copy_dir(&fixture(), dir.path());
    dir
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("create a directory");
    for entry in fs::read_dir(from).expect("read the fixture") {
        let entry = entry.expect("a fixture entry");
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("copy a fixture file");
        }
    }
}

fn xtask(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("i18n")
        .arg("--root")
        .arg(root)
        .args(args)
        .output()
        .expect("run xtask")
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn succeeds(root: &Path, args: &[&str]) -> String {
    let output = xtask(root, args);
    let text = text(&output);
    assert!(output.status.success(), "`i18n {args:?}` failed:\n{text}");
    text
}

fn fails(root: &Path, args: &[&str]) -> String {
    let output = xtask(root, args);
    let text = text(&output);
    assert!(!output.status.success(), "`i18n {args:?}` passed:\n{text}");
    text
}

fn append(path: &Path, more: &str) {
    let mut text = fs::read_to_string(path).expect("read a fixture file");
    text.push_str(more);
    fs::write(path, text).expect("write a fixture file");
}

/// A PO file's entries by (context, source).
fn catalogue(path: &Path) -> BTreeMap<(Option<String>, String), String> {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    po::parse(&text)
        .expect("the file parses")
        .into_iter()
        .map(|entry| ((entry.context, entry.source), entry.translation))
        .collect()
}

fn key(context: Option<&str>, source: &str) -> (Option<String>, String) {
    (context.map(str::to_owned), source.to_owned())
}

const POT: &str = "crates/flaxative-i18n/locales/source.pot";

#[test]
fn extract_finds_both_forms_and_contexts() {
    let dir = tree();
    let root = dir.path();
    fs::remove_file(root.join(POT)).expect("remove the fixture's source.pot");
    succeeds(root, &["extract"]);
    let pot = catalogue(&root.join(POT));
    let keys: Vec<_> = pot.keys().cloned().collect();
    assert_eq!(
        keys,
        [
            key(None, "Delete"),
            key(None, "Time format"),
            key(None, "Welcome back, {name}!"),
            key(
                Some("forum-card-footer"),
                "{count, plural, one {# new} other {# new}}"
            ),
            key(Some("greet"), "Hi there {0}"),
            key(Some("keyboard-key-name"), "Delete"),
        ]
    );
    let text = fs::read_to_string(root.join(POT)).expect("read source.pot");
    assert!(
        text.contains("#: crates/flaxative-ui/src/helper.rs\nmsgctxt \"greet\"\n"),
        "{text}"
    );
    assert!(
        text.contains("#: crates/flaxative-core/src/lib.rs\n"),
        "{text}"
    );
    // The committed fixture is what `extract` writes.
    assert_eq!(
        text,
        fs::read_to_string(fixture().join(POT)).expect("read the fixture")
    );
}

#[test]
fn extract_ignores_tests_and_comments() {
    let dir = tree();
    let root = dir.path();
    succeeds(root, &["extract"]);
    let text = fs::read_to_string(root.join(POT)).expect("read source.pot");
    for absent in [
        "Only in a test",
        "Only in a test module file",
        "Only in an integration test",
        "Line comment mark",
        "Block comment mark",
        "Doc comment mark",
    ] {
        assert!(!text.contains(absent), "{absent:?} extracted:\n{text}");
    }
}

#[test]
fn extract_refuses_a_mark_it_cannot_read() {
    let dir = tree();
    let root = dir.path();
    append(
        &root.join("crates/flaxative-core/src/lib.rs"),
        "\npub const BAD: &str = msg!(concat!(\"a\", \"b\"));\n",
    );
    let text = fails(root, &["extract"]);
    assert!(
        text.contains("crates/flaxative-core/src/lib.rs: line"),
        "{text}"
    );
}

#[test]
fn sync_takes_only_used_translated_entries() {
    let dir = tree();
    let root = dir.path();
    let fork = root.join("fork");
    let text = succeeds(root, &["sync", "--from", fork.to_str().expect("UTF-8")]);
    assert!(text.contains("fr      4 found, 2 missing"), "{text}");
    assert!(text.contains("de      1 found, 5 missing"), "{text}");
    let fr_path = root.join("crates/flaxative-i18n/locales/upstream/fr.po");
    let fr = catalogue(&fr_path);
    assert_eq!(
        fr.get(&key(None, "Time format")).map(String::as_str),
        Some("Format de l’heure")
    );
    // Not in source.pot, or not translated: left out.
    assert!(!fr.contains_key(&key(None, "Unused message")), "{fr:?}");
    assert!(
        !fr.contains_key(&key(None, "Welcome back, {name}!")),
        "{fr:?}"
    );
    let fr_text = fs::read_to_string(&fr_path).expect("read fr.po");
    assert!(
        !fr_text.lines().any(|line| line.starts_with('#')),
        "comments kept:\n{fr_text}"
    );
    assert!(
        fr_text.contains("\"X-Source-Commit: unknown\\n\""),
        "{fr_text}"
    );
    assert!(fr_text.contains("\"Language: fr\\n\""), "{fr_text}");
    // The client's own: in source.pot, in no catalogue of the fork.
    let todo = catalogue(&root.join("crates/flaxative-i18n/locales/own/TODO.pot"));
    let own: Vec<_> = todo.keys().cloned().collect();
    assert_eq!(own, [key(Some("greet"), "Hi there {0}")]);
    // What sync writes passes the check.
    succeeds(root, &["check"]);
}

#[test]
fn sync_keeps_msgctxt_apart() {
    let dir = tree();
    let root = dir.path();
    let fork = root.join("fork");
    succeeds(root, &["sync", "--from", fork.to_str().expect("UTF-8")]);
    let fr = catalogue(&root.join("crates/flaxative-i18n/locales/upstream/fr.po"));
    assert_eq!(
        fr.get(&key(None, "Delete")).map(String::as_str),
        Some("Supprimer")
    );
    assert_eq!(
        fr.get(&key(Some("keyboard-key-name"), "Delete"))
            .map(String::as_str),
        Some("Suppr")
    );
    assert!(fr.contains_key(&key(
        Some("forum-card-footer"),
        "{count, plural, one {# new} other {# new}}"
    )));
}

#[test]
fn sync_reads_a_commit_with_rev() {
    let dir = tree();
    let root = dir.path();
    let fork = root.join("fork");
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .arg("-C")
            .arg(&fork)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .output()
            .expect("run git");
        assert!(output.status.success(), "git {args:?}: {}", text(&output));
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    };
    git(&["init", "-q"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "catalogues"]);
    let commit = git(&["rev-parse", "HEAD"]);
    // The working tree changes after the commit; `--rev` reads the commit.
    let de = fork.join("fluxer_app/src/features/i18n/locales/de/messages.po");
    fs::write(&de, "msgid \"Time format\"\nmsgstr \"Uhrzeitformat\"\n").expect("edit de");
    succeeds(
        root,
        &[
            "sync",
            "--from",
            fork.to_str().expect("UTF-8"),
            "--rev",
            "HEAD",
        ],
    );
    let path = root.join("crates/flaxative-i18n/locales/upstream/de.po");
    assert_eq!(
        catalogue(&path)
            .get(&key(None, "Time format"))
            .map(String::as_str),
        Some("Zeitformat")
    );
    let text = fs::read_to_string(&path).expect("read de.po");
    assert!(
        text.contains(&format!("X-Source-Commit: {commit}")),
        "{text}"
    );
}

#[test]
fn check_passes_on_the_fixture() {
    let dir = tree();
    let text = succeeds(dir.path(), &["check"]);
    assert!(
        text.contains("crates/flaxative-ui: 2 unmarked literals in 1 files"),
        "{text}"
    );
}

#[test]
fn check_fails_when_a_count_rises() {
    let dir = tree();
    let root = dir.path();
    append(
        &root.join("crates/flaxative-ui/src/lib.rs"),
        "\npub fn more() -> &'static str {\n    \"A new unmarked label\"\n}\n",
    );
    fs::create_dir_all(root.join("crates/flaxative-platform/src")).expect("create src");
    fs::write(
        root.join("crates/flaxative-platform/src/tray.rs"),
        "pub const QUIT: &str = \"Quit Flaxative\";\n",
    )
    .expect("write tray.rs");
    let text = fails(root, &["check"]);
    assert!(
        text.contains("crates/flaxative-ui/src/lib.rs: 3 unmarked text-like literals, 2 recorded"),
        "{text}"
    );
    assert!(text.contains("\"A new unmarked label\""), "{text}");
    assert!(
        text.contains("crates/flaxative-platform/src/tray.rs: 1 unmarked text-like literals in a file without any recorded"),
        "{text}"
    );
    assert!(text.contains("line 1: \"Quit Flaxative\""), "{text}");
    // `--update` does not record a rise.
    fails(root, &["check", "--update"]);
    // Marked, or listed as not text, it passes again.
    let lib = root.join("crates/flaxative-ui/src/lib.rs");
    let marked = fs::read_to_string(&lib)
        .expect("read lib.rs")
        .replace("\"A new unmarked label\"", "msg!(\"A new unmarked label\")");
    fs::write(&lib, marked).expect("write lib.rs");
    append(
        &root.join("tools/i18n/not-text.toml"),
        "\n[\"crates/flaxative-platform/src/tray.rs\"]\n\"*\" = \"test\"\n",
    );
    succeeds(root, &["check"]);
}

#[test]
fn check_fails_when_a_count_falls_until_it_is_recorded() {
    let dir = tree();
    let root = dir.path();
    let core = root.join("crates/flaxative-core/src/lib.rs");
    let marked = fs::read_to_string(&core)
        .expect("read lib.rs")
        .replace("\"Hello there\"", "msg!(\"Hello there\")");
    fs::write(&core, marked).expect("write lib.rs");
    let text = fails(root, &["check"]);
    assert!(
        text.contains("crates/flaxative-core/src/lib.rs: 1 → 0"),
        "{text}"
    );
    succeeds(root, &["check", "--update"]);
    let unmigrated = fs::read_to_string(root.join("tools/i18n/unmigrated.toml")).expect("read");
    assert!(!unmigrated.contains("flaxative-core"), "{unmigrated}");
    succeeds(root, &["check"]);
}

#[test]
fn check_fails_on_set_language_in_a_library() {
    let dir = tree();
    let root = dir.path();
    // The app's own call and the text ledger's pseudo mode (in the fixture) are allowed.
    succeeds(root, &["check"]);
    append(
        &root.join("crates/flaxative-core/src/lib.rs"),
        "\npub fn apply() {\n    flaxative_i18n::set_language(\"de\");\n}\n",
    );
    let text = fails(root, &["check"]);
    assert!(
        text.contains("crates/flaxative-core/src/lib.rs:10: `set_language`"),
        "{text}"
    );
    assert!(
        text.contains("`set_language` is called outside apps/flaxative"),
        "{text}"
    );

    // A test is no exception.
    let dir = tree();
    let root = dir.path();
    append(
        &root.join("crates/flaxative-ui/tests/view.rs"),
        "\n#[test]\nfn french() {\n    flaxative_i18n::set_language(\"fr\");\n}\n",
    );
    let text = fails(root, &["check"]);
    assert!(
        text.contains("crates/flaxative-ui/tests/view.rs:"),
        "{text}"
    );
}

#[test]
fn check_fails_on_an_invalid_translation() {
    let dir = tree();
    let root = dir.path();
    fs::write(
        root.join("crates/flaxative-i18n/locales/upstream/de.po"),
        "msgid \"Welcome back, {name}!\"\nmsgstr \"Willkommen zurück, {nom}!\"\n\nmsgid \"Time format\"\nmsgstr \"Zeitformat\"\n",
    )
    .expect("write de.po");
    let text = fails(root, &["check"]);
    assert!(
        text.contains("crates/flaxative-i18n/locales/upstream/de.po: the translation of \"Welcome back, {name}!\" is not valid"),
        "{text}"
    );
    assert!(!text.contains("\"Time format\""), "{text}");

    // A file that does not parse, and a file for a locale that does not exist.
    let dir = tree();
    let root = dir.path();
    fs::write(
        root.join("crates/flaxative-i18n/locales/own/fr.po"),
        "msgid \"Time format\"\nmsgstr Format\n",
    )
    .expect("write own/fr.po");
    fs::write(root.join("crates/flaxative-i18n/locales/own/xx.po"), "").expect("write xx.po");
    let text = fails(root, &["check"]);
    assert!(text.contains("locales/own/fr.po: line 2"), "{text}");
    assert!(text.contains("`xx` is not a locale"), "{text}");
}

#[test]
fn check_fails_on_a_stale_not_text_entry() {
    let dir = tree();
    let root = dir.path();
    append(
        &root.join("tools/i18n/not-text.toml"),
        "\"A literal that is gone\" = \"key\"\n\n[\"crates/flaxative-ui/src/gone.rs\"]\n\"*\" = \"font\"\n",
    );
    let text = fails(root, &["check"]);
    assert!(
        text.contains("\"A literal that is gone\" is no longer an unmarked literal"),
        "{text}"
    );
    assert!(
        text.contains("[\"crates/flaxative-ui/src/gone.rs\"] does not exist"),
        "{text}"
    );

    let dir = tree();
    let root = dir.path();
    append(
        &root.join("tools/i18n/not-text.toml"),
        "\"Unmarked label\" = \"two words\"\n",
    );
    let text = fails(root, &["check"]);
    assert!(text.contains("the reason must be one word"), "{text}");
}

#[test]
fn coverage_lists_a_marked_text_shown_without_t() {
    let dir = tree();
    let root = dir.path();
    let pseudo = root.join("pseudo");
    let pseudo = pseudo.to_str().expect("UTF-8");
    let output = xtask(root, &["coverage", "--texts", pseudo]);
    assert!(!output.status.success(), "{}", text(&output));
    let listed = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        listed,
        "chat_main: \"Time format\"\nsettings_chat: \"Delete\"\n"
    );

    // Only the scenes named.
    let output = xtask(root, &["coverage", "--texts", pseudo, "--", "settings_"]);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "settings_chat: \"Delete\"\n"
    );
    succeeds(root, &["coverage", "--texts", pseudo, "--", "nothing_"]);
}
