//! The SQLite cache (Foundation plan, Task 12), in a temporary directory.

use std::fs;

use flaxative_platform::{Cache, Paths};
use fluxer_proto::{Message, ReadyPayload, Snowflake};
use serde_json::Value;

const MESSAGES_PAGE: &str = include_str!("../../../fixtures/rest/messages_page.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

fn paths(dir: &tempfile::TempDir) -> Paths {
    Paths::under(dir.path())
}

/// The fixture page: four messages of one channel, newest first.
fn page() -> Vec<Message> {
    serde_json::from_str(MESSAGES_PAGE).expect("messages fixture")
}

fn ready() -> ReadyPayload {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("READY payload")
}

fn ids(messages: &[Message]) -> Vec<Snowflake> {
    messages.iter().map(|message| message.id).collect()
}

fn user_version(paths: &Paths) -> i64 {
    let conn = rusqlite::Connection::open(Cache::file(paths)).expect("open");
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("user_version")
}

#[test]
fn cache_rebuilt_when_corrupt() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    fs::create_dir_all(&paths.cache_dir).expect("cache dir");
    fs::write(
        Cache::file(&paths),
        b"definitely not an sqlite database, just garbage bytes",
    )
    .expect("write garbage");

    let cache = Cache::open(&paths);
    assert!(!cache.is_in_memory());
    let channel = page()[0].channel_id;
    assert!(cache.get_messages(channel, 50).expect("get").is_empty());
    assert!(cache.get_ready().expect("get").is_none());

    // And it works from here on.
    cache.put_messages(channel, &page()).expect("put");
    assert_eq!(cache.get_messages(channel, 50).expect("get").len(), 4);
    drop(cache);
    assert_eq!(user_version(&paths), 1);
}

#[test]
fn cache_rebuilt_when_truncated_mid_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let channel = page()[0].channel_id;
    {
        let cache = Cache::open(&paths);
        cache.put_messages(channel, &page()).expect("put");
        cache.put_ready(&ready()).expect("put");
    }
    // A valid header with everything behind it gone.
    let bytes = fs::read(Cache::file(&paths)).expect("read");
    fs::write(Cache::file(&paths), &bytes[..bytes.len().min(1500)]).expect("truncate");

    let cache = Cache::open(&paths);
    assert!(cache.get_messages(channel, 50).expect("get").is_empty());
    assert!(cache.get_ready().expect("get").is_none());
    cache.put_messages(channel, &page()).expect("put");
}

#[test]
fn cache_rebuilt_when_user_version_differs() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let channel = page()[0].channel_id;
    {
        let cache = Cache::open(&paths);
        cache.put_messages(channel, &page()).expect("put");
        cache.put_ready(&ready()).expect("put");
    }
    {
        // What a later (or earlier) version of the client would have left behind.
        let conn = rusqlite::Connection::open(Cache::file(&paths)).expect("open");
        conn.execute_batch("PRAGMA user_version = 7; ALTER TABLE messages RENAME TO old_messages;")
            .expect("change schema");
    }

    let cache = Cache::open(&paths);
    assert!(!cache.is_in_memory());
    assert!(cache.get_messages(channel, 50).expect("get").is_empty());
    assert!(cache.get_ready().expect("get").is_none());
    drop(cache);
    assert_eq!(user_version(&paths), 1);
}

#[test]
fn tables_without_a_version_are_an_old_schema() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    fs::create_dir_all(&paths.cache_dir).expect("cache dir");
    {
        let conn = rusqlite::Connection::open(Cache::file(&paths)).expect("open");
        conn.execute_batch("CREATE TABLE messages (whatever TEXT);")
            .expect("old schema");
    }
    let cache = Cache::open(&paths);
    cache
        .put_messages(page()[0].channel_id, &page())
        .expect("the current schema is in place");
}

#[test]
fn cache_roundtrips_messages_in_id_order() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let page = page();
    let channel = page[0].channel_id;
    let mut ascending = page.clone();
    ascending.sort_by_key(|message| message.id);
    assert_ne!(ids(&page), ids(&ascending), "the fixture is newest first");

    {
        let cache = Cache::open(&paths);
        cache.put_messages(channel, &page).expect("put");
        assert_eq!(cache.get_messages(channel, 50).expect("get"), ascending);
    }
    // Still there after a restart, and `limit` keeps the newest.
    let cache = Cache::open(&paths);
    assert_eq!(cache.get_messages(channel, 50).expect("get"), ascending);
    assert_eq!(
        cache.get_messages(channel, 2).expect("get"),
        ascending[2..].to_vec()
    );
    assert!(cache.get_messages(channel, 0).expect("get").is_empty());
    assert!(
        cache
            .get_messages(Snowflake(1), 50)
            .expect("get")
            .is_empty(),
        "another channel"
    );
}

