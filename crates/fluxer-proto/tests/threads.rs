//! Threads: the `threads` key of a guild snapshot, thread channels and members, and the
//! thread-create requests (`S/channel/ThreadSchemas.ts`, `ThreadRequestSchemas.ts`).

use std::path::PathBuf;

use fluxer_proto::gateway::{Envelope, GuildReadyData, ReadyPayload};
use fluxer_proto::models::{Channel, Message, ThreadCreate, ThreadCreateFromMessage};
use fluxer_proto::{ChannelType, Snowflake};
use serde_json::{Value, json};

fn read(dir: &str, name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(dir)
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn gateway_d(name: &str) -> Value {
    let frame: Envelope = serde_json::from_str(&read("gateway", name)).expect("envelope");
    frame.d.expect("d")
}

fn sf(id: &str) -> Snowflake {
    id.parse().expect("snowflake")
}

#[test]
fn ready_threads_key_absent_vs_present() {
    // In the READY fixture, threads are on exactly for the guilds that carry the key.
    let d = gateway_d("ready.json");
    let ready: ReadyPayload = serde_json::from_value(d.clone()).expect("ready");
    let raw_guilds = d["guilds"].as_array().expect("guilds");
    assert_eq!(raw_guilds.len(), ready.guilds.len());
    assert!(raw_guilds.iter().any(|g| g.get("threads").is_some()));
    assert!(raw_guilds.iter().any(|g| g.get("threads").is_none()));
    for (raw, guild) in raw_guilds.iter().zip(&ready.guilds) {
        assert_eq!(
            guild.threads.is_some(),
            raw.get("threads").is_some(),
            "{}",
            guild.id
        );
    }

    let mut guild = gateway_d("guild_create.json");
    let off: GuildReadyData = serde_json::from_value(guild.clone()).expect("guild");
    assert!(off.threads.is_none());

    // Present but empty: threads are on, the user is in none.
    guild["threads"] = json!([]);
    let on: GuildReadyData = serde_json::from_value(guild.clone()).expect("guild");
    assert_eq!(on.threads.as_deref(), Some(&[][..]));

    // `null` counts as present, as in the original (`'threads' in guild && !== undefined`).
    guild["threads"] = Value::Null;
    let null: GuildReadyData = serde_json::from_value(guild.clone()).expect("guild");
    assert_eq!(null.threads.as_deref(), Some(&[][..]));

    // Joined threads, one of them unreadable: that one is dropped, the key stays present.
    let thread = gateway_d("thread_update.json");
    guild["threads"] = json!([thread, {"id": "nope"}]);
    let joined: GuildReadyData = serde_json::from_value(guild.clone()).expect("guild");
    let threads = joined.threads.as_ref().expect("present");
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].r#type, ChannelType::PublicThread);

    // Written back, the key's presence survives.
    let written = serde_json::to_value(&joined).expect("serialise");
    assert!(written.get("threads").is_some());
    let written_off = serde_json::to_value(&off).expect("serialise");
    assert!(written_off.get("threads").is_none());
}

#[test]
fn thread_channel_fields_parse() {
    let created: Channel =
        serde_json::from_str(&read("rest", "thread_created.json")).expect("thread");
    assert_eq!(created.id, sf("1569900000000000006"));
    assert_eq!(created.owner_id, Some(sf("1533492756723935786")));
    assert_eq!(created.message_count, Some(0));
    assert_eq!(created.total_message_sent, Some(2));
    assert_eq!(created.member_count, Some(3));
    let meta = created.thread_metadata.as_ref().expect("metadata");
    assert!(!meta.locked);
    let member = created.member.as_ref().expect("own membership");
    assert_eq!(member.user_id, Some(sf("1533492756723935786")));
    assert!(!member.muted);
    assert!(member.mute_config.is_none());

    // Ordinary channels have none of it.
    let text: Channel = serde_json::from_str(&read("rest", "channel_text.json")).expect("text");
    assert!(text.thread_metadata.is_none() && text.member.is_none());
    assert!(text.message_count.is_none() && text.member_count.is_none());

    // The `thread` object on a message carries the viewer's membership too.
    let message: Message =
        serde_json::from_str(&read("rest", "message_thread.json")).expect("message");
    let thread = message.thread.as_ref().expect("thread");
    let member = thread.member.as_ref().expect("member");
    assert_eq!(member.id, Some(thread.id));
}

#[test]
fn thread_create_request_shapes() {
    // `StartThreadFromMessageRequest`: optional fields left out when unset.
    let plain = ThreadCreateFromMessage {
        name: "Rollout".to_owned(),
        auto_archive_duration: None,
    };
    assert_eq!(
        serde_json::to_value(&plain).unwrap(),
        json!({"name": "Rollout"})
    );
    let timed = ThreadCreateFromMessage {
        name: "Rollout".to_owned(),
        auto_archive_duration: Some(1440),
    };
    assert_eq!(
        serde_json::to_value(&timed).unwrap(),
        json!({"name": "Rollout", "auto_archive_duration": 1440})
    );

    // `StartThreadRequest`: the type travels as `type`.
    let private = ThreadCreate {
        name: "Mods".to_owned(),
        r#type: ChannelType::PrivateThread,
        invitable: Some(false),
        auto_archive_duration: Some(60),
    };
    assert_eq!(
        serde_json::to_value(&private).unwrap(),
        json!({"name": "Mods", "type": 12, "invitable": false, "auto_archive_duration": 60})
    );
    let public = ThreadCreate {
        name: "Chat".to_owned(),
        r#type: ChannelType::PublicThread,
        invitable: None,
        auto_archive_duration: None,
    };
    assert_eq!(
        serde_json::to_value(&public).unwrap(),
        json!({"name": "Chat", "type": 11})
    );
}
