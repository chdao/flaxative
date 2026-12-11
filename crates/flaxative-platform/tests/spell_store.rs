//! The dictionary store (i18n Task 32, spec §8.3) against a wiremock server on `127.0.0.1`:
//! no test contacts the dictionary host or any other, and every file is written under a
//! temporary directory. The package downloaded is `dictionary-en`, whose files the client
//! bundles, so the table's real sizes and SHA-256 are served.

use std::path::Path;
use std::time::Duration;

use flaxative_platform::spell_store::{SpellStore, StoreError, SystemPair};
use flaxative_platform::update::DownloadError;
use flaxative_spell::{BUNDLED_AFF, BUNDLED_DIC, Package, package_named};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn english() -> &'static Package {
    package_named("dictionary-en").expect("the table has English")
}

fn file_path(package: &Package, file: &str) -> String {
    format!("/dicts/{}@{}/{file}", package.name, package.version)
}

/// A store under `dir` downloading from `server`, with no system folders and no waits.
fn store(dir: &Path, server: &MockServer) -> SpellStore {
    let base = Url::parse(&format!("{}/dicts/", server.uri())).expect("url");
    SpellStore::new(dir)
        .with_base_url(&base)
        .expect("a loopback base")
        .with_system_dirs(Vec::new())
        .with_retry_delays(vec![Duration::from_millis(1); 3])
}

async fn serve(server: &MockServer, file: &str, body: impl Into<Vec<u8>>, times: u64) {
    Mock::given(method("GET"))
        .and(path(file_path(english(), file)))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(body.into()))
        .expect(times)
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_download_lands_in_the_cache_and_is_reused() {
    let server = MockServer::start().await;
    serve(&server, "index.aff", BUNDLED_AFF, 1).await;
    serve(&server, "index.dic", BUNDLED_DIC, 1).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store(dir.path(), &server);
    assert!(!store.is_cached(english()));

    let seen = std::sync::Mutex::new(Vec::new());
    store
        .download(english(), |percent| {
            seen.lock().expect("lock").push(percent)
        })
        .await
        .expect("downloaded");
    let seen = seen.into_inner().expect("lock");
    assert_eq!(seen.last(), Some(&100));
    assert!(seen.windows(2).all(|pair| pair[0] <= pair[1]), "{seen:?}");
    assert!(
        store
            .package_dir(english())
            .starts_with(dir.path().join("spellcheck"))
    );

    // Another start finds it and asks nothing (the mocks expect one request each).
    let again = self::store(dir.path(), &server);
    assert!(again.is_cached(english()));
    again
        .download(english(), |_| {})
        .await
        .expect("already there");
    let (aff, dic) = again.read_cached(english()).expect("verified");
    assert_eq!((aff.as_str(), dic.as_str()), (BUNDLED_AFF, BUNDLED_DIC));
}

#[tokio::test]
async fn a_file_with_a_wrong_hash_is_deleted() {
    let server = MockServer::start().await;
    // The right size, the wrong bytes: tried four times, then given up.
    let wrong = vec![b'x'; BUNDLED_AFF.len()];
    serve(&server, "index.aff", wrong, 4).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store(dir.path(), &server);
    let error = store
        .download(english(), |_| {})
        .await
        .expect_err("damaged");
    assert_eq!(error, StoreError::Download(DownloadError::Sha256Mismatch));
    let folder = store.package_dir(english());
    assert!(!folder.join("index.aff").exists());
    assert!(!folder.join("index.aff.part").exists());

    // A cached file changed on disk is deleted when it is read, never used.
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("index.aff"), vec![b'y'; BUNDLED_AFF.len()]).expect("write");
    std::fs::write(folder.join("index.dic"), BUNDLED_DIC).expect("write");
    assert!(store.is_cached(english()), "the sizes are the table's");
    assert_eq!(store.read_cached(english()), Err(StoreError::Damaged));
    assert!(!folder.join("index.aff").exists());
    assert!(!folder.join("index.dic").exists());
}