#[test]
fn put_replaces_a_message_with_the_same_id() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = Cache::open(&paths(&dir));
    let page = page();
    let channel = page[0].channel_id;
    cache.put_messages(channel, &page).expect("put");

    let mut edited = page[0].clone();
    edited.content = "edited".to_owned();
    cache.put_messages(channel, &[edited.clone()]).expect("put");

    let stored = cache.get_messages(channel, 50).expect("get");
    assert_eq!(stored.len(), page.len());
    assert_eq!(
        stored.iter().find(|message| message.id == edited.id),
        Some(&edited)
    );
}

#[test]
fn messages_per_channel_are_bounded() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = Cache::open(&paths(&dir));
    let template = page().remove(0);
    let channel = template.channel_id;
    let total = Cache::MESSAGES_PER_CHANNEL + 25;
    let many: Vec<Message> = (1..=total)
        .map(|n| {
            let mut message = template.clone();
            message.id = Snowflake(n as u64);
            message
        })
        .collect();
    for chunk in many.chunks(50) {
        cache.put_messages(channel, chunk).expect("put");
    }

    let stored = cache.get_messages(channel, total).expect("get");
    assert_eq!(stored.len(), Cache::MESSAGES_PER_CHANNEL);
    assert_eq!(
        stored.first().map(|message| message.id),
        Some(Snowflake(26))
    );
    assert_eq!(
        stored.last().map(|message| message.id),
        Some(Snowflake(total as u64))
    );
}

#[test]
fn ready_roundtrips_and_is_replaced() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let first = ready();
    let mut second = ready();
    second.session_id = "another-session".to_owned();
    {
        let cache = Cache::open(&paths);
        assert!(cache.get_ready().expect("get").is_none());
        cache.put_ready(&first).expect("put");
        assert_eq!(cache.get_ready().expect("get"), Some(first));
        cache.put_ready(&second).expect("put");
    }
    let cache = Cache::open(&paths);
    assert_eq!(cache.get_ready().expect("get"), Some(second));
}

#[test]
fn undecodable_rows_are_skipped_not_fatal() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = paths(&dir);
    let channel = page()[0].channel_id;
    {
        let cache = Cache::open(&paths);
        cache.put_messages(channel, &page()).expect("put");
        cache.put_ready(&ready()).expect("put");
    }
    {
        let conn = rusqlite::Connection::open(Cache::file(&paths)).expect("open");
        conn.execute_batch(
            "UPDATE ready SET json = '{\"not\": \"a ready payload\"}';
             UPDATE messages SET json = 'nonsense' WHERE id = (SELECT min(id) FROM messages);",
        )
        .expect("damage rows");
    }
    let cache = Cache::open(&paths);
    assert!(cache.get_ready().expect("get").is_none());
    assert_eq!(cache.get_messages(channel, 50).expect("get").len(), 3);
}

#[test]
fn clear_empties_everything() {
    let dir = tempfile::tempdir().expect("temp dir");
    let cache = Cache::open(&paths(&dir));
    let channel = page()[0].channel_id;
    cache.put_messages(channel, &page()).expect("put");
    cache.put_ready(&ready()).expect("put");

    cache.clear().expect("clear");
    assert!(cache.get_messages(channel, 50).expect("get").is_empty());
    assert!(cache.get_ready().expect("get").is_none());
}

#[test]
fn unusable_cache_dir_falls_back_to_memory() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut paths = paths(&dir);
    // A file where the directory should be: the database cannot be created there.
    fs::write(dir.path().join("blocker"), b"x").expect("write");
    paths.cache_dir = dir.path().join("blocker");

    let cache = Cache::open(&paths);
    assert!(cache.is_in_memory());
    let channel = page()[0].channel_id;
    cache.put_messages(channel, &page()).expect("put");
    assert_eq!(cache.get_messages(channel, 50).expect("get").len(), 4);
}
