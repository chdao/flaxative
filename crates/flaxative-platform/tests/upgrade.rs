//! The one-way upgrade to the per-account layout (multi-instance plan, Task 8; spec §10.4),
//! in a temporary directory: from the recorded one-account `settings.toml` of
//! `fixtures/upgrade/one_account/` and a cache built here from `fixtures/gateway/ready.json`,
//! and the move of the token to the account's keyring entry, on a `MemoryTokenStore` (never
//! the OS keyring).

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use flaxative_core::client::AccountKey;
use flaxative_core::machine::settings::AccountRecord;
use flaxative_platform::accounts::{account_cache_dir, account_config_dir, load_client};
use flaxative_platform::secrets::{
    MemoryTokenStore, SecretsError, TokenCall, TokenStore, account_entry_user,
};
use flaxative_platform::upgrade::{
    UPGRADE_STEPS, UpgradeOutcome, backup_file, interrupted_upgrade, rekey_token, upgrade_if_needed,
};
use flaxative_platform::{Cache, Paths, settings};
use fluxer_proto::{Message, ReadyPayload, Snowflake};
use secrecy::{ExposeSecret, SecretString};
use url::Url;

const SETTINGS: &str = include_str!("../../../fixtures/upgrade/one_account/settings.toml");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MESSAGES_PAGE: &str = include_str!("../../../fixtures/rest/messages_page.json");
const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
/// The user of `fixtures/gateway/ready.json`.
const USER: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The fixture's instance and its keyring entry in the one-account layout.
const INSTANCE: &str = "http://127.0.0.1:4567/";
const HOST_ENTRY: &str = "http://127.0.0.1:4567";

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("READY payload")
}

fn messages() -> Vec<Message> {
    serde_json::from_str(MESSAGES_PAGE).expect("messages fixture")
}

fn instance() -> Url {
    Url::parse(INSTANCE).expect("a URL")
}

/// The recorded one-account install under `root`: its `settings.toml` and, with `cache`, a
/// `cache.sqlite3` holding the fixture's `READY` and a page of messages.
fn one_account_install(root: &Path, cache: bool) -> Paths {
    let paths = Paths::under(root);
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    fs::write(settings::file(&paths), SETTINGS).expect("settings.toml");
    if cache {
        let cache = Cache::open(&paths);
        assert!(!cache.is_in_memory());
        cache.put_ready(&ready()).expect("put READY");
        let page = messages();
        cache
            .put_messages(page[0].channel_id, &page)
            .expect("put messages");
    }
    paths
}

