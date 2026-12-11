//! Spellcheck at run time (i18n plan Task 32; spec §8.3, §8.5): `spell_rt::SpellRuntime`
//! against a wiremock server on `127.0.0.1` and dictionaries in temporary directories. No test
//! contacts the dictionary host or any other, reads the system's dictionary folders or the
//! user's data. A "French" package is served with the bundled English files (the only ones
//! whose real SHA-256 the tests have), under a version of its own.

use std::io::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use flaxative::Config;
use flaxative::spell_rt::{self, SpellRuntime};
use flaxative_platform::spell_store::SpellStore;
use flaxative_spell::{BUNDLED_AFF, BUNDLED_DIC, FileSpec, Package, package_named};
use flaxative_ui::spell::{DictionaryState, SpellLanguages, Speller};
use futures_util::FutureExt as _;
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The name of the threads of the tests' tokio runtime: the blocking pool's too.
const POOL: &str = "spell-test-pool";
const STEP: Duration = Duration::from_secs(20);

fn runtime() -> tokio::runtime::Runtime {
    logs();
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name(POOL)
        .enable_all()
        .build()
        .expect("a runtime")
}

/// Everything logged by this test binary (one global subscriber, thread names on).
fn logs() -> &'static Mutex<Vec<u8>> {
    static LOGS: OnceLock<&'static Mutex<Vec<u8>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: &'static Mutex<Vec<u8>> = Box::leak(Box::new(Mutex::new(Vec::new())));
        let writer = move || Sink(logs);
        tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::new(
                "flaxative=debug,flaxative_platform=debug",
            ))
            .with_ansi(false)
            .with_thread_names(true)
            .with_writer(writer)
            .init();
        logs
    })
}

