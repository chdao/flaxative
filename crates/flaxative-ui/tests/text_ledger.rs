//! The text ledger (i18n plan Task 4, spec §10): the screenshot suite's text mode lays frames
//! out with the software renderer and records their texts, compared exactly with
//! `fixtures/golden-text/`; the pseudo-locale run writes them for `cargo xtask i18n coverage`.
//!
//! The switches are read once per process from the environment, so the tests of a mode run a
//! probe of this binary in a child process with the switch set.

use std::path::{Path, PathBuf};
use std::process::Command;

use flaxative_ui::testing::ledger::{self, Collect};
use flaxative_ui::testing::{self, Offscreen, assert_matches_golden, render};
use flaxative_ui::{Element, UiMessage};
use iced::widget::{column, row, text, text_input};

/// Set in a probe's child process: the probe runs only then (`cargo xtask ci` runs the
/// ignored tests too, without it).
const PROBE_ENV: &str = "FLUXER_TEXT_LEDGER_PROBE";
/// The scene the pseudo probe writes.
const PROBE_SCENE_ENV: &str = "FLUXER_TEXT_LEDGER_PROBE_SCENE";

/// A view with texts in a column, a row, an empty text input (its placeholder) and a filled
/// one (its value).
fn view<'a>() -> Element<'a, UiMessage> {
    column![
        text("One"),
        row![text("Two"), text_input("Search", ""), text("Three")],
        text_input("Name", "Ada\tLovelace"),
        text("Last\nline"),
    ]
    .into()
}