/// Every file under `root` by its path relative to it, with its bytes; the SQLite files
/// (`cache.sqlite3` and what may sit beside it) are left out: they are compared by content
/// (plan decision 16).
fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                walk(root, &path, out);
            } else if !path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("cache.sqlite3"))
            {
                let relative = path.strip_prefix(root).expect("under root").to_owned();
                out.insert(relative, fs::read(&path).expect("read"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// Every path under `root`, files and folders.
fn all_paths(root: &Path) -> Vec<PathBuf> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries {
            let path = entry.expect("an entry").path();
            out.push(path.strip_prefix(root).expect("under root").to_owned());
            if path.is_dir() {
                walk(root, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// What account 1's cache holds: its `READY` and the fixture channel's messages.
fn account_cache_content(paths: &Paths) -> (Option<ReadyPayload>, Vec<Message>) {
    assert!(Cache::account_file(paths, AccountKey::FIRST).is_file());
    let cache = Cache::open_account(paths, AccountKey::FIRST);
    let channel = messages()[0].channel_id;
    (
        cache.get_ready().expect("get READY"),
        cache.get_messages(channel, 200).expect("get messages"),
    )
}

/// The fixture's one-account settings as today's client loads them.
fn old_settings() -> flaxative_core::persist::LocalSettings {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = one_account_install(dir.path(), false);
    settings::load(&paths)
}

fn record(paths: &Paths) -> AccountRecord {
    let client = load_client(paths).expect("the per-account layout");
    assert_eq!(client.accounts.accounts.len(), 1);
    client.accounts.accounts[0].clone()
}

#[test]
fn upgrade_moves_each_table_to_its_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = one_account_install(dir.path(), true);
    assert!(matches!(
        upgrade_if_needed(&paths),
        UpgradeOutcome::Upgraded { .. }
    ));

    let (machine, local) = old_settings().split();
    let client = load_client(&paths).expect("the per-account layout");
    assert_eq!(client.machine, machine);
    assert_eq!(client.accounts.front, Some(AccountKey::FIRST));
    assert_eq!(client.accounts.next_key, 2);
    assert_eq!(client.accounts.accounts[0].instance, instance());
    assert_eq!(client.locals.get(&AccountKey::FIRST), Some(&local));
    assert_eq!(client.locals.len(), 1);

    let machine_text = fs::read_to_string(settings::file(&paths)).expect("settings.toml");
    let account_text =
        fs::read_to_string(account_config_dir(&paths, AccountKey::FIRST).join("account.toml"))
            .expect("account.toml");
    for account_only in [
        "half a thought",
        "a second draft",
        "from:ada",
        "example.org",
        "[navigation",
        "[voice.volumes]",
        "local_mutes",
        "[voice.soundboard]",
        "[voice.entrance]",
        "[voice.stream_audio]",
        "quiet-otter",
    ] {
        assert!(
            account_text.contains(account_only),
            "{account_only} in account.toml"
        );
        assert!(
            !machine_text.contains(account_only),
            "{account_only} not in settings.toml"
        );
    }
    for machine_only in [
        "[rejoin_voice]",
        "installation_id = \"00000000-0000-4000-8000-000000000008\"",
        "upgrade-fixture-status-token-made-up",
        "[voice.settings]",
        "[media]",
        "[shell]",
        "[appearance]",
        "hide_crosspost_nudge = true",
        "[[accounts]]",
        "front = 1",
        "next_account_key = 2",
    ] {
        assert!(
            machine_text.contains(machine_only),
            "{machine_only} in settings.toml"
        );
        assert!(
            !account_text.contains(machine_only),
            "{machine_only} not in account.toml"
        );
    }
    // The instance URL is the account list's, not a top-level key any more.
    assert!(
        !machine_text
            .lines()
            .take_while(|line| !line.starts_with('['))
            .any(|line| line.starts_with("instance_url"))
    );
}

#[test]
fn upgrade_keeps_a_backup_named_pre_accounts() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = one_account_install(dir.path(), true);
    let _ = upgrade_if_needed(&paths);
    assert_eq!(
        backup_file(&paths),
        paths.config_dir.join("settings.toml.pre-accounts")
    );
    assert_eq!(
        fs::read_to_string(backup_file(&paths)).expect("the backup"),
        SETTINGS
    );

    // A backup already there (an earlier upgrade's) is kept as it is.
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = one_account_install(dir.path(), false);
    fs::write(backup_file(&paths), "# an earlier backup\n").expect("backup");
    let _ = upgrade_if_needed(&paths);
    assert_eq!(
        fs::read_to_string(backup_file(&paths)).expect("the backup"),
        "# an earlier backup\n"
    );
    // And never deleted: not by a start that has nothing to do either.
    assert_eq!(upgrade_if_needed(&paths), UpgradeOutcome::NothingToDo);
    assert!(backup_file(&paths).is_file());
}

#[test]
fn upgrade_moves_the_cache() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = one_account_install(dir.path(), true);
    let _ = upgrade_if_needed(&paths);
    assert!(!Cache::file(&paths).exists(), "the old cache file is gone");
    assert_eq!(
        Cache::account_file(&paths, AccountKey::FIRST),
        account_cache_dir(&paths, AccountKey::FIRST).join("cache.sqlite3")
    );
    let (cached_ready, cached_messages) = account_cache_content(&paths);
    assert_eq!(cached_ready, Some(ready()));
    assert_eq!(cached_messages.len(), messages().len());
}

#[test]
fn upgrade_reads_the_user_id_from_the_cache() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = one_account_install(dir.path(), true);
    assert_eq!(
        upgrade_if_needed(&paths),
        UpgradeOutcome::Upgraded {
            key: AccountKey::FIRST,
            user_id: Some(USER),
        }
    );
    let user = ready().user;
    assert_eq!(
        record(&paths),
        AccountRecord {
            key: AccountKey::FIRST,
            instance: instance(),
            user_id: Some(USER),
            username: Some(user.username),
            avatar: user.avatar,
            collapsed: false,
        }
    );
}

#[test]
fn upgrade_without_cache_leaves_user_id_unknown() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = one_account_install(dir.path(), false);
    assert_eq!(
        upgrade_if_needed(&paths),
        UpgradeOutcome::Upgraded {
            key: AccountKey::FIRST,
            user_id: None,
        }
    );
    assert_eq!(
        record(&paths),
        AccountRecord {
            key: AccountKey::FIRST,
            instance: instance(),
            user_id: None,
            username: None,
            avatar: None,
            collapsed: false,
        }
    );
    // No cache was made up for it.
    assert!(!Cache::account_file(&paths, AccountKey::FIRST).exists());
    assert!(!Cache::file(&paths).exists());
}

#[test]
fn upgrade_twice_is_nothing_to_do() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = one_account_install(dir.path(), true);
    assert!(matches!(
        upgrade_if_needed(&paths),
        UpgradeOutcome::Upgraded { .. }
    ));
    let after_first = files(dir.path());
    assert_eq!(upgrade_if_needed(&paths), UpgradeOutcome::NothingToDo);
    assert_eq!(files(dir.path()), after_first);
    assert_eq!(account_cache_content(&paths).0, Some(ready()));
}

