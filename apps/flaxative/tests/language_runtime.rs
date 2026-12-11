//! The interface language at run time (i18n plan Task 8; spec §5.5): the runtime against an
//! in-process `DevServer`, no window. The process's language (`flaxative_i18n::language`) is
//! what these tests read; the runtime is what sets it, so the tests of this binary run one at
//! a time ([`serial`]). Nothing leaves the loopback interface or writes outside a temporary
//! directory, and the system's locale is the one each test gives (`with_system_locale`), never
//! the machine's.

#![cfg(feature = "devserver")]

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use flaxative::record::{GATEWAY_FILE, REST_FILE};
use flaxative::{AppSnapshot, Config, Handle, Runtime};
use flaxative_core::language::ChosenLanguage;
use flaxative_core::{App, CoreEvent, GatewayState, LanguageAction, UserAction};
use flaxative_platform::Paths;
use serde_json::Value;
use tokio::sync::{Mutex, MutexGuard, mpsc};

const STEP: Duration = Duration::from_secs(30);
/// The scenario [`fixtures`] adds: `basic`, with a step where the account's other device
/// changes its `locale` to German.
const REMOTE_SCENARIO: &str = "language_remote";
const REMOTE_STEP: &str = "other-device-locale";

/// One test at a time: the process has one language.
async fn serial() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::const_new(());
    LOCK.lock().await
}

fn config(scenario: &str, language: Option<&str>, record: Option<PathBuf>) -> Config {
    Config {
        devserver: Some(scenario.to_owned()),
        language: language.map(str::to_owned),
        record,
        ..Config::default()
    }
}

async fn wait_for(handle: &Handle, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
    let mut snapshots = handle.snapshots();
    let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
        .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
    AppSnapshot::clone(&snapshot)
}

/// Waits until the process's language is `code`.
async fn wait_for_language(code: &str) {
    let deadline = Instant::now() + STEP;
    while flaxative_i18n::language() != code {
        assert!(
            Instant::now() < deadline,
            "the language stayed {} instead of {code}",
            flaxative_i18n::language()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn gateway_ready(app: &App) -> bool {
    app.session.user().is_some() && matches!(app.session.gateway, GatewayState::Ready { .. })
}

fn settings_loaded(app: &App) -> bool {
    app.machine.settings.is_some()
}

/// The machine's stored language.
fn machine_language(app: &App) -> Option<&'static str> {
    app.machine
        .settings
        .as_ref()
        .and_then(|settings| settings.language())
        .map(ChosenLanguage::code)
}

/// The `locale` of the account's settings as shown.
fn account_locale(app: &App) -> Option<String> {
    app.user_settings
        .queue
        .settings()
        .and_then(|settings| settings.locale().map(str::to_owned))
}

async fn send(events: &mpsc::Sender<CoreEvent>, action: UserAction) {
    events
        .send(CoreEvent::User(action))
        .await
        .expect("the runtime is running");
}

/// The JSON lines of a recording's file.
fn recorded(dir: &Path, file: &str) -> Vec<Value> {
    std::fs::read_to_string(dir.join(file))
        .expect("the recording")
        .lines()
        .map(|line| serde_json::from_str(line).expect("a JSON line"))
        .collect()
}

/// The repository's fixtures, with [`REMOTE_SCENARIO`] added to `scenarios/`.
fn fixtures() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("language_runtime_fixtures");
        if dir.exists() {
            std::fs::remove_dir_all(&dir).expect("remove the previous copy");
        }
        std::fs::create_dir_all(&dir).expect("make the copy");
        for entry in std::fs::read_dir(&repo).expect("the fixtures") {
            let entry = entry.expect("an entry");
            let name = entry.file_name();
            if name == "scenarios" {
                std::fs::create_dir_all(dir.join(&name)).expect("the scenarios of the copy");
                for inner in std::fs::read_dir(entry.path()).expect("the scenarios") {
                    let inner = inner.expect("an entry");
                    link(&inner.path(), &dir.join(&name).join(inner.file_name()));
                }
            } else {
                link(&entry.path(), &dir.join(&name));
            }
        }
        std::fs::write(
            dir.join("scenarios").join(format!("{REMOTE_SCENARIO}.toml")),
            format!(
                "extends = \"basic\"\n\n[settings]\n\n[[settings.step]]\nname = \"{REMOTE_STEP}\"\nset = {{ locale = \"de\" }}\n"
            ),
        )
        .expect("write the scenario");
        dir
    })
}

#[cfg(unix)]
fn link(from: &Path, to: &Path) {
    std::os::unix::fs::symlink(from, to).expect("link a fixture");
}

#[cfg(windows)]
fn link(from: &Path, to: &Path) {
    if from.is_dir() {
        std::os::windows::fs::symlink_dir(from, to).expect("link a fixture folder");
    } else {
        std::fs::copy(from, to).expect("copy a fixture");
    }
}

