//! The session token in the OS keyring: Secret Service on Linux, Credential Manager on
//! Windows, Keychain on macOS.
//!
//! One entry per account: service `flaxative`, user = the instance's host (with a scheme
//! other than https written in front, #1365) and the account's user id
//! ([`account_entry_user`]; [`instance_entry_user`] before the user is known). The token
//! never touches the settings file, the cache or the logs.
//!
//! Before the client was renamed the service was `fluxer-native`. [`Secrets::load_token`]
//! moves such an entry to the new service the first time it finds one (the old entry is
//! deleted only once the new one is written), and [`Secrets::clear_token`] deletes both.
//! The Preview build (feature `preview`, service `flaxative-preview`) does neither: the old
//! name's entry belongs to the daily build.
//!
//! Every call talks to the keyring service (D-Bus on Linux) and may block, for instance
//! while the desktop asks the user to unlock the keyring: call it off the UI thread.
//!
//! [`TokenStore`] is the port the [`Store`](crate::Store) keeps tokens through, one entry per
//! keyring user name: [`KeyringStore`] is the OS keyring (the entries of [`Secrets`]),
//! [`MemoryTokenStore`] keeps them in memory and records the calls ([`TokenCall`], entry names
//! only) for the tests that pin what the client asks the keyring.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use fluxer_proto::Snowflake;
use secrecy::{ExposeSecret, SecretString};
use url::Url;

/// The keyring service name all entries are stored under.
pub const SERVICE: &str = crate::APP_NAME;

/// The service entries were stored under before the client was renamed.
pub const LEGACY_SERVICE: &str = crate::LEGACY_APP_NAME;

/// The keyring cannot be used: there is none (a headless session), it is locked, or the
/// user refused access. The client then works without a stored token: the user logs in at
/// every start.
#[derive(Debug, thiserror::Error)]
#[error("keyring: {0}")]
pub struct SecretsError(#[from] keyring::Error);

/// The keyring user name of an instance in the one-account layout: its origin without the
/// scheme when the scheme is `https` (`host`, with `:port` when it is not 443), which is the
/// name every release used, so existing entries are found as they are; any other scheme is
/// written in front (`http://127.0.0.1:4567`, `http://h.example`), so that `http://h` and
/// `https://h` never share an entry and a token an https instance issued is never read for,
/// or sent in clear text to, the same host over http (#1365). The port is written only when
/// it is not the scheme's default (two instances on one host are two entries); the whole
/// URL for one without a host.
#[must_use]
pub fn instance_entry_user(instance: &Url) -> String {
    let Some(host) = instance.host_str() else {
        return instance.as_str().to_owned();
    };
    let authority = match instance.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };
    match instance.scheme() {
        "https" => authority,
        scheme => format!("{scheme}://{authority}"),
    }
}

/// The keyring user name of one account in the per-account layout (multi-instance spec
/// §10.1): `<instance entry>#<user id>`, the instance's entry as [`instance_entry_user`]
/// names it (`fluxer.forked.io#1554…`, `http://localhost:4567#1554…`). Two accounts on one
/// instance are two entries; http and https on one host are two instances.
#[must_use]
pub fn account_entry_user(instance: &Url, user_id: Snowflake) -> String {
    format!("{}#{}", instance_entry_user(instance), user_id.0)
}

/// The keyring user name of the token account `key` signed in with on `instance` before its
/// user is known (a login whose `SaveAccounts` and `RekeyToken` have not come yet):
/// `<instance entry>#pending-<key>`. One per account, never the instance's bare entry, so
/// another account of the same instance can never pick it up (review of #1278, F2); it is
/// moved to [`account_entry_user`] once the user is known.
#[must_use]
pub fn pending_entry_user(instance: &Url, key: flaxative_core::client::AccountKey) -> String {
    format!("{}#pending-{}", instance_entry_user(instance), key.get())
}

/// A token's fingerprint: SHA-256 of the token, in hex. Kept in the keyring cleanup list
/// to tell the token an entry held when it was recorded from a later one (review of PR #1412,
/// M1); the token itself is never written there. Not logged either.
#[must_use]
pub fn token_fingerprint(token: &SecretString) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(token.expose_secret().as_bytes());
    digest
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            use std::fmt::Write;
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// The keyring entry holding one instance's session token (and the one it had under the
/// client's old name).
pub struct Secrets {
    entry: keyring::Entry,
    // The Preview build never reads it (`load_token`, `clear_token`).
    #[cfg_attr(feature = "preview", allow(dead_code))]
    legacy: keyring::Entry,
}

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Secrets").finish_non_exhaustive()
    }
}

