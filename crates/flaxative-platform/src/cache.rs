//! The SQLite cache: the last `READY` and the newest messages per channel, for an instant
//! open and for reading offline.
//!
//! The cache is disposable and the server is authoritative, so nothing here is worth
//! failing over: a file that cannot be opened, is corrupt, or was written with another
//! schema is deleted and created again, and if even that fails the cache lives in memory
//! for this run. [`Cache::open`] always returns a working cache.
//!
//! Schema (`PRAGMA user_version` = [`Cache::SCHEMA_VERSION`]); change the tables and bump
//! the version together, the old file is then rebuilt on the next start:
//!
//! ```sql
//! CREATE TABLE messages (channel_id INTEGER, id INTEGER, json TEXT, PRIMARY KEY (channel_id, id));
//! CREATE TABLE ready (id INTEGER PRIMARY KEY CHECK (id = 1), json TEXT);
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use flaxative_core::client::AccountKey;
use fluxer_proto::{Message, ReadyPayload, Snowflake};
use rusqlite::{Connection, OptionalExtension, params};

use crate::accounts::account_cache_dir;
use crate::paths::Paths;

const FILE_NAME: &str = "cache.sqlite3";

const SCHEMA: &str = "
CREATE TABLE messages (
    channel_id INTEGER NOT NULL,
    id         INTEGER NOT NULL,
    json       TEXT    NOT NULL,
    PRIMARY KEY (channel_id, id)
) WITHOUT ROWID;
CREATE TABLE ready (
    id   INTEGER PRIMARY KEY CHECK (id = 1),
    json TEXT NOT NULL
);
";

/// A cache read or write failed. Never fatal: the caller logs it and carries on.
#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("cache: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("cache: cannot encode: {0}")]
    Encode(#[from] serde_json::Error),
    #[error("cache: no database could be opened")]
    Unavailable,
}

/// The open cache database.
#[derive(Debug)]
pub struct Cache {
    /// `None` only if not even an in-memory database could be created.
    conn: Option<Connection>,
    in_memory: bool,
}

impl Cache {
    /// `PRAGMA user_version` of the schema this build reads and writes.
    pub const SCHEMA_VERSION: i64 = 1;
    /// How many messages are kept per channel: the newest ones.
    pub const MESSAGES_PER_CHANNEL: usize = 200;

    /// The database file inside `paths.cache_dir`.
    #[must_use]
    pub fn file(paths: &Paths) -> PathBuf {
        paths.cache_dir.join(FILE_NAME)
    }

    /// Opens the cache, creating it if needed. A file that cannot be opened, fails SQLite's
    /// integrity check, or has another schema version is deleted and created again; if the
    /// file cannot be used at all (a read-only or missing disk) the cache is kept in memory.
    /// This never fails and never blocks startup on a bad file.
    #[must_use]
    pub fn open(paths: &Paths) -> Self {
        Self::open_at(&Self::file(paths))
    }

    /// One account's database file in the per-account layout (multi-instance spec §10.1):
    /// `<cache_dir>/accounts/<n>/cache.sqlite3`.
    #[must_use]
    pub fn account_file(paths: &Paths, key: AccountKey) -> PathBuf {
        account_cache_dir(paths, key).join(FILE_NAME)
    }

    /// Opens one account's cache ([`Self::account_file`]), as [`Self::open`] opens today's:
    /// same schema, same recovery, never fails.
    #[must_use]
    pub fn open_account(paths: &Paths, key: AccountKey) -> Self {
        Self::open_at(&Self::account_file(paths, key))
    }

    fn open_at(path: &Path) -> Self {
        let path = path.to_owned();
        match open_file(&path) {
            Ok(conn) => return Self::on_disk(conn),
            Err(reason) => {
                tracing::warn!(path = %path.display(), %reason, "discarding the cache and rebuilding it");
            }
        }
        remove_database(&path);
        match open_file(&path) {
            Ok(conn) => Self::on_disk(conn),
            Err(reason) => {
                tracing::warn!(path = %path.display(), %reason, "cache file unusable; caching in memory for this run");
                Self::in_memory()
            }
        }
    }

    fn on_disk(conn: Connection) -> Self {
        Self {
            conn: Some(conn),
            in_memory: false,
        }
    }

    /// A cache that is gone when it is dropped. Should SQLite be unable to create even
    /// that, the cache is empty and every read and write returns
    /// [`CacheError::Unavailable`], which callers tolerate like any other cache error.
    #[must_use]
    pub fn in_memory() -> Self {
        let conn = Connection::open_in_memory()
            .and_then(|conn| create_schema(&conn).map(|()| conn))
            .map_err(|error| tracing::error!(%error, "cannot create an in-memory cache"))
            .ok();
        Self {
            conn,
            in_memory: true,
        }
    }

    fn conn(&self) -> Result<&Connection, CacheError> {
        self.conn.as_ref().ok_or(CacheError::Unavailable)
    }

    /// Whether the cache could not use its file and will not survive this run.
    #[must_use]
    pub fn is_in_memory(&self) -> bool {
        self.in_memory
    }

