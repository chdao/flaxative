//! Community settings and roles (server administration, Task 1): the guild's admin fields,
//! the guild PATCH, delete and transfer bodies with the identity check's fields, the role
//! requests and `GUILD_ROLE_UPDATE_BULK`.
//!
//! Shapes: `S/guild/GuildResponseSchemas.ts`, `S/guild/GuildRequestSchemas.ts`,
//! `S/auth/AuthSchemas.ts` (`SudoVerificationSchema`), `C/GuildConstants.ts`.

use std::path::PathBuf;

use fluxer_proto::gateway::GatewayEvent;
use fluxer_proto::models::{
    Guild, GuildDeleteRequest, GuildUpdateRequest, MessageNotifications, MfaMethod,
    RoleCreateRequest, RolePosition, RoleUpdateRequest, Secret, SudoVerification,
    SystemChannelFlags, TransferOwnershipRequest, guild_features,
};
use fluxer_proto::{
    Envelope, ExplicitContentFilter, MfaLevel, Permissions, Snowflake, VerificationLevel,
};
use proptest::prelude::*;
use serde_json::{Value, json};

const FORKED: Snowflake = Snowflake(1_533_494_601_170_563_073);
const LOUNGE: Snowflake = Snowflake(1_533_494_601_422_221_316);
const GENERAL: Snowflake = Snowflake(1_533_494_601_355_112_451);
const MODERATORS: Snowflake = Snowflake(1_533_504_967_690_694_662);
const HELPERS: Snowflake = Snowflake(1_533_771_692_336_222_211);
const CHARLIE: Snowflake = Snowflake(1_533_771_692_336_222_210);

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

fn guild(value: Value) -> Guild {
    serde_json::from_value(value).expect("guild")
}

#[test]
fn guild_admin_fields_parse_and_default() {
    let admin = guild(fixture("rest", "guild_response_admin.json"));
    assert_eq!(admin.afk_channel_id, Some(LOUNGE));
    assert_eq!(admin.afk_timeout, 900);
    assert_eq!(admin.system_channel_id, Some(GENERAL));
    assert!(
        admin
            .system_channel_flags
            .contains(SystemChannelFlags::SUPPRESS_JOIN_NOTIFICATIONS)
    );
    assert_eq!(
        admin.default_message_notifications,
        MessageNotifications::OnlyMentions
    );
    assert_eq!(admin.verification_level, VerificationLevel::Medium);
    assert_eq!(admin.mfa_level, MfaLevel::Elevated);
    assert_eq!(
        admin.explicit_content_filter,
        ExplicitContentFilter::MembersWithoutRoles
    );
    assert_eq!(
        admin.splash.as_deref(),
        Some("3e8a1c5f7b9d2e4a6c8f0b1d3e5a7c9f")
    );
    assert!(admin.has_feature(guild_features::INVITES_DISABLED));
    assert!(!admin.has_feature(guild_features::TEXT_CHANNEL_FLEXIBLE_NAMES));

    // The same over the gateway.
    let GatewayEvent::GuildUpdate(updated) = dispatch("guild_update_admin.json") else {
        panic!("GUILD_UPDATE")
    };
    assert_eq!(updated.id, FORKED);
    assert_eq!(updated.afk_timeout, 1800);
    assert_eq!(
        updated.explicit_content_filter,
        ExplicitContentFilter::AllMembers
    );
    assert_eq!(
        updated.default_message_notifications,
        MessageNotifications::AllMessages
    );
    assert_eq!(updated.splash, None);

    // A guild without any of them (an old fixture, a partial payload) reads the defaults
    // the original's `Guild` model uses.
    let bare = guild(json!({"id": "1", "name": "g", "owner_id": "2"}));
    assert_eq!(bare.afk_channel_id, None);
    assert_eq!(bare.afk_timeout, 0);
    assert_eq!(bare.system_channel_flags, SystemChannelFlags::empty());
    assert_eq!(
        bare.default_message_notifications,
        MessageNotifications::AllMessages
    );
    assert_eq!(bare.verification_level, VerificationLevel::None);
    assert_eq!(bare.mfa_level, MfaLevel::None);
    assert_eq!(
        bare.explicit_content_filter,
        ExplicitContentFilter::Disabled
    );
    assert_eq!(bare.splash, None);

    // `null` everywhere reads the same defaults.
    let nulls = guild(json!({
        "id": "1", "name": "g", "owner_id": "2",
        "afk_channel_id": null, "afk_timeout": null, "system_channel_flags": null,
        "default_message_notifications": null, "verification_level": null,
        "mfa_level": null, "explicit_content_filter": null, "splash": null,
    }));
    assert_eq!(nulls, bare);
}