struct Sink(&'static Mutex<Vec<u8>>);

impl std::io::Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().expect("logs").extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn logged() -> String {
    String::from_utf8_lossy(&logs().lock().expect("logs")).into_owned()
}

fn english_files() -> (FileSpec, FileSpec) {
    let english = package_named("dictionary-en").expect("English");
    (english.aff, english.dic)
}

/// `dictionary-fr`, served with the English files.
fn french() -> Package {
    let (aff, dic) = english_files();
    Package {
        name: "dictionary-fr",
        version: "0.0.0-test",
        aff,
        dic,
    }
}

fn url_path(package: &Package, file: &str) -> String {
    format!("/dicts/{}@{}/{file}", package.name, package.version)
}

/// A store under `dir`, downloading from `server` (or from a closed port), with the system
/// folders given and no waits between tries.
fn store(dir: &Path, server: Option<&MockServer>, system: Vec<std::path::PathBuf>) -> SpellStore {
    let base = server.map_or_else(
        || "http://127.0.0.1:9/dicts/".to_owned(),
        |server| format!("{}/dicts/", server.uri()),
    );
    SpellStore::new(dir)
        .with_base_url(&Url::parse(&base).expect("url"))
        .expect("loopback")
        .with_system_dirs(system)
        .with_retry_delays(vec![Duration::from_millis(1); 3])
}

fn speller(rt: &tokio::runtime::Runtime, store: SpellStore) -> SpellRuntime {
    SpellRuntime::start_with_table(
        store,
        rt.handle().clone(),
        vec!["en-US".to_owned()],
        vec![french()],
    )
}

fn picked(tags: &[&str]) -> SpellLanguages {
    SpellLanguages {
        languages: tags.iter().map(|tag| (*tag).to_owned()).collect(),
        auto_detect: false,
        personal: Vec::new(),
    }
}

fn state(speller: &SpellRuntime, tag: &str) -> DictionaryState {
    speller
        .status()
        .into_iter()
        .find(|status| status.tag == tag)
        .map(|status| status.state)
        .expect("a tag of the table")
}

/// Waits until `tag`'s dictionary is in a state `done` accepts.
fn wait_for(
    speller: &SpellRuntime,
    tag: &str,
    done: impl Fn(DictionaryState) -> bool,
) -> DictionaryState {
    let until = Instant::now() + STEP;
    loop {
        let now = state(speller, tag);
        if done(now) {
            return now;
        }
        assert!(Instant::now() < until, "{tag} is still {now:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn words<'a>(text: &'a str, ranges: &[std::ops::Range<usize>]) -> Vec<&'a str> {
    ranges.iter().map(|range| &text[range.clone()]).collect()
}

async fn serve_french(server: &MockServer, times: u64) {
    let package = french();
    for (file, body) in [("index.aff", BUNDLED_AFF), ("index.dic", BUNDLED_DIC)] {
        Mock::given(method("GET"))
            .and(path(url_path(&package, file)))
            .respond_with(ResponseTemplate::new(200).set_body_string(body))
            .expect(times)
            .mount(server)
            .await;
    }
}

#[test]
fn english_works_with_no_network() {
    let rt = runtime();
    let dir = tempfile::tempdir().expect("temp dir");
    let speller = speller(&rt, store(dir.path(), None, Vec::new()));
    let text = "This sentnce has one typo.".to_owned();
    for languages in [
        SpellLanguages::default(),
        picked(&["en-US"]),
        SpellLanguages {
            auto_detect: true,
            ..SpellLanguages::default()
        },
    ] {
        let ranges = rt.block_on(speller.check(text.clone(), languages));
        assert_eq!(words(&text, &ranges), ["sentnce"]);
    }
    let suggestions = rt.block_on(speller.suggest("sentnce".to_owned(), picked(&["en-US"])));
    assert!(
        suggestions.iter().any(|word| word == "sentence"),
        "{suggestions:?}"
    );
    assert!(suggestions.len() <= 12);
    assert_eq!(state(&speller, "en-US"), DictionaryState::Bundled);
    assert_eq!(state(&speller, "en"), DictionaryState::Bundled);
    assert_eq!(state(&speller, "fr"), DictionaryState::Absent);
    assert_eq!(speller.status().len(), flaxative_spell::LANGUAGES.len());
}

#[test]
fn a_system_dictionary_is_preferred_to_a_download() {
    let rt = runtime();
    let server = rt.block_on(MockServer::start());
    rt.block_on(serve_french(&server, 0));
    let dir = tempfile::tempdir().expect("temp dir");
    let system = tempfile::tempdir().expect("system dir");
    std::fs::write(system.path().join("fr_FR.aff"), BUNDLED_AFF).expect("aff");
    std::fs::write(system.path().join("fr_FR.dic"), BUNDLED_DIC).expect("dic");
    let speller = speller(
        &rt,
        store(dir.path(), Some(&server), vec![system.path().to_path_buf()]),
    );
    speller.ensure("fr".to_owned());
    assert_eq!(
        wait_for(&speller, "fr", |state| state == DictionaryState::Installed),
        DictionaryState::Installed
    );
    let text = "This sentnce".to_owned();
    let ranges = rt.block_on(speller.check(text.clone(), picked(&["fr"])));
    assert_eq!(words(&text, &ranges), ["sentnce"]);
    assert!(
        rt.block_on(server.received_requests())
            .unwrap_or_default()
            .is_empty()
    );
}

#[test]
fn a_download_lands_in_the_cache_and_is_reused() {
    let rt = runtime();
    let server = rt.block_on(MockServer::start());
    rt.block_on(serve_french(&server, 1));
    let dir = tempfile::tempdir().expect("temp dir");
    {
        let speller = speller(&rt, store(dir.path(), Some(&server), Vec::new()));
        // While it is not here, the picked language is simply not checked.
        speller.ensure("fr".to_owned());
        wait_for(&speller, "fr", |state| state == DictionaryState::Ready);
        let text = "This sentnce".to_owned();
        let ranges = rt.block_on(speller.check(text.clone(), picked(&["fr"])));
        assert_eq!(words(&text, &ranges), ["sentnce"]);
    }
    assert!(
        dir.path()
            .join("spellcheck/dictionary-fr@0.0.0-test/index.dic")
            .is_file()
    );

    // The next run finds it in the cache and asks nothing (one request per file in all).
    let speller = speller(&rt, store(dir.path(), Some(&server), Vec::new()));
    wait_for(&speller, "fr", |state| state == DictionaryState::Ready);
    speller.ensure("fr".to_owned());
    let text = "Another sentnce".to_owned();
    let ranges = rt.block_on(speller.check(text.clone(), picked(&["fr"])));
    assert_eq!(words(&text, &ranges), ["sentnce"]);
    assert_eq!(state(&speller, "fr"), DictionaryState::Ready);
    assert_eq!(
        rt.block_on(server.received_requests())
            .unwrap_or_default()
            .len(),
        2
    );
}

#[test]
fn a_file_with_a_wrong_hash_is_deleted() {
    let rt = runtime();
    let server = rt.block_on(MockServer::start());
    let package = french();
    rt.block_on(
        Mock::given(method("GET"))
            .and(path(url_path(&package, "index.aff")))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![b'x'; BUNDLED_AFF.len()]))
            .mount(&server),
    );
    let dir = tempfile::tempdir().expect("temp dir");
    let speller = speller(&rt, store(dir.path(), Some(&server), Vec::new()));
    speller.ensure("fr".to_owned());
    wait_for(&speller, "fr", |state| state == DictionaryState::Failed);
    let folder = dir.path().join("spellcheck/dictionary-fr@0.0.0-test");
    assert!(!folder.join("index.aff").exists());
    assert!(!folder.join("index.aff.part").exists());
    // Not checked with it, and no marks from another language.
    let text = "This sentnce".to_owned();
    assert!(rt.block_on(speller.check(text, picked(&["fr"]))).is_empty());
}

#[test]
fn store_refuses_other_hosts() {
    for refused in [
        "https://fluxerstatic.com/desktop/spellcheck/dictionaries/",
        "http://example.org/",
        "http://192.0.2.7/",
    ] {
        assert!(
            !spell_rt::is_test_base(&Url::parse(refused).expect("url")),
            "{refused}"
        );
    }
    assert!(spell_rt::is_test_base(
        &Url::parse("http://127.0.0.1:1/").expect("url")
    ));
    // A fixture run fetches nothing from the internet.
    let devserver = Config {
        devserver: Some("basic".to_owned()),
        ..Config::default()
    };
    assert!(!spell_rt::store_for(&devserver, Path::new("unused")).downloads_allowed());
    assert!(spell_rt::store_for(&Config::default(), Path::new("unused")).downloads_allowed());
}

#[test]
fn retries_then_fails_and_reports_failed() {
    let rt = runtime();
    let server = rt.block_on(MockServer::start());
    rt.block_on(
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(503))
            .mount(&server),
    );
    let dir = tempfile::tempdir().expect("temp dir");
    let speller = speller(&rt, store(dir.path(), Some(&server), Vec::new()));
    speller.ensure("fr".to_owned());
    wait_for(&speller, "fr", |state| state == DictionaryState::Failed);
    // The first try and three more.
    assert_eq!(
        rt.block_on(server.received_requests())
            .unwrap_or_default()
            .len(),
        4
    );
    // A check does not start it again; asking does.
    let _ = rt.block_on(speller.check("Bonjour".to_owned(), picked(&["fr"])));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        rt.block_on(server.received_requests())
            .unwrap_or_default()
            .len(),
        4
    );
    speller.ensure("fr".to_owned());
    wait_for(&speller, "fr", |state| state == DictionaryState::Failed);
    let until = Instant::now() + STEP;
    while rt
        .block_on(server.received_requests())
        .unwrap_or_default()
        .len()
        < 8
    {
        assert!(Instant::now() < until, "not tried again");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn detect_downloads_only_after_three_detections() {
    let rt = runtime();
    let server = rt.block_on(MockServer::start());
    rt.block_on(serve_french(&server, 1));
    let dir = tempfile::tempdir().expect("temp dir");
    let speller = speller(&rt, store(dir.path(), Some(&server), Vec::new()));
    let detect = SpellLanguages {
        auto_detect: true,
        ..SpellLanguages::default()
    };
    let text =
        "Bonjour, je voudrais savoir où se trouve la gare et combien coûte un billet pour Paris.";
    for _ in 0..2 {
        // French is detected but not here: nothing is checked, nothing is marked.
        let ranges = rt.block_on(speller.check(text.to_owned(), detect.clone()));
        assert!(ranges.is_empty());
    }
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        rt.block_on(server.received_requests())
            .unwrap_or_default()
            .is_empty()
    );
    assert_eq!(state(&speller, "fr"), DictionaryState::Absent);
    let _ = rt.block_on(speller.check(text.to_owned(), detect));
    wait_for(&speller, "fr", |state| state == DictionaryState::Ready);
}

