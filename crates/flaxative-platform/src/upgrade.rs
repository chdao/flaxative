//! The one-way upgrade from today's one-account files to the per-account layout of
//! [`accounts`](crate::accounts) (multi-instance spec §10.4), and the move of the session
//! token to the account's keyring entry. The runtime's storage (`apps/flaxative`'s
//! `storage_rt`, plan Task 15) runs the upgrade once at every start, before the first load,
//! and moves the token once the account's user id is known.
//!
//! [`upgrade_if_needed`] runs before the first load. With a one-account `settings.toml` it
//! makes that account the first entry of `[[accounts]]`, in these steps:
//!
//! 1. copy `settings.toml` to `settings.toml.pre-accounts` (a backup already there is kept,
//!    and it is never deleted);
//! 2. write `accounts/1/account.toml` from the old file's account tables;
//! 3. move `cache.sqlite3` to `accounts/1/cache.sqlite3` (a rename; copy-then-delete across
//!    filesystems);
//! 4. read the user id from the moved cache's `READY`;
//! 5. rewrite `settings.toml` without the account tables, with `[[accounts]]` (key 1, the
//!    instance URL, the user id, username and avatar of the cached `READY` if any),
//!    `front = 1` and `next_account_key = 2`.
//!
//! Key 1 is the key of a first upgrade. A one-account `settings.toml` beside `accounts/<n>/`
//! folders is either an upgrade a crash interrupted or the file of an older build started
//! after an upgrade (spec Q7), whose folders belong to real accounts that a key must never
//! be handed out over. The upgrade tells them apart by its backup: with `n` the highest
//! folder, it finishes the upgrade into `n` when `n`'s backup (`settings.toml.pre-accounts`
//! for key 1, `settings.toml.pre-accounts.<n>` for the others) is byte for byte
//! `settings.toml`, as it always is until step 5; otherwise it upgrades into the key past
//! every folder, `n + 1`, backed up to `settings.toml.pre-accounts.<n + 1>`, and the accounts
//! on disk are left as they are.
//!
//! Step 5 is the commit point. Before it `settings.toml` is still the one-account file, so a
//! start after a crash or power cut at any step does every step again from it (each step
//! gives the same result when done twice); after it [`load_client`](crate::accounts::load_client)
//! sees the new layout and the upgrade has nothing to do. An older build started afterwards
//! sees no account and asks to log in (spec Q7).
//!
//! The token is not moved here: its new entry needs the user id, known from the cache or else
//! only after the first `READY`. [`rekey_token`] moves it then, and deletes the old entry only
//! once the new one reads back.
//!
//! Logs name the account by its key (`account = a1`), never by username, user id or token.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use flaxative_core::client::AccountKey;
use flaxative_core::machine::settings::{AccountRecord, AccountsStored};
use flaxative_core::persist::LocalSettings;
use fluxer_proto::{ReadyPayload, Snowflake};
use secrecy::ExposeSecret;
use url::Url;

use crate::accounts::{self, AccountIdentity, save_account_local_changed, save_machine};
use crate::cache::Cache;
use crate::paths::Paths;
use crate::secrets::{SecretsError, TokenStore, account_entry_user, instance_entry_user};
use crate::settings::{self, OnDisk, SettingsError};

/// The backup's suffix: `settings.toml.pre-accounts`.
const BACKUP_SUFFIX: &str = ".pre-accounts";

/// The number of steps of the upgrade (see the module documentation).
pub const UPGRADE_STEPS: usize = 5;

/// What [`upgrade_if_needed`] found and did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpgradeOutcome {
    /// `settings.toml` is already in the per-account layout (or it is gone while account
    /// folders remain, or cannot be read at all, which
    /// [`load_client`](crate::accounts::load_client) deals with).
    NothingToDo,
    /// No `settings.toml` (or one that cannot be read, set aside as
    /// [`settings::load`] does) and no account folder: nothing was written.
    FreshInstall,
    /// The one account of the old layout is now account `key`; `user_id` is the user of its
    /// cached `READY`, `None` without one (its token is then moved after the first `READY`).
    Upgraded {
        key: AccountKey,
        user_id: Option<Snowflake>,
    },
    /// `settings.toml` is there but cannot be read, and there is no account folder: it may
    /// be a released build's profile, which must not start as an empty install (review of PR
    /// #1412, S1). Nothing was done; the storage runs read-only on it, as after `Failed`.
    Unreadable,
    /// A step could not be done; why, without any of the user's data. Nothing was lost:
    /// `settings.toml` is still the one-account file and the next start tries again.
    Failed(String),
}

