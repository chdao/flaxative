//! Channel administration (Server administration Task 2): `PATCH /channels/{id}` for guild
//! channels, `PATCH /guilds/{id}/channels` (one moved channel), the announcement follower
//! count, permission overrides and `CHANNEL_UPDATE_BULK`. Shapes from
//! `S/channel/ChannelRequestSchemas.ts`, `S/channel/ChannelFollowSchemas.ts`,
//! `S/channel/ChannelSchemas.ts` and `GuildCommands.ts` (`channelMovePayload`).

use std::path::PathBuf;

use fluxer_proto::gateway::Envelope;
use fluxer_proto::models::{
    Channel, ChannelPosition, ChannelUpdateRequest, FollowerStats, OverwriteType,
    PermissionOverwrite,
};
use fluxer_proto::{ChannelType, GatewayEvent, Permissions, Snowflake};
use proptest::prelude::*;
use serde_json::{Value, json};

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const CATEGORY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const RULES: Snowflake = Snowflake(1_554_245_923_565_993_985);
const LOUNGE: Snowflake = Snowflake(1_554_245_923_565_993_990);
const MODS: Snowflake = Snowflake(1_554_245_917_000_000_001);
const MAYA: Snowflake = Snowflake(1_533_771_692_336_222_210);

fn read(dir: &str, name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(dir)
        .join(name);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn rest(name: &str) -> Value {
    read("rest", name)
}

fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("serialize")
}

#[test]
fn channel_update_only_set_fields() {
    // Nothing set: an empty object, nothing changes.
    assert_eq!(to_json(&ChannelUpdateRequest::default()), json!({}));

    // The text channel Overview's save (with the announcement switch on).
    let text = ChannelUpdateRequest {
        name: Some("announcements".to_owned()),
        topic: Some(Some("News from the team".to_owned())),
        rate_limit_per_user: Some(30),
        r#type: Some(ChannelType::GuildAnnouncement),
        ..ChannelUpdateRequest::default()
    };
    assert_eq!(to_json(&text), rest("channel_update_text.json"));
    let back: ChannelUpdateRequest =
        serde_json::from_value(rest("channel_update_text.json")).expect("reads back");
    assert_eq!(back, text);

    // A link channel's URL alone.
    let link = ChannelUpdateRequest {
        url: Some("https://example.com/docs".to_owned()),
        ..ChannelUpdateRequest::default()
    };
    assert_eq!(to_json(&link), json!({"url": "https://example.com/docs"}));
}

#[test]
fn topic_null_clears_and_absent_keeps() {
    let cleared = ChannelUpdateRequest {
        topic: Some(None),
        ..ChannelUpdateRequest::default()
    };
    assert_eq!(to_json(&cleared), json!({"topic": null}));
    let kept = ChannelUpdateRequest {
        name: Some("general".to_owned()),
        ..ChannelUpdateRequest::default()
    };
    assert!(to_json(&kept).get("topic").is_none());

    // And the difference survives a read.
    let read_cleared: ChannelUpdateRequest =
        serde_json::from_value(json!({"topic": null})).expect("null");
    assert_eq!(read_cleared.topic, Some(None));
    let read_kept: ChannelUpdateRequest = serde_json::from_value(json!({})).expect("absent");
    assert_eq!(read_kept.topic, None);
}

#[test]
fn rtc_region_null_is_automatic() {
    // "Automatic" is `null` on the wire.
    let automatic = ChannelUpdateRequest {
        rtc_region: Some(None),
        ..ChannelUpdateRequest::default()
    };
    assert_eq!(to_json(&automatic), json!({"rtc_region": null}));
    let montreal = ChannelUpdateRequest {
        rtc_region: Some(Some("montreal".to_owned())),
        ..ChannelUpdateRequest::default()
    };
    assert_eq!(to_json(&montreal), json!({"rtc_region": "montreal"}));

    // The voice channel Overview's save: bitrate in bit/s, limits, region automatic.
    let voice = ChannelUpdateRequest {
        name: Some("Lounge".to_owned()),
        bitrate: Some(96_000),
        user_limit: Some(10),
        voice_connection_limit: Some(3),
        rtc_region: Some(None),
        ..ChannelUpdateRequest::default()
    };
    assert_eq!(to_json(&voice), rest("channel_update_voice.json"));
    let back: ChannelUpdateRequest =
        serde_json::from_value(rest("channel_update_voice.json")).expect("reads back");
    assert_eq!(back, voice);
}