#[test]
fn personal_words_rebuild_the_checker() {
    let rt = runtime();
    let dir = tempfile::tempdir().expect("temp dir");
    let speller = speller(&rt, store(dir.path(), None, Vec::new()));
    let text = "Zorblax met Flaxative".to_owned();
    let ranges = rt.block_on(speller.check(text.clone(), picked(&["en-US"])));
    assert_eq!(words(&text, &ranges), ["Zorblax"]);
    let mut languages = picked(&["en-US"]);
    languages.personal = vec!["zorblax".to_owned()];
    assert!(
        rt.block_on(speller.check(text.clone(), languages))
            .is_empty()
    );
    let ranges = rt.block_on(speller.check(text.clone(), picked(&["en-US"])));
    assert_eq!(words(&text, &ranges), ["Zorblax"]);
}

#[test]
fn nothing_is_logged_of_the_text() {
    let rt = runtime();
    let dir = tempfile::tempdir().expect("temp dir");
    let speller = speller(&rt, store(dir.path(), None, Vec::new()));
    let secret = "Qwxyzzyplugh";
    let text = format!("A secret word, {secret}, and a typo: recieve.");
    let mut languages = SpellLanguages {
        auto_detect: true,
        ..SpellLanguages::default()
    };
    let _ = rt.block_on(speller.check(text.clone(), languages.clone()));
    let _ = rt.block_on(speller.suggest(secret.to_owned(), languages.clone()));
    languages.personal = vec!["Personalwordxyz".to_owned()];
    let _ = rt.block_on(speller.check(text, languages));
    let logged = logged();
    assert!(logged.contains("a text was checked"), "{logged}");
    for leaked in [secret, "recieve", "Personalwordxyz"] {
        assert!(!logged.contains(leaked), "{leaked} was logged");
    }
}