/// A directory of its own under the system's temporary directory.
fn scratch(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "flaxative-ui-text-ledger-{}-{test}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

fn panic_message(run: impl FnOnce() + std::panic::UnwindSafe) -> String {
    let payload = std::panic::catch_unwind(run).expect_err("the assertion fails");
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .expect("a panic message")
}

/// Runs the ignored probe `probe` of this binary in a child process with `env`, and asserts
/// that it ran and passed.
fn run_probe(probe: &str, env: &[(&str, &str)]) {
    let mut command = Command::new(std::env::current_exe().expect("the test binary"));
    command
        .args(["--exact", probe, "--ignored", "--test-threads=1"])
        .env(PROBE_ENV, "1")
        .env_remove(ledger::TEXT_ENV)
        .env_remove(ledger::UPDATE_ENV)
        .env_remove(ledger::PSEUDO_ENV)
        .env_remove(ledger::PSEUDO_OUT_ENV)
        .env_remove(testing::UPDATE_ENV);
    for (name, value) in env {
        command.env(name, value);
    }
    let output = command.output().expect("the probe runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{probe}: {}\n{stdout}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn probing() -> bool {
    std::env::var_os(PROBE_ENV).is_some_and(|value| value == "1")
}

#[test]
fn text_mode_collects_every_text_in_layout_order() {
    let mut offscreen = Offscreen::text_only();
    assert_eq!(offscreen.backend(), "tiny-skia");
    let image = offscreen.render(view(), (400, 300));
    assert_eq!(image.dimensions(), (400, 300));
    assert_eq!(
        ledger::texts_of(&image).expect("a text-mode frame"),
        [
            "One",
            "Two",
            "Search",
            "Three",
            "Ada\tLovelace",
            "Last\nline"
        ]
    );
    // Each frame stands for its own texts, also when an earlier one is compared later.
    let other = offscreen.render(text("Alone"), (400, 300));
    assert_eq!(ledger::texts_of(&other).expect("a frame"), ["Alone"]);
    assert_eq!(ledger::texts_of(&image).expect("a frame").len(), 6);
    // The collecting operation is the one the frames run.
    let mut collect = Collect::default();
    iced::advanced::widget::Operation::<()>::text(
        &mut collect,
        None,
        iced::Rectangle::default(),
        "x",
    );
    assert_eq!(collect.texts, ["x"]);
}

#[test]
fn update_writes_the_file() {
    let dir = scratch("update");
    let texts: Vec<String> = ["One", "Ada\tLovelace", "Last\nline", ""]
        .map(String::from)
        .into();
    ledger::assert_matches_ledger_in(&dir, "area/scene", &texts, true);
    let written = std::fs::read_to_string(dir.join("area/scene.txt")).expect("the ledger file");
    assert_eq!(written, "One\nAda\\tLovelace\nLast\\nline\n\n");
    // The same texts then match it.
    ledger::assert_matches_ledger_in(&dir, "area/scene", &texts, false);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_changed_word_fails_with_both_lines_shown() {
    let dir = scratch("changed");
    let texts: Vec<String> = ["Settings", "Log out", "Close"].map(String::from).into();
    ledger::assert_matches_ledger_in(&dir, "scene", &texts, true);
    let changed: Vec<String> = ["Settings", "Sign out", "Close"].map(String::from).into();
    let message = panic_message(|| {
        ledger::assert_matches_ledger_in(&dir, "scene", &changed, false);
    });
    assert!(message.contains("-2: Log out"), "{message}");
    assert!(message.contains("+2: Sign out"), "{message}");
    assert!(!message.contains("Settings"), "{message}");
    assert!(message.contains("UPDATE_TEXT_LEDGER=1"), "{message}");
    // A missing file says how to write it.
    let message = panic_message(|| {
        ledger::assert_matches_ledger_in(&dir, "absent", &texts, false);
    });
    assert!(message.contains("absent.txt"), "{message}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn text_mode_needs_no_adapter() {
    // No Vulkan driver can be found in the child: wgpu would find no adapter.
    run_probe(
        "probe_text_mode_without_an_adapter",
        &[
            (ledger::TEXT_ENV, "1"),
            ("WGPU_BACKEND", "vulkan"),
            ("VK_ICD_FILENAMES", "/nonexistent/icd.json"),
            ("VK_DRIVER_FILES", "/nonexistent/icd.json"),
        ],
    );
}

#[test]
#[ignore = "a probe that `text_mode_needs_no_adapter` runs in a child process"]
fn probe_text_mode_without_an_adapter() {
    if !probing() {
        return;
    }
    assert_eq!(ledger::mode(), ledger::Mode::Text { update: false });
    assert_eq!(Offscreen::wgpu().backend(), "tiny-skia");
    assert!(Offscreen::try_wgpu().is_none());
    let image = render(view(), (400, 300));
    assert_eq!(
        ledger::texts_of(&image).expect("a text-mode frame").len(),
        6
    );
}

#[test]
fn pseudo_mode_writes_to_the_target_dir_and_compares_nothing() {
    let scene = format!("text-ledger-probe-{}", std::process::id());
    let written = ledger::pseudo_dir().join(format!("{scene}.txt"));
    let _ = std::fs::remove_file(&written);
    run_probe(
        "probe_pseudo_mode",
        &[(ledger::PSEUDO_ENV, "1"), (PROBE_SCENE_ENV, &scene)],
    );
    let texts = std::fs::read_to_string(&written).expect("the pseudo-locale's texts");
    // A text shown through `t` is wrapped, a literal is not.
    assert_eq!(texts, "⟦Save⟧\nAda\n");
    // Nothing was compared with or written to the ledger or the goldens.
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    assert!(!fixtures.join(format!("golden-text/{scene}.txt")).exists());
    assert!(!fixtures.join(format!("golden/{scene}.png")).exists());
    // This process sets no language.
    assert_eq!(flaxative_i18n::t("Save"), "Save");
    let _ = std::fs::remove_file(&written);
}

#[test]
#[ignore = "a probe that `pseudo_mode_writes_to_the_target_dir_and_compares_nothing` runs in a child process"]
fn probe_pseudo_mode() {
    if !probing() {
        return;
    }
    let scene = std::env::var(PROBE_SCENE_ENV).expect("the scene's name");
    testing::load_fonts();
    assert_eq!(flaxative_i18n::language(), "x-pseudo");
    let image = render(
        column![text(flaxative_i18n::t("Save")), text("Ada")].into(),
        (400, 300),
    );
    assert_matches_golden(&scene, &image, testing::DEFAULT_TOLERANCE);
}

/// `tools/i18n/ledger-skip.toml`: the screenshot tests the ledger's runner skips, each with
/// its reason.
fn skipped() -> toml::Table {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/i18n/ledger-skip.toml");
    let source = std::fs::read_to_string(&path).expect("the skip file");
    toml::from_str(&source).expect("the skip file is TOML")
}

#[test]
fn every_skipped_test_is_a_screenshot_test_with_a_reason() {
    let suite = include_str!("screenshots.rs");
    let skipped = skipped();
    assert!(
        skipped.len() <= 30,
        "{} screenshot tests skip the ledger; more than 30 is a stop-and-report (plan Task 4)",
        skipped.len()
    );
    for (test, reason) in &skipped {
        assert!(
            suite.contains(&format!("fn {test}()")),
            "{test} is not a test of tests/screenshots.rs"
        );
        assert!(
            reason
                .as_str()
                .is_some_and(|reason| !reason.trim().is_empty()),
            "{test} has no reason"
        );
    }
}
