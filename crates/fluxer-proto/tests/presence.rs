//! Custom status, the user's own status settings and the status `PATCH` (spec §3.3, §5).

use std::path::PathBuf;

use fluxer_proto::gateway::{
    Envelope, GatewayEvent, GuildMemberListUpdate, MemberListPresence, PresenceUpdate,
};
use fluxer_proto::models::{CustomStatus, Presence, UserSettings, UserSettingsPatch};
use fluxer_proto::{Snowflake, Timestamp, UserStatus};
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

fn sf(id: &str) -> Snowflake {
    id.parse().expect("snowflake")
}

fn ts(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

fn heads_down() -> CustomStatus {
    CustomStatus {
        text: Some("heads down".to_owned()),
        expires_at: Some(ts("2026-11-15T18:00:00.000Z")),
        emoji_id: Some(sf("1554245950000000001")),
        emoji_name: Some("blobfocus".to_owned()),
        emoji_animated: true,
    }
}

#[test]
fn custom_status_shapes_and_garbage_is_none() {
    // The full response shape, in a PRESENCE_UPDATE.
    let frame: Envelope =
        serde_json::from_value(fixture("gateway", "presence_update_custom_status.json"))
            .expect("envelope");
    let GatewayEvent::PresenceUpdate(presence) =
        GatewayEvent::from_dispatch(&frame.t.expect("t"), frame.d.clone().expect("d"))
            .expect("dispatch")
    else {
        panic!("PRESENCE_UPDATE")
    };
    assert_eq!(presence.custom_status, Some(heads_down()));
    assert_eq!(
        serde_json::to_value(&presence.custom_status).expect("json"),
        frame.d.expect("d")["custom_status"],
        "written back as read"
    );

    // Text only, with the other members null or absent (the existing presence fixture).
    let frame: Envelope =
        serde_json::from_value(fixture("gateway", "presence_update.json")).expect("envelope");
    let presence: Presence = serde_json::from_value(frame.d.expect("d")).expect("presence");
    assert_eq!(
        presence.custom_status,
        Some(CustomStatus {
            text: Some("heads down".to_owned()),
            ..CustomStatus::default()
        })
    );
    // A Unicode emoji alone.
    let emoji: CustomStatus =
        serde_json::from_value(json!({"emoji_name": "🍜"})).expect("custom status");
    assert_eq!(emoji.emoji_name.as_deref(), Some("🍜"));
    assert_eq!(emoji.text, None);
    assert_eq!(
        serde_json::to_value(&emoji).expect("json"),
        json!({"emoji_name": "🍜"}),
        "unset members are left out, as the original's API payload does"
    );

    // Garbage reads as no custom status, never as an error, wherever it appears.
    let user = json!({"id": "1554240000000000002", "username": "ada", "discriminator": "0000"});
    for garbage in [
        json!("busy"),
        json!(42),
        json!([]),
        json!({}),
        json!({"text": "   "}),
        json!({"text": 7, "emoji_name": false}),
        json!({"text": null, "expires_at": null, "emoji_id": null, "emoji_name": null}),
    ] {
        let presence: Presence = serde_json::from_value(json!({
            "user": user, "status": "online", "custom_status": garbage
        }))
        .unwrap_or_else(|e| panic!("{garbage}: {e}"));
        assert_eq!(presence.custom_status, None, "{garbage}");
        let row: MemberListPresence = serde_json::from_value(json!({
            "status": "online", "custom_status": garbage
        }))
        .unwrap_or_else(|e| panic!("{garbage}: {e}"));
        assert_eq!(row.custom_status, None, "{garbage}");
        let op3: PresenceUpdate = serde_json::from_value(json!({
            "status": "online", "afk": false, "mobile": false, "custom_status": garbage
        }))
        .unwrap_or_else(|e| panic!("{garbage}: {e}"));
        assert_eq!(op3.custom_status, None, "{garbage}");
    }
    // A bad member costs that member only; text is trimmed as the original normalises it.
    let partial: Presence = serde_json::from_value(json!({
        "user": user,
        "custom_status": {"text": "  lunch  ", "expires_at": "tomorrow", "emoji_id": "x",
            "emoji_name": "🍜", "emoji_animated": "yes"}
    }))
    .expect("presence");
    assert_eq!(
        partial.custom_status,
        Some(CustomStatus {
            text: Some("lunch".to_owned()),
            emoji_name: Some("🍜".to_owned()),
            ..CustomStatus::default()
        })
    );

    // Member-list rows carry it typed too.
    let mut list = fixture("gateway", "guild_member_list_update.json");
    let presence = list["d"]["ops"][0]["items"]
        .as_array_mut()
        .expect("items")
        .iter_mut()
        .find_map(|item| item.get_mut("member"))
        .expect("a member row")
        .get_mut("presence")
        .expect("with a presence");
    presence["custom_status"] = json!({"text": "on call", "emoji_animated": false});
    let list: GuildMemberListUpdate = serde_json::from_value(list["d"].clone()).expect("list");
    let typed = serde_json::to_value(&list).expect("json");
    assert!(
        typed
            .to_string()
            .contains(r#""custom_status":{"text":"on call"}"#),
        "{typed}"
    );

    // Op 3 sends the whole object, and `null` when there is none.
    let op3 = PresenceUpdate {
        status: UserStatus::Dnd,
        afk: false,
        mobile: false,
        custom_status: Some(heads_down()),
        activities: None,
    };
    assert_eq!(
        serde_json::to_value(&op3).expect("json"),
        json!({"status": "dnd", "afk": false, "mobile": false, "custom_status": {
            "text": "heads down",
            "expires_at": "2026-11-15T18:00:00.000Z",
            "emoji_id": "1554245950000000001",
            "emoji_name": "blobfocus",
            "emoji_animated": true
        }})
    );
}

#[test]
fn user_settings_accessor_defaults() {
    let settings: UserSettings =
        serde_json::from_value(fixture("rest", "user_settings_status.json")).expect("settings");
    assert_eq!(settings.status(), UserStatus::Dnd);
    assert_eq!(
        settings.status_resets_at(),
        Some(ts("2026-11-14T19:00:00.000Z"))
    );
    assert_eq!(settings.status_resets_to(), Some(UserStatus::Online));
    assert_eq!(settings.custom_status(), Some(heads_down()));
    assert_eq!(settings.afk_timeout(), 300);
    assert_eq!(settings.trusted_domains(), ["example.com", "*.forked.io"]);
    assert!(settings.default_hide_muted_channels());
    assert!(settings.developer_mode());

    // The server's defaults when missing or unreadable.
    for odd in [
        json!({}),
        json!(null),
        json!({"status": 3, "status_resets_at": "later", "status_resets_to": 1,
            "custom_status": "x", "afk_timeout": "ten", "trusted_domains": "example.com",
            "default_hide_muted_channels": "yes", "developer_mode": 1}),
    ] {
        let settings: UserSettings = serde_json::from_value(odd.clone()).expect("settings");
        assert_eq!(settings.status(), UserStatus::Online, "{odd}");
        assert_eq!(settings.status_resets_at(), None);
        assert_eq!(settings.status_resets_to(), None);
        assert_eq!(settings.custom_status(), None);
        assert_eq!(settings.afk_timeout(), 600);
        assert!(settings.trusted_domains().is_empty());
        assert!(!settings.default_hide_muted_channels());
        assert!(!settings.developer_mode());
    }

    // afk_timeout is clamped to the server's 60–600 s.
    for (wire, seconds) in [(10, 60), (60, 60), (599, 599), (10_000, 600), (-5, 60)] {
        let settings: UserSettings =
            serde_json::from_value(json!({"afk_timeout": wire})).expect("settings");
        assert_eq!(settings.afk_timeout(), seconds, "{wire}");
    }
    // Non-string trusted domains are skipped.
    let settings: UserSettings =
        serde_json::from_value(json!({"trusted_domains": ["a.example", 3, null, "*"]}))
            .expect("settings");
    assert_eq!(settings.trusted_domains(), ["a.example", "*"]);
}

#[test]
fn status_patch_nullable_fields() {
    // Setting a status without an expiry clears the reset (StatusExpiry.ts:109-139).
    let forever = UserSettingsPatch {
        status: Some(UserStatus::Idle),
        status_resets_at: Some(None),
        status_resets_to: Some(None),
        ..UserSettingsPatch::default()
    };
    assert_eq!(
        serde_json::to_value(&forever).expect("json"),
        json!({"status": "idle", "status_resets_at": null, "status_resets_to": null})
    );
    let timed = UserSettingsPatch {
        status: Some(UserStatus::Dnd),
        status_resets_at: Some(Some(ts("2026-11-14T19:00:00.000Z"))),
        status_resets_to: Some(Some(UserStatus::Online)),
        ..UserSettingsPatch::default()
    };
    let wire = serde_json::to_value(&timed).expect("json");
    assert_eq!(
        wire,
        json!({"status": "dnd", "status_resets_at": "2026-11-14T19:00:00.000Z",
            "status_resets_to": "online"})
    );
    assert_eq!(
        serde_json::from_value::<UserSettingsPatch>(wire).expect("patch"),
        timed
    );

    // Custom status: the object, or null to clear; untouched fields stay off the wire.
    let set = UserSettingsPatch {
        custom_status: Some(Some(CustomStatus {
            text: Some("lunch".to_owned()),
            expires_at: Some(ts("2026-11-15T18:00:00.000Z")),
            emoji_name: Some("🍜".to_owned()),
            ..CustomStatus::default()
        })),
        ..UserSettingsPatch::default()
    };
    assert_eq!(
        serde_json::to_value(&set).expect("json"),
        json!({"custom_status": {"text": "lunch", "expires_at": "2026-11-15T18:00:00.000Z",
            "emoji_name": "🍜"}})
    );
    let clear = UserSettingsPatch {
        custom_status: Some(None),
        ..UserSettingsPatch::default()
    };
    assert_eq!(
        serde_json::to_value(&clear).expect("json"),
        json!({"custom_status": null})
    );
    assert_eq!(
        serde_json::from_value::<UserSettingsPatch>(json!({"custom_status": null})).expect("patch"),
        clear
    );

    let other = UserSettingsPatch {
        trusted_domains: Some(vec!["example.com".to_owned()]),
        default_hide_muted_channels: Some(true),
        ..UserSettingsPatch::default()
    };
    assert_eq!(
        serde_json::to_value(&other).expect("json"),
        json!({"trusted_domains": ["example.com"], "default_hide_muted_channels": true})
    );
    assert_eq!(
        serde_json::to_value(UserSettingsPatch::default()).expect("json"),
        json!({})
    );
}