/// A step that failed.
#[derive(Debug, thiserror::Error)]
enum StepError {
    #[error("cannot back up the settings file: {0}")]
    Backup(io::Error),
    #[error("cannot move the cache: {0}")]
    Cache(io::Error),
    #[error("cannot read the settings file or its backup: {0}")]
    Compare(io::Error),
    #[error("no account key is left past the account folders")]
    NoKey,
    #[error("cannot read the keyring cleanup list: {0}")]
    Ledger(io::Error),
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

/// `<config_dir>/settings.toml.pre-accounts`: the one-account `settings.toml` as it was
/// before the first upgrade (an upgrade into key `n` after a downgrade backs up to
/// `settings.toml.pre-accounts.<n>`). Never deleted.
#[must_use]
pub fn backup_file(paths: &Paths) -> PathBuf {
    with_suffix(&settings::file(paths), BACKUP_SUFFIX)
}

/// Upgrades the files of a one-account install to the per-account layout, or finishes an
/// upgrade a crash interrupted; see the module documentation. Blocks on the disk: call it
/// before the runtime starts, off the UI thread.
#[must_use]
pub fn upgrade_if_needed(paths: &Paths) -> UpgradeOutcome {
    let old = match settings::on_disk(paths) {
        // Unreadable: not known which layout it is; nothing is done this run. With account
        // folders `load_client` reads them without writing the file (review of #1278, F1).
        OnDisk::PerAccount => return UpgradeOutcome::NothingToDo,
        OnDisk::Unreadable if accounts::past_account_folders(paths).is_some() => {
            return UpgradeOutcome::NothingToDo;
        }
        // No account folder: it may be a released build's profile, which must not start
        // as an empty install (review of PR #1412, S1): the storage runs read-only on it.
        OnDisk::Unreadable => return UpgradeOutcome::Unreadable,
        OnDisk::Nothing if accounts::past_account_folders(paths).is_some() => {
            return UpgradeOutcome::NothingToDo;
        }
        OnDisk::Nothing => return UpgradeOutcome::FreshInstall,
        OnDisk::OneAccount(old) => old,
    };
    let steps = upgrade_key(paths)
        .and_then(|key| run_steps(paths, key, *old, UPGRADE_STEPS).map(|user_id| (key, user_id)));
    match steps {
        Ok((key, user_id)) => {
            tracing::info!(
                account = %key,
                user_id_known = user_id.is_some(),
                "settings upgraded to the per-account layout"
            );
            UpgradeOutcome::Upgraded { key, user_id }
        }
        Err(error) => {
            tracing::warn!(%error, "cannot upgrade the settings to the per-account layout; trying again at the next start");
            UpgradeOutcome::Failed(error.to_string())
        }
    }
}

/// The first `steps` steps of the upgrade of a one-account install, then a stop, as a crash
/// after step `steps` would leave the files: for the tests of an interrupted upgrade
/// (`upgrade_resumes_after_a_stop_at_every_step`). Does nothing when `settings.toml` is not a
/// one-account file.
///
/// # Errors
///
/// A step failed; the steps after it were not done.
#[doc(hidden)]
pub fn interrupted_upgrade(paths: &Paths, steps: usize) -> Result<(), String> {
    match settings::on_disk(paths) {
        OnDisk::OneAccount(old) => upgrade_key(paths)
            .and_then(|key| run_steps(paths, key, *old, steps))
            .map(|_| ())
            .map_err(|error| error.to_string()),
        OnDisk::Nothing | OnDisk::PerAccount | OnDisk::Unreadable => Ok(()),
    }
}

/// The key the one account of `settings.toml` becomes: 1 without an account folder or a
/// key in the keyring cleanup list, the highest folder's key when its backup shows an
/// interrupted upgrade of this very file, else the key past every folder and every key the
/// cleanup list names (a key whose pending login may still be in the keyring is never
/// handed out again; review of PR #1412, round 2, S2).
fn upgrade_key(paths: &Paths) -> Result<AccountKey, StepError> {
    let past_folders = accounts::past_account_folders(paths);
    let past_ledger = past_ledger_keys(paths)?;
    if let Some(past) = past_folders {
        let last = past
            .checked_sub(1)
            .and_then(AccountKey::from_stored)
            .ok_or(StepError::NoKey)?;
        if is_backup_of_settings(paths, last).map_err(StepError::Compare)? {
            return Ok(last);
        }
    }
    match past_folders.into_iter().chain(past_ledger).max() {
        None => Ok(AccountKey::FIRST),
        Some(past) => settings::usable_stored_key(past).ok_or(StepError::NoKey),
    }
}

/// The key past every key `keyring-cleanup.toml` names; `None` without one.
fn past_ledger_keys(paths: &Paths) -> Result<Option<u32>, StepError> {
    let ledger = accounts::load_keyring_ledger(paths).map_err(StepError::Ledger)?;
    Ok(ledger
        .pending
        .iter()
        .chain(&ledger.forget)
        .map(|entry| entry.key.get().saturating_add(1))
        .max())
}

/// Whether `key`'s backup is there and byte for byte `settings.toml`.
fn is_backup_of_settings(paths: &Paths, key: AccountKey) -> io::Result<bool> {
    let backup = match fs::read(backup_file_of(paths, key)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    Ok(fs::read(settings::file(paths))? == backup)
}

/// The backup of the upgrade into `key`: [`backup_file`] for key 1,
/// `settings.toml.pre-accounts.<key>` for the others.
fn backup_file_of(paths: &Paths, key: AccountKey) -> PathBuf {
    if key == AccountKey::FIRST {
        backup_file(paths)
    } else {
        with_suffix(&backup_file(paths), &format!(".{}", key.get()))
    }
}

/// Steps 1 to `steps` (at most [`UPGRADE_STEPS`]) into `key`; the user id read at step 4.
fn run_steps(
    paths: &Paths,
    key: AccountKey,
    old: LocalSettings,
    steps: usize,
) -> Result<Option<Snowflake>, StepError> {
    let (machine, local) = old.split();
    // 1. The backup.
    if steps < 1 {
        return Ok(None);
    }
    back_up(paths, key).map_err(StepError::Backup)?;
    // 2. The account's half, with its identity: its token is the released build's, under the
    // instance's entry, which only this account may read (review of #1278, F2).
    if steps < 2 {
        return Ok(None);
    }
    // The released build's half is the user's latest: changed when the released build last
    // wrote its file (after any downgrade, so later than an account of before it; round 2,
    // S3). The file is untouched until step 5, so a resumed upgrade writes the same value.
    let changed_at = fs::metadata(settings::file(paths))
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or_else(settings::now_secs, |since| since.as_secs());
    let mut identity = AccountIdentity {
        record: AccountRecord {
            key,
            instance: local.instance_url.clone(),
            user_id: None,
            username: None,
            avatar: None,
            collapsed: false,
        },
        released_token: true,
    };
    save_account_local_changed(paths, &identity, &local, Some(changed_at))?;
    // 3. The cache.
    if steps < 3 {
        return Ok(None);
    }
    move_cache(paths, key).map_err(StepError::Cache)?;
    // 4. The user, from the cache.
    if steps < 4 {
        return Ok(None);
    }
    let ready = cached_ready(paths, key);
    let user_id = ready.as_ref().map(|ready| ready.user.id);
    // 5. The commit point: `settings.toml` in the new layout.
    if steps < 5 {
        return Ok(user_id);
    }
    identity.record.user_id = user_id;
    identity.record.username = ready.as_ref().map(|ready| ready.user.username.clone());
    identity.record.avatar = ready.and_then(|ready| ready.user.avatar);
    // The identity as the list will have it, before the list (the commit point).
    if identity.record.user_id.is_some() {
        save_account_local_changed(paths, &identity, &local, Some(changed_at))?;
    }
    let accounts = AccountsStored {
        accounts: vec![identity.record],
        front: Some(key),
        // Past an `accounts/<n>/` folder an earlier upgrade or build may have left.
        next_key: accounts::past_account_folders(paths)
            .unwrap_or(0)
            .max(key.get() + 1),
        last_instance: None,
    };
    save_machine(paths, &machine, &accounts)?;
    Ok(user_id)
}

/// Step 1: `settings.toml` copied to `key`'s backup, unless there is one. The copy is written
/// beside it, flushed to the disk and renamed (and the rename flushed), so neither a crash nor
/// a power cut leaves half a backup that would then be kept (review of #1278, F6).
fn back_up(paths: &Paths, key: AccountKey) -> io::Result<()> {
    let backup = backup_file_of(paths, key);
    if backup.try_exists()? {
        return Ok(());
    }
    copy_durably(&settings::file(paths), &backup)
}

/// `from` copied to `to` through `<to>.tmp`: the copy is synced to the disk before it is
/// renamed over `to`, and the folder after the rename, so that what the next step relies on
/// is on the disk before the commit point (step 5) is written.
fn copy_durably(from: &Path, to: &Path) -> io::Result<()> {
    let partial = with_suffix(to, ".tmp");
    let copied = (|| {
        fs::copy(from, &partial)?;
        fs::File::options().write(true).open(&partial)?.sync_all()?;
        fs::rename(&partial, to)
    })();
    if copied.is_err() {
        // Best effort: the error that matters is the one being returned.
        let _ = fs::remove_file(&partial);
    }
    copied?;
    sync_dir(to)
}

/// Flushes the folder holding `path`, so a rename into it survives a power cut. Windows has
/// no such call for a folder (its renames are journaled by NTFS); nothing is done there.
fn sync_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        fs::File::open(dir)?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Step 3: today's `cache.sqlite3`, and the files SQLite may keep beside it, moved into the
/// account's cache folder. The database itself goes last: once it is gone from the old place
/// the move is done (a later start skips this step).
fn move_cache(paths: &Paths, key: AccountKey) -> io::Result<()> {
    let from = Cache::file(paths);
    if !from.try_exists()? {
        return Ok(());
    }
    let to = Cache::account_file(paths, key);
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir)?;
    }
    for suffix in ["-journal", "-wal", "-shm", ""] {
        let source = with_suffix(&from, suffix);
        if source.try_exists()? {
            move_file(&source, &with_suffix(&to, suffix))?;
        }
    }
    Ok(())
}