#[test]
fn upgrade_resumes_after_a_stop_at_every_step() {
    let reference = tempfile::tempdir().expect("temp dir");
    let reference_paths = one_account_install(reference.path(), true);
    // The upgrade stamps the account's `changed_at` from the released `settings.toml`'s
    // modification time; each profile below is written later, maybe in another second (as
    // on a slow runner), so each gets the reference's.
    let released_at = fs::metadata(settings::file(&reference_paths))
        .and_then(|metadata| metadata.modified())
        .expect("the reference's modification time");
    let reference_outcome = upgrade_if_needed(&reference_paths);
    assert_eq!(
        reference_outcome,
        UpgradeOutcome::Upgraded {
            key: AccountKey::FIRST,
            user_id: Some(USER),
        }
    );
    let reference_files = files(reference.path());
    let reference_cache = account_cache_content(&reference_paths);

    assert_eq!(UPGRADE_STEPS, 5);
    for k in 1..=UPGRADE_STEPS {
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = one_account_install(dir.path(), true);
        fs::File::options()
            .write(true)
            .open(settings::file(&paths))
            .and_then(|file| file.set_modified(released_at))
            .expect("the released file's modification time");
        interrupted_upgrade(&paths, k).expect("the first steps");
        let outcome = upgrade_if_needed(&paths);
        if k < UPGRADE_STEPS {
            // Before the commit point the next start does the upgrade again.
            assert_eq!(outcome, reference_outcome, "stopped after step {k}");
        } else {
            assert_eq!(
                outcome,
                UpgradeOutcome::NothingToDo,
                "stopped after step {k}"
            );
        }
        assert_eq!(files(dir.path()), reference_files, "stopped after step {k}");
        assert_eq!(
            account_cache_content(&paths),
            reference_cache,
            "stopped after step {k}"
        );
        assert!(!Cache::file(&paths).exists(), "stopped after step {k}");
    }
}

