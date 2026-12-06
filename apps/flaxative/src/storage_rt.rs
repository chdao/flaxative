//! Local storage of an installed client in the per-account layout (multi-instance spec
//! §10.1, §10.4; plan Task 15): what the persist worker keeps for [`PersistenceKind::Disk`]
//! (`runtime.rs`).
//!
//! - At the start, [`AccountStorage::load`] runs the one-way upgrade
//!   ([`upgrade_if_needed`]), then reads the machine's half, the account list and each
//!   account's half ([`load_client`]), each account's token and cached `READY`, and hands the
//!   client a [`ClientLoad`].
//! - The machine's half and the account list go to `settings.toml` ([`save_machine`]), each
//!   account's half to its `accounts/<key>/account.toml` ([`save_account_local`]) and each
//!   account's cache to its own file ([`Cache::open_account`]). An account the list does not
//!   name (one being added, or one signed out of) writes no file: its half is kept in memory
//!   until the list names it. An account that leaves the list loses its files
//!   ([`remove_account_files`]).
//! - Tokens: an account's token is filed under its user (`<[scheme://]host[:port]>#<user id>`,
//!   [`account_entry_user`]) once its record names a user on the instance it is signed in
//!   on; before that (a login whose user the list does not hold yet) under the account's own
//!   pending entry (`<…>#pending-<key>`, [`pending_entry_user`]) of the instance the
//!   account's link is on, and `RekeyToken` then moves it. The instance's bare entry
//!   ([`instance_entry_user`], where released builds kept the token) is read only by the
//!   account the upgrade made of that released profile (its `released_token`), and moved
//!   under its user as soon as the user is known; no other account ever reads it, nor
//!   another account's pending entry (review of #1278, F2).
//! - Keyring entries nothing may point to any more are looked after in
//!   `keyring-cleanup.toml` ([`KeyringLedger`]): a pending entry of an account the client
//!   stopped before listing, an entry whose clearing failed, the entries of an account
//!   removed while its token could not be read. What is done to them, and when, is in
//!   [`AccountStorage::look_after_entries`] (review of #1278, F3; PR #1412, M1, S3, S6).
//! - The command line's instance (`--instance`, or the devserver's) changes nothing stored
//!   (#1360): every account loads as it is. With no account, the login screen is on that
//!   instance; else the client brings the account on it to the front, or starts adding one
//!   there (`ClientAction::StartOn`, which the runtime sends after the load), or picks it
//!   on a front account that is only a login screen (no user, no token), whose record then
//!   follows as any login screen choice does.
//!
//! Logs name an account by its key (`account = a1`), never by its user, instance or token;
//! no [`AccountRecord`] or [`AccountsStored`] is logged with `{:?}` (they name users).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use flaxative_core::{
    AccountKey, AccountLocal, AccountRecord, AccountsStored, ClientLoad, LoadedAccount,
    LocalSettings, MachineSettings, PersistOp, PersistResult,
};
use flaxative_platform::accounts::{
    AccountIdentity, KeyringEntry, KeyringLedger, StoredClient, load_client, load_client_with,
    load_keyring_ledger, remove_account_files, save_account_local_changed, save_keyring_ledger,
    save_machine, save_machine_with_removed,
};
use flaxative_platform::secrets::{
    account_entry_user, instance_entry_user, pending_entry_user, token_fingerprint,
};
use flaxative_platform::upgrade::{UpgradeOutcome, move_token, upgrade_if_needed};
use flaxative_platform::{Cache, Paths, TokenStore, settings};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;

/// Local storage in the per-account layout, as the persist worker keeps it.
pub(crate) struct AccountStorage {
    paths: Paths,
    tokens: Arc<dyn TokenStore>,
    /// The machine's half as last written.
    machine: MachineSettings,
    /// The account list as `settings.toml` holds it.
    stored: AccountsStored,
    /// Each account's half as last given, the accounts the list does not name included
    /// (until the list drops one it named: its half goes with its files).
    locals: BTreeMap<AccountKey, AccountLocal>,
    /// The caches opened so far.
    caches: BTreeMap<AccountKey, Cache>,
    /// The instance each account's link is on, as it last said ([`Self::session`]).
    sessions: BTreeMap<AccountKey, Url>,
    /// The upgrade could not be done (or a released profile's `settings.toml` could not be
    /// read, review of PR #1412 S1): the one-account files are read, nothing is written, a
    /// login is kept for the session only (S4), and the next start tries again.
    read_only: bool,
    /// The accounts that may read their instance's released token entry (`<host>`, spec
    /// §10.4): the one the upgrade made of a released build's profile, until its token is
    /// moved under its user, or its own entry is found filled, or the bare one empty.
    released: BTreeSet<AccountKey>,
    /// `settings.toml` is there but could not be read (review of #1278, F1): it is kept as
    /// it is and not written this run (the machine's half, the list), and no account's
    /// folders are deleted; the listed accounts' own files are written as usual; an account
    /// added this run is not stored at all (PR #1412, N4).
    settings_read_only: bool,
    /// The accounts whose `account.toml` could not be read: not written this run.
    locals_read_only: BTreeSet<AccountKey>,
    /// The accounts listed at the load.
    loaded_keys: BTreeSet<AccountKey>,
    /// The removed accounts whose folders may still be on disk, written with the list
    /// (`removed_accounts`, PR #1412, N3).
    removed: BTreeSet<AccountKey>,
    /// The keyring entries to look after (`keyring-cleanup.toml`).
    ledger: KeyringLedger,
    /// The ledger may be written: this process holds the instance lock, storage is not
    /// read-only and the ledger was read (PR #1412, S3, N1). Without it nothing is recorded
    /// and a login that would need a pending entry is kept for the session only.
    ledger_writable: bool,
    /// Revoking and clearing forgotten entries is allowed this run: the ledger is writable
    /// and the account list is known complete (every file read, nothing listed again or
    /// merged at this load; PR #1412, S3). Otherwise it waits for a start that is.
    cleanup: bool,
    /// Ends the server session of a token nothing points to, then clears its entry.
    revoke: Revoker,
    /// The accounts whose token could not be read at the load and that have not saved one
    /// since: their session's token was never sent a logout (review of #1278, F3).
    unrevoked: BTreeSet<AccountKey>,
    /// The shutdown's storage gate, which the ledger is written through.
    gate: WriteGate,
    /// A read-only run is one whose upgrade failed (else its settings file could not be read
    /// though the profile was upgraded before): which banner shows.
    upgrade_failed: bool,
    /// The fingerprint of the token each keyring entry held when this run last read or wrote
    /// it (entry name → fingerprint): what a failed clear records (PR #1412, M1).
    fingerprints: BTreeMap<String, String>,
    /// When the user last changed each account's own data (written as `[account]
    /// changed_at`; round 2, S3).
    changed_at: BTreeMap<AccountKey, u64>,
}

/// A stored token whose server session is to be ended (review of #1278, F3): `POST
/// /auth/logout` on `instance` with `token`; once the server has answered (success, already
/// rejected, or no such route) the keyring entry `entry` is cleared if it still holds exactly
/// `token` (PR #1412, M1 c, S6). Its `Debug` shows neither the token nor the entry (which
/// holds a user id).
pub(crate) struct Revocation {
    pub(crate) instance: Url,
    pub(crate) token: SecretString,
    pub(crate) entry: String,
    pub(crate) installation_id: Uuid,
}

impl std::fmt::Debug for Revocation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Revocation").finish_non_exhaustive()
    }
}

/// What carries out a [`Revocation`]: the runtime sends the logout on its own task (the
/// storage worker never waits on the network).
pub(crate) type Revoker = Arc<dyn Fn(Revocation) + Send + Sync>;

/// The shutdown's storage gate (#1269) as storage sees it: runs the write it is given and
/// says whether it did (`false` once the storage was handed over to the next process). The
/// keyring cleanup list is written through it, as the settings files are, so the two
/// processes of an update relaunch never write it both (review of PR #1412, round 2, N2).
pub(crate) type WriteGate = Arc<dyn Fn(&mut dyn FnMut()) -> bool + Send + Sync>;

impl std::fmt::Debug for AccountStorage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountStorage")
            .field("accounts", &keys(&self.stored))
            .field("read_only", &self.read_only)
            .finish_non_exhaustive()
    }
}

/// The keys of a list, for logs and `Debug`.
fn keys(stored: &AccountsStored) -> Vec<String> {
    stored
        .accounts
        .iter()
        .map(|record| record.key.to_string())
        .collect()
}

/// Today, in Unix days.
fn today() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() / 86_400)
}

impl AccountStorage {
    /// Upgrades the files if they are in the one-account layout, reads them, and returns
    /// what the client starts from, as a process holding the instance lock. For tests.
    #[cfg(test)]
    pub(crate) fn load(
        paths: Paths,
        tokens: Arc<dyn TokenStore>,
        instance: Option<&Url>,
    ) -> (Self, ClientLoad) {
        Self::load_with(
            paths,
            tokens,
            instance,
            Arc::new(|_| tracing::warn!("no revoker: a stored token is left for the next start")),
            true,
            Arc::new(|write: &mut dyn FnMut()| {
                write();
                true
            }),
        )
    }

    /// Upgrades the files if they are in the one-account layout, reads them, and returns
    /// what the client starts from. `instance` is the command line's (see the module
    /// documentation); `revoke` ends the server sessions of forgotten tokens; `exclusive`:
    /// this process holds the instance lock (without it, the keyring cleanup list is neither
    /// acted on nor written, PR #1412 S3). Never fails: what cannot be read starts empty,
    /// with a log line.
    pub(crate) fn load_with(
        paths: Paths,
        tokens: Arc<dyn TokenStore>,
        instance: Option<&Url>,
        revoke: Revoker,
        exclusive: bool,
        gate: WriteGate,
    ) -> (Self, ClientLoad) {
        let outcome = upgrade(&paths);
        // A settings file that cannot be read, with no account folder, says "not saved" but
        // not "could not be updated" when the profile was upgraded before (its backup is
        // there): no upgrade was needed (round 2, N8).
        let upgrade_failed = match &outcome {
            UpgradeOutcome::Failed(_) => true,
            UpgradeOutcome::Unreadable => {
                !flaxative_platform::upgrade::backup_file(&paths).exists()
            }
            _ => false,
        };
        let (stored, read_only) = match outcome {
            // Today's one-account file (or a released profile's unreadable one), read and
            // never written.
            UpgradeOutcome::Failed(_) | UpgradeOutcome::Unreadable => (one_account(&paths), true),
            _ => match load_client_with(&paths, exclusive) {
                Some(stored) => (stored, false),
                None if outcome == UpgradeOutcome::FreshInstall => (fresh(&paths), false),
                None => (one_account(&paths), true),
            },
        };
        let StoredClient {
            machine,
            accounts: stored,
            locals,
            released_tokens,
            identity_stale,
            relisted,
            settings_unreadable,
            unreadable_locals,
            removed,
            merged,
            changed_at,
        } = stored;
        for key in &relisted {
            tracing::warn!(account = %key, "listed again from its folder");
        }
        let loaded_keys = stored.accounts.iter().map(|record| record.key).collect();
        let mut storage = Self {
            paths,
            tokens,
            machine,
            stored,
            locals,
            caches: BTreeMap::new(),
            sessions: BTreeMap::new(),
            read_only,
            released: released_tokens,
            settings_read_only: settings_unreadable,
            locals_read_only: unreadable_locals,
            loaded_keys,
            removed,
            ledger: KeyringLedger::default(),
            ledger_writable: false,
            cleanup: false,
            revoke,
            unrevoked: BTreeSet::new(),
            fingerprints: BTreeMap::new(),
            changed_at,
            gate,
            upgrade_failed,
        };
        if !storage.read_only && exclusive {
            match load_keyring_ledger(&storage.paths) {
                Ok(ledger) => {
                    // A key whose pending login may still be in the keyring is never handed
                    // out again (round 2, S2).
                    let past = ledger
                        .pending
                        .iter()
                        .chain(&ledger.forget)
                        .map(|entry| entry.key.get().saturating_add(1))
                        .max()
                        .unwrap_or(0);
                    storage.stored.next_key = storage.stored.next_key.max(past);
                    storage.ledger = ledger;
                    storage.ledger_writable = true;
                }
                Err(error) => {
                    tracing::warn!(%error, "cannot read the keyring cleanup list; it is kept as it is and not acted on this run");
                }
            }
        } else if !storage.read_only {
            tracing::warn!(
                "no instance lock: the keyring cleanup list is left to the process that holds it"
            );
        }
        storage.cleanup = storage.ledger_writable
            && !storage.settings_read_only
            && storage.locals_read_only.is_empty()
            && relisted.is_empty()
            && merged.is_empty();
        // Each account's file names it as the list does, so the list can be rebuilt from the
        // folders (review of #1278, F1): a file of an earlier build gains its identity.
        for key in identity_stale {
            if let Err(error) = storage.write_local(key) {
                tracing::warn!(account = %key, %error, "cannot write the account's identity");
            }
        }
        let shown = storage.start_on(instance);
        let accounts: Vec<LoadedAccount> = shown
            .accounts
            .iter()
            .map(|record| storage.loaded(record))
            .collect();
        // After the listed accounts' tokens are loaded: a token one of them holds is never
        // revoked or cleared, under whatever name (round 2, N3).
        if storage.cleanup {
            let in_use: BTreeSet<String> = accounts
                .iter()
                .filter_map(|account| account.token.as_ref())
                .map(token_fingerprint)
                .collect();
            storage.look_after_entries(&in_use);
        }
        for record in &shown.accounts {
            storage.sessions.insert(record.key, record.instance.clone());
            tracing::info!(account = %record.key, "starting with the stored account");
        }
        let load = ClientLoad {
            machine: storage.machine.clone(),
            stored: shown,
            accounts,
        };
        (storage, load)
    }

    /// Why local storage keeps nothing (or not everything) this session, for the banner
    /// (review of #1278, F4; PR #1412, N7); `None` when it works.
    pub(crate) fn problem(&self) -> Option<flaxative_core::shell::StorageProblem> {
        use flaxative_core::shell::StorageProblem;
        if self.read_only && self.upgrade_failed {
            Some(StorageProblem::UpgradeFailed)
        } else if self.read_only || self.settings_read_only {
            Some(StorageProblem::SettingsUnreadable)
        } else if !self.locals_read_only.is_empty() {
            Some(StorageProblem::AccountFileUnreadable)
        } else {
            None
        }
    }

