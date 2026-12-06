//! Notification settings (`UserGuildSettings`), `PASSIVE_UPDATES` and the voice user limit,
//! against the fixtures in `fixtures/rest` and `fixtures/gateway` (spec §3.4, §5).

use std::collections::BTreeMap;
use std::path::PathBuf;

use fluxer_proto::gateway::{Envelope, GatewayEvent, ReadyPayload};
use fluxer_proto::models::{
    Channel, ChannelOverride, MessageNotifications, MuteConfig, UserGuildSettings,
    UserGuildSettingsPatch,
};
use fluxer_proto::{Snowflake, Timestamp};
use proptest::prelude::*;
use serde_json::{Value, json};

fn fixture(dir: &str, name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(dir)
        .join(name);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn dispatch(name: &str) -> GatewayEvent {
    let frame: Envelope = serde_json::from_value(fixture("gateway", name)).expect("envelope");
    GatewayEvent::from_dispatch(&frame.t.expect("t"), frame.d.expect("d")).expect("dispatch")
}

fn sf(id: &str) -> Snowflake {
    id.parse().expect("snowflake")
}

fn ts(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

#[test]
fn ready_user_guild_settings_parse() {
    let mut ready = fixture("gateway", "ready.json");
    ready["d"]["user_guild_settings"] = json!([
        fixture("rest", "user_guild_settings.json"),
        fixture("rest", "user_guild_settings_me.json"),
        {"guild_id": true, "mobile_push": "no"},
        "not settings"
    ]);
    let ready: ReadyPayload = serde_json::from_value(ready["d"].clone()).expect("READY");
    assert_eq!(
        ready.user_guild_settings.len(),
        3,
        "only the string is dropped"
    );
    let guild = &ready.user_guild_settings[0];
    assert_eq!(guild.guild_id, Some(sf("1554245914976059392")));
    assert_eq!(
        guild.message_notifications,
        MessageNotifications::OnlyMentions
    );
    assert!(guild.muted && guild.mobile_push && guild.suppress_everyone);
    assert!(!guild.suppress_roles && !guild.hide_muted_channels);
    assert_eq!(guild.version, Some(7));
    let me = &ready.user_guild_settings[1];
    assert_eq!(me.guild_id, None, "the DM scope has no guild");
    assert!(me.channel_overrides[&sf("1554250000000000010")].muted);

    // Members of the wrong type read as the client defaults; the entry is kept.
    let odd = &ready.user_guild_settings[2];
    assert_eq!(odd.guild_id, None);
    assert_eq!(odd.message_notifications, MessageNotifications::AllMessages);
    assert!(
        odd.mobile_push,
        "mobile_push defaults to true (UserGuildSettings.ts:67-79)"
    );

    // Absent from READY reads as empty.
    let bare: ReadyPayload =
        serde_json::from_value(fixture("gateway", "ready.json")["d"].clone()).expect("READY");
    assert!(bare.user_guild_settings.is_empty());

    // And the dispatch carries the full object.
    let GatewayEvent::UserGuildSettingsUpdate(update) = dispatch("user_guild_settings_update.json")
    else {
        panic!("USER_GUILD_SETTINGS_UPDATE")
    };
    assert_eq!(&update, guild);
}

#[test]
fn channel_overrides_keyed_by_id() {
    let settings: UserGuildSettings =
        serde_json::from_value(fixture("rest", "user_guild_settings.json")).expect("settings");
    let keys: Vec<Snowflake> = settings.channel_overrides.keys().copied().collect();
    assert_eq!(
        keys,
        [
            sf("1554245919271026688"),
            sf("1554245923565993984"),
            sf("1554245923565993985")
        ]
    );
    let category = &settings.channel_overrides[&sf("1554245919271026688")];
    assert!(category.collapsed);
    assert_eq!(
        category.message_notifications,
        MessageNotifications::Inherit
    );
    let nothing = &settings.channel_overrides[&sf("1554245923565993984")];
    assert_eq!(
        nothing.message_notifications,
        MessageNotifications::NoMessages
    );
    assert!(nothing.muted);
    assert_eq!(
        nothing.mute_config, None,
        "an indefinite mute has no config"
    );
    let flagged = &settings.channel_overrides[&sf("1554245923565993985")];
    assert_eq!(
        flagged.unread_badges,
        Some(MessageNotifications::OnlyMentions)
    );
    assert_eq!(flagged.flags, Some(16_384));

    // Written back exactly as read, so a whole-map write loses nothing.
    assert_eq!(
        serde_json::to_value(&settings).expect("json"),
        fixture("rest", "user_guild_settings.json")
    );

    // `null` and an empty object are the same empty map, written back as the server writes it.
    let mut empty = fixture("rest", "user_guild_settings.json");
    empty["channel_overrides"] = Value::Null;
    let empty: UserGuildSettings = serde_json::from_value(empty).expect("settings");
    assert!(empty.channel_overrides.is_empty());
    assert_eq!(
        serde_json::to_value(&empty).expect("json")["channel_overrides"],
        Value::Null
    );

    // The client also accepts the overrides as a list with `channel_id` (UserGuildSettings.ts:55);
    // entries whose key is not an id, or whose body is not an override, are dropped.
    let listed: UserGuildSettings = serde_json::from_value(json!({
        "guild_id": "1554245914976059392",
        "channel_overrides": [
            {"channel_id": "1554245923565993984", "collapsed": true, "message_notifications": 3,
             "muted": false, "mute_config": null},
            {"collapsed": true},
            "nonsense"
        ]
    }))
    .expect("settings");
    assert_eq!(listed.channel_overrides.len(), 1);
    assert!(listed.channel_overrides[&sf("1554245923565993984")].collapsed);
    let keyed: UserGuildSettings = serde_json::from_value(json!({
        "guild_id": "1554245914976059392",
        "channel_overrides": {"not-an-id": {"muted": true}, "1554245923565993984": 7}
    }))
    .expect("settings");
    assert!(keyed.channel_overrides.is_empty());

    // The new-override default is the original's (UserGuildSettings.ts:80-87).
    assert_eq!(
        ChannelOverride::default(),
        ChannelOverride {
            collapsed: false,
            message_notifications: MessageNotifications::Inherit,
            muted: false,
            mute_config: None,
            unread_badges: None,
            flags: None,
        }
    );
}

#[test]
fn mute_config_null_and_ms() {
    let settings: UserGuildSettings =
        serde_json::from_value(fixture("rest", "user_guild_settings.json")).expect("settings");
    assert_eq!(
        settings.mute_config,
        Some(MuteConfig {
            end_time: Some(ts("2026-11-14T19:00:00.000Z")),
            selected_time_window: 3_600_000,
        }),
        "one hour, in milliseconds as the original sends it (spec §17 Q10)"
    );

    let me: UserGuildSettings =
        serde_json::from_value(fixture("rest", "user_guild_settings_me.json")).expect("settings");
    assert_eq!(me.mute_config, None);
    assert_eq!(
        me.channel_overrides[&sf("1554250000000000010")]
            .mute_config
            .map(|config| config.selected_time_window),
        Some(86_400_000)
    );

    // `end_time` null or unreadable is an indefinite mute; a missing window is 0.
    let config: MuteConfig =
        serde_json::from_value(json!({"end_time": null, "selected_time_window": 900_000}))
            .expect("config");
    assert_eq!(config.end_time, None);
    assert_eq!(
        serde_json::to_value(config).expect("json"),
        json!({"end_time": null, "selected_time_window": 900_000})
    );
    let odd: MuteConfig = serde_json::from_value(json!({"end_time": "soon"})).expect("config");
    assert_eq!(
        odd,
        MuteConfig {
            end_time: None,
            selected_time_window: 0
        }
    );
    // Three days in ms does not fit the response schema's seconds claim but fits an Int32.
    let three_days: MuteConfig =
        serde_json::from_value(json!({"end_time": null, "selected_time_window": 259_200_000}))
            .expect("config");
    assert_eq!(three_days.selected_time_window, 259_200_000);
}

#[test]
fn unknown_notification_level_kept() {
    for (wire, level) in [
        (-1, MessageNotifications::Null),
        (0, MessageNotifications::AllMessages),
        (1, MessageNotifications::OnlyMentions),
        (2, MessageNotifications::NoMessages),
        (3, MessageNotifications::Inherit),
        (9, MessageNotifications::Unknown(9)),
    ] {
        let read: MessageNotifications = serde_json::from_value(json!(wire)).expect("level");
        assert_eq!(read, level);
        assert_eq!(serde_json::to_value(level).expect("json"), json!(wire));
        assert_eq!(level.to_wire(), wire);
    }

    let settings: UserGuildSettings = serde_json::from_value(json!({
        "guild_id": "1554245914976059392",
        "message_notifications": 42,
        "channel_overrides": {"1554245923565993984": {"message_notifications": 5, "muted": false,
            "collapsed": false, "mute_config": null}}
    }))
    .expect("settings");
    assert_eq!(
        settings.message_notifications,
        MessageNotifications::Unknown(42)
    );
    assert_eq!(
        settings.channel_overrides[&sf("1554245923565993984")].message_notifications,
        MessageNotifications::Unknown(5)
    );
    assert_eq!(
        serde_json::to_value(&settings).expect("json")["message_notifications"],
        json!(42),
        "an unknown level is written back unchanged"
    );

    // Out of range or not a number: the field's default, never an error.
    let garbage: UserGuildSettings = serde_json::from_value(json!({
        "guild_id": "1554245914976059392",
        "message_notifications": 1000,
        "channel_overrides": {"1554245923565993984": {"message_notifications": "all"}}
    }))
    .expect("settings");
    assert_eq!(
        garbage.message_notifications,
        MessageNotifications::AllMessages
    );
    assert_eq!(
        garbage.channel_overrides[&sf("1554245923565993984")].message_notifications,
        MessageNotifications::Inherit
    );
}

#[test]
fn patch_serialises_full_override_map_or_null() {
    assert_eq!(
        serde_json::to_value(UserGuildSettingsPatch::default()).expect("json"),
        json!({}),
        "only the fields that are set go out"
    );
    assert_eq!(
        serde_json::to_value(UserGuildSettingsPatch {
            muted: Some(true),
            ..UserGuildSettingsPatch::default()
        })
        .expect("json"),
        json!({"muted": true})
    );

    let settings: UserGuildSettings =
        serde_json::from_value(fixture("rest", "user_guild_settings.json")).expect("settings");
    let mut overrides = settings.channel_overrides.clone();
    overrides.insert(sf("1554245927860961280"), ChannelOverride::default());
    let patch = UserGuildSettingsPatch {
        channel_overrides: Some(Some(overrides)),
        ..UserGuildSettingsPatch::default()
    };
    let wire = serde_json::to_value(&patch).expect("json");
    let mut expected = fixture("rest", "user_guild_settings.json")["channel_overrides"].clone();
    expected["1554245927860961280"] = json!({
        "collapsed": false,
        "message_notifications": 3,
        "muted": false,
        "mute_config": null,
        "unread_badges": null
    });
    assert_eq!(
        wire,
        json!({"channel_overrides": expected}),
        "the whole map, the other overrides untouched"
    );

    let cleared = UserGuildSettingsPatch {
        channel_overrides: Some(None),
        mute_config: Some(None),
        ..UserGuildSettingsPatch::default()
    };
    assert_eq!(
        serde_json::to_value(&cleared).expect("json"),
        json!({"channel_overrides": null, "mute_config": null})
    );

    let full = UserGuildSettingsPatch {
        message_notifications: Some(MessageNotifications::OnlyMentions),
        muted: Some(true),
        mute_config: Some(Some(MuteConfig {
            end_time: Some(ts("2026-11-14T19:00:00.000Z")),
            selected_time_window: 3_600_000,
        })),
        mobile_push: Some(false),
        suppress_everyone: Some(true),
        suppress_roles: Some(true),
        hide_muted_channels: Some(true),
        channel_overrides: Some(Some(BTreeMap::new())),
    };
    let wire = serde_json::to_value(&full).expect("json");
    assert_eq!(
        wire,
        json!({
            "message_notifications": 1,
            "muted": true,
            "mute_config": {"end_time": "2026-11-14T19:00:00.000Z", "selected_time_window": 3_600_000},
            "mobile_push": false,
            "suppress_everyone": true,
            "suppress_roles": true,
            "hide_muted_channels": true,
            "channel_overrides": {}
        })
    );
    assert_eq!(
        serde_json::from_value::<UserGuildSettingsPatch>(wire).expect("patch"),
        full
    );
}

#[test]
fn passive_updates_parse() {
    let GatewayEvent::PassiveUpdates(update) = dispatch("passive_updates.json") else {
        panic!("PASSIVE_UPDATES")
    };
    assert_eq!(update.guild_id, sf("1554245914976059392"));
    assert_eq!(
        update.channels,
        BTreeMap::from([
            (sf("1554245923565993984"), sf("1554260000000000100")),
            (sf("1554245923565993985"), sf("1554260000000000101")),
        ])
    );
    assert_eq!(update.voice_states.len(), 2);
    assert_eq!(
        update.voice_states[0].channel_id,
        Some(sf("1554245927860961280"))
    );
    assert_eq!(
        update.voice_states[1].channel_id, None,
        "a connection that left"
    );

    // `voice_states` is left out when nothing changed; bad entries cost only themselves.
    let terse = GatewayEvent::from_dispatch(
        "PASSIVE_UPDATES",
        json!({
            "guild_id": "1554245914976059392",
            "channels": {"1554245923565993984": "1554260000000000100", "x": "1", "1": 2},
        }),
    )
    .expect("dispatch");
    let GatewayEvent::PassiveUpdates(terse) = terse else {
        panic!("PASSIVE_UPDATES")
    };
    assert_eq!(terse.channels.len(), 1);
    assert!(terse.voice_states.is_empty());
}

#[test]
fn channel_user_limit() {
    let mut voice = fixture("rest", "channel_voice.json");
    voice["user_limit"] = json!(5);
    let channel: Channel = serde_json::from_value(voice.clone()).expect("channel");
    assert_eq!(channel.user_limit, Some(5));
    assert_eq!(
        serde_json::to_value(&channel).expect("json")["user_limit"],
        json!(5)
    );

    for none in [
        json!(null),
        json!(0),
        json!(-3),
        json!(70_000),
        json!("ten"),
    ] {
        voice["user_limit"] = none.clone();
        let channel: Channel = serde_json::from_value(voice.clone()).expect("channel");
        assert_eq!(channel.user_limit, None, "{none} is no limit");
    }
    let text: Channel =
        serde_json::from_value(fixture("rest", "channel_text.json")).expect("channel");
    assert_eq!(text.user_limit, None);
}

fn arbitrary_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(|n| json!(n)),
        any::<f64>().prop_map(|n| json!(n)),
        "[0-9]{1,20}".prop_map(Value::String),
        ".{0,8}".prop_map(Value::String),
    ];
    leaf.prop_recursive(3, 24, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::Array),
            prop::collection::btree_map(
                prop_oneof![
                    Just("guild_id".to_owned()),
                    Just("message_notifications".to_owned()),
                    Just("muted".to_owned()),
                    Just("mute_config".to_owned()),
                    Just("end_time".to_owned()),
                    Just("selected_time_window".to_owned()),
                    Just("channel_overrides".to_owned()),
                    Just("channel_id".to_owned()),
                    Just("version".to_owned()),
                    "[0-9]{1,20}",
                ],
                inner,
                0..6
            )
            .prop_map(|map| Value::Object(map.into_iter().collect())),
        ]
    })
}

proptest! {
    #[test]
    fn arbitrary_guild_settings_json_never_panics(value in arbitrary_json()) {
        // Whatever the server sends, reading it returns (Ok or Err) and never panics; what
        // reads also writes and reads back to the same value.
        if let Ok(settings) = serde_json::from_value::<UserGuildSettings>(value.clone()) {
            let again: UserGuildSettings =
                serde_json::from_value(serde_json::to_value(&settings).expect("json"))
                    .expect("what was read reads back");
            prop_assert_eq!(again, settings);
        }
        let _ = GatewayEvent::from_dispatch("USER_GUILD_SETTINGS_UPDATE", value.clone());
        let _ = GatewayEvent::from_dispatch("PASSIVE_UPDATES", value.clone());
        let mut ready = json!({"session_id": "s", "guilds": [], "user": {
            "id": "1", "username": "u", "discriminator": "0000"}});
        ready["user_guild_settings"] = json!([value]);
        let _ = serde_json::from_value::<ReadyPayload>(ready);
    }
}
