//! Template documents and the `template` of `POST /guilds` (#1533): the code pattern, the
//! tolerant and bounded reading of a foreign document, and the request's shape.

use fluxer_proto::models::template::{
    MAX_READ_CHANNELS, MAX_READ_OVERWRITES, MAX_READ_ROLES, MAX_READ_TEXT, OverwriteKind,
};
use fluxer_proto::models::{
    DocumentError, GuildCreateRequest, MAX_TEMPLATE_BYTES, TemplateChannel, TemplateCode,
    TemplateDocument, TemplateOverwrite, TemplateRole, TemplateSerializedGuild,
};
use serde_json::json;

const STUDY_GROUP: &str = include_str!("../../../fixtures/templates/study_group.json");

#[test]
fn codes_are_letters_and_digits_only() {
    for good in ["a", "flaxdemo", "AbC123xyz", &"z".repeat(64)] {
        assert_eq!(
            TemplateCode::new(good).map(|c| c.as_str().to_owned()),
            Some(good.to_owned()),
            "{good}"
        );
    }
    for bad in [
        "",
        &"z".repeat(65),
        " abc",
        "abc ",
        "ab-cd",
        "ab_cd",
        "ab/cd",
        "../x",
        "ab%2F",
        "ab?c",
        "ab#c",
        "ab.c",
        "abç",
        "ab\u{0}",
        "аbc",    // Cyrillic a
        "１２３", // full-width digits
    ] {
        assert_eq!(TemplateCode::new(bad), None, "{bad:?}");
    }
}

#[test]
fn the_fixture_reads_whole() {
    let document = TemplateDocument::parse(STUDY_GROUP.as_bytes()).expect("reads");
    assert_eq!(document.code, "flaxdemo");
    assert_eq!(document.name, "Study Group");
    let source = &document.source;
    assert_eq!(source.name, "Study Group");
    assert_eq!(source.roles.len(), 4);
    assert_eq!(source.channels.len(), 12);
    assert_eq!(source.unreadable_channels + source.unreadable_roles, 0);
    assert_eq!(source.system_channel_id.as_deref(), Some("3"));
    assert_eq!(source.verification_level, Some(1));
    let everyone = &source.roles[0];
    assert_eq!(
        (everyone.id.as_str(), everyone.name.as_str()),
        ("0", "@everyone")
    );
    assert!(
        everyone
            .permissions
            .is_some_and(|bits| bits & (1 << 31) != 0)
    );
    let forum = source
        .channels
        .iter()
        .find(|c| c.kind == 15)
        .expect("forum");
    assert_eq!(forum.available_tags.len(), 2);
    assert_eq!(forum.default_reaction_emoji.as_deref(), Some("\u{1F44D}"));
    let log = source
        .channels
        .iter()
        .find(|c| c.name == "mod-log")
        .expect("mod-log");
    assert_eq!(log.parent_id.as_deref(), Some("11"));
    assert_eq!(
        log.overwrites.iter().map(|o| o.kind).collect::<Vec<_>>(),
        [
            OverwriteKind::Role,
            OverwriteKind::Role,
            OverwriteKind::Member
        ]
    );
}

#[test]
fn every_field_is_tolerant() {
    let document = json!({
        "code": 7,
        "name": ["not", "a", "name"],
        "serialized_source_guild": {
            "name": null,
            "verification_level": "high",
            "afk_timeout": 300.0,
            "system_channel_id": "12x",
            "roles": [
                {"id": "5", "name": 3, "permissions": 1024, "color": 1.5, "hoist": "yes"},
                {"id": "6", "permissions_new": "2048", "permissions": "1"},
                {"id": "7", "permissions": "x"},
                {"id": -1},
                {"name": "no id"},
                "not a role",
                null,
            ],
            "channels": [
                {"id": "1", "type": 0},
                {"id": 2, "type": 2.0, "name": "v", "nsfw": "true", "position": "3",
                 "permission_overwrites": [
                     {"id": "5", "type": "role", "allow": 1, "deny": "2"},
                     {"id": "6", "type": "member", "allow": "x", "deny": null},
                     {"id": "7", "type": "1"},
                     {"id": "8", "type": 9},
                     {"type": 0},
                     "nope",
                 ],
                 "available_tags": [{"name": "t"}, {"moderated": true}, 5],
                 "default_reaction_emoji": "not an object"},
                {"id": "3", "type": "text"},
                {"id": "4"},
                {"type": 0},
                [],
            ],
        },
    });
    let document = TemplateDocument::parse(document.to_string().as_bytes()).expect("reads");
    assert_eq!(document.code, "");
    assert_eq!(document.name, "");
    let source = &document.source;
    assert_eq!(source.name, "");
    assert_eq!(source.verification_level, None);
    assert_eq!(source.afk_timeout, Some(300));
    assert_eq!(source.system_channel_id, None);
    assert_eq!(
        source
            .roles
            .iter()
            .map(|r| (r.id.as_str(), r.permissions))
            .collect::<Vec<_>>(),
        [("5", Some(1024)), ("6", Some(2048)), ("7", None)]
    );
    assert_eq!(source.roles[0].color, None);
    assert!(!source.roles[0].hoist);
    assert_eq!(source.unreadable_roles, 4);
    assert_eq!(source.channels.len(), 2);
    assert_eq!(source.unreadable_channels, 4);
    let voice = &source.channels[1];
    assert_eq!((voice.kind, voice.position, voice.nsfw), (2, 0, false));
    assert_eq!(
        voice
            .overwrites
            .iter()
            .map(|o| (o.id.as_str(), o.kind, o.allow, o.deny))
            .collect::<Vec<_>>(),
        [
            ("5", OverwriteKind::Role, 1, 2),
            ("6", OverwriteKind::Member, 0, 0),
            ("7", OverwriteKind::Member, 0, 0),
            ("8", OverwriteKind::Other, 0, 0),
        ]
    );
    assert_eq!(voice.overwrites_dropped, 2);
    assert_eq!(voice.available_tags.len(), 1);
    assert_eq!(voice.default_reaction_emoji, None);
}