/// A language chosen on this machine is the one the next start begins in, before its first
/// snapshot (so before the window's first frame). The first run is forced to German: the
/// choice is written, the process keeps German; the second, not forced, starts in French.
#[tokio::test(flavor = "multi_thread")]
async fn starts_in_the_stored_language() {
    let _serial = serial().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = || Paths::under(dir.path());

    let (events, _applied, handle) = Runtime::new(config("basic", Some("de"), None), paths())
        .with_devserver_settings()
        .start();
    wait_for(&handle, "login and READY", gateway_ready).await;
    send(&events, UserAction::Language(LanguageAction::Choose("fr"))).await;
    wait_for(&handle, "French stored", |app| {
        machine_language(app) == Some("fr")
    })
    .await;
    assert_eq!(flaxative_i18n::language(), "de", "FLAXATIVE_LANG holds");
    handle.shutdown().await;

    let (_events, _applied, handle) = Runtime::new(config("basic", None, None), paths())
        .with_devserver_settings()
        .with_system_locale("ja-JP".to_owned())
        .start();
    let app = wait_for(&handle, "the settings loaded", settings_loaded).await;
    assert_eq!(machine_language(&app), Some("fr"));
    assert_eq!(flaxative_i18n::language(), "fr");
    // The account's `locale` (`en-US` in READY) is not adopted: the machine chose.
    wait_for(&handle, "login and READY", gateway_ready).await;
    assert_eq!(flaxative_i18n::language(), "fr");
    handle.shutdown().await;
}

/// `FLAXATIVE_LANG` wins over the system's locale and over the account's `locale`, which a
/// machine that never chose would otherwise adopt.
#[tokio::test(flavor = "multi_thread")]
async fn forced_language_wins() {
    let _serial = serial().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (_events, _applied, handle) =
        Runtime::new(config("basic", Some("ja"), None), Paths::under(dir.path()))
            .with_system_locale("de-DE".to_owned())
            .start();
    wait_for(&handle, "the settings loaded", settings_loaded).await;
    assert_eq!(flaxative_i18n::language(), "ja");
    let app = wait_for(&handle, "login and READY", gateway_ready).await;
    assert_eq!(app.machine.system_locale.as_deref(), Some("de-DE"));
    // READY's `en-US` was adopted by the machine, not by this run.
    wait_for(&handle, "the account's locale adopted", |app| {
        machine_language(app) == Some("en-US")
    })
    .await;
    assert_eq!(flaxative_i18n::language(), "ja");
    handle.shutdown().await;
}

/// `IDENTIFY` sends the language as `locale` and the system's locale as `system_locale`
/// (spec §5.5 rule 5). The machine never chose: the language is the system's, `fr`.
#[tokio::test(flavor = "multi_thread")]
async fn identify_carries_locale_and_system_locale() {
    let _serial = serial().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let record = dir.path().join("record");
    let (_events, _applied, handle) = Runtime::new(
        config("basic", None, Some(record.clone())),
        Paths::under(&dir.path().join("home")),
    )
    .with_system_locale("fr-CA".to_owned())
    .start();
    wait_for(&handle, "the settings loaded", settings_loaded).await;
    assert_eq!(flaxative_i18n::language(), "fr");
    wait_for(&handle, "login and READY", gateway_ready).await;
    handle.shutdown().await;

    let identify = recorded(&record, GATEWAY_FILE)
        .into_iter()
        .find(|line| line["dir"] == "send" && line["frame"]["op"] == 2)
        .expect("IDENTIFY was sent");
    let properties = &identify["frame"]["d"]["properties"];
    assert_eq!(properties["locale"], "fr", "{properties}");
    assert_eq!(properties["system_locale"], "fr-CA", "{properties}");
}

/// The picker writes the machine's language, applies it at once and patches the account's
/// `locale` (spec §5.5 rule 3).
#[tokio::test(flavor = "multi_thread")]
async fn choosing_a_language_patches_the_account_and_applies() {
    let _serial = serial().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let record = dir.path().join("record");
    let (events, _applied, handle) = Runtime::new(
        config("basic", None, Some(record.clone())),
        Paths::under(&dir.path().join("home")),
    )
    .start();
    wait_for(&handle, "login and READY", gateway_ready).await;
    wait_for_language("en-US").await;

    send(
        &events,
        UserAction::Language(LanguageAction::Choose("es-ES")),
    )
    .await;
    wait_for(&handle, "Spanish stored and shown", |app| {
        machine_language(app) == Some("es-ES") && account_locale(app).as_deref() == Some("es-ES")
    })
    .await;
    wait_for_language("es-ES").await;
    // Settled: the server's answer came back.
    tokio::time::sleep(Duration::from_millis(500)).await;
    handle.shutdown().await;
    assert_eq!(flaxative_i18n::language(), "es-ES");

    let patches: Vec<Value> = recorded(&record, REST_FILE)
        .into_iter()
        .filter(|line| line["method"] == "PATCH" && line["path"] == "/api/v1/users/@me/settings")
        .collect();
    assert_eq!(patches.len(), 1, "{patches:?}");
    assert_eq!(patches[0]["request"]["locale"], "es-ES");
    assert_eq!(patches[0]["status"], 200);
    assert_eq!(patches[0]["response"]["locale"], "es-ES");
}

/// A `locale` change made on the account's other device is adopted (spec §5.5 rule 4).
#[tokio::test(flavor = "multi_thread")]
async fn a_remote_locale_change_is_applied() {
    let _serial = serial().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (_events, _applied, handle) = Runtime::new(
        config(REMOTE_SCENARIO, None, None),
        Paths::under(dir.path()),
    )
    .with_devserver_fixtures(fixtures().to_path_buf())
    .start();
    wait_for(&handle, "login and READY", gateway_ready).await;
    wait_for_language("en-US").await;

    handle
        .settings_script()
        .expect("the devserver runs")
        .trigger(REMOTE_STEP)
        .expect("the step");
    wait_for(&handle, "the other device's locale", |app| {
        account_locale(app).as_deref() == Some("de")
    })
    .await;
    wait_for_language("de").await;
    let app = handle.snapshot();
    assert_eq!(machine_language(&app), Some("de"));
    handle.shutdown().await;
}
