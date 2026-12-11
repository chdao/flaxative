//! Message retention (#1589): `message_retention_seconds` on the guild and the channel, in their
//! PATCH bodies (`null` vs `0` vs a value), the allowed values, and the capability
//! (discovery's `features.message_retention`).
//!
//! There are no vendored fixtures of the fork's server half yet, so the bodies are written here.

use fluxer_proto::models::{
    Channel, ChannelUpdateRequest, FEATURE_MESSAGE_RETENTION, Guild, GuildUpdateRequest,
    MESSAGE_RETENTION_CHOICES, WellKnown, is_message_retention,
};
use serde_json::{Value, json};

fn guild(extra: Value) -> Value {
    let mut value = json!({
        "id": "1554245914976059392",
        "name": "Forked",
        "owner_id": "1554240000000000001",
    });
    for (key, field) in extra.as_object().expect("an object") {
        value[key] = field.clone();
    }
    value
}

fn channel(extra: Value) -> Value {
    let mut value = json!({
        "id": "1554245923565993984",
        "guild_id": "1554245914976059392",
        "name": "general",
        "type": 0,
    });
    for (key, field) in extra.as_object().expect("an object") {
        value[key] = field.clone();
    }
    value
}

#[test]
fn the_allowed_values() {
    assert_eq!(
        MESSAGE_RETENTION_CHOICES,
        [
            86_400, 604_800, 2_592_000, 7_776_000, 15_552_000, 31_536_000
        ]
    );
    for seconds in MESSAGE_RETENTION_CHOICES {
        assert!(is_message_retention(seconds));
    }
    for seconds in [0, 1, 3_600, 86_399, 172_800, 31_536_001, u32::MAX] {
        assert!(!is_message_retention(seconds), "{seconds}");
    }
}

#[test]
fn a_guild_reads_and_writes_its_retention() {
    let read: Guild =
        serde_json::from_value(guild(json!({"message_retention_seconds": 604_800}))).unwrap();
    assert_eq!(read.message_retention_seconds, Some(604_800));
    let written = serde_json::to_value(&read).unwrap();
    assert_eq!(written["message_retention_seconds"], 604_800);
    let again: Guild = serde_json::from_value(written).unwrap();
    assert_eq!(again, read);

    // Absent, `null` and unreadable are off, and off is left out.
    for value in [
        guild(json!({})),
        guild(json!({"message_retention_seconds": null})),
        guild(json!({"message_retention_seconds": "soon"})),
        guild(json!({"message_retention_seconds": -5})),
    ] {
        let read: Guild = serde_json::from_value(value.clone()).expect("never fails the guild");
        assert_eq!(read.message_retention_seconds, None, "{value}");
        let written = serde_json::to_value(&read).unwrap();
        assert!(written.get("message_retention_seconds").is_none());
    }
}

#[test]
fn a_channel_tells_inherit_from_off() {
    let inherit: Channel = serde_json::from_value(channel(json!({}))).unwrap();
    assert_eq!(inherit.message_retention_seconds, None);
    let null: Channel =
        serde_json::from_value(channel(json!({"message_retention_seconds": null}))).unwrap();
    assert_eq!(null.message_retention_seconds, None);
    let off: Channel =
        serde_json::from_value(channel(json!({"message_retention_seconds": 0}))).unwrap();
    assert_eq!(off.message_retention_seconds, Some(0));
    let month: Channel =
        serde_json::from_value(channel(json!({"message_retention_seconds": 2_592_000}))).unwrap();
    assert_eq!(month.message_retention_seconds, Some(2_592_000));

    // Round trips: 0 stays 0 (off is not inherit), none stays absent.
    for read in [&inherit, &off, &month] {
        let written = serde_json::to_value(read).unwrap();
        let again: Channel = serde_json::from_value(written).unwrap();
        assert_eq!(&again, read);
    }
    let written = serde_json::to_value(&off).unwrap();
    assert_eq!(written["message_retention_seconds"], 0);
    let written = serde_json::to_value(&inherit).unwrap();
    assert!(written.get("message_retention_seconds").is_none());

    // Unreadable costs the field, not the channel.
    let bad: Channel =
        serde_json::from_value(channel(json!({"message_retention_seconds": [1]}))).unwrap();
    assert_eq!(bad.message_retention_seconds, None);
}

#[test]
fn the_guild_patch_sends_null_for_off() {
    let unchanged = serde_json::to_value(GuildUpdateRequest::default()).unwrap();
    assert_eq!(unchanged, json!({}));
    let off = GuildUpdateRequest {
        message_retention_seconds: Some(None),
        ..GuildUpdateRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&off).unwrap(),
        json!({"message_retention_seconds": null})
    );
    let week = GuildUpdateRequest {
        message_retention_seconds: Some(Some(604_800)),
        ..GuildUpdateRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&week).unwrap(),
        json!({"message_retention_seconds": 604_800})
    );
    for request in [off, week] {
        let value = serde_json::to_value(&request).unwrap();
        let again: GuildUpdateRequest = serde_json::from_value(value).unwrap();
        assert_eq!(again, request);
    }
}

#[test]
fn the_channel_patch_sends_null_zero_or_a_value() {
    let cases = [
        (None, json!({})),
        (Some(None), json!({"message_retention_seconds": null})),
        (Some(Some(0)), json!({"message_retention_seconds": 0})),
        (
            Some(Some(31_536_000)),
            json!({"message_retention_seconds": 31_536_000}),
        ),
    ];
    for (field, body) in cases {
        let request = ChannelUpdateRequest {
            message_retention_seconds: field,
            ..ChannelUpdateRequest::default()
        };
        assert_eq!(serde_json::to_value(&request).unwrap(), body);
        let again: ChannelUpdateRequest = serde_json::from_value(body).unwrap();
        assert_eq!(again, request, "null (the community's) is not absent");
    }
}

#[test]
fn the_capability_is_in_discovery() {
    assert_eq!(FEATURE_MESSAGE_RETENTION, "message_retention");
    let mut known: Value =
        serde_json::from_str(include_str!("../../../fixtures/rest/well_known.json")).unwrap();
    let document: WellKnown = serde_json::from_value(known.clone()).unwrap();
    assert!(!document.message_retention(), "missing is no");
    known["features"]["message_retention"] = json!(false);
    let document: WellKnown = serde_json::from_value(known.clone()).unwrap();
    assert!(!document.message_retention());
    known["features"]["message_retention"] = json!("yes");
    let document: WellKnown = serde_json::from_value(known.clone()).unwrap();
    assert!(!document.message_retention(), "only true is yes");
    known["features"]["message_retention"] = json!(true);
    let document: WellKnown = serde_json::from_value(known).unwrap();
    assert!(document.message_retention());
}