#[test]
fn unknown_levels_kept() {
    let odd = guild(json!({
        "id": "1", "name": "g", "owner_id": "2",
        "verification_level": 7, "mfa_level": 9, "explicit_content_filter": 4,
        "default_message_notifications": 5,
    }));
    assert_eq!(odd.verification_level, VerificationLevel::Unknown(7));
    assert_eq!(odd.mfa_level, MfaLevel::Unknown(9));
    assert_eq!(
        odd.explicit_content_filter,
        ExplicitContentFilter::Unknown(4)
    );
    assert_eq!(
        odd.default_message_notifications,
        MessageNotifications::Unknown(5)
    );
    let written = serde_json::to_value(&odd).unwrap();
    assert_eq!(written["verification_level"], 7);
    assert_eq!(written["mfa_level"], 9);
    assert_eq!(written["explicit_content_filter"], 4);
    assert_eq!(written["default_message_notifications"], 5);

    // A value that is not a level at all (a string, a negative, too large) reads as the
    // default instead of losing the guild.
    let garbage = guild(json!({
        "id": "1", "name": "g", "owner_id": "2",
        "verification_level": "high", "mfa_level": -1, "explicit_content_filter": 100_000,
        "afk_timeout": "soon", "system_channel_flags": [],
    }));
    assert_eq!(garbage.verification_level, VerificationLevel::None);
    assert_eq!(garbage.mfa_level, MfaLevel::None);
    assert_eq!(
        garbage.explicit_content_filter,
        ExplicitContentFilter::Disabled
    );
    assert_eq!(garbage.afk_timeout, 0);
    assert_eq!(garbage.system_channel_flags, SystemChannelFlags::empty());

    for (level, wire) in [
        (VerificationLevel::None, 0),
        (VerificationLevel::Low, 1),
        (VerificationLevel::Medium, 2),
        (VerificationLevel::High, 3),
    ] {
        assert_eq!(serde_json::to_value(level).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<VerificationLevel>(json!(wire)).unwrap(),
            level
        );
    }
    for (level, wire) in [(MfaLevel::None, 0), (MfaLevel::Elevated, 1)] {
        assert_eq!(serde_json::to_value(level).unwrap(), wire);
    }
    for (level, wire) in [
        (ExplicitContentFilter::Disabled, 0),
        (ExplicitContentFilter::MembersWithoutRoles, 1),
        (ExplicitContentFilter::AllMembers, 2),
    ] {
        assert_eq!(serde_json::to_value(level).unwrap(), wire);
    }
}

#[test]
fn system_channel_flags_keep_unknown_bits() {
    let admin = guild(fixture("rest", "guild_response_admin.json"));
    // 5 = SUPPRESS_JOIN_NOTIFICATIONS | an unknown bit 1 << 2.
    assert_eq!(admin.system_channel_flags.bits(), 5);
    assert_eq!(
        serde_json::to_value(&admin).unwrap()["system_channel_flags"],
        5
    );
    assert_eq!(SystemChannelFlags::SUPPRESS_JOIN_NOTIFICATIONS.bits(), 1);
    let cleared = admin.system_channel_flags - SystemChannelFlags::SUPPRESS_JOIN_NOTIFICATIONS;
    assert_eq!(serde_json::to_value(cleared).unwrap(), 4);
}

