//! Unread counts (unread counts spec §5, client plan Task 7): the two read-state keys read
//! leniently, the identify bit, the `unread_counts` capability and the types of
//! `POST /read-states/unread-counts`, against the hand-written fixtures under `fixtures/`.

use std::path::PathBuf;

use fluxer_proto::Snowflake;
use fluxer_proto::gateway::{
    GATEWAY_FEATURE_UNREAD_COUNTS, IDENTIFY_FLAG_UNREAD_COUNTS, IDENTIFY_FLAGS, ReadyPayload,
};
use fluxer_proto::models::{
    ReadState, UNREAD_COUNT_CAP, UnreadCountEntry, UnreadCountsRequest, UnreadCountsResponse,
    WellKnown,
};
use serde_json::{Value, json};

fn fixture_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(relative)
}

fn fixture(relative: &str) -> Value {
    let path = fixture_path(relative);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn sf(id: &str) -> Snowflake {
    id.parse().expect("snowflake")
}

/// `d` of a READY fixture, whether it is a whole frame or the payload alone.
fn ready_d(value: Value) -> Value {
    match value.get("d") {
        Some(d) if d.is_object() => d.clone(),
        _ => value,
    }
}

/// Every READY fixture of the repository that existed before this work.
const EXISTING_READY_FIXTURES: &[&str] = &[
    "gateway/ready.json",
    "gateway/dailyuse_ready.json",
    "gateway/ready_game_icons_faults.json",
    "gateway/ready_presences_activities.json",
    "gateway/textchat_ready.json",
    "gateway/ready_activity_groups.json",
    "gateway/ready_personal_nameplates.json",
    "gateway/overlay_ready.json",
    "gateway/camera_ready.json",
    "gateway/ready_activity.json",
    "gateway/serveradmin_moderator_ready.json",
    "gateway/ready_game_icons.json",
    "gateway/screenshare_ready.json",
    "gateway/voice_ready.json",
    "gateway/serveradmin_ready.json",
    "rest/ready_demo2.json",
    "worlds/second/ready.json",
];

#[test]
fn read_state_without_the_keys_is_as_before() {
    let mut rows = 0;
    for name in EXISTING_READY_FIXTURES {
        let d = ready_d(fixture(name));
        let Some(raw_rows) = d["read_states"].as_array() else {
            continue;
        };
        for raw in raw_rows {
            assert!(
                raw.get("unread_count").is_none(),
                "{name} already has counts"
            );
            let state: ReadState = serde_json::from_value(raw.clone())
                .unwrap_or_else(|e| panic!("{name}: read state: {e}"));
            assert_eq!(state.unread_count, None, "{name}");
            assert_eq!(state.unread_through, None, "{name}");
            let written = serde_json::to_value(&state).expect("json");
            let object = written.as_object().expect("object");
            assert!(
                !object.contains_key("unread_count") && !object.contains_key("unread_through"),
                "{name}: {written}"
            );
            // The same bytes as a row read and written before the keys existed: every key of
            // the written row comes from the input, with the same value.
            let mut expected = raw.as_object().expect("row").clone();
            expected.retain(|key, _| object.contains_key(key));
            for (key, value) in object {
                if let Some(input) = expected.get(key) {
                    assert_eq!(input, value, "{name}: {key}");
                }
            }
            let again: ReadState = serde_json::from_value(written).expect("round trip");
            assert_eq!(again, state, "{name}");
            rows += 1;
        }
        let ready: ReadyPayload = serde_json::from_value(d).expect(name);
        assert!(!ready.unread_counts(), "{name}");
    }
    assert!(rows > 10, "the fixtures carry read states ({rows})");
}

#[test]
fn read_state_with_counts_parses() {
    let ready: ReadyPayload =
        serde_json::from_value(ready_d(fixture("dailyuse/ready_unread_counts.json")))
            .expect("ready");
    assert!(ready.unread_counts());
    let by_id = |id: &str| {
        ready
            .read_states
            .iter()
            .find(|state| state.id == sf(id))
            .unwrap_or_else(|| panic!("row {id}"))
    };
    let general = by_id("1554245923565993984");
    assert_eq!(general.mention_count, 1);
    assert_eq!(general.unread_count, Some(7));
    assert_eq!(general.unread_through, Some(sf("1554250000000000009")));
    let news = by_id("1554245923565993985");
    assert_eq!(news.unread_count, Some(UNREAD_COUNT_CAP));
    let staff = by_id("1554245927860961281");
    assert_eq!(staff.unread_count, Some(0), "zero is a count, not absent");
    assert_eq!(staff.unread_through, Some(sf("1554250000000000004")));
    let dm = by_id("1554246065299914752");
    assert_eq!((dm.unread_count, dm.unread_through), (None, None));

    // Written back with the keys, as read.
    let written = serde_json::to_value(general).expect("json");
    assert_eq!(written["unread_count"], json!(7));
    assert_eq!(written["unread_through"], json!("1554250000000000009"));
    assert_eq!(
        serde_json::from_value::<ReadState>(written).expect("again"),
        *general
    );
}

#[test]
fn hostile_counts_read_as_absent() {
    let base = json!({
        "id": "1554245923565993984",
        "mention_count": 2,
        "last_message_id": "1554250000000000001",
        "last_pin_timestamp": null,
        "version": "5"
    });
    let read = |key: &str, value: Value| -> ReadState {
        let mut row = base.clone();
        row[key] = value.clone();
        serde_json::from_value(row).unwrap_or_else(|e| panic!("{key} = {value}: {e}"))
    };
    let rest_is_kept = |state: &ReadState| {
        assert_eq!(state.id, sf("1554245923565993984"));
        assert_eq!(state.mention_count, 2);
        assert_eq!(state.last_message_id, Some(sf("1554250000000000001")));
        assert_eq!(state.version, Some(5));
    };

    for value in [
        json!(-1),
        json!("7"),
        json!(1.5),
        json!(null),
        json!({}),
        json!([]),
        json!(true),
        json!(-9_223_372_036_854_775_807_i64),
        json!(1e300),
    ] {
        let state = read("unread_count", value.clone());
        assert_eq!(state.unread_count, None, "{value}");
        rest_is_kept(&state);
    }
    for (value, expected) in [
        (json!(4_294_967_295_u64), 100),
        (json!(101), 100),
        (json!(u64::MAX), 100),
        (json!(100), 100),
        (json!(99), 99),
        (json!(0), 0),
    ] {
        let state = read("unread_count", value.clone());
        assert_eq!(state.unread_count, Some(expected), "{value}");
        rest_is_kept(&state);
    }

    for value in [
        json!("x"),
        json!(0),
        json!("0"),
        json!(null),
        json!(""),
        json!("-5"),
        json!(-5),
        json!({}),
        json!(1.5),
        json!("99999999999999999999999"),
    ] {
        let state = read("unread_through", value.clone());
        assert_eq!(state.unread_through, None, "{value}");
        rest_is_kept(&state);
    }
    let state = read("unread_through", json!("1554250000000000009"));
    assert_eq!(state.unread_through, Some(sf("1554250000000000009")));

    // A hostile row inside a READY costs nothing else: the row and the session are kept.
    let mut d = ready_d(fixture("dailyuse/ready_unread_counts.json"));
    d["read_states"][0]["unread_count"] = json!("lots");
    d["read_states"][0]["unread_through"] = json!({"id": 1});
    let ready: ReadyPayload = serde_json::from_value(d).expect("ready");
    assert_eq!(ready.read_states.len(), 4);
    assert_eq!(ready.read_states[0].unread_count, None);
    assert_eq!(ready.read_states[0].unread_through, None);
    assert_eq!(ready.read_states[0].mention_count, 1);
}

#[test]
fn identify_flags_carry_bit_30() {
    assert_eq!(IDENTIFY_FLAG_UNREAD_COUNTS, 1 << 30);
    assert_eq!(IDENTIFY_FLAGS, 1_073_741_838);
    assert_eq!(IDENTIFY_FLAGS, 14 | IDENTIFY_FLAG_UNREAD_COUNTS);
    // The three upstream bits are still set.
    assert_eq!(IDENTIFY_FLAGS & 14, 14);
}

#[test]
fn ready_and_discovery_capability() {
    assert_eq!(GATEWAY_FEATURE_UNREAD_COUNTS, "unread_counts");
    let mut d = ready_d(fixture("dailyuse/ready_unread_counts.json"));
    let ready: ReadyPayload = serde_json::from_value(d.clone()).expect("ready");
    assert!(ready.unread_counts());
    assert!(ready.presence_activities());
    d["gateway_features"] = json!(["presence_activities"]);
    let without: ReadyPayload = serde_json::from_value(d.clone()).expect("ready");
    assert!(!without.unread_counts());
    d["gateway_features"] = json!([1, {"unread_counts": true}, "unread_counts "]);
    let odd: ReadyPayload = serde_json::from_value(d).expect("ready");
    assert!(!odd.unread_counts());

    let mut raw = fixture("rest/well_known.json");
    let old: WellKnown = serde_json::from_value(raw.clone()).expect("discovery");
    assert!(!old.unread_counts(), "absent");
    for (flag, expected) in [
        (json!(true), true),
        (json!(false), false),
        (json!("true"), false),
        (json!(1), false),
        (json!(null), false),
    ] {
        raw["features"]["unread_counts"] = flag.clone();
        let doc: WellKnown = serde_json::from_value(raw.clone()).expect("doc");
        assert_eq!(doc.unread_counts(), expected, "{flag}");
    }
}

#[test]
fn a_ready_without_gateway_features_says_no() {
    let mut d = ready_d(fixture("dailyuse/ready_unread_counts.json"));
    d.as_object_mut()
        .expect("object")
        .remove("gateway_features");
    let ready: ReadyPayload = serde_json::from_value(d.clone()).expect("ready");
    assert!(!ready.unread_counts());
    for odd in [
        json!(null),
        json!("unread_counts"),
        json!({"unread_counts": true}),
    ] {
        d["gateway_features"] = odd.clone();
        let ready: ReadyPayload = serde_json::from_value(d.clone()).expect("ready");
        assert!(!ready.unread_counts(), "{odd}");
    }
}

#[test]
fn unread_counts_request_serialises_ids_as_strings() {
    let request = UnreadCountsRequest {
        channel_ids: vec![sf("1554245923565993984"), sf("1554245927860961281")],
    };
    assert_eq!(
        serde_json::to_value(&request).expect("json"),
        json!({"channel_ids": ["1554245923565993984", "1554245927860961281"]})
    );
    let back: UnreadCountsRequest =
        serde_json::from_value(json!({"channel_ids": ["1", "2"]})).expect("request");
    assert_eq!(back.channel_ids, vec![sf("1"), sf("2")]);
}

#[test]
fn batches_cut_at_100() {
    assert_eq!(UnreadCountsRequest::MAX_CHANNELS, 100);
    assert_eq!(UNREAD_COUNT_CAP, 100);
    assert!(UnreadCountsRequest::batches(Vec::new()).is_empty());
    let one = UnreadCountsRequest::batches([sf("7")]);
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].channel_ids, vec![sf("7")]);
    let batches = UnreadCountsRequest::batches((1..=250_u64).map(Snowflake::from));
    assert_eq!(
        batches
            .iter()
            .map(|batch| batch.channel_ids.len())
            .collect::<Vec<_>>(),
        vec![100, 100, 50]
    );
    let flat: Vec<u64> = batches
        .iter()
        .flat_map(|batch| batch.channel_ids.iter().map(|id| id.0))
        .collect();
    assert_eq!(flat, (1..=250).collect::<Vec<_>>(), "in order, none lost");
    let exact = UnreadCountsRequest::batches((1..=200_u64).map(Snowflake::from));
    assert_eq!(exact.len(), 2);
}

