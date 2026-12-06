//! Activities in presence and the capability flag (game activity spec §5.1, plan Task 4),
//! against the fixtures of Task 1 (`fixtures/gateway/*activit*.json`; hand-written, and
//! checked member by member against the merged server commit `a654f1286` by Task 19:
//! `docs/superpowers/research/2026-11-21-activity-spikes.md` §1.2 and §1.5).

use std::path::PathBuf;
use std::time::Duration;

use fluxer_proto::gateway::{
    Envelope, GatewayEvent, MemberListItem, MemberListOp, PresenceUpdate, ReadyPayload,
};
use fluxer_proto::models::{
    ACTIVITY_MAX_AGE, ACTIVITY_NAME_LIMIT, Activity, ActivityKind, Presence, WellKnown,
    activities_from_json,
};
use fluxer_proto::{Timestamp, UserStatus};
use proptest::prelude::*;
use serde_json::{Value, json};

/// 2026-11-21T18:30:00.000Z, the start time of the fixtures.
const START_MS: i64 = 1_795_285_800_000;

fn fixture(dir: &str, name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(dir)
        .join(name);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn ms(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(millis).expect("in range")
}

fn quest(started_at: Option<Timestamp>) -> Activity {
    Activity {
        kind: ActivityKind::Playing,
        name: "Example Quest".to_owned(),
        started_at,
        steam_app_id: None,
        icon: None,
    }
}

fn presence_update(name: &str) -> Presence {
    let frame: Envelope = serde_json::from_value(fixture("gateway", name)).expect("envelope");
    let GatewayEvent::PresenceUpdate(presence) =
        GatewayEvent::from_dispatch(&frame.t.expect("t"), frame.d.expect("d")).expect("dispatch")
    else {
        panic!("{name} is a PRESENCE_UPDATE")
    };
    *presence
}

fn presence_with(activities: Value) -> Presence {
    serde_json::from_value(json!({
        "user": {"id": "1554240000000000002"},
        "status": "online",
        "activities": activities,
    }))
    .expect("a presence parses whatever its activities")
}

// ---- The fixtures of Task 1 ----

#[test]
fn fixture_presence_update_with_activity() {
    let presence = presence_update("presence_update_activity.json");
    assert_eq!(presence.activities, [quest(Some(ms(START_MS)))]);
    assert_eq!(presence.custom_status, None);
}

#[test]
fn fixture_presence_update_with_activity_and_custom_status() {
    let presence = presence_update("presence_update_activity_and_custom_status.json");
    assert_eq!(presence.activities, [quest(None)]);
    assert_eq!(presence.status, UserStatus::Dnd);
    assert_eq!(
        presence
            .custom_status
            .as_ref()
            .and_then(|status| status.text.as_deref()),
        Some("heads down")
    );
}

#[test]
fn fixture_presence_update_with_unknown_entries() {
    let presence = presence_update("presence_update_activity_unknown.json");
    assert_eq!(presence.activities, [quest(Some(ms(START_MS)))]);
}

#[test]
fn fixture_ready_presences_and_gateway_features() {
    let frame = fixture("gateway", "ready_presences_activities.json");
    let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
    assert_eq!(ready.presences.len(), 1);
    assert_eq!(ready.presences[0].activities, [quest(None)]);
    assert_eq!(ready.gateway_features, ["presence_activities"]);
    assert!(ready.presence_activities());

    let old = fixture("gateway", "ready.json");
    let old: ReadyPayload = serde_json::from_value(old["d"].clone()).expect("ready");
    assert!(old.gateway_features.is_empty());
    assert!(!old.presence_activities(), "a READY without the list");
}

#[test]
fn ready_gateway_features_are_read_leniently() {
    let mut frame = fixture("gateway", "ready.json");
    for (features, expected) in [
        (json!(null), false),
        (json!("presence_activities"), false),
        (json!({"presence_activities": true}), false),
        (json!([1, 2]), false),
        (json!(["other"]), false),
        (json!([1, "presence_activities"]), true),
        (json!(["other", "presence_activities"]), true),
    ] {
        frame["d"]["gateway_features"] = features.clone();
        let ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
        assert_eq!(ready.presence_activities(), expected, "{features}");
    }
}

#[test]
fn fixture_member_list_rows() {
    let frame: Envelope =
        serde_json::from_value(fixture("gateway", "member_list_update_activities.json"))
            .expect("envelope");
    let GatewayEvent::GuildMemberListUpdate(list) =
        GatewayEvent::from_dispatch(&frame.t.expect("t"), frame.d.expect("d")).expect("dispatch")
    else {
        panic!("GUILD_MEMBER_LIST_UPDATE")
    };
    let MemberListOp::Sync { items, .. } = &list.ops[0] else {
        panic!("SYNC")
    };
    let rows: Vec<Vec<Activity>> = items
        .iter()
        .filter_map(|item| match item {
            MemberListItem::Member(member) => Some(
                member
                    .presence
                    .as_ref()
                    .map(|presence| presence.activities.clone())
                    .unwrap_or_default(),
            ),
            _ => None,
        })
        .collect();
    assert_eq!(
        rows,
        [vec![], vec![quest(Some(ms(START_MS)))], vec![]],
        "charlie none, ada Example Quest, relay's offline row (no key) none"
    );
}

#[test]
fn fixture_op3_frames() {
    for (name, activities) in [
        (
            "op3_presence_activity.json",
            vec![quest(Some(ms(START_MS)))],
        ),
        ("op3_presence_no_activity.json", vec![]),
    ] {
        let wire = fixture("gateway", name);
        let update: PresenceUpdate = serde_json::from_value(wire["d"].clone()).expect("op 3");
        assert_eq!(update.activities, Some(activities.clone()), "{name}");
        let built = PresenceUpdate {
            status: UserStatus::Online,
            afk: false,
            mobile: false,
            custom_status: None,
            activities: Some(activities),
        };
        assert_eq!(
            serde_json::to_value(Envelope::presence_update(&built)).expect("json"),
            wire,
            "{name} byte for byte"
        );
    }
}

#[test]
fn fixture_well_known_flag() {
    let doc: WellKnown =
        serde_json::from_value(fixture("gateway", "well_known_presence_activities.json"))
            .expect("discovery");
    assert!(doc.presence_activities());
    let old: WellKnown =
        serde_json::from_value(fixture("rest", "well_known.json")).expect("discovery");
    assert!(!old.presence_activities(), "absent");
}

#[test]
fn well_known_flag_true_false_absent_not_a_boolean() {
    let mut doc = fixture("gateway", "well_known_presence_activities.json");
    for (flag, expected) in [
        (Some(json!(true)), true),
        (Some(json!(false)), false),
        (None, false),
        (Some(json!(null)), false),
        (Some(json!("true")), false),
        (Some(json!(1)), false),
    ] {
        match &flag {
            Some(value) => doc["features"]["presence_activities"] = value.clone(),
            None => {
                doc["features"]
                    .as_object_mut()
                    .expect("features")
                    .remove("presence_activities");
            }
        }
        let parsed: WellKnown = serde_json::from_value(doc.clone()).expect("discovery");
        assert_eq!(parsed.presence_activities(), expected, "{flag:?}");
    }
    doc["features"] = json!("not an object");
    let parsed: WellKnown = serde_json::from_value(doc).expect("discovery");
    assert!(!parsed.presence_activities());
}

// ---- The lenient reader ----

#[test]
fn missing_key_is_empty() {
    let presence: Presence = serde_json::from_value(json!({
        "user": {"id": "1554240000000000002"},
        "status": "online",
    }))
    .expect("presence");
    assert!(presence.activities.is_empty());
}

#[test]
fn null_is_empty() {
    assert!(presence_with(json!(null)).activities.is_empty());
    assert!(activities_from_json(&json!(null)).is_empty());
}

#[test]
fn not_an_array_is_empty() {
    for value in [
        json!("Example Quest"),
        json!(0),
        json!(true),
        json!({"type": 0, "name": "Example Quest"}),
    ] {
        assert!(activities_from_json(&value).is_empty(), "{value}");
        assert!(presence_with(value).activities.is_empty());
    }
}

#[test]
fn entry_not_an_object_is_skipped() {
    let read = activities_from_json(&json!([
        "Example Quest",
        0,
        null,
        [],
        {"type": 0, "name": "Example Quest"}
    ]));
    assert_eq!(read, [quest(None)]);
}

#[test]
fn nameless_entry_is_skipped() {
    assert!(activities_from_json(&json!([{"type": 0}])).is_empty());
    assert!(activities_from_json(&json!([{"type": 0, "name": null}])).is_empty());
    assert!(activities_from_json(&json!([{"type": 0, "name": 7}])).is_empty());
}

#[test]
fn blank_name_is_skipped() {
    assert!(activities_from_json(&json!([{"type": 0, "name": ""}])).is_empty());
    assert!(activities_from_json(&json!([{"type": 0, "name": "  \t "}])).is_empty());
    assert!(activities_from_json(&json!([{"type": 0, "name": "\u{202e}\u{000c} "}])).is_empty());
}

#[test]
fn unknown_type_is_skipped() {
    for kind in [
        json!(1),
        json!(2),
        json!(-1),
        json!("0"),
        json!(null),
        json!(0.5),
    ] {
        assert!(
            activities_from_json(&json!([{"type": kind, "name": "Example Quest"}])).is_empty(),
            "{kind}"
        );
    }
    assert!(activities_from_json(&json!([{"name": "Example Quest"}])).is_empty());
}

#[test]
fn extra_members_are_ignored() {
    let read = activities_from_json(&json!([{
        "type": 0,
        "name": "Example Quest",
        "started_at": START_MS,
        "details": "x",
        "assets": {"large_image": "y"},
        "party": null,
    }]));
    assert_eq!(read, [quest(Some(ms(START_MS)))]);
}

#[test]
fn bad_started_at_reads_as_no_time() {
    for at in [
        json!("yesterday"),
        json!(true),
        json!({}),
        json!([]),
        json!(null),
        json!(1.5),
        json!(u64::MAX),
        json!(i64::MAX),
    ] {
        assert_eq!(
            activities_from_json(&json!([{"type": 0, "name": "Example Quest", "started_at": at}])),
            [quest(None)],
            "{at}"
        );
    }
}

#[test]
fn started_at_reads_milliseconds_and_iso() {
    assert_eq!(
        activities_from_json(
            &json!([{"type": 0, "name": "Example Quest", "started_at": START_MS}])
        ),
        [quest(Some(ms(START_MS)))]
    );
    assert_eq!(
        activities_from_json(&json!([{
            "type": 0,
            "name": "Example Quest",
            "started_at": "2026-11-21T18:30:00.000Z"
        }])),
        [quest(Some(ms(START_MS)))]
    );
}

#[test]
fn started_at_is_written_as_integer_milliseconds() {
    assert_eq!(
        serde_json::to_value(quest(Some(ms(START_MS)))).expect("json"),
        json!({"type": 0, "name": "Example Quest", "started_at": START_MS})
    );
    assert_eq!(
        serde_json::to_value(quest(None)).expect("json"),
        json!({"type": 0, "name": "Example Quest"}),
        "no started_at, not null"
    );
}

#[test]
fn long_name_is_cut() {
    let long = "a".repeat(ACTIVITY_NAME_LIMIT + 10);
    let read = activities_from_json(&json!([{"type": 0, "name": long}]));
    assert_eq!(read[0].name, "a".repeat(ACTIVITY_NAME_LIMIT));

    // The limit counts UTF-16 code units, as the server does: a character outside the BMP
    // is two, and the cut never splits one.
    let wide = "\u{1F3AE}".repeat(ACTIVITY_NAME_LIMIT);
    let read = activities_from_json(&json!([{"type": 0, "name": wide}]));
    assert_eq!(read[0].name, "\u{1F3AE}".repeat(ACTIVITY_NAME_LIMIT / 2));
    assert_eq!(read[0].name.encode_utf16().count(), ACTIVITY_NAME_LIMIT);

    let odd = format!("a{}", "\u{1F3AE}".repeat(ACTIVITY_NAME_LIMIT));
    let read = activities_from_json(&json!([{"type": 0, "name": odd}]));
    assert!(read[0].name.encode_utf16().count() <= ACTIVITY_NAME_LIMIT);
    assert_eq!(read[0].name.encode_utf16().count(), ACTIVITY_NAME_LIMIT - 1);

    let trimmed = activities_from_json(&json!([{"type": 0, "name": "  Example Quest  "}]));
    assert_eq!(trimmed, [quest(None)]);
}

#[test]
fn first_valid_entry_wins() {
    let read = activities_from_json(&json!([
        {"type": 2, "name": "Example Song"},
        {"type": 0, "name": ""},
        {"type": 0, "name": "Example Quest"},
        {"type": 0, "name": "Second Example"},
    ]));
    assert_eq!(read, [quest(None)]);
}

#[test]
fn malformed_activities_do_not_fail_the_presence() {
    for value in [
        json!("x"),
        json!(42),
        json!({"type": 0}),
        json!([[], {}, null, {"type": "zero", "name": {}}]),
    ] {
        let presence = presence_with(value.clone());
        assert!(presence.activities.is_empty(), "{value}");
        assert_eq!(presence.status, UserStatus::Online);
    }
}

#[test]
fn single_activity_deserializes_and_round_trips() {
    let activity: Activity =
        serde_json::from_value(json!({"type": 0, "name": "Example Quest", "started_at": START_MS}))
            .expect("activity");
    assert_eq!(activity, quest(Some(ms(START_MS))));
    assert!(serde_json::from_value::<Activity>(json!({"type": 3, "name": "x"})).is_err());
}

#[test]
fn presence_writes_activities_only_when_some() {
    let empty = presence_with(json!([]));
    let written = serde_json::to_value(&empty).expect("json");
    assert!(written.get("activities").is_none(), "{written}");

    let playing = presence_with(json!([{"type": 0, "name": "Example Quest"}]));
    let written = serde_json::to_value(&playing).expect("json");
    assert_eq!(
        written["activities"],
        json!([{"type": 0, "name": "Example Quest"}])
    );
}

// ---- Op 3 and Identify's presence ----

fn update(activities: Option<Vec<Activity>>) -> PresenceUpdate {
    PresenceUpdate {
        status: UserStatus::Online,
        afk: false,
        mobile: false,
        custom_status: None,
        activities,
    }
}

#[test]
fn update_none_writes_no_key() {
    let written = serde_json::to_value(update(None)).expect("json");
    assert_eq!(
        written,
        json!({"status": "online", "afk": false, "mobile": false, "custom_status": null})
    );
}

#[test]
fn update_empty_writes_empty_array() {
    let written = serde_json::to_value(update(Some(vec![]))).expect("json");
    assert_eq!(written["activities"], json!([]));
}

#[test]
fn update_entry_without_time_writes_no_started_at() {
    let written = serde_json::to_value(update(Some(vec![quest(None)]))).expect("json");
    assert_eq!(
        written["activities"],
        json!([{"type": 0, "name": "Example Quest"}])
    );
}

#[test]
fn update_round_trips() {
    for activities in [
        None,
        Some(vec![]),
        Some(vec![quest(None)]),
        Some(vec![quest(Some(ms(START_MS)))]),
    ] {
        let value = update(activities);
        let back: PresenceUpdate =
            serde_json::from_value(serde_json::to_value(&value).expect("json")).expect("parse");
        assert_eq!(back, value);
    }
    let read = |activities: Value| -> Option<Vec<Activity>> {
        let mut wire =
            json!({"status": "online", "afk": false, "mobile": false, "custom_status": null});
        wire["activities"] = activities;
        serde_json::from_value::<PresenceUpdate>(wire)
            .expect("op 3")
            .activities
    };
    assert_eq!(read(json!(null)), Some(vec![]));
    assert_eq!(read(json!([])), Some(vec![]));
    assert_eq!(read(json!("garbage")), Some(vec![]));
}

#[test]
fn existing_op3_fixtures_unchanged() {
    // Today's frame: the op 3 fixtures without their `activities` key are what a client that
    // does not know the capability sends, and a frame built with `activities: None` is that.
    for name in [
        "op3_presence_activity.json",
        "op3_presence_no_activity.json",
    ] {
        let mut wire = fixture("gateway", name);
        wire["d"].as_object_mut().expect("d").remove("activities");
        let today: PresenceUpdate = serde_json::from_value(wire["d"].clone()).expect("op 3");
        assert_eq!(today.activities, None, "absent reads as None");
        assert_eq!(
            serde_json::to_value(Envelope::presence_update(&today)).expect("json"),
            wire
        );
    }
}

// ---- Building the own activity ----

#[test]
fn playing_trims_and_ellipsises() {
    let played = Activity::playing("  Example Quest\u{000c} ", None).expect("a name");
    assert_eq!(played, quest(None));
    let played = Activity::playing("\u{202e}Example Quest", None).expect("a name");
    assert_eq!(played.name, "Example Quest");
    assert_eq!(Activity::playing("   ", None), None);
    assert_eq!(Activity::playing("\u{202e}\u{000c}", None), None);

    let exact = "a".repeat(ACTIVITY_NAME_LIMIT);
    assert_eq!(
        Activity::playing(&exact, None).expect("a name").name,
        exact,
        "at the limit: unchanged"
    );
    let long = "a".repeat(ACTIVITY_NAME_LIMIT + 1);
    let cut = Activity::playing(&long, None).expect("a name").name;
    assert_eq!(
        cut,
        format!("{}\u{2026}", "a".repeat(ACTIVITY_NAME_LIMIT - 1))
    );
    assert_eq!(cut.encode_utf16().count(), ACTIVITY_NAME_LIMIT);

    let wide = "\u{1F3AE}".repeat(ACTIVITY_NAME_LIMIT);
    let cut = Activity::playing(&wide, None).expect("a name").name;
    assert!(cut.ends_with('\u{2026}'));
    assert!(cut.encode_utf16().count() <= ACTIVITY_NAME_LIMIT);
    assert_eq!(cut.encode_utf16().count(), ACTIVITY_NAME_LIMIT - 1);
}

#[test]
fn playing_truncates_to_seconds() {
    let played = Activity::playing("Example Quest", Some(ms(START_MS + 999))).expect("a name");
    assert_eq!(played.started_at, Some(ms(START_MS)));
    let played = Activity::playing("Example Quest", Some(ms(START_MS))).expect("a name");
    assert_eq!(played.started_at, Some(ms(START_MS)));
    assert_eq!(played.kind, ActivityKind::Playing);
    let before_1970 = Activity::playing("Example Quest", Some(ms(-1_500))).expect("a name");
    assert_eq!(
        before_1970.started_at, None,
        "the server refuses a negative start"
    );
}

#[test]
fn limits_are_the_servers() {
    assert_eq!(ACTIVITY_NAME_LIMIT, 128);
    assert_eq!(ACTIVITY_MAX_AGE, Duration::from_secs(364 * 24 * 60 * 60));
}

#[test]
fn debug_prints_no_name() {
    let activity = quest(Some(ms(START_MS)));
    assert_eq!(format!("{activity:?}"), "Activity(Playing)");
    let presence = presence_update("presence_update_activity.json");
    assert!(!format!("{presence:?}").contains("Example Quest"));
    assert!(!format!("{presence:#?}").contains("Example Quest"));
    let op3 = update(Some(vec![activity]));
    assert!(!format!("{op3:?}").contains("Example Quest"));
}

// ---- Properties ----

fn any_json() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(Value::from),
        any::<u64>().prop_map(Value::from),
        any::<f64>()
            .prop_map(|f| serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number)),
        ".{0,200}".prop_map(Value::String),
        Just(json!(0)),
        Just(json!("name")),
        Just(json!("type")),
        Just(json!("started_at")),
    ];
    leaf.prop_recursive(4, 64, 8, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
            prop::collection::vec(
                (
                    prop_oneof![
                        Just("type".to_owned()),
                        Just("name".to_owned()),
                        Just("started_at".to_owned()),
                        "[a-z]{1,6}"
                    ],
                    inner
                ),
                0..5
            )
            .prop_map(|entries| Value::Object(entries.into_iter().collect())),
        ]
    })
}