#[test]
fn guild_update_serialises_only_set_fields() {
    assert_eq!(
        serde_json::to_value(GuildUpdateRequest::default()).unwrap(),
        json!({})
    );
    let rename = GuildUpdateRequest {
        name: Some("Forked HQ".to_owned()),
        ..GuildUpdateRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&rename).unwrap(),
        json!({"name": "Forked HQ"})
    );

    // Every field the Overview and Moderation tabs change, as the fixture.
    let full = GuildUpdateRequest {
        name: Some("Forked HQ".to_owned()),
        icon: Some(None),
        banner: None,
        system_channel_id: Some(Some(GENERAL)),
        system_channel_flags: Some(SystemChannelFlags::SUPPRESS_JOIN_NOTIFICATIONS),
        afk_channel_id: Some(None),
        afk_timeout: Some(600),
        default_message_notifications: Some(MessageNotifications::OnlyMentions),
        verification_level: Some(VerificationLevel::High),
        mfa_level: Some(MfaLevel::Elevated),
        explicit_content_filter: Some(ExplicitContentFilter::AllMembers),
        features: Some(vec![
            guild_features::ANIMATED_BANNER.to_owned(),
            guild_features::BANNER.to_owned(),
            guild_features::HIDE_OWNER_CROWN.to_owned(),
            guild_features::INVITES_DISABLED.to_owned(),
            guild_features::TEXT_CHANNEL_FLEXIBLE_NAMES.to_owned(),
        ]),
        sudo: SudoVerification::totp(Secret::new("000000")),
        nameplate_flags: None,
        nameplate_flags_mask: None,
        message_retention_seconds: None,
    };
    assert_eq!(
        serde_json::to_value(&full).unwrap(),
        fixture("rest", "guild_update_request.json")
    );
    let read: GuildUpdateRequest =
        serde_json::from_value(fixture("rest", "guild_update_request.json")).unwrap();
    assert_eq!(read, full);
}

#[test]
fn guild_update_null_icon_and_absent_icon_differ() {
    let remove = GuildUpdateRequest {
        icon: Some(None),
        banner: Some(None),
        ..GuildUpdateRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&remove).unwrap(),
        json!({"icon": null, "banner": null})
    );
    let set = GuildUpdateRequest {
        icon: Some(Some("data:image/png;base64,AA==".to_owned())),
        ..GuildUpdateRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&set).unwrap(),
        json!({"icon": "data:image/png;base64,AA=="})
    );
    let unset_channels = GuildUpdateRequest {
        system_channel_id: Some(None),
        afk_channel_id: Some(Some(LOUNGE)),
        ..GuildUpdateRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&unset_channels).unwrap(),
        json!({"system_channel_id": null, "afk_channel_id": "1533494601422221316"})
    );
    // Read back, `null` and absent stay apart.
    let read: GuildUpdateRequest = serde_json::from_value(json!({"icon": null})).unwrap();
    assert_eq!(read.icon, Some(None));
    assert_eq!(read.banner, None);
}

#[test]
fn features_sent_whole() {
    let admin = guild(fixture("rest", "guild_response_admin.json"));
    assert_eq!(guild_features::TOGGLEABLE.len(), 7);
    for feature in [
        "INVITES_DISABLED",
        "TEXT_CHANNEL_FLEXIBLE_NAMES",
        "DETACHED_BANNER",
        "CLONE_EMOJI_ENABLED",
        "CLONE_STICKER_ENABLED",
        "HIDE_OWNER_CROWN",
        "VISITS_ENABLED",
    ] {
        assert!(guild_features::TOGGLEABLE.contains(&feature), "{feature}");
    }
    assert!(!guild_features::TOGGLEABLE.contains(&guild_features::BANNER));
    // Unknown names are kept as they came, so a whole-list write does not drop them.
    assert!(admin.has_feature("SOME_FUTURE_FEATURE"));
    let mut features = admin.features.clone();
    features.retain(|name| name != guild_features::INVITES_DISABLED);
    let body = serde_json::to_value(GuildUpdateRequest {
        features: Some(features),
        ..GuildUpdateRequest::default()
    })
    .unwrap();
    assert_eq!(
        body,
        json!({"features": [
            "ANIMATED_BANNER", "BANNER", "HIDE_OWNER_CROWN", "SOME_FUTURE_FEATURE"
        ]})
    );
    // An empty list is a list, not an absent key.
    let none = GuildUpdateRequest {
        features: Some(Vec::new()),
        ..GuildUpdateRequest::default()
    };
    assert_eq!(serde_json::to_value(none).unwrap(), json!({"features": []}));
}

#[test]
fn sudo_fields_flatten_and_skip_when_empty() {
    assert!(SudoVerification::default().is_empty());
    assert!(!SudoVerification::password(Secret::new("p")).is_empty());
    assert_eq!(
        serde_json::to_value(SudoVerification::default()).unwrap(),
        json!({})
    );
    assert_eq!(
        serde_json::to_value(SudoVerification::password(Secret::new("hunter2"))).unwrap(),
        json!({"password": "hunter2"})
    );
    assert_eq!(
        serde_json::to_value(SudoVerification::totp(Secret::new("123456"))).unwrap(),
        json!({"mfa_method": "totp", "mfa_code": "123456"})
    );
    assert_eq!(serde_json::to_value(MfaMethod::Totp).unwrap(), "totp");
    // Flattened into the guild PATCH, next to the changed field.
    let body = GuildUpdateRequest {
        mfa_level: Some(MfaLevel::Elevated),
        sudo: SudoVerification::password(Secret::new("hunter2")),
        ..GuildUpdateRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&body).unwrap(),
        json!({"mfa_level": 1, "password": "hunter2"})
    );
}

