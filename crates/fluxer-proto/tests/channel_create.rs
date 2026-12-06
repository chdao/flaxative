//! `POST /guilds/{id}/channels` (#663): the body the create-channel and create-category
//! modals send, as the original's `createChannel` and `CategoryCreateModal.tsx` write it.

use fluxer_proto::models::GuildChannelCreate;
use fluxer_proto::{ChannelType, Snowflake};
use serde_json::json;

const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);

#[test]
fn text_channel_sends_every_field_with_nulls() {
    let request = GuildChannelCreate::channel(
        ChannelType::GuildText,
        "New Channel".to_owned(),
        Some("https://ignored.example".to_owned()),
        Some(LOBBY),
    );
    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        json!({
            "name": "New Channel",
            "url": null,
            "type": 0,
            "parent_id": "1554245919271026688",
            "bitrate": null,
            "user_limit": null,
            "voice_connection_limit": null,
        })
    );
}

#[test]
fn voice_channel_gets_the_voice_defaults() {
    let request =
        GuildChannelCreate::channel(ChannelType::GuildVoice, "Hangout".to_owned(), None, None);
    assert_eq!(
        serde_json::to_value(&request).unwrap(),
        json!({
            "name": "Hangout",
            "url": null,
            "type": 2,
            "parent_id": null,
            "bitrate": 64000,
            "user_limit": 0,
            "voice_connection_limit": 5,
        })
    );
}

#[test]
fn link_channel_carries_its_url() {
    let request = GuildChannelCreate::channel(
        ChannelType::GuildLink,
        "Docs".to_owned(),
        Some("https://example.com".to_owned()),
        None,
    );
    let body = serde_json::to_value(&request).unwrap();
    assert_eq!(body["type"], 998);
    assert_eq!(body["url"], "https://example.com");
    assert_eq!(body["bitrate"], serde_json::Value::Null);
}

#[test]
fn category_is_a_top_level_channel_of_type_4() {
    let body = serde_json::to_value(GuildChannelCreate::category("Games".to_owned())).unwrap();
    assert_eq!(body["type"], 4);
    assert_eq!(body["name"], "Games");
    assert_eq!(body["parent_id"], serde_json::Value::Null);
    assert_eq!(body["url"], serde_json::Value::Null);
}

#[test]
fn reads_back_what_it_writes() {
    let request = GuildChannelCreate::channel(
        ChannelType::GuildForum,
        "ideas".to_owned(),
        None,
        Some(LOBBY),
    );
    let back: GuildChannelCreate =
        serde_json::from_value(serde_json::to_value(&request).unwrap()).unwrap();
    assert_eq!(back, request);
}

/// "Duplicate channel" (`ChannelCreateModalUtils.ts` `duplicateChannel`) sends the source's
/// overrides; the create modals send none and leave the key out
/// (`ChannelRequestSchemas.ts:96-99`, `permission_overwrites` optional).
#[test]
fn duplicate_carries_the_source_overrides() {
    use fluxer_proto::Permissions;
    use fluxer_proto::models::PermissionOverwrite;

    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../fixtures/rest/channel_create_duplicate.json"
    ))
    .unwrap();
    let request = GuildChannelCreate {
        permission_overwrites: vec![
            PermissionOverwrite {
                id: Snowflake(1_533_494_601_170_563_073),
                kind: 0,
                allow: Permissions::empty(),
                deny: Permissions::SEND_MESSAGES,
            },
            PermissionOverwrite {
                id: Snowflake(1_533_504_967_690_694_662),
                kind: 1,
                allow: Permissions::SEND_MESSAGES,
                deny: Permissions::empty(),
            },
        ],
        ..GuildChannelCreate::channel(
            ChannelType::GuildText,
            "general-copy".to_owned(),
            None,
            Some(LOBBY),
        )
    };
    assert_eq!(serde_json::to_value(&request).unwrap(), fixture);
    let back: GuildChannelCreate = serde_json::from_value(fixture).unwrap();
    assert_eq!(back, request);
    let plain = GuildChannelCreate::category("Games".to_owned());
    assert!(plain.permission_overwrites.is_empty());
    assert!(
        serde_json::to_value(&plain)
            .unwrap()
            .get("permission_overwrites")
            .is_none()
    );
}
