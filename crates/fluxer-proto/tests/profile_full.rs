//! Full profile details and single-attachment forwards (Daily use Task 2, formerly Task 3;
//! spec §3.9, §3.10, §5).

use std::path::PathBuf;

use fluxer_proto::models::{
    ConnectedAccount, MessageReferenceRequest, SendMessageRequest, UserNote, UserNotes,
    UserProfileResponse,
};
use fluxer_proto::{Envelope, GatewayEvent, Snowflake};
use serde_json::{Value, json};

fn fixture(dir: &str, name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(dir)
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).expect("fixture")).expect("json")
}

#[test]
fn connected_accounts_typed_and_bad_entry_dropped() {
    let profile: UserProfileResponse =
        serde_json::from_value(fixture("rest", "profile_connections.json")).unwrap();
    let accounts = profile.connected_accounts.as_ref().expect("connections");
    assert_eq!(
        accounts[0],
        ConnectedAccount {
            id: "cn_9f2a61d04b7e".to_owned(),
            r#type: "bsky".to_owned(),
            name: "charlie.forked.io".to_owned(),
            verified: true,
            visibility_flags: 1,
            sort_order: 0,
        }
    );
    assert_eq!(accounts[1].r#type, "domain");
    assert_eq!(profile.timezone_offset, Some(-300));

    // An unreadable entry is dropped; the rest and the profile stay.
    let mut value = fixture("rest", "profile_connections.json");
    value["connected_accounts"]
        .as_array_mut()
        .unwrap()
        .insert(0, json!({"id": 5, "type": null}));
    let profile: UserProfileResponse = serde_json::from_value(value).unwrap();
    assert_eq!(profile.connected_accounts.unwrap().len(), 2);
    // Absent (a hidden profile) stays `None`; an empty list is not absent.
    let mut value = fixture("rest", "profile_connections.json");
    value.as_object_mut().unwrap().remove("connected_accounts");
    let profile: UserProfileResponse = serde_json::from_value(value).unwrap();
    assert_eq!(profile.connected_accounts, None);
    let empty: UserProfileResponse =
        serde_json::from_value(fixture("rest", "user_profile_charlie.json")).unwrap();
    assert_eq!(empty.connected_accounts, Some(Vec::new()));
}

#[test]
fn user_note_and_notes_map() {
    let note: UserNote = serde_json::from_value(fixture("rest", "user_note.json")).unwrap();
    assert_eq!(note.note.as_deref(), Some("Met at the Forked meetup."));
    // `PUT /users/@me/notes/{id}`: `null` (or an empty note) clears it
    // (`UserAccountNotesService.ts:29-38`).
    assert_eq!(
        serde_json::to_value(UserNote { note: None }).unwrap(),
        json!({"note": null})
    );
    let notes: UserNotes = serde_json::from_value(fixture("rest", "user_notes.json")).unwrap();
    assert_eq!(notes.len(), 2);
    assert_eq!(
        notes
            .get(&Snowflake(1_554_240_000_000_000_003))
            .map(String::as_str),
        Some("Owes me a coffee.")
    );
}

#[test]
fn user_note_update_event() {
    let frame: Envelope =
        serde_json::from_value(fixture("gateway", "user_note_update.json")).unwrap();
    let event =
        GatewayEvent::from_dispatch(frame.t.as_deref().unwrap(), frame.d.unwrap_or_default())
            .unwrap();
    assert_eq!(
        event,
        GatewayEvent::UserNoteUpdate {
            id: Snowflake(1_554_240_000_000_000_002),
            note: "Met at the Forked meetup.".to_owned(),
        }
    );
    // A cleared note arrives as an empty string.
    let cleared = GatewayEvent::from_dispatch(
        "USER_NOTE_UPDATE",
        json!({"id": "1554240000000000002", "note": ""}),
    )
    .unwrap();
    assert!(matches!(cleared, GatewayEvent::UserNoteUpdate { note, .. } if note.is_empty()));
    assert!(
        fluxer_proto::gateway::TYPED_DISPATCH_NAMES.contains(&"USER_NOTE_UPDATE")
            && !fluxer_proto::gateway::UNTYPED_IN_FOUNDATION.contains(&"USER_NOTE_UPDATE")
    );
}

#[test]
fn forward_reference_with_attachment_ids() {
    // `MediaViewerModal.tsx:462-493`: forward one attachment.
    let reference = MessageReferenceRequest {
        message_id: Snowflake(2),
        channel_id: Snowflake(1),
        guild_id: Some(Snowflake(3)),
        r#type: 1,
        attachment_ids: vec![Snowflake(9)],
        embed_indices: Vec::new(),
    };
    assert_eq!(
        serde_json::to_value(&reference).unwrap(),
        json!({"message_id": "2", "channel_id": "1", "guild_id": "3", "type": 1, "attachment_ids": ["9"]})
    );
    let embed = MessageReferenceRequest {
        attachment_ids: Vec::new(),
        embed_indices: vec![0],
        ..reference.clone()
    };
    assert_eq!(
        serde_json::to_value(&embed).unwrap()["embed_indices"],
        json!([0])
    );
    let send = SendMessageRequest {
        nonce: "n".to_owned(),
        message_reference: Some(reference.clone()),
        ..SendMessageRequest::default()
    };
    let read: SendMessageRequest =
        serde_json::from_value(serde_json::to_value(&send).unwrap()).unwrap();
    assert_eq!(read.message_reference, Some(reference));
}

#[test]
fn plain_reference_unchanged() {
    let reply = MessageReferenceRequest {
        message_id: Snowflake(2),
        channel_id: Snowflake(1),
        guild_id: None,
        r#type: 0,
        attachment_ids: Vec::new(),
        embed_indices: Vec::new(),
    };
    assert_eq!(
        serde_json::to_value(&reply).unwrap(),
        json!({"message_id": "2", "channel_id": "1", "type": 0})
    );
    let read: MessageReferenceRequest =
        serde_json::from_value(json!({"message_id": "2", "channel_id": "1", "type": 0})).unwrap();
    assert_eq!(read, reply);
}