#[test]
fn secret_debug_prints_no_value() {
    let secret = Secret::new("hunter2");
    assert_eq!(format!("{secret:?}"), "…");
    assert_eq!(secret.expose(), "hunter2");
    let sudo = SudoVerification::totp(Secret::new("424242"));
    let body = GuildDeleteRequest { sudo: sudo.clone() };
    let transfer = TransferOwnershipRequest {
        new_owner_id: CHARLIE,
        sudo: SudoVerification::password(Secret::new("hunter2")),
    };
    let update = GuildUpdateRequest {
        sudo,
        ..GuildUpdateRequest::default()
    };
    for printed in [
        format!("{body:?}"),
        format!("{transfer:?}"),
        format!("{update:?}"),
        format!("{body:#?}"),
    ] {
        assert!(!printed.contains("424242"), "{printed}");
        assert!(!printed.contains("hunter2"), "{printed}");
    }
}

#[test]
fn transfer_and_delete_bodies_with_and_without_sudo() {
    // First try: no verification fields. Delete sends `{}`.
    assert_eq!(
        serde_json::to_value(GuildDeleteRequest::default()).unwrap(),
        json!({})
    );
    let transfer = TransferOwnershipRequest {
        new_owner_id: CHARLIE,
        sudo: SudoVerification::default(),
    };
    assert_eq!(
        serde_json::to_value(&transfer).unwrap(),
        fixture("rest", "transfer_ownership.json")
    );
    // Replayed after the identity check: the same body plus the fields.
    let delete = GuildDeleteRequest {
        sudo: SudoVerification::password(Secret::new("fixture-password-not-real")),
    };
    assert_eq!(
        serde_json::to_value(&delete).unwrap(),
        fixture("rest", "guild_delete_sudo.json")
    );
    let transfer = TransferOwnershipRequest {
        new_owner_id: CHARLIE,
        sudo: SudoVerification::totp(Secret::new("123456")),
    };
    assert_eq!(
        serde_json::to_value(&transfer).unwrap(),
        json!({
            "new_owner_id": "1533771692336222210",
            "mfa_method": "totp",
            "mfa_code": "123456",
        })
    );
    let read: TransferOwnershipRequest =
        serde_json::from_value(fixture("rest", "transfer_ownership.json")).unwrap();
    assert_eq!(read.new_owner_id, CHARLIE);
    assert!(read.sudo.is_empty());
}

#[test]
fn role_create_minimal_body() {
    // The client's "Create role" sends `{name: "New role"}` (`GuildRolesTab.tsx`).
    let create = RoleCreateRequest::named("New role".to_owned());
    assert_eq!(
        serde_json::to_value(&create).unwrap(),
        fixture("rest", "role_create.json")
    );
    // "Duplicate role": the copy's permissions travel, and the source role's icon.
    let duplicate = RoleCreateRequest {
        name: "Moderators copy".to_owned(),
        color: Some(3_447_003),
        permissions: Some(Permissions::KICK_MEMBERS | Permissions::BAN_MEMBERS),
        icon_source_role_id: Some(MODERATORS),
    };
    assert_eq!(
        serde_json::to_value(&duplicate).unwrap(),
        json!({
            "name": "Moderators copy",
            "color": 3_447_003,
            "permissions": "6",
            "icon_source_role_id": "1533504967690694662",
        })
    );
}

#[test]
fn role_update_only_set_fields_permissions_decimal_string() {
    assert_eq!(
        serde_json::to_value(RoleUpdateRequest::default()).unwrap(),
        json!({})
    );
    let hoist = RoleUpdateRequest {
        hoist: Some(false),
        ..RoleUpdateRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&hoist).unwrap(),
        json!({"hoist": false})
    );
    let all = RoleUpdateRequest {
        name: Some("Moderators".to_owned()),
        color: Some(15_844_367),
        permissions: Some(Permissions::from_bits_retain(1_099_511_635_974)),
        hoist: Some(true),
        mentionable: Some(false),
    };
    let body = serde_json::to_value(&all).unwrap();
    assert_eq!(body, fixture("rest", "role_update.json"));
    assert!(body["permissions"].is_string());
    // A permission above 2^53 survives as a string.
    let high = RoleUpdateRequest {
        permissions: Some(Permissions::VIEW_CHANNEL_MEMBERS | Permissions::UPDATE_RTC_REGION),
        ..RoleUpdateRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&high).unwrap(),
        json!({"permissions": ((1_u64 << 54) | (1_u64 << 53)).to_string()})
    );
}