/// A rename, replacing `to`; across filesystems (where a rename fails) a copy beside `to`,
/// synced and renamed over it ([`copy_durably`]), then the source deleted. Either way the
/// folder of `to` is synced before the source can be gone, so a power cut never loses both.
fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    if fs::rename(from, to).is_ok() {
        return sync_dir(to);
    }
    copy_durably(from, to)?;
    fs::remove_file(from)
}

/// Step 4: the `READY` in the account's moved cache; `None` without a cache file or a
/// readable `READY` in it. No cache file is created.
fn cached_ready(paths: &Paths, key: AccountKey) -> Option<ReadyPayload> {
    if !Cache::account_file(paths, key).is_file() {
        return None;
    }
    match Cache::open_account(paths, key).get_ready() {
        Ok(ready) => ready,
        Err(error) => {
            tracing::warn!(account = %key, %error, "cannot read the cached READY");
            None
        }
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}

/// Moves the session token of the one-account layout (the entry named by
/// [`instance_entry_user`], `<[scheme://]host[:port]>`) to the account's entry ([`account_entry_user`],
/// `<[scheme://]host[:port]>#<user id>`), once the user id is known: it saves the token under the new
/// name, reads it back, and deletes the old entry only when the read-back is the same token.
/// Returns whether it moved the token: `false` when there is no old entry, and when the
/// read-back differs (both entries are then kept, and the next call tries again).
///
/// # Errors
///
/// The store refused or is unavailable. The old entry is then still there unless only its
/// deletion failed, which leaves both entries, the new one good.
pub fn rekey_token(
    tokens: &dyn TokenStore,
    instance: &Url,
    user_id: Snowflake,
) -> Result<bool, SecretsError> {
    move_token(
        tokens,
        &instance_entry_user(instance),
        &account_entry_user(instance, user_id),
    )
}

/// Moves the token stored under the keyring user name `from` to `to`, as [`rekey_token`]
/// does: saved under `to`, read back, and `from` deleted only when the read-back is the same
/// token. Returns whether it moved the token (`false`: nothing under `from`, or a different
/// read-back, both entries then kept). Names are not logged (they hold user ids).
///
/// # Errors
///
/// As [`rekey_token`].
pub fn move_token(tokens: &dyn TokenStore, from: &str, to: &str) -> Result<bool, SecretsError> {
    let Some(token) = tokens.load(from)? else {
        return Ok(false);
    };
    tokens.save(to, &token)?;
    let same = tokens
        .load(to)?
        .is_some_and(|read| read.expose_secret() == token.expose_secret());
    if !same {
        tracing::warn!(
            "the session token did not read back from its new keyring entry; keeping the old entry"
        );
        return Ok(false);
    }
    tokens.clear(from)?;
    tracing::info!("moved the session token to the account's keyring entry");
    Ok(true)
}
