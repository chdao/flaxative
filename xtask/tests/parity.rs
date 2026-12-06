//! Tests for `cargo xtask extract-parity` and `cargo xtask parity-check`: run the real binary
//! against a small stand-in for the fork's settings search index (same syntax as the fork's
//! `*Index.ts` files, so no fork checkout is needed), and, when `FLUXER_FORK_PATH` points at
//! one, against the real fork.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const INDEX_DIR: &str = "fluxer_app/src/features/user/components/settings_utils/search_index";
const SHARED_DIR: &str = "fluxer_app/src/features/user/components/settings_utils/section_registry";

/// Labels declared in the file, imported under another name, written on the next line with
/// double quotes, and spread into an object with `values`.
const APPEARANCE_INDEX: &str = "// SPDX-License-Identifier: AGPL-3.0-or-later

import {Routes} from '@app/app/Routes';
import type {SearchableSettingDescriptor} from '@app/features/user/components/settings_utils/search_index/SearchIndexTypes';
import {
\tNEKO_DESCRIPTOR,
\tSHOW_NEKO_DESCRIPTOR as SHOW_THE_CAT_DESCRIPTOR,
} from '@app/features/user/components/settings_utils/section_registry/SharedDescriptors';
import {msg} from '@lingui/core/macro';

const VOICE_JOIN_DESCRIPTOR = msg({
\tmessage: 'Voice channel join behavior',
\tcomment: 'Settings search entry label. Names the entry: with a colon, {braces} and a comma, inside.',
});
const LONG_DESCRIPTOR = msg({
\tmessage:
\t\t\"Don't show the \\\"help\\\" button\",
\tcomment: 'Settings search entry label.',
});
const LAUNCH_DESCRIPTOR = msg({
\tmessage: 'Launch {productName} at login',
\tcomment: 'Preserve {productName}.',
});

export const appearanceIndex: Array<SearchableSettingDescriptor> = [
\t{
\t\tid: 'appearance-show-neko',
\t\ttabType: 'appearance',
\t\tsectionId: 'interface',
\t\tlabel: SHOW_THE_CAT_DESCRIPTOR,
\t\tkeywords: [NEKO_DESCRIPTOR, VOICE_JOIN_DESCRIPTOR],
\t\tdescription: LONG_DESCRIPTOR,
\t\taudience: 'advanced',
\t\ttags: ['appearance', 'chat'],
\t},
\t{
\t\tid: 'appearance-voice-join',
\t\ttabType: 'appearance',
\t\tsectionId: 'interface',
\t\tlabel: VOICE_JOIN_DESCRIPTOR,
\t\tkeywords: [
\t\t\tNEKO_DESCRIPTOR,
\t\t],
\t\ttags: ['appearance', 'voice'],
\t\tisVisible: () => Routes.help() != null && [1, 2].length > 1,
\t},
\t{
\t\tid: 'appearance-help-button',
\t\ttabType: 'appearance',
\t\tlabel: LONG_DESCRIPTOR,
\t\tkeywords: [],
\t\taudience: 'primary',
\t},
];
";

const DESKTOP_INDEX: &str = "import type {SearchableSettingDescriptor} from '@app/features/user/components/settings_utils/search_index/SearchIndexTypes';
import {msg} from '@lingui/core/macro';

const LAUNCH_DESCRIPTOR = msg({
\tmessage: 'Launch {productName} at login',
\tcomment: 'Preserve {productName}.',
});

export const desktopSettingsIndex: Array<SearchableSettingDescriptor> = [
\t{
\t\tid: 'advanced-autostart',
\t\ttabType: 'desktop_settings',
\t\tlabel: {...LAUNCH_DESCRIPTOR, values: {productName: PRODUCT_NAME}},
\t\tkeywords: [],
\t\taudience: 'primary',
\t\ttags: ['desktop'],
\t\tisVisible: isDesktop,
\t},
];
";

/// Not an index: the type declarations next to them must be ignored.
const INDEX_TYPES: &str = "export interface SearchableSettingDescriptor extends SettingsMetadata {
\tid: string;
\ttabType: UserSettingsTabType;
\tlabel: SearchableSettingKeyword;
}
";