#[test]
fn role_positions_body_is_array() {
    let order = vec![
        RolePosition {
            id: MODERATORS,
            position: 2,
        },
        RolePosition {
            id: HELPERS,
            position: 1,
        },
    ];
    assert_eq!(
        serde_json::to_value(&order).unwrap(),
        fixture("rest", "role_positions.json")
    );
    let read: Vec<RolePosition> =
        serde_json::from_value(fixture("rest", "role_positions.json")).unwrap();
    assert_eq!(read, order);
}

#[test]
fn guild_role_update_bulk_parses() {
    let GatewayEvent::GuildRoleUpdateBulk { guild_id, roles } =
        dispatch("guild_role_update_bulk.json")
    else {
        panic!("GUILD_ROLE_UPDATE_BULK")
    };
    assert_eq!(guild_id, FORKED);
    assert_eq!(roles.len(), 2);
    assert_eq!(roles[0].id, MODERATORS);
    assert_eq!(roles[0].position, 2);
    assert_eq!(roles[1].id, HELPERS);
    assert_eq!(roles[1].name, "Helpers");
    assert_eq!(roles[1].hoist_position, None);

    // A role that does not parse costs that role, not the event.
    let event = GatewayEvent::from_dispatch(
        "GUILD_ROLE_UPDATE_BULK",
        json!({"guild_id": "1", "roles": [{"id": "x"}, {"id": "3", "name": "r"}]}),
    )
    .expect("parses");
    let GatewayEvent::GuildRoleUpdateBulk { roles, .. } = event else {
        panic!("bulk")
    };
    assert_eq!(roles.len(), 1);
    assert!(fluxer_proto::gateway::TYPED_DISPATCH_NAMES.contains(&"GUILD_ROLE_UPDATE_BULK"));
    assert!(!fluxer_proto::gateway::UNTYPED_IN_FOUNDATION.contains(&"GUILD_ROLE_UPDATE_BULK"));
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
                    Just("id".to_owned()),
                    Just("name".to_owned()),
                    Just("owner_id".to_owned()),
                    Just("afk_channel_id".to_owned()),
                    Just("afk_timeout".to_owned()),
                    Just("system_channel_flags".to_owned()),
                    Just("default_message_notifications".to_owned()),
                    Just("verification_level".to_owned()),
                    Just("mfa_level".to_owned()),
                    Just("explicit_content_filter".to_owned()),
                    Just("splash".to_owned()),
                    Just("features".to_owned()),
                    Just("roles".to_owned()),
                    Just("guild_id".to_owned()),
                    "[a-z_]{1,12}",
                ],
                inner,
                0..8,
            )
            .prop_map(|map| Value::Object(map.into_iter().collect())),
        ]
    })
}

proptest! {
    #[test]
    fn arbitrary_guild_json_never_panics(value in arbitrary_json(), admin in arbitrary_json()) {
        // Whatever the server sends, reading it returns and never panics; what reads also
        // writes and reads back to the same value.
        if let Ok(read) = serde_json::from_value::<Guild>(value.clone()) {
            let again: Guild = serde_json::from_value(serde_json::to_value(&read).expect("json"))
                .expect("what was read reads back");
            prop_assert_eq!(again, read);
        }
        // The admin fields over a valid guild: never lose the guild.
        let mut base = json!({"id": "1", "name": "g", "owner_id": "2"});
        if let Value::Object(fields) = &admin {
            for (key, field) in fields {
                if [
                    "afk_channel_id", "afk_timeout", "system_channel_flags",
                    "default_message_notifications", "verification_level", "mfa_level",
                    "explicit_content_filter", "splash",
                ]
                .contains(&key.as_str())
                {
                    base[key] = field.clone();
                }
            }
        }
        prop_assert!(serde_json::from_value::<Guild>(base).is_ok());
        let _ = GatewayEvent::from_dispatch("GUILD_UPDATE", value.clone());
        let _ = GatewayEvent::from_dispatch("GUILD_ROLE_UPDATE_BULK", value);
    }
}