/// An upgraded install with a second account, then an older build (spec Q7) that rewrote
/// `settings.toml` as a one-account file (another draft) and made a new `cache.sqlite3`
/// (a `READY`, no messages). Returns the bytes of every file under the account folders.
fn downgraded_install(root: &Path) -> (Paths, BTreeMap<PathBuf, Vec<u8>>) {
    let paths = one_account_install(root, true);
    assert!(matches!(
        upgrade_if_needed(&paths),
        UpgradeOutcome::Upgraded { .. }
    ));
    let second = AccountKey::from_stored(2).expect("key 2");
    fs::create_dir_all(account_config_dir(&paths, second)).expect("account 2");
    fs::write(
        account_config_dir(&paths, second).join("account.toml"),
        "# account 2\n",
    )
    .expect("account 2's file");
    let accounts_before: BTreeMap<_, _> = files(root)
        .into_iter()
        .filter(|(path, _)| path.components().any(|part| part.as_os_str() == "accounts"))
        .collect();
    assert!(!accounts_before.is_empty());

    fs::write(
        settings::file(&paths),
        SETTINGS.replace("half a thought", "a thought of the older build"),
    )
    .expect("the older build's settings.toml");
    Cache::open(&paths).put_ready(&ready()).expect("put READY");
    (paths, accounts_before)
}

fn assert_upgraded_past_the_accounts_on_disk(
    root: &Path,
    paths: &Paths,
    accounts_before: &BTreeMap<PathBuf, Vec<u8>>,
    context: &str,
) {
    let third = AccountKey::from_stored(3).expect("key 3");
    // The accounts already on disk are left as they were.
    for (path, bytes) in accounts_before {
        assert_eq!(
            fs::read(root.join(path)).ok().as_ref(),
            Some(bytes),
            "{} {context}",
            path.display()
        );
    }
    assert_eq!(
        account_cache_content(paths).1.len(),
        messages().len(),
        "account 1's cache {context}"
    );
    // The older build's account is a new one, the same user on the same instance as
    // account 1.
    assert!(
        fs::read_to_string(account_config_dir(paths, third).join("account.toml"))
            .expect("account 3's file")
            .contains("a thought of the older build"),
        "{context}"
    );
    assert!(Cache::account_file(paths, third).is_file(), "{context}");
    assert!(!Cache::file(paths).exists(), "{context}");
    assert!(
        !account_config_dir(paths, AccountKey::from_stored(4).expect("key 4")).exists(),
        "{context}"
    );
    // #1342: the load lists account 1 again and merges account 3 into it (same user, same
    // instance): account 1's data, with the older build's draft added; account 3's folders
    // go. Account 2's file names no account (an earlier build's): it is not listed.
    let client = load_client(paths).expect("the per-account layout");
    let first = AccountKey::FIRST;
    assert_eq!(
        client
            .accounts
            .accounts
            .iter()
            .map(|record| record.key)
            .collect::<Vec<_>>(),
        [first],
        "{context}"
    );
    assert_eq!(client.accounts.front, Some(first), "{context}");
    assert_eq!(client.accounts.next_key, 4, "{context}");
    assert_eq!(client.released_tokens, [first].into(), "{context}");
    assert_eq!(
        client.locals[&first]
            .drafts
            .values()
            .cloned()
            .collect::<Vec<_>>(),
        [
            "a thought of the older build",
            "a second draft\nwith a line"
        ],
        "{context}"
    );
    assert!(!account_config_dir(paths, third).exists(), "{context}");
    assert!(!Cache::account_file(paths, third).exists(), "{context}");
    assert_eq!(
        account_cache_content(paths).1.len(),
        messages().len(),
        "account 1's cache is kept {context}"
    );
    // The first backup is kept as it was.
    assert_eq!(
        fs::read_to_string(backup_file(paths)).expect("the backup"),
        SETTINGS,
        "{context}"
    );
}