    /// The account list the client starts from: the stored one. With no account, the login
    /// screen is on the command line's `instance`, whatever instance was signed out of last
    /// (not saved). Nothing else of `instance` is taken in here: no record moves and nothing
    /// is set aside (#1360); the client brings the account on it to the front, or adds one.
    fn start_on(&self, instance: Option<&Url>) -> AccountsStored {
        let mut shown = self.stored.clone();
        if let Some(instance) = instance
            && shown.accounts.is_empty()
        {
            shown.last_instance = Some(instance.clone());
        }
        shown
    }

    /// What account `record` kept: its half, its token and, with a token, its cached `READY`.
    fn loaded(&mut self, record: &AccountRecord) -> LoadedAccount {
        let key = record.key;
        let local = self
            .locals
            .get(&key)
            .cloned()
            .unwrap_or_else(|| AccountLocal::new(record.instance.clone()));
        let (token, token_unreadable) = match self.load_token(record) {
            Ok(token) => (token, false),
            Err(()) => {
                self.unrevoked.insert(key);
                (None, true)
            }
        };
        // Without a token the cache is the data of an account no longer signed in.
        let cached_ready = match (&token, self.read_only) {
            (Some(_), false) => match self.cache(key).get_ready() {
                Ok(ready) => ready.map(Box::new),
                Err(error) => {
                    tracing::warn!(account = %key, %error, "cannot read the cached READY");
                    None
                }
            },
            _ => None,
        };
        LoadedAccount {
            key,
            token,
            local,
            cached_ready,
            token_unreadable,
        }
    }

    /// Reads `entry`, noting the fingerprint of a token found there.
    fn read_entry(
        &mut self,
        entry: &str,
    ) -> Result<Option<SecretString>, flaxative_platform::SecretsError> {
        let token = self.tokens.load(entry)?;
        if let Some(token) = &token {
            self.fingerprints
                .insert(entry.to_owned(), token_fingerprint(token));
        }
        Ok(token)
    }

    /// The account's stored token (review of #1278, F2):
    ///
    /// - a record that names a user: its own entry (`<host>#<user id>`); when empty, its
    ///   pending entry (`<host>#pending-<key>`, a login whose move a stop interrupted) moved
    ///   there; then, only for the account the upgrade made of a released build's profile,
    ///   the instance's entry (`<host>`) moved there;
    /// - a record without a user: its pending entry, then, only for the upgrade's account,
    ///   the instance's entry (read, not moved: the user is not known);
    /// - after a failed upgrade (read-only): the instance's entry, as the released build.
    ///
    /// No other account ever reads `<host>` or another key's pending entry. `Err` when the
    /// keyring could not be read (logged): not the same as no token stored.
    fn load_token(&mut self, record: &AccountRecord) -> Result<Option<SecretString>, ()> {
        let key = record.key;
        if flaxative_core::is_no_instance(&record.instance) {
            // No instance is named (#1556: a released profile whose settings cannot be
            // read): no entry is anyone's, and none is read.
            return Ok(None);
        }
        let bare = instance_entry_user(&record.instance);
        let loaded = if self.read_only {
            self.read_entry(&bare)
        } else {
            let pending = pending_entry_user(&record.instance, key);
            let released = self.released.contains(&key);
            match record.user_id {
                Some(user_id) => {
                    let own = account_entry_user(&record.instance, user_id);
                    self.load_own(key, &own, &pending, released.then_some(bare.as_str()))
                }
                None => {
                    let loaded = if self.pending_is_ours(key, &pending) {
                        self.read_entry(&pending)
                            .map(|token| token.filter(|token| !self.signed_out_of(&pending, token)))
                    } else {
                        Ok(None)
                    };
                    match loaded {
                        Ok(None) if released => self.read_entry(&bare),
                        loaded => loaded,
                    }
                }
            }
        };
        loaded.map_err(|error| {
            tracing::warn!(account = %key, %error, "cannot read the session token; starting logged out");
        })
    }

    /// The token under `own`; when there is none, the one under `pending`, else under
    /// `released` (the instance's entry, for the upgrade's account only), moved to `own`.
    /// The right to the instance's entry ends once it is used: the own entry found filled,
    /// the token moved (the instance's entry is cleared by the move once the token read back
    /// from `own`), or the instance's entry found empty (PR #1412, N5).
    fn load_own(
        &mut self,
        key: AccountKey,
        own: &str,
        pending: &str,
        released: Option<&str>,
    ) -> Result<Option<SecretString>, flaxative_platform::SecretsError> {
        if let Some(token) = self.read_entry(own)? {
            if self.signed_out_of(own, &token) {
                // Signed out of, its clear failed: it waits to be revoked, and is not this
                // account's any more (review of #1455, finding 2).
                tracing::info!(account = %key, "the stored token was signed out of; starting logged out");
                return Ok(None);
            }
            if released.is_some() {
                self.end_released(key);
            }
            return Ok(Some(token));
        }
        if self.may_write(key)
            && self.pending_is_ours(key, pending)
            && move_token(self.tokens.as_ref(), pending, own)?
        {
            tracing::info!(account = %key, "the pending session token moved to the account's entry");
            // A token written under `own`: no longer one to forget (M1 a). A stop before
            // this leaves a record whose fingerprint or name rules it out (M1 b).
            self.superseded(own);
            self.drop_pending(key);
            return self.read_entry(own);
        }
        let Some(released) = released else {
            return Ok(None);
        };
        if !self.may_write(key) {
            return self.read_entry(released);
        }
        // An upgraded install's token, not moved yet (spec §10.4).
        if move_token(self.tokens.as_ref(), released, own)? {
            tracing::info!(account = %key, "the session token moved to the account's entry");
            self.superseded(own);
            self.end_released(key);
            return self.read_entry(own);
        }
        if self.tokens.load(released)?.is_none() {
            self.end_released(key);
        }
        Ok(None)
    }

    /// Whether `pending` is account `key`'s own pending entry: the cleanup list's pending
    /// list names it for that key (it records every pending login before it is written). A
    /// pending entry of a key used before, left in the keyring, is never read (round 2, S2).
    fn pending_is_ours(&self, key: AccountKey, pending: &str) -> bool {
        self.ledger
            .pending
            .iter()
            .any(|entry| entry.key == key && entry.entry == pending)
    }

    /// Account `key` no longer reads its instance's released entry; its file says so.
    fn end_released(&mut self, key: AccountKey) {
        if self.released.remove(&key)
            && let Err(error) = self.write_local(key)
        {
            tracing::warn!(account = %key, %error, "cannot write the account's file");
        }
    }

    /// Whether this run may write account `key`'s keyring entries and files: not after a
    /// failed upgrade, and, when `settings.toml` could not be read, only for an account
    /// listed at the load (an account added then is kept for the session only, N4).
    fn may_write(&self, key: AccountKey) -> bool {
        !self.read_only && (!self.settings_read_only || self.loaded_keys.contains(&key))
    }

    /// Writes the ledger.
    fn save_ledger(&self) -> Result<(), StorageError> {
        if !self.ledger_writable {
            return Err(StorageError::NoLedger);
        }
        let mut saved = Err(StorageError::HandedOver);
        let ran = (self.gate)(&mut || {
            saved = save_keyring_ledger(&self.paths, &self.ledger).map_err(StorageError::from);
        });
        if !ran {
            return Err(StorageError::HandedOver);
        }
        saved
    }

    /// Writes the ledger; a failure is logged.
    fn save_ledger_or_log(&self) {
        if let Err(error) = self.save_ledger() {
            tracing::warn!(%error, "cannot write the keyring cleanup list");
        }
    }

    /// A token is about to be written under `entry`: an entry to forget of that name is no
    /// longer one (its old token is superseded, never revoked for it; PR #1412, M1 a).
    fn superseded(&mut self, entry: &str) {
        let before = self.ledger.forget.len();
        self.ledger.forget.retain(|forget| forget.entry != entry);
        if self.ledger.forget.len() != before {
            self.save_ledger_or_log();
        }
    }

    /// Whether `token`, found under `name`, is one an account signed out of: the ledger's
    /// entries to forget name that entry with that token's fingerprint (its clear failed, or
    /// it was never sent a logout). It is revoked and cleared at a clean start, never read
    /// back as an account's (review of #1455, finding 2). A new login under that name
    /// removed the record ([`Self::superseded`]), so it is read as usual.
    fn signed_out_of(&self, name: &str, token: &SecretString) -> bool {
        let fingerprint = token_fingerprint(token);
        self.ledger.forget.iter().any(|forget| {
            forget.entry == name && forget.fingerprint.as_deref() == Some(fingerprint.as_str())
        })
    }

    /// Account `key`'s pending entry is moved or cleared: no longer looked after.
    fn drop_pending(&mut self, key: AccountKey) {
        let before = self.ledger.pending.len();
        self.ledger.pending.retain(|entry| entry.key != key);
        if self.ledger.pending.len() != before {
            self.save_ledger_or_log();
        }
    }

    /// Whether keyring user name `name` is one a listed account reads: its own entry, its
    /// pending entry, or, for the upgrade's account, its instance's entry.
    fn name_in_use(&self, name: &str) -> bool {
        self.stored.accounts.iter().any(|record| {
            record
                .user_id
                .is_some_and(|user| account_entry_user(&record.instance, user) == name)
                || pending_entry_user(&record.instance, record.key) == name
                || (self.released.contains(&record.key)
                    && instance_entry_user(&record.instance) == name)
        })
    }

    /// At a clean start ([`Self::cleanup`]) the ledger is acted on:
    ///
    /// - a pending entry of an account no longer listed (the client stopped before the list
    ///   named it) becomes an entry to forget;
    /// - an entry to forget is dropped untouched when its name is not one of its instance's
    ///   (N2), when a listed account reads that name and it does not hold the token recorded
    ///   (a signed-out account's own entry whose clear failed is still revoked; review of
    ///   #1455, finding 2), when it is empty, or when the token in it is not the one recorded
    ///   (its fingerprint differs: a newer token, M1);
    /// - else the token in it is handed to the revoker (which clears the entry once the
    ///   server answered, if it still holds that token), and counted; past
    ///   [`FORGET_ATTEMPTS`](flaxative_platform::accounts::FORGET_ATTEMPTS) starts or
    ///   [`FORGET_DAYS`](flaxative_platform::accounts::FORGET_DAYS) it is cleared here without a
    ///   logout (S6);
    /// - an entry holding a token one of the listed accounts loaded at this start (`in_use`,
    ///   fingerprints) is dropped untouched (round 2, N3);
    /// - an entry that cannot be read is kept for the next start.
    fn look_after_entries(&mut self, in_use: &BTreeSet<String>) {
        let listed: BTreeSet<AccountKey> = self
            .stored
            .accounts
            .iter()
            .map(|record| record.key)
            .collect();
        let before = self.ledger.clone();
        let (stale, pending): (Vec<KeyringEntry>, Vec<KeyringEntry>) =
            std::mem::take(&mut self.ledger.pending)
                .into_iter()
                .partition(|entry| !listed.contains(&entry.key));
        self.ledger.pending = pending;
        for entry in stale {
            tracing::info!(account = %entry.key, "a pending session token of an account not listed is forgotten");
            self.ledger.forget.push(KeyringEntry::new(
                entry.entry,
                entry.instance,
                entry.key,
                None,
            ));
        }
        let today = today();
        let forget = std::mem::take(&mut self.ledger.forget);
        for mut entry in forget {
            let own_name = instance_entry_user(&entry.instance);
            if entry.entry != own_name && !entry.entry.starts_with(&format!("{own_name}#")) {
                tracing::warn!(account = %entry.key, "a forgotten entry names another instance; dropped");
                continue;
            }
            // A name a listed account reads is still looked after when it holds the very
            // token recorded to forget: that account signed out of it (Log out keeps the
            // record) and its clear failed (review of #1455, finding 2). Any other token
            // there is that account's own and is left alone.
            let in_use_name = self.name_in_use(&entry.entry);
            if in_use_name && entry.fingerprint.is_none() {
                tracing::info!(account = %entry.key, "a forgotten entry is a listed account's now; dropped untouched");
                continue;
            }
            let token = match self.tokens.load(&entry.entry) {
                Ok(Some(token)) => token,
                Ok(None) => continue,
                Err(error) => {
                    tracing::warn!(account = %entry.key, %error, "cannot read a forgotten token; trying again at the next start");
                    self.ledger.forget.push(entry);
                    continue;
                }
            };
            let fingerprint = token_fingerprint(&token);
            if in_use_name && entry.fingerprint.as_deref() != Some(fingerprint.as_str()) {
                tracing::info!(account = %entry.key, "a forgotten entry is a listed account's now; dropped untouched");
                continue;
            }
            if in_use.contains(&fingerprint) {
                tracing::info!(account = %entry.key, "a forgotten entry holds a listed account's token; dropped untouched");
                continue;
            }
            if entry
                .fingerprint
                .as_ref()
                .is_some_and(|recorded| *recorded != fingerprint)
            {
                tracing::info!(account = %entry.key, "a forgotten entry holds a newer token; dropped untouched");
                continue;
            }
            if entry.given_up(today) {
                tracing::warn!(account = %entry.key, "a forgotten session could not be ended; its token is cleared here");
                if let Err(error) = self.tokens.clear(&entry.entry) {
                    tracing::warn!(account = %entry.key, %error, "cannot clear a forgotten token");
                    self.ledger.forget.push(entry);
                }
                continue;
            }
            tracing::info!(account = %entry.key, "ending the server session of a forgotten token");
            (self.revoke)(Revocation {
                instance: entry.instance.clone(),
                token,
                entry: entry.entry.clone(),
                installation_id: self.machine.installation_id,
            });
            entry.fingerprint = Some(fingerprint);
            entry.attempts = entry.attempts.saturating_add(1);
            self.ledger.forget.push(entry);
        }
        if self.ledger != before {
            self.save_ledger_or_log();
        }
    }

    /// The link of account `key` is on `instance` now: a token it saves before its user is
    /// recorded is filed under that instance.
    pub(crate) fn session(&mut self, key: AccountKey, instance: Url) {
        self.sessions.insert(key, instance);
    }

