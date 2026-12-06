//! Invites and guild membership (Daily use Task 2; spec §3.6, §5).

use std::path::PathBuf;

use fluxer_proto::errors::{self, ApiErrorBody};
use fluxer_proto::models::{
    ChannelInviteCreate, GuildCreateRequest, InviteMetadata, InviteResponse, InviteType,
    LeaveGroupQuery, LeaveGuildQuery, WellKnown,
};
use fluxer_proto::{ChannelType, Snowflake, Timestamp};
use proptest::prelude::*;
use serde_json::{Value, json};

fn rest(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/rest")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).expect("fixture")).expect("json")
}

#[test]
fn invite_guild_and_group_dm_parse() {
    let guild: InviteResponse = serde_json::from_value(rest("invite_guild.json")).unwrap();
    assert_eq!(guild.code, "forked");
    assert_eq!(guild.r#type, InviteType::Guild);
    let partial = guild.guild.as_ref().expect("guild");
    assert_eq!(partial.id, Snowflake(1_533_494_601_170_563_073));
    assert_eq!(partial.name, "Forked");
    assert_eq!(partial.splash.as_deref(), Some("7c2e9a4b1d3f5086"));
    assert!(partial.features.iter().any(|f| f == "INVITE_SPLASH"));
    assert!(!partial.visits_enabled);
    assert_eq!(guild.channel.name.as_deref(), Some("general"));
    assert_eq!(guild.channel.r#type, ChannelType::GuildText);
    assert_eq!(guild.member_count, 12);
    assert_eq!(guild.presence_count, Some(4));
    assert_eq!(
        guild.inviter.as_ref().map(|u| u.username.as_str()),
        Some("charlie")
    );
    assert!(guild.expires_at.is_some());
    assert!(!guild.temporary);

    let group: InviteResponse = serde_json::from_value(rest("invite_group_dm.json")).unwrap();
    assert_eq!(group.r#type, InviteType::GroupDm);
    assert!(group.guild.is_none());
    assert_eq!(group.presence_count, None);
    assert_eq!(group.channel.r#type, ChannelType::GroupDm);
    assert_eq!(group.channel.name.as_deref(), Some("Weekend plans"));
    assert_eq!(
        group
            .channel
            .recipients
            .iter()
            .map(|r| r.username.as_str())
            .collect::<Vec<_>>(),
        ["charlie", "ada"]
    );
    assert_eq!(group.expires_at, None);
    // `expires_at` is always sent, `null` for an invite that never expires.
    assert_eq!(
        serde_json::to_value(&group).unwrap()["expires_at"],
        Value::Null
    );

    // The embed splash (#632): `null` here; with one, its hash and size; an unreadable size
    // costs only itself.
    assert_eq!(partial.embed_splash, None);
    let mut splashed = rest("invite_guild.json");
    splashed["guild"]["embed_splash"] = json!("0a1b2c3d4e5f6a7b");
    splashed["guild"]["embed_splash_width"] = json!(1920);
    splashed["guild"]["embed_splash_height"] = json!("tall");
    let splashed: InviteResponse = serde_json::from_value(splashed).unwrap();
    let splashed = splashed.guild.unwrap();
    assert_eq!(splashed.embed_splash.as_deref(), Some("0a1b2c3d4e5f6a7b"));
    assert_eq!(splashed.embed_splash_width, Some(1920));
    assert_eq!(splashed.embed_splash_height, None);

    // `visits_enabled` comes with the guild visits experiment only.
    let mut visits = rest("invite_guild.json");
    visits["guild"]["visits_enabled"] = json!(true);
    let visits: InviteResponse = serde_json::from_value(visits).unwrap();
    assert!(visits.guild.unwrap().visits_enabled);

    // An unknown invite is the API's 404 body.
    let unknown: ApiErrorBody = serde_json::from_value(rest("invite_unknown.json")).unwrap();
    assert!(unknown.has_code(errors::UNKNOWN_INVITE));
}

#[test]
fn invite_unknown_type_kept() {
    let mut value = rest("invite_guild.json");
    value["type"] = json!(7);
    let invite: InviteResponse = serde_json::from_value(value).unwrap();
    assert_eq!(invite.r#type, InviteType::Unknown(7));
    assert_eq!(serde_json::to_value(&invite).unwrap()["type"], 7);
    // A guild the client cannot read costs the guild, not the invite.
    let mut value = rest("invite_guild.json");
    value["guild"] = json!({"id": 3});
    let invite: InviteResponse = serde_json::from_value(value).unwrap();
    assert!(invite.guild.is_none());
    // So does an unreadable inviter.
    let mut value = rest("invite_guild.json");
    value["inviter"] = json!("nobody");
    let invite: InviteResponse = serde_json::from_value(value).unwrap();
    assert!(invite.inviter.is_none());
}

#[test]
fn invite_metadata_parse() {
    let created: InviteMetadata = serde_json::from_value(rest("invite_metadata.json")).unwrap();
    assert_eq!(created.invite.code, "Xk3mQ9aB");
    assert_eq!(created.uses, 0);
    assert_eq!(created.max_uses, 0);
    assert_eq!(created.max_age, Some(604_800));
    assert_eq!(
        created.created_at,
        "2026-11-14T09:30:00.000Z".parse::<Timestamp>().unwrap()
    );
    // A group DM invite has no `max_age` (`mapInviteToGroupDmInviteMetadataResponse`).
    let mut group = rest("invite_group_dm.json");
    group["created_at"] = json!("2026-11-14T09:30:00.000Z");
    group["uses"] = json!(1);
    group["max_uses"] = json!(0);
    let group: InviteMetadata = serde_json::from_value(group).unwrap();
    assert_eq!(group.max_age, None);
    assert_eq!(group.invite.r#type, InviteType::GroupDm);

    // `POST /channels/{id}/invites`: the body the invite modal sends when it opens.
    assert_eq!(
        serde_json::to_value(ChannelInviteCreate::default()).unwrap(),
        json!({"max_age": 604_800, "max_uses": 0, "temporary": false})
    );
    assert_eq!(
        serde_json::to_value(ChannelInviteCreate {
            max_age: 0,
            max_uses: 5,
            temporary: true,
            unique: true,
        })
        .unwrap(),
        json!({"max_age": 0, "max_uses": 5, "temporary": true, "unique": true})
    );
}

#[test]
fn guild_create_body() {
    assert_eq!(
        serde_json::to_value(GuildCreateRequest {
            name: "Board games".to_owned(),
            icon: None,
            template: None,
        })
        .unwrap(),
        json!({"name": "Board games"})
    );
    assert_eq!(
        serde_json::to_value(GuildCreateRequest {
            name: "Board games".to_owned(),
            icon: Some("data:image/png;base64,AA==".to_owned()),
            template: None,
        })
        .unwrap(),
        json!({"name": "Board games", "icon": "data:image/png;base64,AA=="})
    );
    // The answer is a full guild; the client opens its system channel.
    let guild: fluxer_proto::Guild = serde_json::from_value(rest("guild_create.json")).unwrap();
    assert_eq!(
        guild.system_channel_id,
        Some(Snowflake(1_570_000_000_000_000_003))
    );

    // Leaving: the flags travel only when true.
    let query = |value: &dyn erased::Query| value.encode();
    assert_eq!(query(&LeaveGuildQuery::default()), "");
    assert_eq!(
        query(&LeaveGuildQuery {
            delete_messages: true
        }),
        "delete_messages=true"
    );
    assert_eq!(query(&LeaveGroupQuery::default()), "");
    assert_eq!(
        query(&LeaveGroupQuery {
            silent: true,
            delete_messages: false
        }),
        "silent=true"
    );
    assert_eq!(
        query(&LeaveGroupQuery {
            silent: true,
            delete_messages: true
        }),
        "delete_messages=true&silent=true"
    );
}

#[test]
fn well_known_invite_endpoint() {
    let doc: WellKnown = serde_json::from_value(rest("well_known.json")).unwrap();
    assert_eq!(
        doc.endpoints.invite.as_deref(),
        Some("https://fluxer.forked.io/invite")
    );
    // An instance that does not send it still loads.
    let mut value = rest("well_known.json");
    value["endpoints"].as_object_mut().unwrap().remove("invite");
    let doc: WellKnown = serde_json::from_value(value).unwrap();
    assert_eq!(doc.endpoints.invite, None);
}

/// Query strings as `reqwest` writes them (`serde_urlencoded`), without the dependency: the
/// structs serialise to a flat JSON object of booleans (keys come out sorted).
mod erased {
    pub trait Query {
        fn encode(&self) -> String;
    }

    impl<T: serde::Serialize> Query for T {
        fn encode(&self) -> String {
            let value = serde_json::to_value(self).unwrap();
            value
                .as_object()
                .unwrap()
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join("&")
        }
    }
}

fn arbitrary_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        any::<i64>().prop_map(Value::from),
        any::<f64>().prop_map(Value::from),
        ".{0,12}".prop_map(Value::from),
        "[0-9]{1,20}".prop_map(Value::from),
    ];
    leaf.prop_recursive(4, 48, 6, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::from),
            prop::collection::btree_map(
                prop_oneof![
                    Just("code".to_owned()),
                    Just("type".to_owned()),
                    Just("guild".to_owned()),
                    Just("channel".to_owned()),
                    Just("inviter".to_owned()),
                    Just("id".to_owned()),
                    Just("name".to_owned()),
                    Just("features".to_owned()),
                    Just("member_count".to_owned()),
                    Just("presence_count".to_owned()),
                    Just("expires_at".to_owned()),
                    Just("recipients".to_owned()),
                    "[a-z_]{1,10}",
                ],
                inner,
                0..6,
            )
            .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

proptest! {
    /// Review Focus 7: an invite answer of any shape is an invite or an error, never a panic.
    #[test]
    fn arbitrary_invite_json_never_panics(value in arbitrary_json(), base in any::<bool>()) {
        let value = if base {
            // Mutate a real answer so the parser gets past `code` and `channel`.
            let mut invite = rest("invite_guild.json");
            if let (Some(object), Value::Object(extra)) = (invite.as_object_mut(), &value) {
                for (key, entry) in extra {
                    object.insert(key.clone(), entry.clone());
                }
            }
            invite
        } else {
            value
        };
        if let Ok(invite) = serde_json::from_value::<InviteResponse>(value.clone()) {
            let written = serde_json::to_value(&invite).unwrap();
            prop_assert!(serde_json::from_value::<InviteResponse>(written).is_ok());
        }
        let _ = serde_json::from_value::<InviteMetadata>(value);
    }
}