#[test]
fn upgrade_after_a_downgrade_keeps_the_accounts_on_disk() {
    let dir = tempfile::tempdir().expect("temp dir");
    let (paths, accounts_before) = downgraded_install(dir.path());
    assert_eq!(
        upgrade_if_needed(&paths),
        UpgradeOutcome::Upgraded {
            key: AccountKey::from_stored(3).expect("key 3"),
            user_id: Some(USER),
        }
    );
    assert_upgraded_past_the_accounts_on_disk(dir.path(), &paths, &accounts_before, "");

    // Stopped after any step, the next start finishes into the same key.
    for k in 1..=UPGRADE_STEPS {
        let dir = tempfile::tempdir().expect("temp dir");
        let (paths, accounts_before) = downgraded_install(dir.path());
        interrupted_upgrade(&paths, k).expect("the first steps");
        let _ = upgrade_if_needed(&paths);
        assert_upgraded_past_the_accounts_on_disk(
            dir.path(),
            &paths,
            &accounts_before,
            &format!("stopped after step {k}"),
        );
    }
}

#[test]
fn fresh_install_writes_no_account() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    assert_eq!(upgrade_if_needed(&paths), UpgradeOutcome::FreshInstall);
    assert_eq!(all_paths(dir.path()), Vec::<PathBuf>::new());
    // The client then starts as a new install.
    assert!(load_client(&paths).is_none());
}

#[test]
fn rekey_moves_the_token_after_read_back() {
    let tokens = MemoryTokenStore::new();
    tokens.insert(HOST_ENTRY, SecretString::from(TOKEN));
    assert_eq!(rekey_token(&tokens, &instance(), USER).ok(), Some(true));

    let new_entry = account_entry_user(&instance(), USER);
    assert_eq!(new_entry, "http://127.0.0.1:4567#1554240000000000001");
    assert_eq!(
        tokens.calls(),
        [
            TokenCall::Load(HOST_ENTRY.to_owned()),
            TokenCall::Save(new_entry.clone()),
            TokenCall::Load(new_entry.clone()),
            TokenCall::Clear(HOST_ENTRY.to_owned()),
        ]
    );
    let token_under = |user: &str| {
        tokens
            .load(user)
            .expect("load")
            .map(|token| token.expose_secret().to_owned())
    };
    assert_eq!(token_under(&new_entry).as_deref(), Some(TOKEN));
    assert_eq!(token_under(HOST_ENTRY), None);
}

/// A store whose saves keep something other than what they were given, as a keyring that
/// mangles a write.
struct Mangling(MemoryTokenStore);

impl TokenStore for Mangling {
    fn load(&self, user: &str) -> Result<Option<SecretString>, SecretsError> {
        self.0.load(user)
    }

    fn save(&self, user: &str, _token: &SecretString) -> Result<(), SecretsError> {
        self.0.save(user, &SecretString::from("flx_mangled"))
    }

    fn clear(&self, user: &str) -> Result<(), SecretsError> {
        self.0.clear(user)
    }
}

#[test]
fn rekey_keeps_the_old_entry_when_read_back_differs() {
    let tokens = Mangling(MemoryTokenStore::new());
    tokens.0.insert(HOST_ENTRY, SecretString::from(TOKEN));
    assert_eq!(rekey_token(&tokens, &instance(), USER).ok(), Some(false));

    let new_entry = account_entry_user(&instance(), USER);
    assert_eq!(
        tokens.0.calls(),
        [
            TokenCall::Load(HOST_ENTRY.to_owned()),
            TokenCall::Save(new_entry.clone()),
            TokenCall::Load(new_entry),
        ]
    );
    assert_eq!(
        tokens
            .0
            .load(HOST_ENTRY)
            .expect("load")
            .map(|token| token.expose_secret().to_owned())
            .as_deref(),
        Some(TOKEN)
    );
}