    /// Carries out `op` for account `key` (for a machine operation, the account it came
    /// through). `None` when it failed (logged).
    pub(crate) fn execute(&mut self, key: AccountKey, op: &PersistOp) -> Option<PersistResult> {
        let done = match op {
            PersistOp::SaveToken(token) => self.save_token(key, token),
            PersistOp::ClearToken => self.clear_token(key),
            PersistOp::SaveMachineSettings(machine) => {
                self.machine = machine.as_ref().clone();
                self.write_machine()
            }
            PersistOp::SaveAccountLocal(local) => {
                // The user's own data changed (not only the navigation, which has its own
                // operation and the same table): stamped for a later merge (round 2, S3).
                let previous = self.locals.get(&key);
                if previous.is_none_or(|previous| !same_user_data(previous, local)) {
                    self.changed_at.insert(key, settings_now());
                }
                self.locals.insert(key, local.as_ref().clone());
                self.follow_login_instance(key);
                self.write_local(key)
            }
            PersistOp::Navigation(navigation) => {
                if !self.locals.contains_key(&key)
                    && let Some(instance) = self.instance_of(key)
                {
                    self.locals.insert(key, AccountLocal::new(instance));
                }
                if let Some(local) = self.locals.get_mut(&key) {
                    (*local.navigation).clone_from(navigation);
                }
                self.write_local(key)
            }
            PersistOp::CacheMessages {
                channel_id,
                messages,
            } => self.with_cache(key, |cache| cache.put_messages(*channel_id, messages)),
            PersistOp::CacheReady(ready) => self.with_cache(key, |cache| cache.put_ready(ready)),
            PersistOp::RegenerateStatusToken => {
                return Some(PersistResult::StatusToken(SecretString::from(
                    settings::new_status_token(),
                )));
            }
            PersistOp::SaveAccounts(stored) => self.save_accounts(stored),
            PersistOp::RekeyToken { user_id } => self.rekey(key, *user_id),
        };
        Self::answer(key, crate::runtime::persist_op_name(op), done)
    }

    /// What an operation answers: `None` when it failed (logged).
    fn answer(
        key: AccountKey,
        op: &'static str,
        done: Result<(), StorageError>,
    ) -> Option<PersistResult> {
        match done {
            Ok(()) => Some(PersistResult::Ok),
            Err(error) => {
                // Never fatal: a token that was not saved means logging in again next time,
                // a cache write that failed means a slower start.
                tracing::warn!(account = %key, %error, op, "local storage write failed");
                None
            }
        }
    }

    /// The token swap's keyring step (Settings plan Task 14): `token` goes where the
    /// account's token is. Whether it is stored.
    pub(crate) fn replace_token(&mut self, key: AccountKey, token: &SecretString) -> bool {
        match self.save_token(key, token) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(account = %key, %error, "cannot store the new session token");
                false
            }
        }
    }

    /// The instance account `key`'s link is on; the record's until the link says.
    fn instance_of(&self, key: AccountKey) -> Option<Url> {
        self.sessions.get(&key).cloned().or_else(|| {
            self.stored
                .accounts
                .iter()
                .find(|record| record.key == key)
                .map(|record| record.instance.clone())
        })
    }

    /// The stored record of `key` that its files belong to: `None` for an account the list
    /// does not name.
    fn record(&self, key: AccountKey) -> Option<&AccountRecord> {
        self.stored.accounts.iter().find(|record| record.key == key)
    }

    /// The keyring entry of account `key`'s token, on the instance its link is on: under
    /// its user when its record names a user of that instance, else its pending entry
    /// (`<host>#pending-<key>`, review of #1278, F2), never the instance's bare entry. After
    /// a failed upgrade (read-only), the instance's entry, where the released build keeps it.
    /// With it, whether it is the pending one.
    fn token_entry(&self, key: AccountKey) -> Option<(String, Option<Url>)> {
        let instance = self.instance_of(key)?;
        if self.read_only {
            return Some((instance_entry_user(&instance), None));
        }
        let entry = match self.record(key) {
            Some(AccountRecord {
                user_id: Some(user_id),
                instance: recorded,
                ..
            }) if recorded.origin() == instance.origin() => {
                (account_entry_user(&instance, *user_id), None)
            }
            _ => (pending_entry_user(&instance, key), Some(instance)),
        };
        Some(entry)
    }

    /// Stores `token` as account `key`'s. Not at all after a failed upgrade: the login lasts
    /// the session, as the banner says, so another user's token can never be filed under
    /// the released profile's user at the next upgrade (PR #1412, S4); nor for an account
    /// added while `settings.toml` could not be read (N4). A pending entry is recorded in the
    /// ledger first; when that cannot be done the token is not stored (N1: the worst case is
    /// a recorded entry with no token, never a token with no record).
    fn save_token(&mut self, key: AccountKey, token: &SecretString) -> Result<(), StorageError> {
        if !self.may_write(key) {
            tracing::info!(account = %key, "the session token is kept for this session only");
            return Ok(());
        }
        let (entry, pending) = self.token_entry(key).ok_or(StorageError::NoInstance)?;
        if let Some(instance) = pending
            && !self.ledger.pending.iter().any(|known| known.entry == entry)
        {
            self.ledger
                .pending
                .push(KeyringEntry::new(entry.clone(), instance, key, None));
            if let Err(error) = self.save_ledger() {
                self.ledger.pending.retain(|known| known.entry != entry);
                return Err(error);
            }
        }
        self.superseded(&entry);
        self.tokens.save(&entry, token)?;
        self.fingerprints.insert(entry, token_fingerprint(token));
        // The session has this token now: a logout will be sent with it.
        self.unrevoked.remove(&key);
        Ok(())
    }

    /// Removes the token and empties the cache: both belong to the account signed out of.
    /// Its record and its `account.toml` stay ("Log out" keeps them; only a removal, the
    /// list saved without it, deletes them). Every entry that may hold the account's token
    /// is cleared: its own, its pending one and, for the upgrade's account, the instance's,
    /// after which that account no longer reads the instance's entry. An entry that cannot be cleared is
    /// recorded to forget, with the fingerprint of the token this run saw in it. For an
    /// account whose token could not be read at the start (so no logout was sent with it)
    /// the entries are not cleared but recorded to forget: at a clean start a token found
    /// there is revoked, then cleared (review of #1278, F3). Where nothing can be recorded
    /// (no lock, the list unreadable) they are cleared.
    fn clear_token(&mut self, key: AccountKey) -> Result<(), StorageError> {
        let cleared = match self.record(key) {
            Some(_) if !self.read_only => self.cache(key).clear().map_err(StorageError::from),
            _ => Ok(()),
        };
        let Some(instance) = self.instance_of(key) else {
            return cleared;
        };
        // After a failed upgrade only the released profile's account has anything stored (the
        // instance's entry it read); an account of this session only has nothing to clear,
        // and must never clear that one (review of PR #1412, round 2, S1).
        if self.read_only && !self.released.contains(&key) {
            return cleared;
        }
        let mut entries = Vec::new();
        if let Some((entry, _)) = self.token_entry(key) {
            entries.push(entry);
        }
        if !self.read_only {
            entries.push(pending_entry_user(&instance, key));
            if self.released.contains(&key) {
                entries.push(instance_entry_user(&instance));
            }
        }
        entries.dedup();
        // A signed-out account stays listed ("Log out" keeps it, Charles 2026-11-25): its
        // right to the instance's entry ends with its sign-out, whatever the clears below
        // do, so a login there later is never read back as this account's. It ends first: a
        // stop between the clears and this write must not leave the right with the entry
        // gone (review of #1455, note 8).
        if !self.read_only {
            self.end_released(key);
        }
        let unrevoked = self.unrevoked.contains(&key) && self.ledger_writable;
        let mut failed = None;
        for name in entries {
            if unrevoked {
                match self.tokens.load(&name) {
                    Ok(None) => {}
                    Ok(Some(token)) => {
                        let fingerprint = Some(token_fingerprint(&token));
                        self.remember_to_forget(name, &instance, key, fingerprint);
                    }
                    Err(_) => self.remember_to_forget(name, &instance, key, None),
                }
                continue;
            }
            if let Err(error) = self.tokens.clear(&name) {
                tracing::warn!(account = %key, %error, "cannot clear a session token; trying again at the next start");
                let fingerprint = self.fingerprints.get(&name).cloned();
                self.remember_to_forget(name, &instance, key, fingerprint);
                failed = Some(error);
            }
        }
        self.drop_pending(key);
        if let Some(error) = failed {
            return Err(error.into());
        }
        cleared
    }

    /// `name` is to be revoked and cleared at a clean start, if it then still holds the token
    /// of `fingerprint` (or, unknown, no listed account reads it); a record of the same name
    /// is replaced.
    fn remember_to_forget(
        &mut self,
        name: String,
        instance: &Url,
        key: AccountKey,
        fingerprint: Option<String>,
    ) {
        if !self.ledger_writable {
            return;
        }
        self.ledger.forget.retain(|known| known.entry != name);
        self.ledger
            .forget
            .push(KeyringEntry::new(name, instance.clone(), key, fingerprint));
        self.save_ledger_or_log();
    }

    /// The account's user is known: its token moves from its pending entry (or, for the
    /// upgrade's account, the instance's) to its own; the right to the instance's entry
    /// ends.
    fn rekey(
        &mut self,
        key: AccountKey,
        user_id: fluxer_proto::Snowflake,
    ) -> Result<(), StorageError> {
        if !self.may_write(key) {
            return Ok(());
        }
        let instance = self.instance_of(key).ok_or(StorageError::NoInstance)?;
        let own = account_entry_user(&instance, user_id);
        let pending = pending_entry_user(&instance, key);
        if self.pending_is_ours(key, &pending) && move_token(self.tokens.as_ref(), &pending, &own)?
        {
            tracing::info!(account = %key, "the session token is filed under the account's user");
            self.superseded(&own);
            self.drop_pending(key);
            // A new login: a released token, if any, is not this account's to take.
            self.end_released(key);
        } else if self.released.contains(&key) {
            let bare = instance_entry_user(&instance);
            if move_token(self.tokens.as_ref(), &bare, &own)? {
                tracing::info!(account = %key, "the session token is filed under the account's user");
                self.superseded(&own);
                self.end_released(key);
            }
        }
        Ok(())
    }

    /// A record without a user follows the instance picked on the login screen, so the
    /// choice survives a restart as it did in the one-account layout.
    fn follow_login_instance(&mut self, key: AccountKey) {
        let Some(instance) = self
            .locals
            .get(&key)
            .map(|local| local.instance_url.clone())
        else {
            return;
        };
        let Some(record) = self
            .stored
            .accounts
            .iter_mut()
            .find(|record| record.key == key && record.user_id.is_none())
        else {
            return;
        };
        if record.instance != instance {
            record.instance = instance;
            if let Err(error) = self.write_machine() {
                tracing::warn!(account = %key, %error, "cannot save the account's instance");
            }
        }
    }

    /// The client's new account list: written with the machine's half, then an account
    /// that left it loses its files; one it names for the first time gets the half it kept.
    fn save_accounts(&mut self, given: &AccountsStored) -> Result<(), StorageError> {
        let listed = self.save_account_list(given)?;
        self.remove_unlisted(&listed.gone);
        listed.local
    }

    /// The first part of [`Self::save_accounts`], what writes the settings files: the list
    /// with the machine's half and the removed keys (`removed_accounts`, N3), then the file
    /// of each account new to it or whose record changed. Returns the accounts that left the
    /// list, whose files [`Self::remove_unlisted`] deletes once the list is written, whatever
    /// became of the accounts' own files (review of #1278, F5; PR #1412, N3). The persist
    /// worker runs this part through its storage gate (#1269, F7).
    pub(crate) fn save_account_list(
        &mut self,
        given: &AccountsStored,
    ) -> Result<ListSaved, StorageError> {
        let after: BTreeSet<AccountKey> = given.accounts.iter().map(|record| record.key).collect();
        let gone: Vec<AccountKey> = self
            .stored
            .accounts
            .iter()
            .map(|record| record.key)
            .filter(|key| !after.contains(key))
            .collect();
        // The accounts new to the list, and those whose record changed: their file names
        // them as the list does (review of #1278, F1).
        let changed: Vec<AccountKey> = given
            .accounts
            .iter()
            // The rail's `collapsed` is the list's alone, never in the file (#1576).
            .filter(|record| {
                !self
                    .record(record.key)
                    .is_some_and(|known| known.same_identity(record))
            })
            .map(|record| record.key)
            .collect();
        let before = std::mem::replace(&mut self.stored, given.clone());
        let removed_before = self.removed.clone();
        self.removed.extend(gone.iter().copied());
        tracing::info!(accounts = ?keys(&self.stored), "saving the account list");
        if let Err(error) = self.write_machine() {
            // Not saved: the list on disk is still the one before, and storage keeps to it.
            self.stored = before;
            self.removed = removed_before;
            return Err(error);
        }
        for key in &gone {
            self.caches.remove(key);
            // Its half goes with its files: a later sign-in under the same key starts anew.
            self.locals.remove(key);
            self.released.remove(key);
        }
        let mut local = Ok(());
        for key in changed {
            if let Err(error) = self.write_local(key)
                && local.is_ok()
            {
                local = Err(error);
            }
        }
        Ok(ListSaved { gone, local })
    }

    /// The answer to a `SaveAccounts` whose list [`Self::save_account_list`] wrote (or
    /// failed to write): the removed accounts' files are deleted after a written list.
    pub(crate) fn answer_saved_accounts(
        &mut self,
        key: AccountKey,
        listed: Result<ListSaved, StorageError>,
    ) -> Option<PersistResult> {
        let done = listed.and_then(|listed| {
            self.remove_unlisted(&listed.gone);
            listed.local
        });
        Self::answer(key, "SaveAccounts", done)
    }

    /// Deletes the files of the accounts [`Self::save_account_list`] saw leave the list. With
    /// a settings file that could not be read the list was not saved: the files stay, or the
    /// next start would list an account with nothing.
    pub(crate) fn remove_unlisted(&mut self, gone: &[AccountKey]) {
        for gone in gone {
            if self.read_only || self.settings_read_only {
                continue;
            }
            match remove_account_files(&self.paths, *gone) {
                Ok(()) => tracing::info!(account = %gone, "the account's files are deleted"),
                Err(error) => {
                    tracing::warn!(account = %gone, %error, "cannot delete the account's files; it stays removed (removed_accounts)");
                }
            }
        }
    }

    fn write_machine(&mut self) -> Result<(), StorageError> {
        if self.read_only || self.settings_read_only {
            return Ok(());
        }
        Ok(save_machine_with_removed(
            &self.paths,
            &self.machine,
            &self.stored,
            &self.removed,
        )?)
    }

    /// Writes account `key`'s half, with its identity, when the list names it.
    fn write_local(&mut self, key: AccountKey) -> Result<(), StorageError> {
        if !self.may_write(key) || self.locals_read_only.contains(&key) {
            return Ok(());
        }
        let (Some(record), Some(local)) = (self.record(key), self.locals.get(&key)) else {
            return Ok(());
        };
        let identity = AccountIdentity {
            record: record.clone(),
            released_token: self.released.contains(&key),
        };
        let changed_at = self.changed_at.get(&key).copied();
        Ok(save_account_local_changed(
            &self.paths,
            &identity,
            local,
            changed_at,
        )?)
    }

    /// Account `key`'s cache, opened on first use.
    fn cache(&mut self, key: AccountKey) -> &Cache {
        let paths = &self.paths;
        self.caches
            .entry(key)
            .or_insert_with(|| Cache::open_account(paths, key))
    }

    /// Runs `write` on account `key`'s cache, when the list names it.
    fn with_cache(
        &mut self,
        key: AccountKey,
        write: impl FnOnce(&Cache) -> Result<(), flaxative_platform::CacheError>,
    ) -> Result<(), StorageError> {
        if !self.may_write(key) || self.record(key).is_none() {
            return Ok(());
        }
        Ok(write(self.cache(key))?)
    }
}