#[test]
fn overwrites_array_decimal_strings() {
    let overwrites = vec![
        PermissionOverwrite::role(
            MODS,
            Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES,
            Permissions::empty(),
        ),
        PermissionOverwrite::member(MAYA, Permissions::empty(), Permissions::SEND_MESSAGES),
        PermissionOverwrite::role(GUILD, Permissions::empty(), Permissions::VIEW_CHANNEL),
    ];
    let request = ChannelUpdateRequest {
        permission_overwrites: Some(overwrites.clone()),
        ..ChannelUpdateRequest::default()
    };
    let body = to_json(&request);
    assert_eq!(body, rest("channel_update_overwrites.json"));
    // Every bitfield travels as a decimal string, every type as a number.
    for entry in body["permission_overwrites"].as_array().expect("array") {
        assert!(entry["allow"].is_string(), "{entry}");
        assert!(entry["deny"].is_string(), "{entry}");
        assert!(entry["type"].is_u64(), "{entry}");
    }
    assert_eq!(overwrites[0].overwrite_type(), OverwriteType::Role);
    assert_eq!(overwrites[1].overwrite_type(), OverwriteType::Member);

    // An empty list is sent (it removes every override), not left out.
    let none = ChannelUpdateRequest {
        permission_overwrites: Some(Vec::new()),
        ..ChannelUpdateRequest::default()
    };
    assert_eq!(to_json(&none), json!({"permission_overwrites": []}));
}

#[test]
fn unknown_overwrite_type_kept() {
    let overwrite: PermissionOverwrite =
        serde_json::from_value(json!({"id": "7", "type": 7, "allow": "1", "deny": "0"}))
            .expect("unknown type");
    assert_eq!(overwrite.overwrite_type(), OverwriteType::Unknown(7));
    assert_eq!(to_json(&overwrite)["type"], 7);
    assert_eq!(OverwriteType::from(0), OverwriteType::Role);
    assert_eq!(OverwriteType::from(1), OverwriteType::Member);
    assert_eq!(u8::from(OverwriteType::Unknown(9)), 9);
    // The type travels as a number on its own too.
    assert_eq!(to_json(&OverwriteType::Member), json!(1));
    assert_eq!(
        serde_json::from_value::<OverwriteType>(json!(42)).expect("unknown"),
        OverwriteType::Unknown(42)
    );
}

#[test]
fn positions_body_one_element_as_the_original() {
    // `channelMovePayload`: one element, every key, `lock_permissions` false.
    let moved = ChannelPosition::moved(GENERAL, Some(CATEGORY), Some(RULES), 2);
    assert_eq!(to_json(&[moved]), rest("channel_positions.json"));
    let back: Vec<ChannelPosition> =
        serde_json::from_value(rest("channel_positions.json")).expect("reads back");
    assert_eq!(back, vec![moved]);

    // First of the top level: both ids written as `null`.
    let top = ChannelPosition::moved(GENERAL, None, None, 0);
    assert_eq!(
        to_json(&top),
        json!({
            "id": "1554245923565993984",
            "parent_id": null,
            "preceding_sibling_id": null,
            "lock_permissions": false,
            "position": 0,
        })
    );
}

#[test]
fn parent_null_versus_absent() {
    let only_id = ChannelPosition {
        id: GENERAL,
        position: None,
        parent_id: None,
        preceding_sibling_id: None,
        lock_permissions: None,
    };
    assert_eq!(to_json(&only_id), json!({"id": "1554245923565993984"}));
    let to_top = ChannelPosition {
        parent_id: Some(None),
        ..only_id
    };
    assert_eq!(
        to_json(&to_top),
        json!({"id": "1554245923565993984", "parent_id": null})
    );
    let read: ChannelPosition =
        serde_json::from_value(json!({"id": "1554245923565993984", "parent_id": null}))
            .expect("null");
    assert_eq!(read.parent_id, Some(None));
    let read: ChannelPosition =
        serde_json::from_value(json!({"id": "1554245923565993984"})).expect("absent");
    assert_eq!(read.parent_id, None);
    assert_eq!(read.preceding_sibling_id, None);
}

#[test]
fn channel_update_bulk_parses() {
    let frame: Envelope =
        serde_json::from_value(read("gateway", "channel_update_bulk.json")).expect("envelope");
    let event =
        GatewayEvent::from_dispatch(frame.t.as_deref().expect("t"), frame.d.clone().expect("d"))
            .expect("typed");
    let GatewayEvent::ChannelUpdateBulk { channels } = event else {
        panic!("not CHANNEL_UPDATE_BULK: {event:?}");
    };
    let ids: Vec<Snowflake> = channels.iter().map(|channel| channel.id).collect();
    assert_eq!(ids, [RULES, GENERAL, LOUNGE]);
    assert_eq!(channels[0].position, Some(1));
    assert_eq!(channels[1].parent_id, Some(CATEGORY));
    assert_eq!(channels[2].parent_id, None);
    assert_eq!(channels[1].permission_overwrites.len(), 1);

    // An entry that does not parse costs that entry, not the reorder.
    let mut d = frame.d.expect("d");
    d["channels"][0]["type"] = json!("text");
    let GatewayEvent::ChannelUpdateBulk { channels } =
        GatewayEvent::from_dispatch("CHANNEL_UPDATE_BULK", d).expect("typed")
    else {
        panic!("not CHANNEL_UPDATE_BULK");
    };
    assert_eq!(channels.len(), 2);

    // No longer listed as untyped.
    assert!(fluxer_proto::gateway::TYPED_DISPATCH_NAMES.contains(&"CHANNEL_UPDATE_BULK"));
    assert!(!fluxer_proto::gateway::UNTYPED_IN_FOUNDATION.contains(&"CHANNEL_UPDATE_BULK"));
}