impl Secrets {
    /// The entry named `instance_host`: a keyring user name as [`instance_entry_user`] or
    /// [`account_entry_user`] make it (`fluxer.forked.io`, `fluxer.forked.io#1554…`,
    /// `http://127.0.0.1:4567`). Nothing is read or written yet.
    ///
    /// # Errors
    ///
    /// The platform's credential store is not available.
    pub fn new(instance_host: &str) -> Result<Self, SecretsError> {
        Ok(Self {
            entry: keyring::Entry::new(SERVICE, instance_host)?,
            legacy: keyring::Entry::new(LEGACY_SERVICE, instance_host)?,
        })
    }

    /// Stores the token, replacing the one already there.
    ///
    /// # Errors
    ///
    /// The keyring refused or is unavailable.
    pub fn save_token(&self, token: &SecretString) -> Result<(), SecretsError> {
        Ok(self.entry.set_password(token.expose_secret())?)
    }

    /// The stored token; `None` if there is none.
    ///
    /// Without an entry under [`SERVICE`] it reads the one under [`LEGACY_SERVICE`] and, when
    /// there is one, writes it under [`SERVICE`] and deletes the old entry once that write
    /// succeeded. A failed write keeps the old entry (and still returns its token): the next
    /// start tries again.
    ///
    /// # Errors
    ///
    /// The keyring refused or is unavailable, or what it holds is not text.
    pub fn load_token(&self) -> Result<Option<SecretString>, SecretsError> {
        // The Preview build (feature `preview`) never reads or moves the entry the client
        // had under its old name: that token belongs to the daily build (spec §13).
        #[cfg(feature = "preview")]
        {
            load_current(&self.entry)
        }
        #[cfg(not(feature = "preview"))]
        {
            load_or_migrate(&self.entry, &self.legacy)
        }
    }

    /// Removes the stored token, under the current and the old service. Removing one that
    /// is not there is not an error.
    ///
    /// # Errors
    ///
    /// The keyring refused or is unavailable.
    pub fn clear_token(&self) -> Result<(), SecretsError> {
        // The Preview build leaves the old name's entry, the daily build's, alone.
        #[cfg(feature = "preview")]
        {
            delete(&self.entry)
        }
        // Both, even if the first fails.
        #[cfg(not(feature = "preview"))]
        {
            let current = delete(&self.entry);
            let legacy = delete(&self.legacy);
            current.and(legacy)
        }
    }

    /// An entry in keyring-core's in-memory mock store instead of the OS keyring.
    #[cfg(test)]
    pub(crate) fn mock(instance_host: &str) -> Self {
        use std::sync::OnceLock;

        // One mock store for the test process, so that two `Secrets` of the same host see
        // the same credential, like two entries in a real keyring.
        static STORE: OnceLock<()> = OnceLock::new();
        STORE.get_or_init(|| {
            keyring_core::set_default_store(
                keyring_core::mock::Store::new().expect("the mock store"),
            );
        });
        let entry = |service| keyring::Entry {
            inner: keyring_core::Entry::new(service, instance_host).expect("a mock entry"),
        };
        Self {
            entry: entry(SERVICE),
            legacy: entry(LEGACY_SERVICE),
        }
    }
}

/// Where the session tokens are kept, by keyring user name ([`instance_entry_user`],
/// [`account_entry_user`]). Implementations may block: call them off
/// the UI thread.
pub trait TokenStore: Send + Sync {
    /// The token stored under `user`; `None` if there is none.
    ///
    /// # Errors
    ///
    /// The store refused or is unavailable.
    fn load(&self, user: &str) -> Result<Option<SecretString>, SecretsError>;

    /// Stores `token` under `user`, replacing the one already there.
    ///
    /// # Errors
    ///
    /// The store refused or is unavailable.
    fn save(&self, user: &str, token: &SecretString) -> Result<(), SecretsError>;

    /// Removes the token stored under `user`; removing one that is not there is not an error.
    ///
    /// # Errors
    ///
    /// The store refused or is unavailable.
    fn clear(&self, user: &str) -> Result<(), SecretsError>;
}