#[test]
fn rekey_with_no_old_entry_does_nothing() {
    let tokens = MemoryTokenStore::new();
    assert_eq!(rekey_token(&tokens, &instance(), USER).ok(), Some(false));
    assert_eq!(tokens.calls(), [TokenCall::Load(HOST_ENTRY.to_owned())]);
}

/// Collects what the log writes, for one thread's subscriber.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The log of this test binary from the first call on: a global subscriber, since a callsite
/// another test thread hits first would otherwise be cached as having no subscriber.
fn captured_logs() -> &'static Capture {
    static LOGS: OnceLock<Capture> = OnceLock::new();
    LOGS.get_or_init(|| {
        let capture = Capture::default();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer({
                let capture = capture.clone();
                move || capture.clone()
            })
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        capture
    })
}

#[test]
fn upgrade_logs_no_username_or_token() {
    let capture = captured_logs();
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = one_account_install(dir.path(), true);
    let outcome = upgrade_if_needed(&paths);
    assert!(matches!(outcome, UpgradeOutcome::Upgraded { .. }));
    let tokens = MemoryTokenStore::new();
    tokens.insert(HOST_ENTRY, SecretString::from(TOKEN));
    assert_eq!(rekey_token(&tokens, &instance(), USER).ok(), Some(true));
    // A read-back that differs logs too.
    let mangling = Mangling(MemoryTokenStore::new());
    mangling.0.insert(HOST_ENTRY, SecretString::from(TOKEN));
    assert_eq!(rekey_token(&mangling, &instance(), USER).ok(), Some(false));

    let log = String::from_utf8(
        capture
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone(),
    )
    .expect("UTF-8");
    assert!(log.contains("account=a1"), "{log}");
    let user = ready().user;
    for secret in [
        user.username.as_str(),
        "charlie@example.com",
        "1554240000000000001",
        TOKEN,
        "flx_",
        "half a thought",
        "upgrade-fixture-status-token-made-up",
    ] {
        assert!(!log.contains(secret), "{secret} in the log:\n{log}");
    }
}

#[test]
fn a_released_https_install_upgrades_and_rekeys_under_its_released_name() {
    // Review of #1408, F2: the names released builds wrote for an https instance. The
    // install's token is under `h.example` (the host, as `host_of` named it); the upgrade
    // records the user from the cache and the re-key moves the token to `h.example#<user>`.
    // Nothing contacts `h.example`: only files and an in-memory store are used.
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    fs::write(
        settings::file(&paths),
        SETTINGS.replace(INSTANCE, "https://h.example/"),
    )
    .expect("settings.toml");
    Cache::open(&paths).put_ready(&ready()).expect("put READY");
    assert_eq!(
        upgrade_if_needed(&paths),
        UpgradeOutcome::Upgraded {
            key: AccountKey::FIRST,
            user_id: Some(USER),
        }
    );
    let client = load_client(&paths).expect("the per-account layout");
    let record = &client.accounts.accounts[0];
    assert_eq!(record.instance.as_str(), "https://h.example/");
    assert_eq!(record.user_id, Some(USER));

    let tokens = MemoryTokenStore::new();
    tokens.insert("h.example", SecretString::from(TOKEN));
    assert_eq!(
        rekey_token(&tokens, &record.instance, USER).ok(),
        Some(true)
    );
    let new_entry = format!("h.example#{}", USER.0);
    assert_eq!(account_entry_user(&record.instance, USER), new_entry);
    assert_eq!(
        tokens.calls(),
        [
            TokenCall::Load("h.example".to_owned()),
            TokenCall::Save(new_entry.clone()),
            TokenCall::Load(new_entry.clone()),
            TokenCall::Clear("h.example".to_owned()),
        ]
    );
    assert_eq!(
        tokens
            .load(&new_entry)
            .expect("load")
            .map(|token| token.expose_secret().to_owned())
            .as_deref(),
        Some(TOKEN)
    );
    assert!(tokens.load("h.example").expect("load").is_none());
}