const SHARED_DESCRIPTORS: &str = "import {msg} from '@lingui/core/macro';

export const NEKO_DESCRIPTOR = msg({
\tmessage: 'Neko',
\tcomment: 'Settings search synonym.',
});
export const SHOW_NEKO_DESCRIPTOR = msg({
\tmessage: 'Show Neko',
\tcomment: 'Toggle label.',
});
";

/// One more entry, for the tests that need the fork to have grown.
const EXTRA_INDEX: &str = "import type {SearchableSettingDescriptor} from '@app/features/user/components/settings_utils/search_index/SearchIndexTypes';

export const languageIndex: Array<SearchableSettingDescriptor> = [
\t{
\t\tid: 'language-locale',
\t\ttabType: 'language',
\t\tlabel: 'Language',
\t\tkeywords: [],
\t},
];
";

/// Writes the stand-in fork under `CARGO_TARGET_TMPDIR/<name>` and returns its root.
fn write_fork(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    // A previous run's files (the output, an extra index) must not leak into this one.
    let _ = fs::remove_dir_all(&root);
    let index = root.join(INDEX_DIR);
    let shared = root.join(SHARED_DIR);
    fs::create_dir_all(&index).expect("create index dir");
    fs::create_dir_all(&shared).expect("create shared dir");
    fs::write(index.join("AppearanceIndex.ts"), APPEARANCE_INDEX).expect("write index");
    fs::write(index.join("DesktopSettingsIndex.ts"), DESKTOP_INDEX).expect("write index");
    fs::write(index.join("SearchIndexTypes.ts"), INDEX_TYPES).expect("write types");
    fs::write(shared.join("SharedDescriptors.ts"), SHARED_DESCRIPTORS).expect("write shared");
    root
}

fn xtask(args: &[&str], paths: &[(&str, &Path)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_xtask"));
    cmd.args(args).env_remove("FLUXER_FORK_PATH");
    for (flag, path) in paths {
        cmd.arg(flag).arg(path);
    }
    cmd.output().expect("spawn xtask")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Runs `extract-parity --fork <fork> --out <out>` and returns the file it wrote.
fn extract(fork: &Path, out: &Path) -> String {
    let output = xtask(&["extract-parity"], &[("--fork", fork), ("--out", out)]);
    assert!(
        output.status.success(),
        "extract-parity failed: {}",
        stderr(&output)
    );
    fs::read_to_string(out).expect("read the parity list")
}

/// The `[[setting]]` blocks of a parity list, each as its lines.
fn settings(list: &str) -> Vec<Vec<&str>> {
    list.split("[[setting]]")
        .skip(1)
        .map(|block| block.lines().filter(|line| !line.is_empty()).collect())
        .collect()
}

fn block<'a>(list: &'a str, id: &str) -> Vec<&'a str> {
    let wanted = format!("id = \"{id}\"");
    settings(list)
        .into_iter()
        .find(|block| block.contains(&wanted.as_str()))
        .unwrap_or_else(|| panic!("no setting `{id}` in:\n{list}"))
}