proptest! {
    #[test]
    fn from_json_never_panics(value in any_json()) {
        let one = Activity::from_json(&value);
        let all = activities_from_json(&value);
        prop_assert!(all.len() <= 1);
        if let Some(activity) = one {
            prop_assert!(!activity.name.trim().is_empty());
            prop_assert!(activity.name.encode_utf16().count() <= ACTIVITY_NAME_LIMIT);
        }
        let wrapped = activities_from_json(&Value::Array(vec![value]));
        prop_assert!(wrapped.len() <= 1);
    }

    #[test]
    fn presence_with_any_activities_value_parses(value in any_json()) {
        let presence = presence_with(value);
        prop_assert!(presence.activities.len() <= 1);
        prop_assert_eq!(presence.status, UserStatus::Online);
    }

    #[test]
    fn playing_never_exceeds_the_limit(name in ".{0,300}", at in any::<i64>()) {
        if let Some(activity) = Activity::playing(&name, Timestamp::from_unix_millis(at)) {
            prop_assert!(activity.name.encode_utf16().count() <= ACTIVITY_NAME_LIMIT);
            prop_assert!(!activity.name.is_empty());
            if let Some(start) = activity.started_at {
                prop_assert_eq!(start.unix_millis() % 1000, 0);
                prop_assert!(start.unix_millis() >= 0);
            }
            let back: Activity =
                serde_json::from_value(serde_json::to_value(&activity).expect("json")).expect("read back");
            prop_assert_eq!(back, activity);
        }
    }
}