#[tokio::test]
async fn a_wrong_size_is_refused_before_hashing() {
    let server = MockServer::start().await;
    let mut longer = BUNDLED_AFF.as_bytes().to_vec();
    longer.extend_from_slice(b"# more\n");
    serve(&server, "index.aff", longer, 4).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store(dir.path(), &server);
    let error = store
        .download(english(), |_| {})
        .await
        .expect_err("too large");
    assert_eq!(error, StoreError::Download(DownloadError::TooLarge));
    assert!(!store.package_dir(english()).join("index.aff").exists());

    // In the cache: a file of another size is not even read.
    let folder = store.package_dir(english());
    std::fs::create_dir_all(&folder).expect("folder");
    std::fs::write(folder.join("index.aff"), "SET UTF-8\n").expect("write");
    std::fs::write(folder.join("index.dic"), BUNDLED_DIC).expect("write");
    assert!(!store.is_cached(english()));
    assert_eq!(store.read_cached(english()), Err(StoreError::Damaged));
}

#[tokio::test]
async fn store_refuses_other_hosts() {
    // No base off the loopback interface is taken.
    for refused in [
        "https://example.org/dicts/",
        "http://192.0.2.1/dicts/",
        "https://127.0.0.1/dicts/",
    ] {
        let url = Url::parse(refused).expect("url");
        assert!(
            SpellStore::new(Path::new("unused"))
                .with_base_url(&url)
                .is_none(),
            "{refused}"
        );
    }
    // A redirect off the list is not followed.
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(
            ResponseTemplate::new(302).insert_header("Location", "http://example.invalid/x"),
        )
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store(dir.path(), &server).with_retry_delays(Vec::new());
    let error = store
        .download(english(), |_| {})
        .await
        .expect_err("refused");
    assert_eq!(error, StoreError::Download(DownloadError::Http(302)));
}

#[tokio::test]
async fn retries_then_fails() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(503))
        .expect(4)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store(dir.path(), &server);
    let error = store.download(english(), |_| {}).await.expect_err("fails");
    assert_eq!(error, StoreError::Download(DownloadError::Http(503)));
}

#[tokio::test]
async fn forbidden_downloads_ask_nothing() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().expect("temp dir");
    let store = store(dir.path(), &server).without_downloads();
    assert!(!store.downloads_allowed());
    assert_eq!(
        store.download(english(), |_| {}).await,
        Err(StoreError::Forbidden)
    );
}

#[test]
fn a_system_dictionary_is_found_by_its_names() {
    let dir = tempfile::tempdir().expect("temp dir");
    let french = package_named("dictionary-fr").expect("French");
    let german = package_named("dictionary-de").expect("German");
    let store = SpellStore::new(dir.path()).with_system_dirs(vec![dir.path().to_path_buf()]);
    assert_eq!(store.system_pair("fr", french), None);

    for name in ["fr_FR", "de_AT"] {
        std::fs::write(dir.path().join(format!("{name}.aff")), BUNDLED_AFF).expect("aff");
        std::fs::write(dir.path().join(format!("{name}.dic")), BUNDLED_DIC).expect("dic");
    }
    let french_pair = store.system_pair("fr", french).expect("fr_FR");
    assert_eq!(french_pair.aff, dir.path().join("fr_FR.aff"));
    // German has one dictionary in the table: any region of it serves.
    let german_pair = store.system_pair("de", german).expect("de_AT");
    assert_eq!(german_pair.dic, dir.path().join("de_AT.dic"));
    let (aff, dic) = SpellStore::read_system(&german_pair).expect("read");
    assert_eq!(
        (aff.len(), dic.len()),
        (BUNDLED_AFF.len(), BUNDLED_DIC.len())
    );

    // A legacy encoding is refused, not mangled.
    std::fs::write(dir.path().join("latin1.aff"), b"SET ISO8859-1\n\xe9\n").expect("aff");
    std::fs::write(dir.path().join("latin1.dic"), b"1\n\xe9t\xe9\n").expect("dic");
    let latin = SystemPair {
        aff: dir.path().join("latin1.aff"),
        dic: dir.path().join("latin1.dic"),
    };
    assert_eq!(SpellStore::read_system(&latin), Err(StoreError::NotUtf8));
}
