//! Relationships, API error codes, read-state acks and member voice moderation (Daily use
//! Task 2; spec §3.5, §3.9, §5).

use std::collections::BTreeSet;
use std::path::PathBuf;

use fluxer_proto::Snowflake;
use fluxer_proto::errors::{self, ApiErrorBody};
use fluxer_proto::models::{
    AckBody, FriendRequestByTag, MemberVoicePatch, ReadStateAckEntry, ReadStatesAck, Relationship,
    RelationshipNickname, RelationshipPut, RelationshipType,
};
use serde_json::{Value, json};

fn rest(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/rest")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).expect("fixture")).expect("json")
}

fn sf(id: u64) -> Snowflake {
    Snowflake(id)
}

#[test]
fn relationship_bodies() {
    // `POST /users/@me/relationships` by tag, as `RelationshipCommands.ts:33` sends it.
    let by_tag = FriendRequestByTag {
        username: "bob".to_owned(),
        discriminator: "0042".to_owned(),
    };
    assert_eq!(
        serde_json::to_value(&by_tag).unwrap(),
        rest("relationship_add_by_tag.json")
    );
    // `PUT …/{id}`: no type is an accept, `{type: 2}` a block.
    assert_eq!(
        serde_json::to_value(RelationshipPut::default()).unwrap(),
        json!({})
    );
    assert_eq!(
        serde_json::to_value(RelationshipPut::block()).unwrap(),
        json!({"type": 2})
    );
    // `PATCH …/{id}`: the nickname is always sent, `null` clears it.
    assert_eq!(
        serde_json::to_value(RelationshipNickname { nickname: None }).unwrap(),
        json!({"nickname": null})
    );
    assert_eq!(
        serde_json::to_value(RelationshipNickname {
            nickname: Some("Ada".to_owned())
        })
        .unwrap(),
        json!({"nickname": "Ada"})
    );
    // The voice-activity flags are read and written back.
    let list: Vec<Relationship> = serde_json::from_value(rest("relationships.json")).unwrap();
    assert!(list[0].share_voice_activity);
    assert!(!list[0].friend_shares_voice_activity);
    assert!(list[1].friend_shares_voice_activity);
    assert_eq!(list[1].r#type, RelationshipType::OutgoingRequest);
    // READY strips them with the user: they read as false.
    let ready: Relationship =
        serde_json::from_value(json!({"id": "1", "type": 1, "nickname": null})).unwrap();
    assert!(!ready.share_voice_activity && !ready.friend_shares_voice_activity);
}

#[test]
fn error_codes_match_server() {
    // Every code the client maps is one the server can send (`C/ApiErrorCodes.ts`, as the
    // vendored document lists it in `APIErrorCode`).
    let spec: Value = serde_json::from_str(
        &std::fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("spec/openapi.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let known: BTreeSet<&str> = spec["components"]["schemas"]["APIErrorCode"]["enum"]
        .as_array()
        .expect("APIErrorCode enum")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for code in errors::API_ERROR_CODES {
        assert!(known.contains(code), "{code} is not an APIErrorCode");
    }
    assert_eq!(
        errors::NO_USERS_WITH_FLUXERTAG_EXIST,
        "NO_USERS_WITH_FLUXERTAG_EXIST"
    );
    assert_eq!(errors::DISCRIMINATOR_REQUIRED, "DISCRIMINATOR_REQUIRED");
    assert_eq!(errors::UNKNOWN_INVITE, "UNKNOWN_INVITE");
    assert_eq!(errors::MAX_FAVORITE_MEMES, "MAX_FAVORITE_MEMES");
    assert_eq!(errors::USER_NOT_IN_VOICE, "USER_NOT_IN_VOICE");
    // A validation code (`C/ValidationErrorCodes.ts:25`), nested in `INVALID_FORM_BODY`.
    assert_eq!(
        errors::validation::CANNOT_LEAVE_GUILD_AS_OWNER,
        "CANNOT_LEAVE_GUILD_AS_OWNER"
    );

    let bodies: Vec<ApiErrorBody> =
        serde_json::from_value(rest("relationship_errors.json")).unwrap();
    assert_eq!(bodies[0].code, errors::NO_USERS_WITH_FLUXERTAG_EXIST);
    assert!(bodies[1].has_code(errors::DISCRIMINATOR_REQUIRED));
    assert!(!bodies[1].has_code(errors::ALREADY_FRIENDS));

    // `InputValidationError.fromCode('guild_id', CANNOT_LEAVE_GUILD_AS_OWNER)`
    // (`GuildMemberOperationsService.ts:547`).
    let owner: ApiErrorBody = serde_json::from_value(json!({
        "code": "INVALID_FORM_BODY",
        "message": "Invalid form body.",
        "errors": [{
            "path": "guild_id",
            "code": "CANNOT_LEAVE_GUILD_AS_OWNER",
            "message": "You can't leave a community as the owner. Transfer ownership or delete the community instead."
        }]
    }))
    .unwrap();
    assert!(owner.has_code(errors::validation::CANNOT_LEAVE_GUILD_AS_OWNER));
    assert!(owner.has_code(errors::INVALID_FORM_BODY));
    // Garbage in `errors` costs only the nested entries.
    let odd: ApiErrorBody =
        serde_json::from_value(json!({"code": "X", "message": "m", "errors": 3})).unwrap();
    assert!(odd.errors.is_empty());
}

#[test]
fn read_states_ack_body_1_to_100() {
    let entry = |n: u64| ReadStateAckEntry {
        channel_id: sf(n),
        message_id: sf(n + 1_000),
        mention_count: None,
        manual: false,
    };
    // The fixture is the manual "Mark as unread" body of `ReadStateCommands.ts:19-68`.
    let manual = ReadStatesAck {
        read_states: vec![ReadStateAckEntry {
            channel_id: sf(1_533_494_601_355_112_451),
            message_id: sf(1_569_823_346_768_498_691),
            mention_count: Some(2),
            manual: true,
        }],
    };
    assert_eq!(
        serde_json::to_value(&manual).unwrap(),
        rest("read_states_ack.json")
    );
    // An automatic entry sends only the two ids.
    assert_eq!(
        serde_json::to_value(entry(1)).unwrap(),
        json!({"channel_id": "1", "message_id": "1001"})
    );
    // 1–100 entries per request: nothing makes no request, 250 make three.
    assert!(ReadStatesAck::batches(Vec::new()).is_empty());
    let batches = ReadStatesAck::batches((0..250).map(entry));
    assert_eq!(
        batches
            .iter()
            .map(|batch| batch.read_states.len())
            .collect::<Vec<_>>(),
        [100, 100, 50]
    );
    assert_eq!(ReadStatesAck::MAX_ENTRIES, 100);
    assert_eq!(batches[2].read_states[49].channel_id, sf(249));

    // The single-message fallback body (`MessageAckRequest`).
    assert_eq!(serde_json::to_value(AckBody::default()).unwrap(), json!({}));
    assert_eq!(
        serde_json::to_value(AckBody {
            manual: true,
            mention_count: Some(0)
        })
        .unwrap(),
        json!({"manual": true, "mention_count": 0})
    );
}

#[test]
fn member_voice_patch_only_set_fields_and_null_channel() {
    let channel = sf(1_533_494_601_414_258_700);
    let bodies = [
        MemberVoicePatch::mute(true),
        MemberVoicePatch::deaf(false),
        MemberVoicePatch::move_to(channel, Some("c0nn3ct10n".to_owned())),
        MemberVoicePatch::disconnect(Some("c0nn3ct10n".to_owned())),
    ];
    assert_eq!(
        serde_json::to_value(&bodies).unwrap(),
        rest("member_voice_patch.json")
    );
    // Read back, `null` stays "disconnect", not "unchanged".
    let read: Vec<MemberVoicePatch> =
        serde_json::from_value(rest("member_voice_patch.json")).unwrap();
    assert_eq!(read[3].channel_id, Some(None));
    assert_eq!(read[0].channel_id, None);
    assert_eq!(read, bodies);
    // A move without a connection id leaves it out.
    assert_eq!(
        serde_json::to_value(MemberVoicePatch::move_to(channel, None)).unwrap(),
        json!({"channel_id": "1533494601414258700"})
    );
    assert_eq!(
        serde_json::to_value(MemberVoicePatch::default()).unwrap(),
        json!({})
    );
}