#[test]
fn what_is_not_a_template_is_refused() {
    assert_eq!(
        TemplateDocument::parse(b"<html>"),
        Err(DocumentError::NotJson)
    );
    assert_eq!(TemplateDocument::parse(b""), Err(DocumentError::NotJson));
    for not in [
        json!([]),
        json!("x"),
        json!({}),
        json!({"serialized_source_guild": []}),
        json!({"serialized_source_guild": {"roles": []}}),
        json!({"serialized_source_guild": {"roles": {}, "channels": []}}),
    ] {
        assert_eq!(
            TemplateDocument::parse(not.to_string().as_bytes()),
            Err(DocumentError::NotATemplate),
            "{not}"
        );
    }
    let big = vec![b' '; MAX_TEMPLATE_BYTES + 1];
    assert_eq!(TemplateDocument::parse(&big), Err(DocumentError::TooLarge));
}

#[test]
fn deep_nesting_is_refused_without_overflowing() {
    let depth = 100_000;
    let mut text = "[".repeat(depth);
    text.push_str(&"]".repeat(depth));
    assert_eq!(
        TemplateDocument::parse(text.as_bytes()),
        Err(DocumentError::NotJson)
    );
    let nested = format!(
        "{{\"serialized_source_guild\":{{\"roles\":[],\"channels\":[{{\"id\":1,\"type\":0,\"topic\":{}{}}}]}}}}",
        "[".repeat(depth),
        "]".repeat(depth)
    );
    assert_eq!(
        TemplateDocument::parse(nested.as_bytes()),
        Err(DocumentError::NotJson)
    );
}

#[test]
fn lists_and_texts_are_bounded() {
    let document = json!({
        "serialized_source_guild": {
            "roles": (0..MAX_READ_ROLES + 3).map(|id| json!({"id": id})).collect::<Vec<_>>(),
            "channels": (0..MAX_READ_CHANNELS + 250)
                .map(|id| json!({"id": id, "type": 0}))
                .collect::<Vec<_>>(),
        },
    });
    let read = TemplateDocument::parse(document.to_string().as_bytes()).expect("reads");
    assert_eq!(read.source.channels.len(), MAX_READ_CHANNELS);
    assert_eq!(read.source.channels_beyond, 250);
    assert_eq!(read.source.roles.len(), MAX_READ_ROLES);
    assert_eq!(read.source.roles_beyond, 3);

    let long = "é".repeat(MAX_READ_TEXT * 3);
    let document = json!({
        "name": long,
        "serialized_source_guild": {
            "name": long,
            "roles": [],
            "channels": [{
                "id": 1,
                "type": 0,
                "name": long,
                "topic": long,
                "permission_overwrites": (0..MAX_READ_OVERWRITES + 7)
                    .map(|role| json!({"id": role, "type": 0, "allow": "1", "deny": "0"}))
                    .collect::<Vec<_>>(),
            }],
        },
    });
    let read = TemplateDocument::parse(document.to_string().as_bytes()).expect("reads");
    assert_eq!(read.name.chars().count(), MAX_READ_TEXT);
    assert_eq!(read.source.name.chars().count(), MAX_READ_TEXT);
    let channel = &read.source.channels[0];
    assert_eq!(channel.name.chars().count(), MAX_READ_TEXT);
    assert_eq!(
        channel.topic.as_deref().map(|t| t.chars().count()),
        Some(MAX_READ_TEXT)
    );
    assert_eq!(channel.overwrites.len(), MAX_READ_OVERWRITES);
    assert_eq!(channel.overwrites_dropped, 7);
}

#[test]
fn the_request_carries_the_template_only_when_set() {
    let plain = GuildCreateRequest {
        name: "Board games".to_owned(),
        icon: None,
        template: None,
    };
    assert_eq!(
        serde_json::to_value(&plain).expect("serialises"),
        json!({"name": "Board games"})
    );
    let with = GuildCreateRequest {
        template: Some(Box::new(TemplateSerializedGuild {
            name: "Study Group".to_owned(),
            system_channel_id: Some("2".to_owned()),
            roles: vec![TemplateRole {
                id: "0".to_owned(),
                name: "@everyone".to_owned(),
                permissions: Some("1024".to_owned()),
                ..TemplateRole::default()
            }],
            channels: vec![TemplateChannel {
                id: "2".to_owned(),
                kind: 0,
                name: "general".to_owned(),
                position: 0,
                permission_overwrites: vec![TemplateOverwrite {
                    id: "0".to_owned(),
                    kind: 0,
                    allow: "0".to_owned(),
                    deny: "2048".to_owned(),
                }],
                ..TemplateChannel::default()
            }],
            ..TemplateSerializedGuild::default()
        })),
        ..plain
    };
    assert_eq!(
        serde_json::to_value(&with).expect("serialises"),
        json!({
            "name": "Board games",
            "template": {
                "name": "Study Group",
                "system_channel_id": "2",
                "roles": [{"id": "0", "name": "@everyone", "permissions": "1024"}],
                "channels": [{
                    "id": "2", "type": 0, "name": "general", "position": 0,
                    "permission_overwrites": [{"id": "0", "type": 0, "allow": "0", "deny": "2048"}],
                }],
            },
        })
    );
}