/// The OS keyring under service [`SERVICE`], moving entries of [`LEGACY_SERVICE`] as
/// [`Secrets`] does: each call opens the [`Secrets`] of `user`.
#[derive(Clone, Copy, Debug, Default)]
pub struct KeyringStore {
    /// keyring-core's in-memory mock store instead of the OS keyring (unit tests).
    #[cfg(test)]
    mock: bool,
}

impl KeyringStore {
    /// The OS keyring. Nothing is read or written yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// keyring-core's in-memory mock store, shared by the tests of this crate.
    #[cfg(test)]
    pub(crate) fn mock() -> Self {
        Self { mock: true }
    }

    fn secrets(self, user: &str) -> Result<Secrets, SecretsError> {
        #[cfg(test)]
        if self.mock {
            return Ok(Secrets::mock(user));
        }
        Secrets::new(user)
    }
}

impl TokenStore for KeyringStore {
    fn load(&self, user: &str) -> Result<Option<SecretString>, SecretsError> {
        self.secrets(user)?.load_token()
    }

    fn save(&self, user: &str, token: &SecretString) -> Result<(), SecretsError> {
        self.secrets(user)?.save_token(token)
    }

    fn clear(&self, user: &str) -> Result<(), SecretsError> {
        self.secrets(user)?.clear_token()
    }
}

/// One call a [`TokenStore`] was asked, with the entry's user name only: never the token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenCall {
    Load(String),
    Save(String),
    Clear(String),
}

/// A [`TokenStore`] in memory that records every call it is asked ([`MemoryTokenStore::calls`]):
/// what tests give the runtime instead of the OS keyring.
#[derive(Default)]
pub struct MemoryTokenStore {
    inner: Mutex<MemoryInner>,
}

#[derive(Default)]
struct MemoryInner {
    tokens: BTreeMap<String, SecretString>,
    calls: Vec<TokenCall>,
    /// Every call fails, as a locked or refused keyring ([`MemoryTokenStore::set_failing`]).
    failing: bool,
}

impl std::fmt::Debug for MemoryTokenStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let inner = self.lock();
        f.debug_struct("MemoryTokenStore")
            .field("users", &inner.tokens.keys().collect::<Vec<_>>())
            .field("calls", &inner.calls)
            .finish()
    }
}

impl MemoryTokenStore {
    /// An empty store that has been asked nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Puts `token` under `user`, as a token stored by an earlier run; not recorded as a call.
    pub fn insert(&self, user: &str, token: SecretString) {
        self.lock().tokens.insert(user.to_owned(), token);
    }

    /// From now on every call fails (still recorded), as a keyring that is locked, refused
    /// or not up yet; `false` ends it.
    pub fn set_failing(&self, failing: bool) {
        self.lock().failing = failing;
    }