#[test]
fn extract_parity_finds_117_items() {
    let Some(fork) = std::env::var_os("FLUXER_FORK_PATH") else {
        eprintln!(
            "extract_parity_finds_117_items: SKIPPED, FLUXER_FORK_PATH is not set (point it at \
             the fluxer fork checkout, the directory containing `fluxer_app/`)"
        );
        return;
    };
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("parity-real-fork.toml");
    let _ = fs::remove_file(&out);
    let list = extract(Path::new(&fork), &out);
    let blocks = settings(&list);
    assert_eq!(
        blocks.len(),
        117,
        "the fork's settings index has 117 entries"
    );
    for block in &blocks {
        assert!(block.contains(&"status = \"planned\""), "{block:?}");
        assert!(
            block.iter().any(|l| l.starts_with("owner = \"")),
            "{block:?}"
        );
        assert!(
            block.iter().any(|l| l.starts_with("label = \"")),
            "{block:?}"
        );
        assert!(block.iter().any(|l| l.starts_with("tab = \"")), "{block:?}");
    }
    assert_eq!(
        block(&list, "appearance-show-neko"),
        [
            "id = \"appearance-show-neko\"",
            "tab = \"appearance\"",
            "section = \"interface\"",
            "label = \"Show Neko\"",
            "audience = \"advanced\"",
            "tags = [\"appearance\", \"chat\"]",
            "status = \"planned\"",
            "owner = \"7\"",
        ]
    );

    // The list in the repository is complete for this fork.
    let output = xtask(&["parity-check"], &[("--fork", Path::new(&fork))]);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn extract_parity_resolves_labels_and_fields() {
    let fork = write_fork("parity-extract");
    let list = extract(&fork, &fork.join("settings.toml"));
    assert_eq!(settings(&list).len(), 4, "{list}");
    // Imported under another name, from the module the import names.
    assert_eq!(
        block(&list, "appearance-show-neko"),
        [
            "id = \"appearance-show-neko\"",
            "tab = \"appearance\"",
            "section = \"interface\"",
            "label = \"Show Neko\"",
            "audience = \"advanced\"",
            "tags = [\"appearance\", \"chat\"]",
            "status = \"planned\"",
            "owner = \"7\"",
        ]
    );
    // Declared in the same file; no audience; an arrow function after the tags.
    assert_eq!(
        block(&list, "appearance-voice-join"),
        [
            "id = \"appearance-voice-join\"",
            "tab = \"appearance\"",
            "section = \"interface\"",
            "label = \"Voice channel join behavior\"",
            "tags = [\"appearance\", \"voice\"]",
            "status = \"planned\"",
            "owner = \"7\"",
        ]
    );
    // The message on its own line, in double quotes with escapes; no section, no tags.
    assert_eq!(
        block(&list, "appearance-help-button"),
        [
            "id = \"appearance-help-button\"",
            "tab = \"appearance\"",
            "label = \"Don't show the \\\"help\\\" button\"",
            "audience = \"primary\"",
            "tags = []",
            "status = \"planned\"",
            "owner = \"7\"",
        ]
    );
    // `{...DESCRIPTOR, values: {…}}`; the desktop tab belongs to sub-project 6.
    assert_eq!(
        block(&list, "advanced-autostart"),
        [
            "id = \"advanced-autostart\"",
            "tab = \"desktop_settings\"",
            "label = \"Launch {productName} at login\"",
            "audience = \"primary\"",
            "tags = [\"desktop\"]",
            "status = \"planned\"",
            "owner = \"6\"",
        ]
    );
}

#[test]
fn extract_parity_rerun_keeps_statuses_and_appends_new_ids() {
    let fork = write_fork("parity-merge");
    let out = fork.join("settings.toml");
    let first = extract(&fork, &out);

    // Someone records progress, moves an owner and adds an entry the fork's index lacks.
    let edited = first
        .replacen("status = \"planned\"", "status = \"done\"", 1)
        .replacen("owner = \"7\"", "owner = \"1\"", 1)
        + "\n[[setting]]\nid = \"desktop-companion-apps\"\ntab = \"desktop_settings\"\n\
           label = \"Companion apps\"\ntags = []\nstatus = \"done\"\nowner = \"1\"\n\
           note = \"fork addition\"\n";
    fs::write(&out, &edited).expect("edit the list");
    fs::write(fork.join(INDEX_DIR).join("LanguageIndex.ts"), EXTRA_INDEX).expect("grow the fork");

    let dry = xtask(
        &["extract-parity", "--dry-run"],
        &[("--fork", &fork), ("--out", &out)],
    );
    assert!(dry.status.success(), "{}", stderr(&dry));
    assert_eq!(stdout(&dry).trim(), "language-locale");
    assert_eq!(
        fs::read_to_string(&out).expect("read"),
        edited,
        "--dry-run must not write"
    );

    let second = extract(&fork, &out);
    let ids: Vec<&str> = settings(&second).iter().map(|block| block[0]).collect();
    assert_eq!(
        ids,
        [
            "id = \"appearance-show-neko\"",
            "id = \"appearance-voice-join\"",
            "id = \"appearance-help-button\"",
            "id = \"advanced-autostart\"",
            "id = \"desktop-companion-apps\"",
            "id = \"language-locale\"",
        ],
        "existing entries keep their place, new ids are appended"
    );
    let neko = block(&second, "appearance-show-neko");
    assert!(neko.contains(&"status = \"done\""), "{neko:?}");
    assert!(neko.contains(&"owner = \"1\""), "{neko:?}");
    let manual = block(&second, "desktop-companion-apps");
    assert!(manual.contains(&"note = \"fork addition\""), "{manual:?}");
    let added = block(&second, "language-locale");
    assert!(added.contains(&"status = \"planned\""), "{added:?}");
    assert!(added.contains(&"label = \"Language\""), "{added:?}");

    // Nothing left to add: a third run changes nothing.
    assert_eq!(extract(&fork, &out), second);
}

#[test]
fn extract_parity_fails_clearly_without_the_fork_files() {
    let missing = Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-such-fork");
    let output = xtask(&["extract-parity", "--dry-run"], &[("--fork", &missing)]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("search_index"),
        "{}",
        stderr(&output)
    );
}

fn check_file(name: &str, content: &str) -> Output {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("parity-check");
    fs::create_dir_all(&dir).expect("create dir");
    let file = dir.join(name);
    fs::write(&file, content).expect("write list");
    xtask(&["parity-check"], &[("--file", &file)])
}

const GOOD_SETTING: &str = "[[setting]]\nid = \"a\"\ntab = \"appearance\"\nlabel = \"A\"\n\
                            tags = []\nstatus = \"done\"\nowner = \"1\"\n";

#[test]
fn parity_check_passes_on_a_complete_list() {
    let output = check_file("good.toml", GOOD_SETTING);
    assert!(output.status.success(), "{}", stderr(&output));
}

#[test]
fn parity_check_fails_on_missing_status() {
    let list = format!(
        "{GOOD_SETTING}\n[[setting]]\nid = \"no-status\"\ntab = \"appearance\"\nlabel = \"B\"\n\
         tags = []\nowner = \"7\"\n"
    );
    let output = check_file("missing-status.toml", &list);
    assert!(
        !output.status.success(),
        "a setting without status must fail"
    );
    let stderr = stderr(&output);
    assert!(stderr.contains("no-status"), "{stderr}");
    assert!(stderr.contains("status"), "{stderr}");
}

#[test]
fn parity_check_fails_on_unknown_status_missing_owner_and_duplicates() {
    let unknown = GOOD_SETTING.replace("\"done\"", "\"someday\"");
    let output = check_file("unknown-status.toml", &unknown);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("someday"), "{}", stderr(&output));

    let no_owner = GOOD_SETTING.replace("owner = \"1\"\n", "");
    let output = check_file("no-owner.toml", &no_owner);
    assert!(!output.status.success());
    assert!(stderr(&output).contains("owner"), "{}", stderr(&output));

    let twice = format!("{GOOD_SETTING}\n{GOOD_SETTING}");
    let output = check_file("duplicate.toml", &twice);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("more than once"),
        "{}",
        stderr(&output)
    );

    let output = check_file("empty.toml", "");
    assert!(!output.status.success(), "an empty list is not complete");
}

#[test]
fn parity_check_fails_when_the_fork_has_ids_the_list_lacks() {
    let fork = write_fork("parity-check-fork");
    let out = fork.join("settings.toml");
    extract(&fork, &out);
    let complete = xtask(&["parity-check"], &[("--file", &out), ("--fork", &fork)]);
    assert!(complete.status.success(), "{}", stderr(&complete));

    fs::write(fork.join(INDEX_DIR).join("LanguageIndex.ts"), EXTRA_INDEX).expect("grow the fork");
    let stale = xtask(&["parity-check"], &[("--file", &out), ("--fork", &fork)]);
    assert!(!stale.status.success(), "a new fork id must fail the check");
    assert!(
        stderr(&stale).contains("language-locale"),
        "{}",
        stderr(&stale)
    );
}

#[test]
fn parity_check_passes_on_the_repository_list() {
    // No `--file`: `docs/parity/settings.toml` of this checkout.
    let output = xtask(&["parity-check"], &[]);
    assert!(output.status.success(), "{}", stderr(&output));
}