/// Whether two halves hold the same settings the user set (round 2, S3): per-user volumes
/// and local mutes, entrance-sound volumes and mutes, soundboard listener mutes, the stream
/// volumes and mutes, drafts and forum filters. Not what changes without the user: the
/// navigation (written on its own), the stream volumes' clock and last use (a timer), the
/// trusted domains (merged into the account's list after a login), the soundboard
/// favourites and recent searches (synced or kept as history), the instance.
fn same_user_data(a: &AccountLocal, b: &AccountLocal) -> bool {
    let streams = |local: &AccountLocal| {
        local
            .stream_audio
            .entries
            .iter()
            .map(|(key, pref)| (key.clone(), pref.volume, pref.muted))
            .collect::<Vec<_>>()
    };
    a.participant_volumes == b.participant_volumes
        && a.entrance == b.entrance
        && a.soundboard.listener_mutes == b.soundboard.listener_mutes
        && a.drafts == b.drafts
        && a.forum_filters == b.forum_filters
        && streams(a) == streams(b)
}

/// Now, in Unix seconds.
fn settings_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// What [`AccountStorage::save_account_list`] did once the list was written: the accounts
/// that left it, and how writing the changed accounts' files went.
pub(crate) struct ListSaved {
    gone: Vec<AccountKey>,
    local: Result<(), StorageError>,
}