    /// Every call asked so far, in order.
    #[must_use]
    pub fn calls(&self) -> Vec<TokenCall> {
        self.lock().calls.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, MemoryInner> {
        // A panic while holding the lock leaves the maps whole.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl TokenStore for MemoryTokenStore {
    fn load(&self, user: &str) -> Result<Option<SecretString>, SecretsError> {
        let mut inner = self.lock();
        inner.calls.push(TokenCall::Load(user.to_owned()));
        refuse(&inner)?;
        Ok(inner.tokens.get(user).cloned())
    }

    fn save(&self, user: &str, token: &SecretString) -> Result<(), SecretsError> {
        let mut inner = self.lock();
        inner.calls.push(TokenCall::Save(user.to_owned()));
        refuse(&inner)?;
        inner.tokens.insert(user.to_owned(), token.clone());
        Ok(())
    }

    fn clear(&self, user: &str) -> Result<(), SecretsError> {
        let mut inner = self.lock();
        inner.calls.push(TokenCall::Clear(user.to_owned()));
        refuse(&inner)?;
        inner.tokens.remove(user);
        Ok(())
    }
}

/// The error of a failing [`MemoryTokenStore`].
fn refuse(inner: &MemoryInner) -> Result<(), SecretsError> {
    if inner.failing {
        return Err(SecretsError(keyring::Error::NoStorageAccess(
            "the test keyring is locked".into(),
        )));
    }
    Ok(())
}

/// The three keyring calls the migration makes; a seam for the tests.
trait Slot {
    fn get(&self) -> keyring::Result<String>;
    fn set(&self, secret: &str) -> keyring::Result<()>;
    fn delete(&self) -> keyring::Result<()>;
}

impl Slot for keyring::Entry {
    fn get(&self) -> keyring::Result<String> {
        self.get_password()
    }

    fn set(&self, secret: &str) -> keyring::Result<()> {
        self.set_password(secret)
    }

    fn delete(&self) -> keyring::Result<()> {
        self.delete_credential()
    }
}

/// The token under [`SERVICE`] only (the Preview build).
#[cfg(feature = "preview")]
fn load_current(current: &impl Slot) -> Result<Option<SecretString>, SecretsError> {
    match current.get() {
        Ok(token) => Ok(Some(SecretString::from(token))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

#[cfg_attr(feature = "preview", allow(dead_code))]
fn load_or_migrate(
    current: &impl Slot,
    legacy: &impl Slot,
) -> Result<Option<SecretString>, SecretsError> {
    match current.get() {
        Ok(token) => return Ok(Some(SecretString::from(token))),
        Err(keyring::Error::NoEntry) => {}
        Err(error) => return Err(error.into()),
    }
    let token = match legacy.get() {
        Ok(token) => SecretString::from(token),
        Err(keyring::Error::NoEntry) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    match current.set(token.expose_secret()) {
        Ok(()) => match legacy.delete() {
            Ok(()) | Err(keyring::Error::NoEntry) => {
                tracing::info!("moved the session token to the keyring service `{SERVICE}`");
            }
            Err(error) => {
                tracing::warn!(%error, "cannot delete the session token under `{LEGACY_SERVICE}`");
            }
        },
        Err(error) => tracing::warn!(
            %error,
            "cannot move the session token to the keyring service `{SERVICE}`; \
             using the old entry and trying again at the next start"
        ),
    }
    Ok(Some(token))
}

fn delete(slot: &impl Slot) -> Result<(), SecretsError> {
    match slot.delete() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";

    #[test]
    fn token_roundtrips_and_clears() {
        let secrets = Secrets::mock("roundtrip.example.org");
        assert!(secrets.load_token().expect("load").is_none());

        secrets
            .save_token(&SecretString::from(TOKEN))
            .expect("save");
        let loaded = secrets.load_token().expect("load").expect("a token");
        assert_eq!(loaded.expose_secret(), TOKEN);

        secrets.clear_token().expect("clear");
        assert!(secrets.load_token().expect("load").is_none());
        // Clearing twice is fine.
        secrets.clear_token().expect("clear again");
    }

    #[test]
    fn tokens_are_kept_per_instance() {
        let a = Secrets::mock("a.example.org");
        let b = Secrets::mock("b.example.org");
        a.save_token(&SecretString::from(TOKEN)).expect("save");
        assert!(b.load_token().expect("load").is_none());
        // Another handle on the same instance sees the same entry.
        let again = Secrets::mock("a.example.org");
        assert_eq!(
            again
                .load_token()
                .expect("load")
                .map(|t| t.expose_secret().to_owned()),
            Some(TOKEN.to_owned())
        );
    }

    #[test]
    fn keyring_failures_are_errors_not_panics() {
        let secrets = Secrets::mock("failing.example.org");
        let mock: &keyring_core::mock::Cred = secrets
            .entry
            .inner
            .as_any()
            .downcast_ref()
            .expect("a mock credential");
        mock.set_error(keyring::Error::NoStorageAccess("locked".into()));
        let error = secrets.load_token().expect_err("the keyring is locked");
        assert!(error.to_string().starts_with("keyring: "), "{error}");
    }

    #[test]
    fn debug_shows_nothing_of_the_entry() {
        let secrets = Secrets::mock("debug.example.org");
        secrets
            .save_token(&SecretString::from(TOKEN))
            .expect("save");
        assert!(!format!("{secrets:?}").contains("flx_"));
    }

    fn token_of(secrets: &Secrets) -> Option<String> {
        secrets
            .load_token()
            .expect("load")
            .map(|token| token.expose_secret().to_owned())
    }

    /// The entry the client wrote before it was renamed.
    fn legacy_entry(host: &str) -> keyring::Entry {
        let _ = Secrets::mock(host);
        keyring::Entry {
            inner: keyring_core::Entry::new("fluxer-native", host).expect("a mock entry"),
        }
    }

    #[test]
    fn keyring_token_moves_to_the_new_service() {
        assert_eq!(SERVICE, "flaxative");
        assert_eq!(LEGACY_SERVICE, "fluxer-native");
        let host = "moves.example.org";
        let old = legacy_entry(host);
        old.set_password(TOKEN).expect("old token");

        let secrets = Secrets::mock(host);
        assert_eq!(token_of(&secrets).as_deref(), Some(TOKEN));
        // Now under the new service only.
        assert_eq!(secrets.entry.get_password().expect("new entry"), TOKEN);
        assert!(matches!(old.get_password(), Err(keyring::Error::NoEntry)));
        // And read from there the next time.
        assert_eq!(token_of(&Secrets::mock(host)).as_deref(), Some(TOKEN));
    }

    #[test]
    fn keyring_prefers_the_new_entry() {
        let host = "prefers.example.org";
        legacy_entry(host).set_password("old").expect("old token");
        let secrets = Secrets::mock(host);
        secrets
            .save_token(&SecretString::from(TOKEN))
            .expect("save");
        assert_eq!(token_of(&secrets).as_deref(), Some(TOKEN));
    }

    /// An entry whose writes fail, as a keyring that refuses them.
    struct ReadOnly<'a>(&'a keyring::Entry);

    impl Slot for ReadOnly<'_> {
        fn get(&self) -> keyring::Result<String> {
            self.0.get_password()
        }
        fn set(&self, _: &str) -> keyring::Result<()> {
            Err(keyring::Error::NoStorageAccess("read-only".into()))
        }
        fn delete(&self) -> keyring::Result<()> {
            self.0.delete_credential()
        }
    }

    #[test]
    fn keyring_keeps_the_legacy_entry_when_the_write_fails() {
        let host = "readonly.example.org";
        let old = legacy_entry(host);
        old.set_password(TOKEN).expect("old token");
        let secrets = Secrets::mock(host);

        let token = load_or_migrate(&ReadOnly(&secrets.entry), &secrets.legacy)
            .expect("load")
            .expect("the old token is used");
        assert_eq!(token.expose_secret(), TOKEN);
        assert_eq!(old.get_password().expect("still there"), TOKEN);
        assert!(matches!(
            secrets.entry.get_password(),
            Err(keyring::Error::NoEntry)
        ));
        // The next start, with a keyring that takes writes, moves it.
        assert_eq!(token_of(&secrets).as_deref(), Some(TOKEN));
        assert!(matches!(old.get_password(), Err(keyring::Error::NoEntry)));
    }

    #[test]
    fn memory_store_records_names_never_values() {
        let store = MemoryTokenStore::new();
        let user = "127.0.0.1:4567";
        assert!(store.load(user).expect("load").is_none());
        store.save(user, &SecretString::from(TOKEN)).expect("save");
        assert_eq!(
            store
                .load(user)
                .expect("load")
                .map(|token| token.expose_secret().to_owned()),
            Some(TOKEN.to_owned())
        );
        store.clear(user).expect("clear");
        assert!(store.load(user).expect("load").is_none());
        // Put there by "an earlier run": not a call.
        store.insert("other.example.org", SecretString::from(TOKEN));

        let calls = store.calls();
        assert_eq!(
            calls,
            [
                TokenCall::Load(user.to_owned()),
                TokenCall::Save(user.to_owned()),
                TokenCall::Load(user.to_owned()),
                TokenCall::Clear(user.to_owned()),
                TokenCall::Load(user.to_owned()),
            ]
        );
        for call in &calls {
            assert!(!format!("{call:?}").contains(TOKEN), "{call:?}");
        }
        assert!(!format!("{calls:?}").contains("flx_"));
        assert!(!format!("{store:?}").contains("flx_"), "{store:?}");
    }

    #[test]
    fn keyring_store_is_the_secrets_entry() {
        let store = KeyringStore::mock();
        let host = "keyring-store.example.org";
        store.save(host, &SecretString::from(TOKEN)).expect("save");
        assert_eq!(token_of(&Secrets::mock(host)).as_deref(), Some(TOKEN));
        assert_eq!(
            store
                .load(host)
                .expect("load")
                .map(|token| token.expose_secret().to_owned()),
            Some(TOKEN.to_owned())
        );
        store.clear(host).expect("clear");
        assert!(token_of(&Secrets::mock(host)).is_none());
    }

    #[test]
    fn logout_deletes_both_entries() {
        let host = "logout.example.org";
        let old = legacy_entry(host);
        old.set_password("old").expect("old token");
        let secrets = Secrets::mock(host);
        secrets
            .save_token(&SecretString::from(TOKEN))
            .expect("save");

        secrets.clear_token().expect("clear");
        assert!(matches!(old.get_password(), Err(keyring::Error::NoEntry)));
        assert!(token_of(&secrets).is_none());
    }
}
