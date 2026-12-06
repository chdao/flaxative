//! Text chat gateway dispatches (Text chat plan, Task 2) against fixtures shaped like what the
//! fork's server sends (`fluxer_api/src/api/**` builds `d`, `fluxer_gateway/src/guild/
//! guild_dispatch*.erl` decorates guild events, `session_dispatch_voice.erl` batches reactions).

use std::path::PathBuf;

use fluxer_proto::gateway::{ReactionAddMany, ReactionEvent};
use fluxer_proto::models::{RelationshipType, SavedMessageStatus};
use fluxer_proto::{Envelope, GatewayEvent, Opcode, ReactionEmoji, Snowflake, Timestamp};
use serde_json::{Value, json};

fn dispatch(name: &str) -> GatewayEvent {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/gateway")
        .join(format!("{name}.json"));
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let frame: Envelope = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
    assert_eq!(frame.op, Opcode::Dispatch, "{name} is not a dispatch frame");
    let t = frame.t.expect("dispatch frame has t");
    GatewayEvent::from_dispatch(&t, frame.d.unwrap_or(Value::Null))
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn sf(id: &str) -> Snowflake {
    id.parse().expect("snowflake")
}

fn ts(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

const GUILD: &str = "1554245914976059392";
const CHANNEL: &str = "1554245923565993984";
const MESSAGE: &str = "1554250000000000002";
const ADA: &str = "1554240000000000002";
const BOB: &str = "1554240000000000003";

fn party() -> ReactionEmoji {
    ReactionEmoji {
        id: Some(sf("1554260000000000010")),
        name: "fluxer_party".to_owned(),
        animated: true,
    }
}

fn unicode(name: &str) -> ReactionEmoji {
    ReactionEmoji {
        id: None,
        name: name.to_owned(),
        animated: false,
    }
}

#[test]
fn each_new_dispatch_fixture_parses() {
    type IsExpected = fn(&GatewayEvent) -> bool;
    let cases: &[(&str, IsExpected)] = &[
        ("message_reaction_add", |e| {
            matches!(e, GatewayEvent::ReactionAdd(_))
        }),
        ("message_reaction_add_guild", |e| {
            matches!(e, GatewayEvent::ReactionAdd(_))
        }),
        ("message_reaction_add_many", |e| {
            matches!(e, GatewayEvent::ReactionAddMany(_))
        }),
        ("message_reaction_remove", |e| {
            matches!(e, GatewayEvent::ReactionRemove(_))
        }),
        ("message_reaction_remove_all", |e| {
            matches!(e, GatewayEvent::ReactionRemoveAll { .. })
        }),
        ("message_reaction_remove_emoji", |e| {
            matches!(e, GatewayEvent::ReactionRemoveEmoji { .. })
        }),
        ("message_delete_bulk", |e| {
            matches!(e, GatewayEvent::MessageDeleteBulk { .. })
        }),
        ("channel_pins_update", |e| {
            matches!(e, GatewayEvent::ChannelPinsUpdate { .. })
        }),
        ("channel_pins_ack", |e| {
            matches!(e, GatewayEvent::ChannelPinsAck { .. })
        }),
        ("channel_recipient_add", |e| {
            matches!(e, GatewayEvent::ChannelRecipientAdd { .. })
        }),
        ("channel_recipient_remove", |e| {
            matches!(e, GatewayEvent::ChannelRecipientRemove { .. })
        }),
        ("saved_message_create", |e| {
            matches!(e, GatewayEvent::SavedMessageCreate(_))
        }),
        ("saved_message_delete", |e| {
            matches!(e, GatewayEvent::SavedMessageDelete { .. })
        }),
        ("recent_mention_delete", |e| {
            matches!(e, GatewayEvent::RecentMentionDelete { .. })
        }),
        ("relationship_add", |e| {
            matches!(e, GatewayEvent::RelationshipAdd(_))
        }),
        ("relationship_remove", |e| {
            matches!(e, GatewayEvent::RelationshipRemove { .. })
        }),
        ("message_update_unfurl", |e| {
            matches!(e, GatewayEvent::MessageUpdate(_))
        }),
    ];
    for (name, is_expected) in cases {
        let event = dispatch(name);
        assert!(is_expected(&event), "{name}: {event:?}");
    }
}

#[test]
fn reaction_add_dm_and_guild() {
    // DM: the API's payload as is, with the acting session (`MessageReactionService.ts:431-449`).
    let GatewayEvent::ReactionAdd(dm) = dispatch("message_reaction_add") else {
        panic!("MESSAGE_REACTION_ADD")
    };
    assert_eq!(
        dm,
        ReactionEvent {
            channel_id: sf("1554246065299914752"),
            message_id: sf("1554250000000000004"),
            guild_id: None,
            user_id: sf(ADA),
            emoji: unicode("👍🏽"),
            session_id: Some("4f1c2a9be0d34c7f".to_owned()),
            member: None,
        }
    );

    // Guild: `guild_id` and the reactor's `member` added, `session_id` stripped.
    let GatewayEvent::ReactionAdd(guild) = dispatch("message_reaction_add_guild") else {
        panic!("MESSAGE_REACTION_ADD")
    };
    assert_eq!(guild.guild_id, Some(sf(GUILD)));
    assert_eq!(guild.emoji, party());
    assert_eq!(guild.session_id, None);
    let member = guild.member.as_ref().expect("member");
    assert_eq!(member.user.id(), sf(ADA));
    assert_eq!(member.nick.as_deref(), Some("ada"));

    let GatewayEvent::ReactionRemove(removed) = dispatch("message_reaction_remove") else {
        panic!("MESSAGE_REACTION_REMOVE")
    };
    assert_eq!(removed.emoji, unicode("🎉"));
    assert_eq!(
        (removed.channel_id, removed.message_id, removed.user_id),
        (sf(CHANNEL), sf(MESSAGE), sf(ADA))
    );

    // A member the client cannot read costs the member, not the reaction.
    let odd = json!({"channel_id": "1", "message_id": "2", "user_id": "3", "emoji": {"name": "x"}, "member": {"nick": 5}});
    let GatewayEvent::ReactionAdd(odd) =
        GatewayEvent::from_dispatch("MESSAGE_REACTION_ADD", odd).expect("lenient member")
    else {
        panic!("MESSAGE_REACTION_ADD")
    };
    assert!(odd.member.is_none());
}

#[test]
fn reaction_add_many_entries() {
    // `session_dispatch_voice.erl:157-195`: one dispatch per message, the reactions in the order
    // they were buffered, `member` only where the guild had one.
    let GatewayEvent::ReactionAddMany(many) = dispatch("message_reaction_add_many") else {
        panic!("MESSAGE_REACTION_ADD_MANY")
    };
    let ReactionAddMany {
        channel_id,
        message_id,
        guild_id,
        reactions,
    } = &many;
    assert_eq!(
        (*channel_id, *message_id, *guild_id),
        (sf(CHANNEL), sf(MESSAGE), Some(sf(GUILD)))
    );
    let entries: Vec<(Snowflake, ReactionEmoji, bool)> = reactions
        .iter()
        .map(|entry| (entry.user_id, entry.emoji.clone(), entry.member.is_some()))
        .collect();
    assert_eq!(
        entries,
        vec![
            (sf(ADA), unicode("🎉"), true),
            (sf(BOB), unicode("🎉"), false),
            (sf(BOB), party(), false),
        ]
    );

    // A DM batch has no guild; a malformed entry costs that entry.
    let dm = json!({"channel_id": "1", "message_id": "2", "reactions": [
        {"user_id": "3", "emoji": {"name": "👍"}},
        {"user_id": "nope", "emoji": {"name": "👍"}}
    ]});
    let GatewayEvent::ReactionAddMany(dm) =
        GatewayEvent::from_dispatch("MESSAGE_REACTION_ADD_MANY", dm).expect("dm batch")
    else {
        panic!("MESSAGE_REACTION_ADD_MANY")
    };
    assert_eq!(dm.guild_id, None);
    assert_eq!(dm.reactions.len(), 1);
}

#[test]
fn reaction_remove_all_and_emoji() {
    assert_eq!(
        dispatch("message_reaction_remove_all"),
        GatewayEvent::ReactionRemoveAll {
            channel_id: sf(CHANNEL),
            message_id: sf(MESSAGE),
            guild_id: Some(sf(GUILD)),
        }
    );
    assert_eq!(
        dispatch("message_reaction_remove_emoji"),
        GatewayEvent::ReactionRemoveEmoji {
            channel_id: sf(CHANNEL),
            message_id: sf(MESSAGE),
            guild_id: Some(sf(GUILD)),
            emoji: party(),
        }
    );
}

#[test]
fn bulk_delete_pins_and_recipients() {
    assert_eq!(
        dispatch("message_delete_bulk"),
        GatewayEvent::MessageDeleteBulk {
            channel_id: sf(CHANNEL),
            ids: vec![sf(MESSAGE), sf("1554250000000000003")],
            guild_id: Some(sf(GUILD)),
        }
    );
    assert_eq!(
        dispatch("channel_pins_update"),
        GatewayEvent::ChannelPinsUpdate {
            channel_id: sf(CHANNEL),
            guild_id: Some(sf(GUILD)),
            last_pin_timestamp: Some(ts("2026-11-12T09:41:00.000Z")),
        }
    );
    // The last pin removed: `last_pin_timestamp: null` (`MessagePinService.ts:259`).
    assert_eq!(
        GatewayEvent::from_dispatch(
            "CHANNEL_PINS_UPDATE",
            json!({"channel_id": "5", "last_pin_timestamp": null})
        )
        .expect("unpinned"),
        GatewayEvent::ChannelPinsUpdate {
            channel_id: Snowflake(5),
            guild_id: None,
            last_pin_timestamp: None,
        }
    );
    assert_eq!(
        dispatch("channel_pins_ack"),
        GatewayEvent::ChannelPinsAck {
            channel_id: sf(CHANNEL),
            timestamp: ts("2026-11-12T09:45:12.500Z"),
        }
    );

    let GatewayEvent::ChannelRecipientAdd { channel_id, user } = dispatch("channel_recipient_add")
    else {
        panic!("CHANNEL_RECIPIENT_ADD")
    };
    assert_eq!(channel_id, sf("1554246065299914760"));
    assert_eq!(user.id, sf(BOB));
    let GatewayEvent::ChannelRecipientRemove { user, .. } = dispatch("channel_recipient_remove")
    else {
        panic!("CHANNEL_RECIPIENT_REMOVE")
    };
    assert_eq!(user.username, "bob");
}

#[test]
fn saved_messages_and_mentions() {
    // The server sends the saved message itself (`UserContentService.ts:114-123,919-943`); the
    // event reads as the list entry `GET /users/@me/saved-messages` would return for it.
    let GatewayEvent::SavedMessageCreate(saved) = dispatch("saved_message_create") else {
        panic!("SAVED_MESSAGE_CREATE")
    };
    assert_eq!(saved.id, sf(MESSAGE));
    assert_eq!(saved.message_id, sf(MESSAGE));
    assert_eq!(saved.channel_id, sf(CHANNEL));
    assert_eq!(saved.status, SavedMessageStatus::Available);
    assert_eq!(
        saved.message.as_ref().map(|m| m.content.as_str()),
        Some("save this for later")
    );

    assert_eq!(
        dispatch("saved_message_delete"),
        GatewayEvent::SavedMessageDelete {
            message_id: sf(MESSAGE)
        }
    );
    assert_eq!(
        dispatch("recent_mention_delete"),
        GatewayEvent::RecentMentionDelete {
            message_id: sf("1554250000000000003")
        }
    );
}

#[test]
fn relationship_events() {
    let GatewayEvent::RelationshipAdd(added) = dispatch("relationship_add") else {
        panic!("RELATIONSHIP_ADD")
    };
    assert_eq!(added.id, sf(BOB));
    assert_eq!(added.r#type, RelationshipType::IncomingRequest);
    assert_eq!(
        added.user.as_ref().map(|u| u.username.as_str()),
        Some("bob")
    );

    let update = json!({"id": BOB, "type": 1, "user": {"id": BOB, "username": "bob", "discriminator": "0042"}, "nickname": "Bobby"});
    let GatewayEvent::RelationshipUpdate(updated) =
        GatewayEvent::from_dispatch("RELATIONSHIP_UPDATE", update).expect("update")
    else {
        panic!("RELATIONSHIP_UPDATE")
    };
    assert_eq!(updated.r#type, RelationshipType::Friend);
    assert_eq!(updated.nickname.as_deref(), Some("Bobby"));

    // `UserRelationshipService.ts:742-748`: only the id.
    assert_eq!(
        dispatch("relationship_remove"),
        GatewayEvent::RelationshipRemove {
            id: sf(BOB),
            r#type: None,
        }
    );
}

#[test]
fn guild_message_event_member_without_user_parses() {
    // `guild_dispatch_decorate.erl:38-41`: guild message events carry `member` without `user`.
    let GatewayEvent::MessageUpdate(update) = dispatch("message_update_unfurl") else {
        panic!("MESSAGE_UPDATE")
    };
    assert_eq!(update.id, sf("1554250000000000003"));
    let embeds = update.embeds.expect("the unfurl carries the embeds");
    assert_eq!(embeds.len(), 1);
    assert_eq!(
        embeds[0].url.as_deref(),
        Some("https://fluxer.forked.io/blog/native")
    );

    let mut created = serde_json::from_str::<Envelope>(include_str!(
        "../../../fixtures/gateway/message_update_unfurl.json"
    ))
    .expect("frame")
    .d
    .expect("d");
    assert!(created["member"].get("user").is_none());
    created["id"] = json!("1554250000000000010");
    assert!(matches!(
        GatewayEvent::from_dispatch("MESSAGE_CREATE", created).expect("MESSAGE_CREATE"),
        GatewayEvent::MessageCreate(_)
    ));
}

#[test]
fn ready_relationships_are_typed() {
    let text = include_str!("../../../fixtures/gateway/ready.json");
    let frame: Envelope = serde_json::from_str(text).expect("frame");
    let GatewayEvent::Ready(ready) =
        GatewayEvent::from_dispatch("READY", frame.d.expect("d")).expect("READY")
    else {
        panic!("READY")
    };
    assert_eq!(ready.relationships.len(), 1);
    let friend = &ready.relationships[0];
    assert_eq!(friend.id, sf(ADA));
    assert_eq!(friend.r#type, RelationshipType::Friend);
    assert!(friend.user.is_none(), "READY strips the user");
}

#[test]
fn malformed_chat_dispatches_are_errors_not_panics() {
    for name in [
        "MESSAGE_REACTION_ADD",
        "MESSAGE_REACTION_ADD_MANY",
        "MESSAGE_REACTION_REMOVE",
        "MESSAGE_REACTION_REMOVE_ALL",
        "MESSAGE_REACTION_REMOVE_EMOJI",
        "CHANNEL_PINS_UPDATE",
        "CHANNEL_PINS_ACK",
        "CHANNEL_RECIPIENT_ADD",
        "CHANNEL_RECIPIENT_REMOVE",
        "SAVED_MESSAGE_CREATE",
        "SAVED_MESSAGE_DELETE",
        "RECENT_MENTION_DELETE",
        "RELATIONSHIP_ADD",
        "RELATIONSHIP_UPDATE",
        "RELATIONSHIP_REMOVE",
    ] {
        for d in [
            json!(null),
            json!([]),
            json!("x"),
            json!({"channel_id": "not-a-snowflake"}),
        ] {
            let result = GatewayEvent::from_dispatch(name, d.clone());
            assert!(
                !matches!(result, Ok(GatewayEvent::Unknown { .. })),
                "{name} must be typed"
            );
            assert!(result.is_err(), "{name} accepted {d}: {result:?}");
        }
    }
}