/// A storage operation that failed; never fatal.
#[derive(Debug, thiserror::Error)]
pub(crate) enum StorageError {
    #[error(transparent)]
    Settings(#[from] flaxative_platform::SettingsError),
    #[error(transparent)]
    Secrets(#[from] flaxative_platform::SecretsError),
    #[error(transparent)]
    Cache(#[from] flaxative_platform::CacheError),
    #[error("the account's instance is not known")]
    NoInstance,
    #[error("the keyring cleanup list cannot be written this run; the token is not stored")]
    NoLedger,
    #[error("local storage was handed over to the next process")]
    HandedOver,
}

/// Runs the one-way upgrade to the per-account layout ([`upgrade_if_needed`]) and logs
/// what it found, by account key only: `main` does it before the runtime starts (the
/// runtime's own call then has nothing to do).
#[must_use]
pub fn upgrade(paths: &Paths) -> UpgradeOutcome {
    let outcome = upgrade_if_needed(paths);
    log_upgrade(&outcome);
    outcome
}

fn log_upgrade(outcome: &UpgradeOutcome) {
    match outcome {
        UpgradeOutcome::NothingToDo => {
            tracing::debug!("the settings are in the per-account layout")
        }
        UpgradeOutcome::FreshInstall => tracing::info!("no settings yet: a new install"),
        UpgradeOutcome::Upgraded { key, user_id } => tracing::info!(
            account = %key,
            user_id_known = user_id.is_some(),
            "the settings moved to the per-account layout"
        ),
        UpgradeOutcome::Unreadable => {
            tracing::warn!(
                "the settings file cannot be read and there is no account folder; nothing is written this run"
            );
        }
        UpgradeOutcome::Failed(why) => {
            tracing::warn!(%why, "the settings could not move to the per-account layout; nothing is written this run");
        }
    }
}

/// A new install's files: the machine's defaults and no account, written at once (the next
/// start then knows the layout).
fn fresh(paths: &Paths) -> StoredClient {
    let (mut machine, _) = LocalSettings::new(Uuid::new_v4(), settings::new_status_token()).split();
    machine.utc_offset_minutes = i16::try_from(settings::local_utc_offset_minutes()).unwrap_or(0);
    let accounts = AccountsStored {
        accounts: Vec::new(),
        front: None,
        next_key: AccountKey::FIRST.get(),
        last_instance: None,
    };
    if let Err(error) = save_machine(paths, &machine, &accounts) {
        tracing::warn!(%error, "cannot write the settings file");
    }
    load_client(paths).unwrap_or(StoredClient {
        machine,
        accounts,
        locals: BTreeMap::new(),
        released_tokens: BTreeSet::new(),
        identity_stale: BTreeSet::new(),
        relisted: Vec::new(),
        settings_unreadable: false,
        unreadable_locals: BTreeSet::new(),
        removed: BTreeSet::new(),
        merged: Vec::new(),
        changed_at: BTreeMap::new(),
    })
}

/// Today's one-account file as the first account, for a run whose upgrade failed (or whose
/// `settings.toml` cannot be read and there is no account folder: the defaults, as the
/// released build would start).
fn one_account(paths: &Paths) -> StoredClient {
    let (machine, local) = settings::load(paths).split();
    let key = AccountKey::FIRST;
    StoredClient {
        machine,
        accounts: AccountsStored {
            accounts: vec![AccountRecord {
                key,
                instance: local.instance_url.clone(),
                user_id: None,
                username: None,
                avatar: None,
                collapsed: false,
            }],
            front: Some(key),
            next_key: key.get() + 1,
            last_instance: None,
        },
        locals: BTreeMap::from([(key, local)]),
        released_tokens: BTreeSet::from([key]),
        identity_stale: BTreeSet::new(),
        relisted: Vec::new(),
        settings_unreadable: false,
        unreadable_locals: BTreeSet::new(),
        removed: BTreeSet::new(),
        merged: Vec::new(),
        changed_at: BTreeMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use flaxative_core::NavigationStored;
    use flaxative_platform::{MemoryTokenStore, TokenCall};
    use fluxer_proto::Snowflake;
    use secrecy::ExposeSecret;

    use super::*;

    /// The devserver's two worlds' kind of instances; nothing here sends anything.
    fn first() -> Url {
        Url::parse("http://127.0.0.1:4567/").expect("url")
    }

    fn second() -> Url {
        Url::parse("http://localhost:4568/").expect("url")
    }

    /// An install whose one account is `user` on `instance`, its token in `tokens`.
    fn installed(dir: &Path, instance: &Url, user: u64, tokens: &MemoryTokenStore) -> Paths {
        let paths = Paths::under(dir);
        let (machine, _) = LocalSettings::new(Uuid::nil(), "t".repeat(32)).split();
        let accounts = AccountsStored {
            accounts: vec![AccountRecord {
                key: AccountKey::FIRST,
                instance: instance.clone(),
                user_id: Some(Snowflake(user)),
                username: Some("someone".to_owned()),
                avatar: None,
                collapsed: false,
            }],
            front: Some(AccountKey::FIRST),
            next_key: 2,
            last_instance: None,
        };
        save_machine(&paths, &machine, &accounts).expect("settings");
        tokens.insert(
            &account_entry_user(instance, Snowflake(user)),
            SecretString::from("flx_second_world_token"),
        );
        paths
    }

    #[test]
    fn an_account_starts_with_its_own_entry_only() {
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &second(), 42, &tokens);
        let (_, load) = AccountStorage::load(paths, tokens.clone(), None);
        assert_eq!(load.stored.accounts[0].instance, second());
        assert_eq!(
            load.accounts[0]
                .token
                .as_ref()
                .map(|token| token.expose_secret().to_owned())
                .as_deref(),
            Some("flx_second_world_token")
        );
        assert_eq!(
            tokens.calls(),
            vec![TokenCall::Load("http://localhost:4568#42".to_owned())]
        );
    }

    #[test]
    fn another_instance_given_changes_no_account() {
        // #1360: the command line's instance never sets an account aside, moves its record or
        // touches its files or token; the client adds an account there instead.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &second(), 42, &tokens);
        let on_disk = std::fs::read_to_string(settings::file(&paths)).expect("settings");
        let (mut storage, load) =
            AccountStorage::load(paths.clone(), tokens.clone(), Some(&first()));
        // The account loads as stored, with its own token.
        let record = &load.stored.accounts[0];
        assert_eq!(
            (record.instance.clone(), record.user_id),
            (second(), Some(Snowflake(42)))
        );
        assert!(load.accounts[0].token.is_some());
        assert_eq!(
            tokens.calls(),
            vec![TokenCall::Load("http://localhost:4568#42".to_owned())]
        );
        assert_eq!(
            std::fs::read_to_string(settings::file(&paths)).expect("settings"),
            on_disk
        );
        // An account added on the given instance (key 2) signs in: account 1 keeps its
        // record and its entry.
        storage.session(AccountKey::FIRST, second());
        let added = AccountKey::from_stored(2).expect("a key");
        storage.session(added, first());
        storage.execute(
            added,
            &PersistOp::SaveToken(SecretString::from("flx_first_world_token")),
        );
        let mut signed_in = load.stored.clone();
        signed_in.accounts.push(AccountRecord {
            key: added,
            instance: first(),
            user_id: Some(Snowflake(7)),
            username: None,
            avatar: None,
            collapsed: false,
        });
        signed_in.next_key = 3;
        storage.execute(added, &PersistOp::SaveAccounts(signed_in));
        storage.execute(
            added,
            &PersistOp::RekeyToken {
                user_id: Snowflake(7),
            },
        );
        assert!(
            tokens.calls()[1..].iter().all(|call| match call {
                TokenCall::Load(user) | TokenCall::Save(user) | TokenCall::Clear(user) =>
                    user.starts_with("http://127.0.0.1:4567"),
            }),
            "{:?}",
            tokens.calls()
        );
        let stored = load_client(&paths).expect("the per-account layout");
        assert_eq!(stored.accounts.accounts[0], load.stored.accounts[0]);
        assert_eq!(stored.accounts.accounts[1].instance, first());
        assert!(
            tokens
                .load("http://localhost:4568#42")
                .expect("the memory store")
                .is_some()
        );
    }

    #[test]
    fn another_instance_given_never_moves_a_record_without_a_user() {
        // #1360 (N5): an upgraded record that names no user yet stays on its instance.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = Paths::under(dir.path());
        let (machine, _) = LocalSettings::new(Uuid::nil(), "t".repeat(32)).split();
        let accounts = AccountsStored {
            accounts: vec![AccountRecord {
                key: AccountKey::FIRST,
                instance: second(),
                user_id: None,
                username: None,
                avatar: None,
                collapsed: false,
            }],
            front: Some(AccountKey::FIRST),
            next_key: 2,
            last_instance: None,
        };
        save_machine(&paths, &machine, &accounts).expect("settings");
        mark_released(&paths, &second(), None);
        tokens.insert(
            "http://localhost:4568",
            SecretString::from("flx_second_world_token"),
        );
        let on_disk = std::fs::read_to_string(settings::file(&paths)).expect("settings");
        let (_, load) = AccountStorage::load(paths.clone(), tokens.clone(), Some(&first()));
        assert_eq!(load.stored.accounts[0].instance, second());
        assert!(load.accounts[0].token.is_some());
        assert_eq!(
            std::fs::read_to_string(settings::file(&paths)).expect("settings"),
            on_disk
        );
    }

    #[test]
    fn another_instance_given_without_an_account_is_the_login_screens() {
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = Paths::under(dir.path());
        let (machine, _) = LocalSettings::new(Uuid::nil(), "t".repeat(32)).split();
        let accounts = AccountsStored {
            accounts: Vec::new(),
            front: None,
            next_key: 2,
            last_instance: Some(second()),
        };
        save_machine(&paths, &machine, &accounts).expect("settings");
        let (_, load) = AccountStorage::load(paths, tokens, Some(&first()));
        assert_eq!(load.stored.last_instance, Some(first()));
    }

    #[test]
    fn a_login_screen_instance_choice_moves_a_record_without_a_user() {
        // Review of plan Task 14: the choice survives a restart, as in the one-account layout.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = Paths::under(dir.path());
        let (machine, _) = LocalSettings::new(Uuid::nil(), "t".repeat(32)).split();
        let accounts = AccountsStored {
            accounts: vec![AccountRecord {
                key: AccountKey::FIRST,
                instance: first(),
                user_id: None,
                username: None,
                avatar: None,
                collapsed: false,
            }],
            front: Some(AccountKey::FIRST),
            next_key: 2,
            last_instance: None,
        };
        save_machine(&paths, &machine, &accounts).expect("settings");
        let (mut storage, _) = AccountStorage::load(paths.clone(), tokens, None);
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveAccountLocal(Box::new(AccountLocal::new(second()))),
        );
        let stored = load_client(&paths).expect("the per-account layout");
        assert_eq!(stored.accounts.accounts[0].instance, second());
    }

    #[test]
    fn a_sign_in_after_a_sign_out_starts_with_a_new_half() {
        // Review of PR #1364: the signed-out account's half (drafts, searches, mutes...)
        // never follows into the next sign-in on the same instance under the same key.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens, None);
        storage.session(AccountKey::FIRST, first());
        let mut local = AccountLocal::new(first());
        local
            .drafts
            .insert(Snowflake(9), "the signed-out user's draft".to_owned());
        local.trusted_domains.push("example.invalid".to_owned());
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveAccountLocal(Box::new(local)),
        );
        // The core's order: sign-out, then the login on the same instance.
        storage.execute(AccountKey::FIRST, &PersistOp::ClearToken);
        let mut signed_out = load.stored.clone();
        signed_out.accounts.clear();
        signed_out.front = None;
        storage.execute(AccountKey::FIRST, &PersistOp::SaveAccounts(signed_out));
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveToken(SecretString::from("flx_next_user_token")),
        );
        let mut signed_in = load.stored.clone();
        signed_in.accounts[0].user_id = Some(Snowflake(43));
        storage.execute(AccountKey::FIRST, &PersistOp::SaveAccounts(signed_in));
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::RekeyToken {
                user_id: Snowflake(43),
            },
        );
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::Navigation(NavigationStored::default()),
        );
        let stored = load_client(&paths).expect("the per-account layout");
        let half = &stored.locals[&AccountKey::FIRST];
        assert!(half.drafts.is_empty(), "{:?}", half.drafts);
        assert!(
            half.trusted_domains.is_empty(),
            "{:?}",
            half.trusted_domains
        );
        assert_eq!(half.instance_url, first());
    }

    #[test]
    fn a_token_before_the_user_goes_under_the_links_instance() {
        // A record without a user signs in on another instance (the login screen's choice):
        // its token is filed under the instance the link is on, never the record's.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = Paths::under(dir.path());
        let (machine, _) = LocalSettings::new(Uuid::nil(), "t".repeat(32)).split();
        let accounts = AccountsStored {
            accounts: vec![AccountRecord {
                key: AccountKey::FIRST,
                instance: first(),
                user_id: None,
                username: None,
                avatar: None,
                collapsed: false,
            }],
            front: Some(AccountKey::FIRST),
            next_key: 2,
            last_instance: None,
        };
        save_machine(&paths, &machine, &accounts).expect("settings");
        let (mut storage, _) = AccountStorage::load(paths, tokens.clone(), None);
        storage.session(AccountKey::FIRST, second());
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveToken(SecretString::from("flx_second_world_token")),
        );
        assert_eq!(
            tokens.calls(),
            vec![TokenCall::Save(
                "http://localhost:4568#pending-1".to_owned()
            )]
        );
    }

    /// A record of account 1 on `instance` (`user` when given), written to `settings.toml`.
    fn recorded(dir: &Path, instance: &Url, user: Option<u64>) -> Paths {
        let paths = Paths::under(dir);
        let (machine, _) = LocalSettings::new(Uuid::nil(), "t".repeat(32)).split();
        let accounts = AccountsStored {
            accounts: vec![AccountRecord {
                key: AccountKey::FIRST,
                instance: instance.clone(),
                user_id: user.map(Snowflake),
                username: None,
                avatar: None,
                collapsed: false,
            }],
            front: Some(AccountKey::FIRST),
            next_key: 2,
            last_instance: None,
        };
        save_machine(&paths, &machine, &accounts).expect("settings");
        paths
    }

    fn https() -> Url {
        Url::parse("https://h.example/").expect("url")
    }

    /// Account 1 of `paths` is the account the upgrade made of a released build's profile:
    /// it alone may read its instance's entry (review of #1278, F2).
    fn mark_released(paths: &Paths, instance: &Url, user: Option<u64>) {
        let identity = AccountIdentity {
            record: AccountRecord {
                key: AccountKey::FIRST,
                instance: instance.clone(),
                user_id: user.map(Snowflake),
                username: None,
                avatar: None,
                collapsed: false,
            },
            released_token: true,
        };
        flaxative_platform::accounts::save_account_local(
            paths,
            &identity,
            &AccountLocal::new(instance.clone()),
        )
        .expect("account file");
    }

    fn http() -> Url {
        Url::parse("http://h.example/").expect("url")
    }

    #[test]
    fn an_existing_https_entry_is_found_under_its_old_name() {
        // #1365: https entries keep the name every release used.
        for (user, entry) in [(None, "h.example"), (Some(42), "h.example#42")] {
            let dir = tempfile::tempdir().expect("temp dir");
            let tokens = Arc::new(MemoryTokenStore::new());
            tokens.insert(entry, SecretString::from("flx_https_token"));
            let paths = recorded(dir.path(), &https(), user);
            mark_released(&paths, &https(), user);
            let (_, load) = AccountStorage::load(paths, tokens.clone(), None);
            assert_eq!(
                load.accounts[0]
                    .token
                    .as_ref()
                    .map(|token| token.expose_secret().to_owned())
                    .as_deref(),
                Some("flx_https_token"),
                "{entry}"
            );
        }
    }

    #[test]
    fn http_never_reads_the_https_entry_of_the_same_host() {
        // #1365: the https instance's entries, with and without the user, are there; the same
        // host over http finds none of them, and its own entries are others.
        for user in [None, Some(42)] {
            let dir = tempfile::tempdir().expect("temp dir");
            let tokens = Arc::new(MemoryTokenStore::new());
            tokens.insert("h.example", SecretString::from("flx_https_token"));
            tokens.insert("h.example#42", SecretString::from("flx_https_token"));
            let paths = recorded(dir.path(), &http(), user);
            let (mut storage, load) = AccountStorage::load(paths, tokens.clone(), None);
            assert!(load.accounts[0].token.is_none(), "{user:?}");
            storage.session(AccountKey::FIRST, http());
            storage.execute(
                AccountKey::FIRST,
                &PersistOp::SaveToken(SecretString::from("flx_http_token")),
            );
            for call in tokens.calls() {
                let (TokenCall::Load(name) | TokenCall::Save(name) | TokenCall::Clear(name)) = call;
                assert!(name.starts_with("http://h.example"), "{name}");
            }
            assert_eq!(
                tokens
                    .load("h.example#42")
                    .expect("the memory store")
                    .map(|token| token.expose_secret().to_owned())
                    .as_deref(),
                Some("flx_https_token")
            );
        }
    }

    #[test]
    fn an_https_token_never_follows_a_login_screen_choice_of_http() {
        // #1365, the issue's sequence: signed in on https://h, stopped before the account list
        // was saved (the token under the host's entry, the record without a user); the next
        // start keeps the token (a network failure); http://h is picked on the login screen and
        // the client quits; the start after that must not hand the https token to http://h.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = recorded(dir.path(), &https(), None);
        let (mut storage, _) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        storage.session(AccountKey::FIRST, https());
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveToken(SecretString::from("flx_https_token")),
        );
        drop(storage);
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        assert!(load.accounts[0].token.is_some());
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveAccountLocal(Box::new(AccountLocal::new(http()))),
        );
        drop(storage);
        let before = tokens.calls().len();
        let (_, load) = AccountStorage::load(paths, tokens.clone(), None);
        assert_eq!(load.stored.accounts[0].instance, http());
        assert!(load.accounts[0].token.is_none());
        // Nothing of h.example is read for http://h.example: no pending login was ever
        // recorded there (round 2, S2).
        for call in &tokens.calls()[before..] {
            let (TokenCall::Load(name) | TokenCall::Save(name) | TokenCall::Clear(name)) = call;
            assert!(name.starts_with("http://h.example"), "{name}");
        }
    }

    #[test]
    fn a_failed_keyring_read_is_not_an_empty_one() {
        // Review of #1408, F4.
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = recorded(dir.path(), &https(), None);
        // The released profile's account: it reads the instance's entry.
        mark_released(&paths, &https(), None);
        let failing = Arc::new(MemoryTokenStore::new());
        failing.set_failing(true);
        let (_, load) = AccountStorage::load(paths.clone(), failing, None);
        assert!(load.accounts[0].token.is_none());
        assert!(load.accounts[0].token_unreadable);
        let (_, load) = AccountStorage::load(paths, Arc::new(MemoryTokenStore::new()), None);
        assert!(!load.accounts[0].token_unreadable);
    }

    #[test]
    fn a_released_https_entry_moves_under_its_user() {
        // Review of #1408, F2: the name released builds wrote for an https instance
        // (`h.example`) is found and moved to `h.example#42`, the old entry cleared.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        tokens.insert("h.example", SecretString::from("flx_https_token"));
        let paths = recorded(dir.path(), &https(), Some(42));
        mark_released(&paths, &https(), Some(42));
        let (_, load) = AccountStorage::load(paths, tokens.clone(), None);
        assert_eq!(
            load.accounts[0]
                .token
                .as_ref()
                .map(|token| token.expose_secret().to_owned())
                .as_deref(),
            Some("flx_https_token")
        );
        assert_eq!(
            tokens.calls(),
            vec![
                TokenCall::Load("h.example#42".to_owned()),
                TokenCall::Load("h.example".to_owned()),
                TokenCall::Save("h.example#42".to_owned()),
                TokenCall::Load("h.example#42".to_owned()),
                TokenCall::Clear("h.example".to_owned()),
                TokenCall::Load("h.example#42".to_owned()),
            ]
        );
        assert!(tokens.load("h.example").expect("memory").is_none());
    }

    #[test]
    fn a_settings_file_lost_to_a_parse_error_is_rebuilt_from_the_folders() {
        // Review of #1278, F1: two accounts signed in; `settings.toml` then cannot be parsed.
        // The next start lists both again, with their halves and their own tokens.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        let added = AccountKey::from_stored(2).expect("a key");
        storage.session(added, second());
        let mut local = AccountLocal::new(second());
        local.drafts.insert(Snowflake(9), "kept".to_owned());
        storage.execute(added, &PersistOp::SaveAccountLocal(Box::new(local)));
        let mut both = load.stored.clone();
        both.accounts.push(AccountRecord {
            key: added,
            instance: second(),
            user_id: Some(Snowflake(7)),
            username: Some("other".to_owned()),
            avatar: None,
            collapsed: false,
        });
        both.next_key = 3;
        storage.execute(added, &PersistOp::SaveAccounts(both.clone()));
        tokens.insert(
            &account_entry_user(&second(), Snowflake(7)),
            SecretString::from("flx_first_world_token"),
        );
        drop(storage);
        std::fs::write(settings::file(&paths), "not = [toml").expect("write");

        let (_, load) = AccountStorage::load(paths, tokens, None);
        assert_eq!(load.stored.accounts, both.accounts);
        assert_eq!(load.stored.front, Some(AccountKey::FIRST));
        assert!(load.accounts.iter().all(|account| account.token.is_some()));
        assert_eq!(
            load.accounts[1]
                .local
                .drafts
                .get(&Snowflake(9))
                .map(String::as_str),
            Some("kept")
        );
    }

    /// Whether the tests run as root, which file permissions do not stop: the tests that
    /// make a file unreadable or a folder read-only say they are skipped and return (review
    /// of PR #1412, N8). As any other user they must set their condition up, or fail.
    #[cfg(unix)]
    fn skipped_as_root(test: &str) -> bool {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().expect("temp dir");
        let root = std::fs::metadata(dir.path()).expect("metadata").uid() == 0;
        if root {
            eprintln!("SKIPPED {test}: running as root, file permissions cannot be tested");
        }
        root
    }

    /// Makes `path` unreadable for this user (a file another program holds, or EACCES) until
    /// the guard is dropped; it must be (the caller has checked [`skipped_as_root`]).
    #[cfg(unix)]
    struct Unreadable(std::path::PathBuf);

    #[cfg(unix)]
    impl Unreadable {
        fn new(path: &Path) -> Self {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000)).expect("chmod");
            assert!(
                std::fs::read(path).is_err(),
                "the file could not be made unreadable"
            );
            Self(path.to_owned())
        }
    }

    /// Makes folder `dir` read-only until the guard is dropped; it must be.
    #[cfg(unix)]
    struct ReadOnlyDir(std::path::PathBuf);

    #[cfg(unix)]
    impl ReadOnlyDir {
        fn new(dir: &Path) -> Self {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o500)).expect("chmod");
            assert!(
                std::fs::write(dir.join("probe"), "x").is_err(),
                "the folder could not be made read-only"
            );
            Self(dir.to_owned())
        }
    }

    #[cfg(unix)]
    impl Drop for ReadOnlyDir {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
        }
    }

    #[cfg(unix)]
    impl Drop for Unreadable {
        fn drop(&mut self) {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o600));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_settings_file_that_cannot_be_read_once_is_kept_and_not_written() {
        // Review of #1278, F1 (b): an I/O error is not bad content. The file is neither set
        // aside nor written over; the run has the folders' accounts; the next start reads
        // the file as it was.
        if skipped_as_root("a_settings_file_that_cannot_be_read_once_is_kept_and_not_written") {
            return;
        }
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        let (storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        drop(storage);
        let file = settings::file(&paths);
        let bytes = std::fs::read(&file).expect("settings");
        {
            let _held = Unreadable::new(&file);
            let (mut storage, during) = AccountStorage::load(paths.clone(), tokens.clone(), None);
            // Account 1's folder names it: the account and its token are there.
            assert_eq!(during.stored.accounts, load.stored.accounts);
            assert!(during.accounts[0].token.is_some());
            // Nothing writes the file this run: settings, the list, a removal.
            let mut machine = during.machine.clone();
            machine.sidebar_width = 333;
            storage.execute(
                AccountKey::FIRST,
                &PersistOp::SaveMachineSettings(Box::new(machine)),
            );
            let mut none = during.stored.clone();
            none.accounts.clear();
            storage.execute(AccountKey::FIRST, &PersistOp::SaveAccounts(none));
            assert!(!file.with_extension("toml.bad").exists());
        }
        assert_eq!(std::fs::read(&file).expect("settings"), bytes);
        assert!(
            flaxative_platform::accounts::account_config_dir(&paths, AccountKey::FIRST).exists(),
            "no folder deleted while the list could not be saved"
        );
        let (_, after) = AccountStorage::load(paths, tokens, None);
        assert_eq!(after.stored, load.stored);
        assert_eq!(after.machine, load.machine);
    }

    #[cfg(unix)]
    #[test]
    fn a_removal_whose_list_cannot_be_written_keeps_the_files() {
        // Review of #1278, F5: the list is written before the removed account's folders are
        // deleted; when it cannot be written (a full disk), the folders stay, so the next
        // start's account still has its data.
        if skipped_as_root("a_removal_whose_list_cannot_be_written_keeps_the_files") {
            return;
        }
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens, None);
        let folder = flaxative_platform::accounts::account_config_dir(&paths, AccountKey::FIRST);
        assert!(folder.join("account.toml").is_file());
        // `settings.toml` cannot be replaced: no new file can be made beside it.
        let held = ReadOnlyDir::new(&paths.config_dir);
        let mut none = load.stored.clone();
        none.accounts.clear();
        none.front = None;
        let answer = storage.execute(AccountKey::FIRST, &PersistOp::SaveAccounts(none));
        drop(held);
        assert!(answer.is_none(), "the write failed");
        assert!(
            folder.join("account.toml").is_file(),
            "the account's files stay while the list still names it"
        );
    }

    /// A gate that is never handed over.
    fn open_gate() -> WriteGate {
        Arc::new(|write: &mut dyn FnMut()| {
            write();
            true
        })
    }

    #[test]
    fn the_cleanup_list_is_written_only_through_the_gate() {
        // Round 2, N2: once the storage is handed over (an update relaunch), this process no
        // longer writes `keyring-cleanup.toml`; a login that needs a pending record is not
        // stored.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        let handed_over = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let gate: WriteGate = {
            let handed_over = Arc::clone(&handed_over);
            Arc::new(move |write: &mut dyn FnMut()| {
                if handed_over.load(std::sync::atomic::Ordering::SeqCst) {
                    return false;
                }
                write();
                true
            })
        };
        let never: Revoker = Arc::new(|_| {});
        let (mut storage, _) =
            AccountStorage::load_with(paths.clone(), tokens.clone(), None, never, true, gate);
        handed_over.store(true, std::sync::atomic::Ordering::SeqCst);
        let added = AccountKey::from_stored(2).expect("a key");
        storage.session(added, first());
        assert!(
            storage
                .execute(
                    added,
                    &PersistOp::SaveToken(SecretString::from("flx_added"))
                )
                .is_none()
        );
        assert!(!paths.config_dir.join("keyring-cleanup.toml").exists());
        assert!(
            tokens
                .load("http://127.0.0.1:4567#pending-2")
                .expect("memory")
                .is_none()
        );
    }

    /// The revocations a test revoker was given: instance, entry, token.
    type Revoked = Arc<std::sync::Mutex<Vec<(Url, String, String)>>>;

    /// A revoker that records the entries it was given and, as a server's answer would,
    /// clears them.
    fn recording_revoker(tokens: Arc<MemoryTokenStore>) -> (Revoker, Revoked) {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let revoke: Revoker = Arc::new(move |revocation: Revocation| {
            record.lock().expect("lock").push((
                revocation.instance.clone(),
                revocation.entry.clone(),
                revocation.token.expose_secret().to_owned(),
            ));
            tokens.clear(&revocation.entry).expect("clear");
        });
        (revoke, seen)
    }

    #[test]
    fn another_accounts_token_never_becomes_this_accounts() {
        // Review of #1278, F2, the reviewer's sequence: A is user 1 on an instance; B (user 2)
        // is added on the same instance and signs in, and the client stops before the list
        // names B. Later A's token is rejected and cleared. A must not start as user 2.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 1, &tokens);
        let (mut storage, _) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        let b = AccountKey::from_stored(2).expect("a key");
        storage.session(b, first());
        storage.execute(
            b,
            &PersistOp::SaveToken(SecretString::from("flx_user_2_token")),
        );
        // Never under the instance's entry, where A could take it.
        assert!(
            tokens
                .load("http://127.0.0.1:4567")
                .expect("memory")
                .is_none()
        );
        drop(storage);

        // The next start: B is not listed; its pending token is revoked and cleared.
        let (revoke, revoked) = recording_revoker(tokens.clone());
        let (mut storage, load) = AccountStorage::load_with(
            paths.clone(),
            tokens.clone(),
            None,
            revoke,
            true,
            open_gate(),
        );
        assert_eq!(load.stored.accounts.len(), 1);
        assert_eq!(
            revoked.lock().expect("lock").as_slice(),
            [(
                first(),
                "http://127.0.0.1:4567#pending-2".to_owned(),
                "flx_user_2_token".to_owned()
            )]
        );
        // A's token is rejected: its entry is emptied.
        storage.session(AccountKey::FIRST, first());
        storage.execute(AccountKey::FIRST, &PersistOp::ClearToken);
        drop(storage);

        let calls_before = tokens.calls().len();
        let (_, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        assert!(
            load.accounts[0].token.is_none(),
            "A does not start as user 2"
        );
        // A reads its own entry only (no pending login of its key is recorded), never the
        // instance's or B's (the cleanup, after the load, reads B's once more, finds it empty
        // and forgets it).
        let reads: Vec<_> = tokens.calls()[calls_before..].to_vec();
        assert_eq!(
            reads,
            [
                TokenCall::Load("http://127.0.0.1:4567#1".to_owned()),
                TokenCall::Load("http://127.0.0.1:4567#pending-2".to_owned()),
            ]
        );
        // Nothing is left to look after.
        assert!(!paths.config_dir.join("keyring-cleanup.toml").exists());
    }

    #[test]
    fn a_pending_token_moves_under_its_user_after_a_stop() {
        // The list named B's user before the stop, the move had not come: B finds its token.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 1, &tokens);
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        let b = AccountKey::from_stored(2).expect("a key");
        storage.session(b, first());
        storage.execute(
            b,
            &PersistOp::SaveToken(SecretString::from("flx_user_2_token")),
        );
        let mut both = load.stored.clone();
        both.accounts.push(AccountRecord {
            key: b,
            instance: first(),
            user_id: Some(Snowflake(2)),
            username: None,
            avatar: None,
            collapsed: false,
        });
        both.next_key = 3;
        storage.execute(b, &PersistOp::SaveAccounts(both));
        drop(storage);
        let (_, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        assert_eq!(
            load.accounts[1]
                .token
                .as_ref()
                .map(|token| token.expose_secret().to_owned())
                .as_deref(),
            Some("flx_user_2_token")
        );
        assert!(
            tokens
                .load("http://127.0.0.1:4567#2")
                .expect("memory")
                .is_some()
        );
        assert!(
            tokens
                .load("http://127.0.0.1:4567#pending-2")
                .expect("memory")
                .is_none()
        );
        assert!(load.accounts[0].token.is_some(), "A keeps its own");
        assert!(!paths.config_dir.join("keyring-cleanup.toml").exists());
    }

    #[test]
    fn a_removal_with_an_unreadable_token_revokes_it_once_it_can_be_read() {
        // Review of #1278, F3: the keyring is locked at the start (no token in the session,
        // so no logout is sent) and still locked at the removal: the entry is remembered; the
        // next start with the keyring open revokes the token, then clears it.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        tokens.set_failing(true);
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        assert!(load.accounts[0].token_unreadable);
        storage.session(AccountKey::FIRST, first());
        storage.execute(AccountKey::FIRST, &PersistOp::ClearToken);
        let mut none = load.stored.clone();
        none.accounts.clear();
        none.front = None;
        storage.execute(AccountKey::FIRST, &PersistOp::SaveAccounts(none));
        drop(storage);
        assert!(paths.config_dir.join("keyring-cleanup.toml").is_file());

        tokens.set_failing(false);
        let (revoke, revoked) = recording_revoker(tokens.clone());
        let _ = AccountStorage::load_with(
            paths.clone(),
            tokens.clone(),
            None,
            revoke,
            true,
            open_gate(),
        );
        assert_eq!(
            revoked.lock().expect("lock").as_slice(),
            [(
                first(),
                "http://127.0.0.1:4567#42".to_owned(),
                "flx_second_world_token".to_owned()
            )]
        );
        assert!(
            tokens
                .load("http://127.0.0.1:4567#42")
                .expect("memory")
                .is_none()
        );
        // The start after that finds it empty and forgets it.
        let _ = AccountStorage::load(paths.clone(), tokens, None);
        assert!(!paths.config_dir.join("keyring-cleanup.toml").exists());
    }

    #[test]
    fn a_removal_after_the_keyring_opened_revokes_the_token_at_the_next_clean_start() {
        // Locked at the start, open at the removal: the token the session never had is
        // recorded with its fingerprint, then revoked and cleared at the next clean start.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        tokens.set_failing(true);
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        tokens.set_failing(false);
        storage.session(AccountKey::FIRST, first());
        storage.execute(AccountKey::FIRST, &PersistOp::ClearToken);
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveAccounts(removed(&load.stored)),
        );
        drop(storage);
        let (revoke, revoked) = recording_revoker(tokens.clone());
        let _ = AccountStorage::load_with(paths, tokens.clone(), None, revoke, true, open_gate());
        assert_eq!(revoked.lock().expect("lock").len(), 1);
        assert!(
            tokens
                .load("http://127.0.0.1:4567#42")
                .expect("memory")
                .is_none()
        );
    }

    /// `stored` without any account.
    fn removed(stored: &AccountsStored) -> AccountsStored {
        let mut none = stored.clone();
        none.accounts.clear();
        none.front = None;
        none
    }

    #[test]
    fn a_failed_clear_of_a_removed_account_is_tried_again_at_the_next_start() {
        // A removal whose clear fails (the keyring locked meanwhile) does not leave a live
        // token behind for good.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        storage.session(AccountKey::FIRST, first());
        tokens.set_failing(true);
        storage.execute(AccountKey::FIRST, &PersistOp::ClearToken);
        tokens.set_failing(false);
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveAccounts(removed(&load.stored)),
        );
        drop(storage);
        let (revoke, revoked) = recording_revoker(tokens.clone());
        let _ = AccountStorage::load_with(paths, tokens.clone(), None, revoke, true, open_gate());
        assert_eq!(revoked.lock().expect("lock").len(), 1);
        assert!(
            tokens
                .load("http://127.0.0.1:4567#42")
                .expect("memory")
                .is_none()
        );
    }

    /// Account 1 (user 42 on the first world) signs in again as a new account (key 2): its
    /// login is filed under its pending entry, then moved under `#42`.
    fn sign_in_again(storage: &mut AccountStorage, stored: &AccountsStored, token: &str) {
        let again = AccountKey::from_stored(2).expect("a key");
        storage.session(again, first());
        storage.execute(
            again,
            &PersistOp::SaveToken(SecretString::from(token.to_owned())),
        );
        let mut listed = stored.clone();
        listed.accounts = vec![AccountRecord {
            key: again,
            instance: first(),
            user_id: Some(Snowflake(42)),
            username: None,
            avatar: None,
            collapsed: false,
        }];
        listed.front = Some(again);
        listed.next_key = 3;
        storage.execute(again, &PersistOp::SaveAccounts(listed));
        storage.execute(
            again,
            &PersistOp::RekeyToken {
                user_id: Snowflake(42),
            },
        );
    }

    #[test]
    fn a_removed_user_signing_in_again_keeps_the_new_login() {
        // Review of PR #1412, M1, sequence 1: the keyring is locked at the start and the
        // account is removed; it opens, and the same user is added again: the new token goes
        // under the same name. The next start must not revoke or clear it.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        tokens.set_failing(true);
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        storage.session(AccountKey::FIRST, first());
        storage.execute(AccountKey::FIRST, &PersistOp::ClearToken);
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveAccounts(removed(&load.stored)),
        );
        tokens.set_failing(false);
        sign_in_again(&mut storage, &removed(&load.stored), "flx_new_login");
        drop(storage);

        let (revoke, revoked) = recording_revoker(tokens.clone());
        let (_, load) =
            AccountStorage::load_with(paths, tokens.clone(), None, revoke, true, open_gate());
        assert!(revoked.lock().expect("lock").is_empty(), "nothing revoked");
        assert_eq!(
            load.accounts[0]
                .token
                .as_ref()
                .map(|token| token.expose_secret().to_owned())
                .as_deref(),
            Some("flx_new_login")
        );
    }

    #[test]
    fn a_rejected_token_whose_clear_failed_never_costs_the_next_login() {
        // Review of PR #1412, M1, sequence 2: the token is rejected and its clear fails; the
        // same user signs back into that account (the token lands under the same name). The
        // next start keeps it.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        let (mut storage, _) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        storage.session(AccountKey::FIRST, first());
        tokens.set_failing(true);
        storage.execute(AccountKey::FIRST, &PersistOp::ClearToken);
        tokens.set_failing(false);
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveToken(SecretString::from("flx_signed_in_again")),
        );
        drop(storage);
        let (revoke, revoked) = recording_revoker(tokens.clone());
        let (_, load) = AccountStorage::load_with(
            paths.clone(),
            tokens.clone(),
            None,
            revoke,
            true,
            open_gate(),
        );
        assert!(revoked.lock().expect("lock").is_empty(), "nothing revoked");
        assert_eq!(
            load.accounts[0]
                .token
                .as_ref()
                .map(|token| token.expose_secret().to_owned())
                .as_deref(),
            Some("flx_signed_in_again")
        );
        assert!(!paths.config_dir.join("keyring-cleanup.toml").exists());
    }

    #[test]
    fn a_forgotten_entry_holding_another_token_is_dropped_untouched() {
        // M1 (b): the token in a forgotten entry is not the one recorded (written by another
        // build meanwhile): it is neither revoked nor cleared.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        storage.session(AccountKey::FIRST, first());
        tokens.set_failing(true);
        storage.execute(AccountKey::FIRST, &PersistOp::ClearToken);
        tokens.set_failing(false);
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveAccounts(removed(&load.stored)),
        );
        drop(storage);
        tokens.insert(
            "http://127.0.0.1:4567#42",
            SecretString::from("flx_from_elsewhere"),
        );
        let (revoke, revoked) = recording_revoker(tokens.clone());
        let _ = AccountStorage::load_with(
            paths.clone(),
            tokens.clone(),
            None,
            revoke,
            true,
            open_gate(),
        );
        assert!(revoked.lock().expect("lock").is_empty());
        assert!(
            tokens
                .load("http://127.0.0.1:4567#42")
                .expect("memory")
                .is_some()
        );
        assert!(!paths.config_dir.join("keyring-cleanup.toml").exists());
    }

    #[test]
    fn no_cleanup_without_the_lock_or_a_complete_list() {
        // Review of PR #1412, S3: a stale pending entry is acted on only by a process that
        // holds the instance lock, in a session whose list is complete; a second process
        // never writes the ledger.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 1, &tokens);
        let (mut storage, _) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        let b = AccountKey::from_stored(2).expect("a key");
        storage.session(b, first());
        storage.execute(
            b,
            &PersistOp::SaveToken(SecretString::from("flx_user_2_token")),
        );
        drop(storage);
        let ledger = std::fs::read(paths.config_dir.join("keyring-cleanup.toml")).expect("ledger");
        // Without the lock: nothing revoked, the ledger untouched, a login not stored.
        let (revoke, revoked) = recording_revoker(tokens.clone());
        let (mut second, _) = AccountStorage::load_with(
            paths.clone(),
            tokens.clone(),
            None,
            revoke,
            false,
            open_gate(),
        );
        let c = AccountKey::from_stored(3).expect("a key");
        second.session(c, first());
        assert!(
            second
                .execute(c, &PersistOp::SaveToken(SecretString::from("flx_c")))
                .is_none(),
            "a pending login cannot be recorded"
        );
        drop(second);
        assert!(revoked.lock().expect("lock").is_empty());
        assert_eq!(
            std::fs::read(paths.config_dir.join("keyring-cleanup.toml")).expect("ledger"),
            ledger
        );
        assert!(
            tokens
                .load("http://127.0.0.1:4567#pending-3")
                .expect("memory")
                .is_none()
        );
        // With the settings file lost (the list rebuilt from the folders): nothing either.
        std::fs::write(settings::file(&paths), "not = [toml").expect("write");
        let (revoke, revoked) = recording_revoker(tokens.clone());
        let _ = AccountStorage::load_with(
            paths.clone(),
            tokens.clone(),
            None,
            revoke,
            true,
            open_gate(),
        );
        assert!(revoked.lock().expect("lock").is_empty());
        // The next clean start does it.
        let (revoke, revoked) = recording_revoker(tokens.clone());
        let _ = AccountStorage::load_with(paths, tokens.clone(), None, revoke, true, open_gate());
        assert_eq!(revoked.lock().expect("lock").len(), 1);
    }

    #[test]
    fn a_forgotten_session_is_given_up_after_its_tries() {
        // S6: an instance that never answers: past FORGET_ATTEMPTS starts the entry is cleared
        // here without a logout, and forgotten.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        storage.session(AccountKey::FIRST, first());
        tokens.set_failing(true);
        storage.execute(AccountKey::FIRST, &PersistOp::ClearToken);
        tokens.set_failing(false);
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveAccounts(removed(&load.stored)),
        );
        drop(storage);
        let never: Revoker = Arc::new(|_| {});
        for _ in 0..flaxative_platform::accounts::FORGET_ATTEMPTS {
            let _ = AccountStorage::load_with(
                paths.clone(),
                tokens.clone(),
                None,
                never.clone(),
                true,
                open_gate(),
            );
            assert!(
                tokens
                    .load("http://127.0.0.1:4567#42")
                    .expect("memory")
                    .is_some()
            );
        }
        let _ = AccountStorage::load_with(
            paths.clone(),
            tokens.clone(),
            None,
            never,
            true,
            open_gate(),
        );
        assert!(
            tokens
                .load("http://127.0.0.1:4567#42")
                .expect("memory")
                .is_none()
        );
        assert!(!paths.config_dir.join("keyring-cleanup.toml").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_ledger_that_cannot_be_read_is_not_written_or_acted_on() {
        // N1.
        if skipped_as_root("a_ledger_that_cannot_be_read_is_not_written_or_acted_on") {
            return;
        }
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 1, &tokens);
        let (mut storage, _) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        let b = AccountKey::from_stored(2).expect("a key");
        storage.session(b, first());
        storage.execute(b, &PersistOp::SaveToken(SecretString::from("flx_b")));
        drop(storage);
        let file = paths.config_dir.join("keyring-cleanup.toml");
        let held = Unreadable::new(&file);
        let (revoke, revoked) = recording_revoker(tokens.clone());
        let _ = AccountStorage::load_with(
            paths.clone(),
            tokens.clone(),
            None,
            revoke,
            true,
            open_gate(),
        );
        drop(held);
        assert!(revoked.lock().expect("lock").is_empty());
        assert!(
            std::fs::read_to_string(&file)
                .expect("ledger")
                .contains("pending-2")
        );
    }

    /// A released build's profile on the first world, `token` under its bare entry, whose
    /// upgrade fails at step 1 (its backup cannot be written).
    fn failed_upgrade(dir: &Path, tokens: &MemoryTokenStore, token: &str) -> Paths {
        let paths = Paths::under(dir);
        let mut old = LocalSettings::new(Uuid::nil(), "t".repeat(32));
        old.instance_url = first();
        settings::save(&paths, &old).expect("a released build's file");
        let blocker = paths.config_dir.join("settings.toml.pre-accounts.tmp");
        std::fs::create_dir_all(&blocker).expect("a blocker");
        std::fs::write(blocker.join("x"), b"x").expect("a blocker");
        tokens.insert(
            "http://127.0.0.1:4567",
            SecretString::from(token.to_owned()),
        );
        paths
    }

    #[test]
    fn a_session_of_both_duplicates_keeps_the_released_half_unless_the_user_changed_the_other() {
        // Round 2, S3: account 1 (user 42, before a downgrade) and account 3 (the upgrade's,
        // user not known yet) both run a session; account 1 is written last (navigation,
        // identity), then account 3 learns its user. The next start merges them: account 3's
        // half (the released profile's, stamped at the upgrade) wins over account 1's later
        // writes, which changed nothing the user set.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        let third = AccountKey::from_stored(3).expect("a key");
        let mut released_half = AccountLocal::new(first());
        released_half
            .participant_volumes
            .volumes
            .insert(Snowflake(5), 40);
        let upgraded = AccountIdentity {
            record: AccountRecord {
                key: third,
                instance: first(),
                user_id: None,
                username: None,
                avatar: None,
                collapsed: false,
            },
            released_token: true,
        };
        flaxative_platform::accounts::save_account_local_changed(
            &paths,
            &upgraded,
            &released_half,
            Some(1_000),
        )
        .expect("the upgrade's half");
        let mut both = load_client(&paths).expect("listed").accounts;
        both.accounts.push(upgraded.record.clone());
        both.next_key = 4;
        save_machine(&paths, &load_client(&paths).expect("listed").machine, &both)
            .expect("settings");
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        assert_eq!(load.stored.accounts.len(), 2);
        // Account 1: a navigation write, and a half whose user data did not change.
        let mut nav = NavigationStored::default();
        nav.selected_channels.insert(None, Snowflake(77));
        storage.execute(AccountKey::FIRST, &PersistOp::Navigation(nav));
        let same = load.accounts[0].local.clone();
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveAccountLocal(Box::new(same)),
        );
        // Account 3 learns its user.
        let mut named = load.stored.clone();
        named.accounts[1].user_id = Some(Snowflake(42));
        storage.execute(third, &PersistOp::SaveAccounts(named));
        drop(storage);
        let stored = load_client(&paths).expect("merged");
        assert_eq!(stored.accounts.accounts.len(), 1);
        assert_eq!(
            stored.locals[&AccountKey::FIRST]
                .participant_volumes
                .volumes
                .get(&Snowflake(5)),
            Some(&40),
            "the released profile's settings win"
        );
    }

    #[test]
    fn only_a_change_the_user_made_is_stamped() {
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens, None);
        let mut nav = NavigationStored::default();
        nav.selected_channels.insert(None, Snowflake(77));
        storage.execute(AccountKey::FIRST, &PersistOp::Navigation(nav));
        let mut moved = load.accounts[0].local.clone();
        moved
            .navigation
            .selected_channels
            .insert(None, Snowflake(78));
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveAccountLocal(Box::new(moved.clone())),
        );
        assert!(load_client(&paths).expect("listed").changed_at.is_empty());
        moved.participant_volumes.volumes.insert(Snowflake(5), 40);
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveAccountLocal(Box::new(moved)),
        );
        assert!(
            load_client(&paths)
                .expect("listed")
                .changed_at
                .contains_key(&AccountKey::FIRST)
        );
    }

    #[test]
    fn a_forgotten_entry_holding_a_listed_accounts_token_is_never_revoked() {
        // Round 2, N3: a move whose final clear failed leaves the same token under a pending
        // name and under `#<uid>`; once that pending name is forgotten (its key gone), the
        // cleanup must not end the live session the listed account holds.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        tokens.insert(
            "http://127.0.0.1:4567#pending-9",
            SecretString::from("flx_second_world_token"),
        );
        let ledger = KeyringLedger {
            pending: Vec::new(),
            forget: vec![KeyringEntry::new(
                "http://127.0.0.1:4567#pending-9".to_owned(),
                first(),
                AccountKey::from_stored(9).expect("a key"),
                None,
            )],
        };
        save_keyring_ledger(&paths, &ledger).expect("ledger");
        let (revoke, revoked) = recording_revoker(tokens.clone());
        let (_, load) = AccountStorage::load_with(
            paths.clone(),
            tokens.clone(),
            None,
            revoke,
            true,
            open_gate(),
        );
        assert!(load.accounts[0].token.is_some());
        assert!(
            revoked.lock().expect("lock").is_empty(),
            "the live session is kept"
        );
        assert!(!paths.config_dir.join("keyring-cleanup.toml").exists());
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_settings_file_of_an_upgraded_profile_is_not_a_failed_upgrade() {
        // Round 2, N8: no upgrade was needed (the profile's backup is there): the banner says
        // the settings could not be read, not that they could not be updated.
        if skipped_as_root(
            "an_unreadable_settings_file_of_an_upgraded_profile_is_not_a_failed_upgrade",
        ) {
            return;
        }
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = recorded(dir.path(), &first(), None);
        std::fs::write(flaxative_platform::upgrade::backup_file(&paths), "x").expect("backup");
        let _held = Unreadable::new(&settings::file(&paths));
        let (storage, _) = AccountStorage::load(paths, tokens, None);
        assert_eq!(
            storage.problem(),
            Some(flaxative_core::shell::StorageProblem::SettingsUnreadable)
        );
    }

    #[test]
    fn a_reused_key_never_reads_another_logins_pending_token() {
        // Round 2, S2: an account being added (key 2) saved its login under `#pending-2`; the
        // client stopped before listing it; the next start could not end that session
        // (offline), so the entry stays. Then a downgrade, and the upgrade again: the
        // released profile must not become key 2 and take that login.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        let (mut storage, _) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        let added = AccountKey::from_stored(2).expect("a key");
        storage.session(added, first());
        storage.execute(
            added,
            &PersistOp::SaveToken(SecretString::from("flx_other_login")),
        );
        drop(storage);
        // Offline: the revocation never answers, the entry stays.
        let never: Revoker = Arc::new(|_| {});
        drop(AccountStorage::load_with(
            paths.clone(),
            tokens.clone(),
            None,
            never,
            true,
            open_gate(),
        ));
        assert!(
            tokens
                .load("http://127.0.0.1:4567#pending-2")
                .expect("memory")
                .is_some()
        );
        // The released build rewrites `settings.toml` as its one-account file, signed in.
        let mut old = LocalSettings::new(Uuid::nil(), "t".repeat(32));
        old.instance_url = first();
        settings::save(&paths, &old).expect("the released build's file");
        tokens.insert("http://127.0.0.1:4567", SecretString::from("flx_released"));
        let (_, load) = AccountStorage::load(paths, tokens.clone(), None);
        for (record, account) in load.stored.accounts.iter().zip(&load.accounts) {
            assert_ne!(
                account
                    .token
                    .as_ref()
                    .map(|token| token.expose_secret().to_owned())
                    .as_deref(),
                Some("flx_other_login"),
                "account {}",
                record.key
            );
        }
        assert!(
            load.stored
                .accounts
                .iter()
                .all(|record| record.key != added),
            "key 2 is not handed out again"
        );
    }

    #[test]
    fn a_session_only_account_never_clears_the_released_login() {
        // Review of PR #1412 (round 2), S1: in a failed upgrade's session a second account on
        // the same instance is signed out of (or removed, or its token rejected): the
        // released profile's stored login stays.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = failed_upgrade(dir.path(), &tokens, "flx_released");
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        assert_eq!(
            storage.problem(),
            Some(flaxative_core::shell::StorageProblem::UpgradeFailed)
        );
        assert!(load.accounts[0].token.is_some());
        let second = AccountKey::from_stored(2).expect("a key");
        storage.session(second, first());
        storage.execute(second, &PersistOp::SaveToken(SecretString::from("flx_c")));
        storage.execute(second, &PersistOp::ClearToken);
        assert_eq!(
            tokens
                .load("http://127.0.0.1:4567")
                .expect("memory")
                .map(|token| token.expose_secret().to_owned())
                .as_deref(),
            Some("flx_released")
        );
        drop(storage);
        let (_, load) = AccountStorage::load(paths, tokens, None);
        assert!(
            load.accounts[0].token.is_some(),
            "still signed in at the next start"
        );
    }

    #[test]
    fn a_failed_upgrade_session_keeps_another_users_login_for_the_session_only() {
        // S4: in a failed upgrade's session, a sign-in (maybe of another user) is not stored
        // under the released entry, which the next upgrade would file under the cached user.
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = Paths::under(dir.path());
        std::fs::create_dir_all(&paths.config_dir).expect("config dir");
        // The upgrade fails at step 1: its backup cannot be written (a folder with a file in
        // it where the backup's temporary copy goes).
        let mut old = LocalSettings::new(Uuid::nil(), "t".repeat(32));
        old.instance_url = first();
        settings::save(&paths, &old).expect("a released build's file");
        let blocker = paths.config_dir.join("settings.toml.pre-accounts.tmp");
        std::fs::create_dir_all(&blocker).expect("a blocker");
        std::fs::write(blocker.join("x"), b"x").expect("a blocker");
        let tokens = Arc::new(MemoryTokenStore::new());
        tokens.insert("http://127.0.0.1:4567", SecretString::from("flx_user_u"));
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        assert_eq!(
            storage.problem(),
            Some(flaxative_core::shell::StorageProblem::UpgradeFailed)
        );
        assert!(
            load.accounts[0].token.is_some(),
            "the released login still works"
        );
        storage.session(AccountKey::FIRST, first());
        storage.execute(AccountKey::FIRST, &PersistOp::ClearToken);
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveToken(SecretString::from("flx_user_c")),
        );
        assert!(
            tokens
                .load("http://127.0.0.1:4567")
                .expect("memory")
                .is_none(),
            "the sign-out cleared U's token, C's is not stored"
        );
        for call in tokens.calls() {
            assert!(!matches!(call, TokenCall::Save(_)), "nothing saved");
            let (TokenCall::Load(name) | TokenCall::Save(name) | TokenCall::Clear(name)) = call;
            assert_eq!(name, "http://127.0.0.1:4567", "nothing else touched");
        }
        assert!(
            !flaxative_platform::accounts::account_config_dir(&paths, AccountKey::FIRST).exists()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_released_profile_whose_settings_cannot_be_read_upgrades_later() {
        // S1: the first start cannot read the released `settings.toml`: a failed upgrade's
        // session (read-only), not an empty install; a later good start upgrades it with
        // every setting. Its instance is not known that first time and there is no default
        // one (#1556): its login screen asks for one and no keyring entry is read.
        if skipped_as_root("a_released_profile_whose_settings_cannot_be_read_upgrades_later") {
            return;
        }
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = Paths::under(dir.path());
        let mut old = LocalSettings::new(Uuid::nil(), "t".repeat(32));
        old.instance_url = first();
        old.sidebar_width = 333;
        old.chat.drafts.insert(Snowflake(9), "kept".to_owned());
        settings::save(&paths, &old).expect("a released build's file");
        let bytes = std::fs::read(settings::file(&paths)).expect("settings");
        let tokens = Arc::new(MemoryTokenStore::new());
        tokens.insert("http://127.0.0.1:4567", SecretString::from("flx_released"));
        // Its instance cannot be read, and there is no default one to guess (#1556).
        {
            let _held = Unreadable::new(&settings::file(&paths));
            let (storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
            assert_eq!(
                storage.problem(),
                Some(flaxative_core::shell::StorageProblem::UpgradeFailed)
            );
            assert!(flaxative_core::is_no_instance(
                &load.stored.accounts[0].instance
            ));
            assert!(load.accounts[0].token.is_none());
            assert!(tokens.calls().is_empty(), "{:?}", tokens.calls());
        }
        assert_eq!(
            std::fs::read(settings::file(&paths)).expect("settings"),
            bytes
        );
        assert!(
            !paths.config_dir.join("accounts").exists(),
            "nothing written"
        );
        let (_, load) = AccountStorage::load(paths, tokens, None);
        assert_eq!(load.machine.sidebar_width, 333);
        assert_eq!(
            load.accounts[0]
                .local
                .drafts
                .get(&Snowflake(9))
                .map(String::as_str),
            Some("kept")
        );
        assert!(load.accounts[0].token.is_some());
    }

    #[cfg(unix)]
    #[test]
    fn an_account_added_while_the_settings_cannot_be_read_is_not_stored() {
        // N4: a key handed out then may be one used before; nothing of the account is
        // stored, so no file or entry of an earlier account under that key is touched.
        if skipped_as_root("an_account_added_while_the_settings_cannot_be_read_is_not_stored") {
            return;
        }
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        drop(AccountStorage::load(paths.clone(), tokens.clone(), None));
        let _held = Unreadable::new(&settings::file(&paths));
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        assert_eq!(
            storage.problem(),
            Some(flaxative_core::shell::StorageProblem::SettingsUnreadable)
        );
        let added = AccountKey::from_stored(load.stored.next_key).expect("a key");
        storage.session(added, second());
        let calls = tokens.calls().len();
        storage.execute(
            added,
            &PersistOp::SaveToken(SecretString::from("flx_added")),
        );
        let mut listed = load.stored.clone();
        listed.accounts.push(AccountRecord {
            key: added,
            instance: second(),
            user_id: Some(Snowflake(7)),
            username: None,
            avatar: None,
            collapsed: false,
        });
        storage.execute(added, &PersistOp::SaveAccounts(listed));
        storage.execute(
            added,
            &PersistOp::RekeyToken {
                user_id: Snowflake(7),
            },
        );
        assert_eq!(tokens.calls().len(), calls, "no keyring call for it");
        assert!(!flaxative_platform::accounts::account_config_dir(&paths, added).exists());
    }

    #[test]
    fn a_removed_account_stays_removed_when_its_files_cannot_be_deleted() {
        // N3: the removal is recorded in `settings.toml` with the list; a folder left behind
        // (its `account.toml` included) is never listed again.
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        let file = flaxative_platform::accounts::account_config_dir(&paths, AccountKey::FIRST)
            .join("account.toml");
        let kept = std::fs::read(&file).expect("account 1's file");
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveAccounts(removed(&load.stored)),
        );
        drop(storage);
        // As if the deletion had failed: the folder is back with its identity.
        std::fs::create_dir_all(file.parent().expect("folder")).expect("folder");
        std::fs::write(&file, kept).expect("write");
        let (_, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        assert!(load.stored.accounts.is_empty(), "not listed again");
        assert!(
            std::fs::read_to_string(settings::file(&paths))
                .expect("settings")
                .contains("removed_accounts = [1]")
        );
    }

    #[test]
    fn the_released_right_ends_once_the_own_entry_is_filled() {
        // N5: the account's own entry holds its token; the instance's entry is not read, and
        // the right to it ends (the file says so).
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = recorded(dir.path(), &https(), Some(42));
        mark_released(&paths, &https(), Some(42));
        tokens.insert("h.example#42", SecretString::from("flx_own"));
        tokens.insert("h.example", SecretString::from("flx_released"));
        let (_, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        assert_eq!(
            load.accounts[0]
                .token
                .as_ref()
                .map(|token| token.expose_secret().to_owned())
                .as_deref(),
            Some("flx_own")
        );
        let stored = load_client(&paths).expect("the per-account layout");
        assert!(stored.released_tokens.is_empty());
        assert!(
            !tokens
                .calls()
                .contains(&TokenCall::Load("h.example".to_owned()))
        );
    }

    #[test]
    fn a_working_storage_reports_no_problem() {
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &tokens);
        let (storage, _) = AccountStorage::load(paths, tokens, None);
        assert_eq!(storage.problem(), None);
    }

    /// "Log out" keeps the account (Charles, 2026-11-25): its `ClearToken` clears the token
    /// and the cache; the record, `account.toml` (with the half in it) and the list stay.
    #[test]
    fn a_log_out_keeps_the_record_and_its_files() {
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = recorded(dir.path(), &first(), Some(42));
        let mut local = AccountLocal::new(first());
        local.drafts.insert(Snowflake(10), "kept".to_owned());
        let identity = AccountIdentity {
            record: load_client(&paths).expect("settings").accounts.accounts[0].clone(),
            released_token: false,
        };
        flaxative_platform::accounts::save_account_local(&paths, &identity, &local)
            .expect("account file");
        tokens.insert("http://127.0.0.1:4567#42", SecretString::from("flx_own"));
        let settings_before = std::fs::read_to_string(settings::file(&paths)).expect("settings");
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        assert!(load.accounts[0].token.is_some());
        storage.session(AccountKey::FIRST, first());
        storage.execute(AccountKey::FIRST, &PersistOp::ClearToken);
        assert!(
            tokens
                .load("http://127.0.0.1:4567#42")
                .expect("memory")
                .is_none(),
            "the token is cleared"
        );
        drop(storage);
        assert_eq!(
            std::fs::read_to_string(settings::file(&paths)).expect("settings"),
            settings_before,
            "the list is as it was"
        );
        let (_, load) = AccountStorage::load(paths, tokens, None);
        assert_eq!(load.stored.accounts[0].user_id, Some(Snowflake(42)));
        assert!(load.accounts[0].token.is_none());
        assert_eq!(
            load.accounts[0]
                .local
                .drafts
                .get(&Snowflake(10))
                .map(String::as_str),
            Some("kept"),
            "the account's half stays"
        );
    }

    /// #1576: collapsing an account's rail group is the list's alone: the toggle writes
    /// `settings.toml`, never the account's own file, and the next start does not find the
    /// file stale and write it again.
    #[test]
    fn a_rail_collapse_never_rewrites_the_account_file() {
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = recorded(dir.path(), &first(), Some(42));
        let identity = AccountIdentity {
            record: load_client(&paths).expect("settings").accounts.accounts[0].clone(),
            released_token: false,
        };
        flaxative_platform::accounts::save_account_local(
            &paths,
            &identity,
            &AccountLocal::new(first()),
        )
        .expect("account file");
        let file = flaxative_platform::accounts::account_config_dir(&paths, AccountKey::FIRST)
            .join("account.toml");
        // A mark no write keeps: the file is the one written above as long as it is there.
        let marked = format!(
            "{}\n# untouched\n",
            std::fs::read_to_string(&file).expect("account file")
        );
        std::fs::write(&file, &marked).expect("mark");

        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        let mut collapsed = load.stored.clone();
        collapsed.accounts[0].collapsed = true;
        storage.execute(AccountKey::FIRST, &PersistOp::SaveAccounts(collapsed));
        drop(storage);
        assert_eq!(
            std::fs::read_to_string(&file).expect("account file"),
            marked
        );
        let stored = load_client(&paths).expect("settings");
        assert!(stored.accounts.accounts[0].collapsed, "the list keeps it");
        assert!(
            stored.identity_stale.is_empty(),
            "{:?}",
            stored.identity_stale
        );

        // The next start reads it and writes nothing to the account's file.
        let (_, load) = AccountStorage::load(paths, tokens, None);
        assert!(load.stored.accounts[0].collapsed);
        assert_eq!(
            std::fs::read_to_string(&file).expect("account file"),
            marked
        );
    }

    /// The upgrade's account signed out while it still read the released build's entry (the
    /// user not known yet): the sign-out clears that entry and ends the account's right to
    /// it, so a token a released build puts there later is not read back as this account's,
    /// now that a signed-out account stays listed.
    #[test]
    fn a_log_out_of_the_upgrades_account_ends_its_released_entry() {
        let dir = tempfile::tempdir().expect("temp dir");
        let tokens = Arc::new(MemoryTokenStore::new());
        let paths = recorded(dir.path(), &https(), None);
        mark_released(&paths, &https(), None);
        tokens.insert("h.example", SecretString::from("flx_released"));
        let (mut storage, load) = AccountStorage::load(paths.clone(), tokens.clone(), None);
        assert!(
            load.accounts[0].token.is_some(),
            "the released entry is read"
        );
        storage.session(AccountKey::FIRST, https());
        storage.execute(AccountKey::FIRST, &PersistOp::ClearToken);
        assert!(tokens.load("h.example").expect("memory").is_none());
        drop(storage);
        assert!(
            flaxative_platform::accounts::account_config_dir(&paths, AccountKey::FIRST).exists(),
            "the account's folder stays"
        );
        tokens.insert("h.example", SecretString::from("flx_someone_else"));
        let (_, load) = AccountStorage::load(paths, tokens, None);
        assert_eq!(load.stored.accounts.len(), 1, "still listed");
        assert!(
            load.accounts[0].token.is_none(),
            "the released entry is no longer this account's"
        );
    }

    /// A token store whose `clear` fails the first `failures` times, else the memory store.
    struct FailingClear {
        inner: Arc<MemoryTokenStore>,
        failures: std::sync::atomic::AtomicUsize,
    }

    impl TokenStore for FailingClear {
        fn load(
            &self,
            user: &str,
        ) -> Result<Option<SecretString>, flaxative_platform::SecretsError> {
            self.inner.load(user)
        }

        fn save(
            &self,
            user: &str,
            token: &SecretString,
        ) -> Result<(), flaxative_platform::SecretsError> {
            self.inner.save(user, token)
        }

        fn clear(&self, user: &str) -> Result<(), flaxative_platform::SecretsError> {
            let left = self.failures.load(std::sync::atomic::Ordering::SeqCst);
            if left > 0 {
                self.failures
                    .store(left - 1, std::sync::atomic::Ordering::SeqCst);
                let locked = MemoryTokenStore::new();
                locked.set_failing(true);
                return locked.clear(user);
            }
            self.inner.clear(user)
        }
    }

    /// Review of #1455, finding 2: "Log out" whose keyring clear fails. The account stays
    /// listed (its record names the user, so its own entry's name is in use), yet the next
    /// start reads no token from it (no sign-in after an explicit Log out), and the clean
    /// start revokes and clears it.
    #[test]
    fn a_log_out_whose_clear_failed_does_not_sign_in_again() {
        let dir = tempfile::tempdir().expect("temp dir");
        let memory = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &memory);
        let own = "http://127.0.0.1:4567#42";
        let failing = Arc::new(FailingClear {
            inner: memory.clone(),
            failures: std::sync::atomic::AtomicUsize::new(1),
        });
        let (mut storage, load) = AccountStorage::load(paths.clone(), failing.clone(), None);
        assert!(load.accounts[0].token.is_some(), "signed in at the start");
        storage.session(AccountKey::FIRST, first());
        assert!(
            storage
                .execute(AccountKey::FIRST, &PersistOp::ClearToken)
                .is_none(),
            "the clear failed"
        );
        assert!(
            memory.load(own).expect("memory").is_some(),
            "still in the keyring"
        );
        drop(storage);

        let (revoke, revoked) = recording_revoker(memory.clone());
        let (_, load) = AccountStorage::load_with(
            paths.clone(),
            failing.clone(),
            None,
            revoke,
            true,
            open_gate(),
        );
        assert_eq!(load.stored.accounts.len(), 1, "the account is kept");
        assert_eq!(load.stored.accounts[0].user_id, Some(Snowflake(42)));
        assert!(load.accounts[0].token.is_none(), "not signed in again");
        let seen = revoked.lock().expect("lock").clone();
        assert_eq!(
            seen,
            vec![(first(), own.to_owned(), "flx_second_world_token".to_owned())],
            "the signed-out token is revoked"
        );
        assert!(memory.load(own).expect("memory").is_none(), "and cleared");
    }

    /// Finding 2's fix must not reopen M1: a new login as the same user after the failed
    /// clear, in the same run, files a new token under the same name; it survives the next
    /// start (read, not revoked).
    #[test]
    fn a_new_login_after_a_failed_log_out_clear_survives_the_next_start() {
        let dir = tempfile::tempdir().expect("temp dir");
        let memory = Arc::new(MemoryTokenStore::new());
        let paths = installed(dir.path(), &first(), 42, &memory);
        let own = "http://127.0.0.1:4567#42";
        let failing = Arc::new(FailingClear {
            inner: memory.clone(),
            failures: std::sync::atomic::AtomicUsize::new(1),
        });
        let (mut storage, _) = AccountStorage::load(paths.clone(), failing.clone(), None);
        storage.session(AccountKey::FIRST, first());
        storage.execute(AccountKey::FIRST, &PersistOp::ClearToken);
        storage.execute(
            AccountKey::FIRST,
            &PersistOp::SaveToken(SecretString::from("flx_new_login")),
        );
        drop(storage);

        let (revoke, revoked) = recording_revoker(memory.clone());
        let (_, load) = AccountStorage::load_with(paths, failing, None, revoke, true, open_gate());
        assert_eq!(
            load.accounts[0]
                .token
                .as_ref()
                .map(|token| token.expose_secret().to_owned())
                .as_deref(),
            Some("flx_new_login")
        );
        assert!(revoked.lock().expect("lock").is_empty(), "nothing revoked");
        assert_eq!(
            memory
                .load(own)
                .expect("memory")
                .map(|token| token.expose_secret().to_owned())
                .as_deref(),
            Some("flx_new_login")
        );
    }

    /// Review of #1455, note 8: the right to the released entry ends before the clears, so
    /// a clear that fails (or a stop after it) cannot leave `released_token` set with the
    /// sign-out done.
    #[test]
    fn a_log_out_ends_the_released_entry_even_when_its_clear_fails() {
        let dir = tempfile::tempdir().expect("temp dir");
        let memory = Arc::new(MemoryTokenStore::new());
        let paths = recorded(dir.path(), &https(), None);
        mark_released(&paths, &https(), None);
        memory.insert("h.example", SecretString::from("flx_released"));
        let failing = Arc::new(FailingClear {
            inner: memory.clone(),
            failures: std::sync::atomic::AtomicUsize::new(usize::MAX),
        });
        let (mut storage, load) = AccountStorage::load(paths.clone(), failing.clone(), None);
        assert!(load.accounts[0].token.is_some());
        storage.session(AccountKey::FIRST, https());
        storage.execute(AccountKey::FIRST, &PersistOp::ClearToken);
        drop(storage);
        let stored = flaxative_platform::accounts::load_client(&paths).expect("the layout");
        assert!(
            !stored.released_tokens.contains(&AccountKey::FIRST),
            "account.toml no longer says released_token"
        );
    }
}