#[test]
fn forbid_variable_disables_downloads() {
    let rt = runtime();
    let server = rt.block_on(MockServer::start());
    rt.block_on(serve_french(&server, 0));
    let base = format!("{}/dicts/", server.uri());
    let env = |name: &str| match name {
        "FLAXATIVE_SPELL_BASE_URL" => Some(base.clone()),
        "FLUXER_SPELL_FORBID" => Some("1".to_owned()),
        _ => None,
    };
    let config = Config::parse(["flaxative"], env).expect("config");
    let dir = tempfile::tempdir().expect("temp dir");
    let store = spell_rt::store_for(&config, dir.path()).with_system_dirs(Vec::new());
    assert!(!store.downloads_allowed());
    let speller = speller(&rt, store);
    speller.ensure("fr".to_owned());
    let _ = rt.block_on(speller.check("Bonjour".to_owned(), picked(&["fr"])));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(state(&speller, "fr"), DictionaryState::Absent);
    // English still works.
    let text = "One typo: recieve".to_owned();
    let ranges = rt.block_on(speller.check(text.clone(), picked(&["en-US"])));
    assert_eq!(words(&text, &ranges), ["recieve"]);
}

#[test]
fn check_runs_off_the_ui_thread() {
    let rt = runtime();
    let dir = tempfile::tempdir().expect("temp dir");
    let speller = Arc::new(speller(&rt, store(dir.path(), None, Vec::new())));
    // Polling the future does no work: it only waits for the blocking pool's answer.
    let started = Instant::now();
    let mut check = speller.check("A sentnce".to_owned(), picked(&["en-US"]));
    let _ = (&mut check).now_or_never();
    assert!(
        started.elapsed() < Duration::from_millis(50),
        "{:?}",
        started.elapsed()
    );
    let ranges = rt.block_on(check);
    assert_eq!(words("A sentnce", &ranges), ["sentnce"]);
    let suggest = speller.suggest("sentnce".to_owned(), picked(&["en-US"]));
    assert!(!rt.block_on(suggest).is_empty());
    // Every check of this binary ran on the runtime's threads, never on a test's.
    let logged = logged();
    let lines: Vec<&str> = logged
        .lines()
        .filter(|line| {
            line.contains("a text was checked") || line.contains("suggestions were made")
        })
        .collect();
    assert!(!lines.is_empty());
    for line in lines {
        assert!(line.contains(POOL), "{line}");
    }
}

#[test]
fn a_dictionary_that_does_not_parse_is_failed() {
    // The original's Turkish does not load with `spellbook` (Task 29): reported, not a panic.
    let rt = runtime();
    let dir = tempfile::tempdir().expect("temp dir");
    let aff = "SET UTF-8\nFLAG num\nSFX 0 N 1\nSFX 0 0 de .\n";
    let dic = "1\nkelime\n";
    let spec = |text: &str| {
        use sha2::Digest as _;
        let digest = sha2::Sha256::digest(text.as_bytes());
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        FileSpec {
            size: text.len() as u64,
            sha256: Box::leak(hex.into_boxed_str()),
        }
    };
    let turkish = Package {
        name: "dictionary-tr",
        version: "0.0.0-test",
        aff: spec(aff),
        dic: spec(dic),
    };
    let folder = dir.path().join("spellcheck/dictionary-tr@0.0.0-test");
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::File::create(folder.join("index.aff"))
        .and_then(|mut file| file.write_all(aff.as_bytes()))
        .expect("aff");
    std::fs::write(folder.join("index.dic"), dic).expect("dic");
    let speller = SpellRuntime::start_with_table(
        store(dir.path(), None, Vec::new()).without_downloads(),
        rt.handle().clone(),
        vec!["en-US".to_owned()],
        vec![turkish],
    );
    wait_for(&speller, "tr", |state| state == DictionaryState::Ready);
    let ranges = rt.block_on(speller.check("Merhaba dünya".to_owned(), picked(&["tr"])));
    assert!(ranges.is_empty());
    assert_eq!(state(&speller, "tr"), DictionaryState::Failed);
    // English beside it still works.
    let text = "Merhaba sentnce".to_owned();
    let ranges = rt.block_on(speller.check(text.clone(), picked(&["tr", "en-US"])));
    assert_eq!(words(&text, &ranges), ["Merhaba", "sentnce"]);
}