#[test]
fn voice_fields_parse() {
    let frame = read("gateway", "channel_update_bulk.json");
    let lounge: Channel = serde_json::from_value(frame["d"]["channels"][2].clone()).expect("voice");
    assert_eq!(lounge.rtc_region.as_deref(), Some("montreal"));
    assert_eq!(lounge.voice_connection_limit, Some(5));
    assert_eq!(lounge.bitrate, Some(64_000));

    // Absent or `null`: automatic region, no connection limit known; written back absent.
    let text: Channel = serde_json::from_value(
        json!({"id": "1", "type": 2, "rtc_region": null, "voice_connection_limit": null}),
    )
    .expect("nulls");
    assert_eq!(text.rtc_region, None);
    assert_eq!(text.voice_connection_limit, None);
    let written = to_json(&text);
    assert!(written.get("rtc_region").is_none());
    assert!(written.get("voice_connection_limit").is_none());

    // A value this client cannot hold costs the field, not the channel.
    let odd: Channel = serde_json::from_value(
        json!({"id": "1", "type": 2, "rtc_region": 7, "voice_connection_limit": -3}),
    )
    .expect("lenient");
    assert_eq!(odd.rtc_region, None);
    assert_eq!(odd.voice_connection_limit, None);

    // And the existing voice fixture's region is now read and written back.
    let voice: Channel = serde_json::from_value(rest("channel_voice.json")).expect("fixture");
    assert_eq!(voice.rtc_region.as_deref(), Some("montreal"));
    assert_eq!(to_json(&voice)["rtc_region"], "montreal");
}

#[test]
fn follower_stats_parse() {
    let stats: FollowerStats = serde_json::from_value(rest("follower_stats.json")).expect("stats");
    assert_eq!(
        stats,
        FollowerStats {
            channel_count: 3,
            guild_count: 2,
        }
    );
    assert_eq!(to_json(&stats), rest("follower_stats.json"));
    // `ChannelOverviewTab.tsx`: the confirm is skipped only when no channel follows it.
    let none: FollowerStats =
        serde_json::from_value(json!({"channel_count": 0, "guild_count": 0})).expect("zero");
    assert!(!none.has_followers());
    assert!(stats.has_followers());
}

/// Values any channel field might hold on a newer or misbehaving server.
fn arbitrary_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        any::<u64>().prop_map(Value::from),
        any::<f64>().prop_map(Value::from),
        ".{0,12}".prop_map(Value::from),
        Just(json!("1554245914976059392")),
        Just(json!("montreal")),
    ];
    leaf.prop_recursive(3, 16, 4, |inner| {
        prop_oneof![
            proptest::collection::vec(inner.clone(), 0..4).prop_map(Value::from),
            proptest::collection::btree_map(
                prop_oneof![
                    Just("id".to_owned()),
                    Just("type".to_owned()),
                    Just("allow".to_owned()),
                    Just("deny".to_owned()),
                    ".{0,6}".prop_map(String::from),
                ],
                inner,
                0..5,
            )
            .prop_map(|map| Value::Object(map.into_iter().collect())),
        ]
    })
}

const CHANNEL_FIELDS: [&str; 12] = [
    "id",
    "type",
    "name",
    "topic",
    "position",
    "parent_id",
    "bitrate",
    "user_limit",
    "voice_connection_limit",
    "rtc_region",
    "permission_overwrites",
    "url",
];

proptest! {
    #![proptest_config(ProptestConfig::with_cases(512))]

    #[test]
    fn arbitrary_channel_json_never_panics(
        values in proptest::collection::vec(arbitrary_json(), CHANNEL_FIELDS.len()),
        mask in any::<u16>(),
    ) {
        let mut channel = read("gateway", "channel_update_bulk.json")["d"]["channels"][2].clone();
        for (index, (key, value)) in CHANNEL_FIELDS.iter().zip(values).enumerate() {
            if mask & (1 << index) != 0 {
                channel[*key] = value;
            }
        }
        // Reading may fail (a channel without an id is not a channel), but never panics; what
        // reads is written back and reads again.
        if let Ok(parsed) = serde_json::from_value::<Channel>(channel.clone()) {
            let again: Channel = serde_json::from_value(to_json(&parsed)).expect("reads back");
            prop_assert_eq!(again.rtc_region, parsed.rtc_region);
            prop_assert_eq!(again.voice_connection_limit, parsed.voice_connection_limit);
        }
        // Nor does a bulk update made of it, nor any of the other answers.
        let _ = GatewayEvent::from_dispatch(
            "CHANNEL_UPDATE_BULK",
            json!({"channels": [channel.clone()]}),
        );
        let _ = GatewayEvent::from_dispatch("CHANNEL_UPDATE_BULK", channel.clone());
        let _ = serde_json::from_value::<FollowerStats>(channel.clone());
        let _ = serde_json::from_value::<ChannelPosition>(channel.clone());
        let _ = serde_json::from_value::<ChannelUpdateRequest>(channel);
    }
}