    /// Adds messages of one channel, replacing those already cached under the same id, then
    /// drops all but the newest [`Self::MESSAGES_PER_CHANNEL`] of that channel. Messages
    /// whose `channel_id` is another channel's are skipped.
    ///
    /// # Errors
    ///
    /// The database refused the write; nothing was changed.
    pub fn put_messages(&self, channel: Snowflake, messages: &[Message]) -> Result<(), CacheError> {
        let Some(channel_key) = key(channel) else {
            return Ok(());
        };
        let tx = self.conn()?.unchecked_transaction()?;
        {
            let mut insert = tx.prepare_cached(
                "INSERT OR REPLACE INTO messages (channel_id, id, json) VALUES (?1, ?2, ?3)",
            )?;
            for message in messages {
                let Some(id) = key(message.id) else {
                    continue;
                };
                if message.channel_id != channel {
                    tracing::debug!("not caching a message under another channel's id");
                    continue;
                }
                insert.execute(params![channel_key, id, serde_json::to_string(message)?])?;
            }
        }
        tx.execute(
            "DELETE FROM messages WHERE channel_id = ?1 AND id NOT IN (
                 SELECT id FROM messages WHERE channel_id = ?1 ORDER BY id DESC LIMIT ?2
             )",
            params![channel_key, limit_param(Self::MESSAGES_PER_CHANNEL)],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The newest `limit` cached messages of a channel, oldest first (ascending id). Rows
    /// this build cannot decode (written by another version) are skipped.
    ///
    /// # Errors
    ///
    /// The database could not be read.
    pub fn get_messages(
        &self,
        channel: Snowflake,
        limit: usize,
    ) -> Result<Vec<Message>, CacheError> {
        let Some(channel_key) = key(channel) else {
            return Ok(Vec::new());
        };
        let mut select = self.conn()?.prepare_cached(
            "SELECT json FROM messages WHERE channel_id = ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = select.query_map(params![channel_key, limit_param(limit)], |row| {
            row.get::<_, String>(0)
        })?;
        let mut messages = Vec::new();
        for json in rows {
            match serde_json::from_str::<Message>(&json?) {
                Ok(message) => messages.push(message),
                Err(error) => tracing::debug!(%error, "skipping an undecodable cached message"),
            }
        }
        messages.reverse();
        Ok(messages)
    }

    /// Replaces the cached `READY` snapshot.
    ///
    /// # Errors
    ///
    /// The database refused the write.
    pub fn put_ready(&self, ready: &ReadyPayload) -> Result<(), CacheError> {
        self.conn()?.execute(
            "INSERT OR REPLACE INTO ready (id, json) VALUES (1, ?1)",
            params![serde_json::to_string(ready)?],
        )?;
        Ok(())
    }

    /// The cached `READY` snapshot; `None` if there is none or this build cannot decode it.
    ///
    /// # Errors
    ///
    /// The database could not be read.
    pub fn get_ready(&self) -> Result<Option<ReadyPayload>, CacheError> {
        let json: Option<String> = self
            .conn()?
            .query_row("SELECT json FROM ready WHERE id = 1", [], |row| row.get(0))
            .optional()?;
        Ok(json.and_then(|json| match serde_json::from_str(&json) {
            Ok(ready) => Some(ready),
            Err(error) => {
                tracing::debug!(%error, "ignoring an undecodable cached READY");
                None
            }
        }))
    }

    /// Empties the cache: on logout, so that the next account does not open with this
    /// one's data.
    ///
    /// # Errors
    ///
    /// The database refused the write.
    pub fn clear(&self) -> Result<(), CacheError> {
        self.conn()?
            .execute_batch("BEGIN; DELETE FROM messages; DELETE FROM ready; COMMIT;")?;
        Ok(())
    }
}

/// Opens `path` and makes sure it holds the current schema. `Err` says why the file has to
/// be thrown away.
fn open_file(path: &Path) -> Result<Connection, String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let conn = Connection::open(path).map_err(|error| error.to_string())?;
    prepare(&conn).map_err(|error| error.to_string())??;
    restrict_to_user(path);
    Ok(conn)
}

/// Outer error: SQLite could not read the file (not a database, damaged). Inner error: it
/// is a database, but not one this build may use.
fn prepare(conn: &Connection) -> rusqlite::Result<Result<(), String>> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let tables: i64 = conn.query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))?;
    if version == 0 && tables == 0 {
        // A file SQLite just created.
        create_schema(conn)?;
        return Ok(Ok(()));
    }
    if version != Cache::SCHEMA_VERSION {
        return Ok(Err(format!(
            "schema version {version}, this build uses {}",
            Cache::SCHEMA_VERSION
        )));
    }
    // A damaged page can sit anywhere; without this it would surface as an error on some
    // later read. The cache is small (bounded per channel), so the check is cheap.
    let check: String = conn.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if check != "ok" {
        return Ok(Err(format!("integrity check failed: {check}")));
    }
    // The version says 1; make sure the tables agree.
    conn.prepare("SELECT channel_id, id, json FROM messages LIMIT 0")?;
    conn.prepare("SELECT id, json FROM ready LIMIT 0")?;
    Ok(Ok(()))
}

fn create_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(&format!(
        "BEGIN; {SCHEMA} PRAGMA user_version = {}; COMMIT;",
        Cache::SCHEMA_VERSION
    ))
}

/// Deletes the database and the files SQLite may have left next to it.
fn remove_database(path: &Path) {
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        match fs::remove_file(&file) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                tracing::warn!(file = %Path::new(&file).display(), %error, "cannot delete the cache file");
            }
        }
    }
}

/// The cache holds the account's messages and e-mail address: on Unix, readable by the user
/// only. (On Windows the per-user cache directory already is.)
fn restrict_to_user(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(error) = fs::set_permissions(path, fs::Permissions::from_mode(0o600)) {
            tracing::debug!(%error, "cannot restrict the cache file's permissions");
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// SQLite integers are signed 64-bit. Snowflakes are 63-bit in practice; one that is not
/// cannot be ordered correctly as an integer, so it is not cached.
fn key(id: Snowflake) -> Option<i64> {
    let key = i64::try_from(id.0).ok();
    if key.is_none() {
        tracing::debug!("not caching under an id beyond 63 bits");
    }
    key
}

fn limit_param(limit: usize) -> i64 {
    i64::try_from(limit).unwrap_or(i64::MAX)
}