#[test]
fn response_fixture_parses() {
    let response: UnreadCountsResponse =
        serde_json::from_value(fixture("dailyuse/unread_counts_response.json")).expect("answer");
    assert_eq!(
        response.unread_counts,
        vec![
            UnreadCountEntry {
                channel_id: sf("1554245923565993984"),
                last_message_id: Some(sf("1554250000000000001")),
                unread_count: 7,
                unread_through: Some(sf("1554250000000000009")),
            },
            UnreadCountEntry {
                channel_id: sf("1554245923565993985"),
                last_message_id: None,
                unread_count: 100,
                unread_through: Some(sf("1554250000000000120")),
            },
            UnreadCountEntry {
                channel_id: sf("1554245927860961281"),
                last_message_id: Some(sf("1554250000000000004")),
                unread_count: 0,
                unread_through: None,
            },
        ]
    );
    // Written back as the wire has it: ids as strings, nulls kept.
    assert_eq!(
        serde_json::to_value(&response).expect("json"),
        fixture("dailyuse/unread_counts_response.json")
    );
}

#[test]
fn a_response_with_a_bad_entry_keeps_the_good_ones() {
    let good = json!({
        "channel_id": "5",
        "last_message_id": "6",
        "unread_count": 3,
        "unread_through": "9"
    });
    let mut entries = vec![good.clone()];
    for bad in [
        json!({"channel_id": "x", "last_message_id": null, "unread_count": 1, "unread_through": null}),
        json!({"last_message_id": null, "unread_count": 1, "unread_through": null}),
        json!({"channel_id": "8", "last_message_id": null, "unread_count": -1, "unread_through": null}),
        json!({"channel_id": "8", "last_message_id": null, "unread_count": "2", "unread_through": null}),
        json!({"channel_id": "8", "last_message_id": null, "unread_through": null}),
        json!({"channel_id": "8", "last_message_id": "y", "unread_count": 2, "unread_through": null}),
        json!({"channel_id": "8", "last_message_id": null, "unread_count": 2, "unread_through": 1.5}),
        json!("8"),
        json!(null),
    ] {
        entries.push(bad);
    }
    entries.push(json!({"channel_id": "10", "unread_count": 4_294_967_295_u64}));
    let response: UnreadCountsResponse =
        serde_json::from_value(json!({"unread_counts": entries})).expect("answer");
    assert_eq!(
        response.unread_counts,
        vec![
            UnreadCountEntry {
                channel_id: sf("5"),
                last_message_id: Some(sf("6")),
                unread_count: 3,
                unread_through: Some(sf("9")),
            },
            UnreadCountEntry {
                channel_id: sf("10"),
                last_message_id: None,
                unread_count: 100,
                unread_through: None,
            },
        ]
    );
    for odd in [
        json!({}),
        json!({"unread_counts": null}),
        json!({"unread_counts": 3}),
    ] {
        let response: UnreadCountsResponse =
            serde_json::from_value(odd.clone()).expect("odd answer");
        assert!(response.unread_counts.is_empty(), "{odd}");
    }
}
