//! Game icons on activities (game icons spec §5, client plan Task 1): the activity's `icon`
//! read leniently, `steam_app_id` written only, the `game_icons` capability and the own
//! lookup's answer, against the hand-written fixtures under `fixtures/`.

use std::num::NonZeroU32;
use std::path::PathBuf;

use fluxer_proto::gateway::{Envelope, GatewayEvent, PresenceUpdate, ReadyPayload};
use fluxer_proto::models::{
    Activity, ActivityKind, GameIcon, IconHash, IconSource, OwnGameIcon, Presence, WellKnown,
};
use fluxer_proto::{Timestamp, UserStatus};
use serde_json::{Value, json};

/// 2026-11-21T18:30:00.000Z, the start time of the fixtures.
const START_MS: i64 = 1_795_285_800_000;
/// The made-up hash of the fixtures.
const HASH: &str = "3f9c0a7d12e4b8a6";
/// Hades' app id, the example of spec §5.1.
const HADES: u32 = 1_145_360;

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

fn steam_icon() -> GameIcon {
    GameIcon {
        source: IconSource::Steam,
        hash: IconHash::parse(HASH).expect("16 lowercase hex"),
        cover: None,
    }
}

fn hades() -> NonZeroU32 {
    NonZeroU32::new(HADES).expect("not zero")
}

fn quest() -> Activity {
    Activity::playing("Example Quest", Some(ms(START_MS))).expect("a name")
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

fn op3(activities: Vec<Activity>) -> Value {
    let update = PresenceUpdate {
        status: UserStatus::Online,
        afk: false,
        mobile: false,
        custom_status: None,
        activities: Some(activities),
    };
    serde_json::to_value(Envelope::presence_update(&update)).expect("json")
}

/// Whether `text` holds a run of 16 hex digits.
fn has_hex16(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes
        .windows(16)
        .any(|run| run.iter().all(u8::is_ascii_hexdigit))
}

#[test]
fn presence_with_icon_parses() {
    let presence = presence_update("presence_update_activity_icon.json");
    assert_eq!(presence.activities.len(), 1);
    let activity = &presence.activities[0];
    assert_eq!(activity.name, "Example Quest");
    assert_eq!(activity.started_at, Some(ms(START_MS)));
    assert_eq!(activity.icon, Some(steam_icon()));
    assert_eq!(activity.icon.expect("icon").hash.to_string(), HASH);
    assert_eq!(activity.steam_app_id, None);
}

#[test]
fn garbage_icons_read_as_none() {
    let doc = fixture("gateway", "presence_update_activity_icon_bad.json");
    let entries = doc["entries"].as_array().expect("entries");
    assert!(
        entries.len() >= 11,
        "every case of the plan is in the fixture"
    );
    for entry in entries {
        let activity = Activity::from_json(entry)
            .unwrap_or_else(|| panic!("the entry still reads: {}", entry["icon"]));
        assert_eq!(activity.name, "Example Quest");
        assert_eq!(activity.started_at, Some(ms(START_MS)));
        assert_eq!(activity.icon, None, "icon {}", entry["icon"]);
        assert_eq!(GameIcon::from_json(&entry["icon"]), None);
    }
}

#[test]
fn unknown_source_reads_as_none() {
    let presence = presence_update("presence_update_activity_icon_unknown_source.json");
    assert_eq!(presence.activities.len(), 1);
    assert_eq!(presence.activities[0].name, "Example Quest");
    assert_eq!(presence.activities[0].icon, None);
}

#[test]
fn unknown_members_still_ignored() {
    let entry = json!({
        "type": 0,
        "name": "Example Quest",
        "started_at": START_MS,
        "party": {"size": 3},
        "icon": {"source": "steam", "hash": HASH, "frames": 4, "url": "https://evil.example/a"},
    });
    let activity = Activity::from_json(&entry).expect("reads");
    assert_eq!(activity.icon, Some(steam_icon()));
}

#[test]
fn icon_hash_parse_and_display() {
    let hash = IconHash::parse(HASH).expect("parses");
    assert_eq!(hash.to_string(), HASH);
    assert_eq!(
        IconHash::parse("0000000000000000")
            .expect("zeros")
            .to_string(),
        "0000000000000000"
    );
    assert_eq!(
        IconHash::parse("ffffffffffffffff").expect("fs").to_string(),
        "ffffffffffffffff"
    );
    for bad in [
        "",
        "3f9c0a7d12e4b8a",
        "3f9c0a7d12e4b8a6f",
        "3F9C0A7D12E4B8A6",
        "3f9c0a7d12e4b8aG",
        "+f9c0a7d12e4b8a6",
        " 3f9c0a7d12e4b8a",
        "3f9c0a7d12e4b8é",
    ] {
        assert_eq!(IconHash::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn steam_app_id_written_only_when_some() {
    let with = op3(vec![quest().with_steam_app_id(hades())]);
    assert_eq!(with, fixture("gateway", "op3_presence_activity_steam.json"));
    let without = op3(vec![quest()]);
    assert_eq!(without, fixture("gateway", "op3_presence_activity.json"));
    // Also as text: the key is absent, not `null`.
    let text = serde_json::to_string(&quest()).expect("json");
    assert!(!text.contains("steam_app_id"), "{text}");
}

#[test]
fn steam_app_id_written_at_the_extremes() {
    for id in [1, u32::MAX] {
        let activity = quest().with_steam_app_id(NonZeroU32::new(id).expect("not zero"));
        let wire = serde_json::to_value(&activity).expect("json");
        assert_eq!(wire["steam_app_id"], json!(id));
    }
}

#[test]
fn icon_is_never_written() {
    let mut activity = quest();
    activity.icon = Some(steam_icon());
    let wire = serde_json::to_value(&activity).expect("json");
    assert_eq!(
        wire,
        json!({"type": 0, "name": "Example Quest", "started_at": START_MS})
    );
}

#[test]
fn steam_app_id_from_server_is_ignored() {
    let entry = json!({
        "type": 0,
        "name": "Example Quest",
        "started_at": START_MS,
        "steam_app_id": HADES,
    });
    let activity = Activity::from_json(&entry).expect("reads");
    assert_eq!(activity.steam_app_id, None);
    assert_eq!(activity, quest());
    // Through the own presence's reader too (op 3 read back).
    let frame = fixture("gateway", "op3_presence_activity_steam.json");
    let update: PresenceUpdate = serde_json::from_value(frame["d"].clone()).expect("op 3");
    assert_eq!(update.activities, Some(vec![quest()]));
}

#[test]
fn debug_prints_neither_id_nor_hash() {
    let mut activity = quest().with_steam_app_id(hades());
    activity.icon = Some(steam_icon());
    let own = OwnGameIcon {
        icon: Some(steam_icon()),
    };
    let printed = [
        format!("{activity:?}"),
        format!("{activity:#?}"),
        format!("{:?}", steam_icon()),
        format!("{:?}", steam_icon().hash),
        format!("{:?}", IconSource::Steam),
        format!("{own:?}"),
        format!("{own:#?}"),
    ];
    for text in &printed {
        assert!(!text.contains(&HADES.to_string()), "{text}");
        assert!(!has_hex16(text), "{text}");
        assert!(!text.contains("Example Quest"), "{text}");
    }
    assert_eq!(printed[0], "Activity(Playing, icon)");
    assert_eq!(format!("{:?}", quest()), "Activity(Playing)");
    assert_eq!(printed[2], "GameIcon(Steam)");
}

/// An op 3 holds the game's name and its Steam app id in `d`, and `Effect::SendGateway`
/// carries the envelope, so the envelope's `Debug` (any `{:?}` of an effect list, a failed
/// `assert_eq!`) leaves the payload of the frames that carry the user's own data out: op 3,
/// and Identify and Resume, which hold the token. Other frames print as before.
#[test]
fn envelope_debug_redacts_presence_identify_and_resume() {
    use fluxer_proto::gateway::Opcode;
    let update = PresenceUpdate {
        status: UserStatus::Online,
        afk: false,
        mobile: false,
        custom_status: None,
        activities: Some(vec![quest().with_steam_app_id(hades())]),
    };
    let op3 = Envelope::presence_update(&update);
    let identify = Envelope::new(
        Opcode::Identify,
        Some(json!({"token": "secret-token-value",
            "presence": {"activities": [{"name": "Example Quest", "steam_app_id": HADES}]}})),
    );
    let resume = Envelope::new(
        Opcode::Resume,
        Some(json!({"token": "secret-token-value", "session_id": "s", "seq": 3})),
    );
    for envelope in [&op3, &identify, &resume] {
        for text in [format!("{envelope:?}"), format!("{envelope:#?}")] {
            assert!(!text.contains(&HADES.to_string()), "{text}");
            assert!(!text.contains("Example Quest"), "{text}");
            assert!(!text.contains("steam_app_id"), "{text}");
            assert!(!text.contains("secret-token-value"), "{text}");
            assert!(text.contains("redacted"), "{text}");
        }
    }
    assert_eq!(
        format!("{op3:?}"),
        "Envelope { op: PresenceUpdate, d: <redacted>, s: None, t: None }"
    );
    // The frame itself is untouched: only its `Debug` hides the payload.
    assert_eq!(
        serde_json::to_value(&op3).expect("json")["d"]["activities"][0]["steam_app_id"],
        json!(HADES)
    );
    // A heartbeat (or any other frame) prints its payload as before.
    assert_eq!(
        format!("{:?}", Envelope::heartbeat(Some(7))),
        "Envelope { op: Heartbeat, d: Some(Number(7)), s: None, t: None }"
    );
}

/// Dispatches that carry other users' presences (their games and icon hashes) print without
/// their payload too (whole-branch review, item 6); any other dispatch prints it.
#[test]
fn envelope_debug_redacts_presence_dispatches() {
    for name in [
        "presence_update_activity_icon.json",
        "ready_game_icons.json",
    ] {
        let frame: Envelope = serde_json::from_value(fixture("gateway", name)).expect("frame");
        for text in [format!("{frame:?}"), format!("{frame:#?}")] {
            assert!(!has_hex16(text.as_str()), "{name}: {text}");
            assert!(!text.contains("Example Quest"), "{name}: {text}");
            assert!(text.contains("<redacted>"), "{name}: {text}");
        }
    }
    let typing = Envelope {
        op: fluxer_proto::gateway::Opcode::Dispatch,
        d: Some(json!({"channel_id": "1"})),
        s: Some(4),
        t: Some("TYPING_START".to_owned()),
    };
    assert!(format!("{typing:?}").contains("channel_id"));
}

#[test]
fn well_known_and_ready_flags() {
    let doc: WellKnown =
        serde_json::from_value(fixture("instance", "well_known_game_icons.json")).expect("doc");
    assert!(doc.game_icons());
    assert!(doc.presence_activities());
    let old: WellKnown =
        serde_json::from_value(fixture("rest", "well_known.json")).expect("discovery");
    assert!(!old.game_icons(), "absent");
    let mut raw = fixture("instance", "well_known_game_icons.json");
    for (flag, expected) in [
        (json!(true), true),
        (json!(false), false),
        (json!("true"), false),
        (json!(1), false),
        (json!(null), false),
    ] {
        raw["features"]["game_icons"] = flag.clone();
        let doc: WellKnown = serde_json::from_value(raw.clone()).expect("doc");
        assert_eq!(doc.game_icons(), expected, "{flag}");
    }

    let ready: ReadyPayload =
        serde_json::from_value(fixture("gateway", "ready_game_icons.json")["d"].clone())
            .expect("ready");
    assert!(ready.game_icons());
    assert!(ready.presence_activities());
    // The fixture's icon carries its cover picture too (#1523).
    assert_eq!(
        ready.presences[0].activities[0].icon,
        Some(steam_icon_with_cover())
    );
    let without: ReadyPayload =
        serde_json::from_value(fixture("gateway", "ready_activity.json")["d"].clone())
            .expect("ready");
    assert!(!without.game_icons());
}

#[test]
fn own_game_icon_reads_icon_and_null() {
    let answer: OwnGameIcon =
        serde_json::from_value(fixture("rest", "own_game_icon.json")).expect("answer");
    assert_eq!(answer.icon, Some(steam_icon()));
    let null: OwnGameIcon =
        serde_json::from_value(fixture("rest", "own_game_icon_null.json")).expect("answer");
    assert_eq!(null.icon, None);
    for garbage in [
        json!({}),
        json!({"icon": "3f9c0a7d12e4b8a6"}),
        json!({"icon": {"source": "epic", "hash": HASH}}),
        json!({"icon": {"source": "steam", "hash": "../../x"}}),
        json!({"icon": [1, 2]}),
        json!([]),
        json!("icon"),
        json!(null),
        json!(7),
    ] {
        let answer: OwnGameIcon =
            serde_json::from_value(garbage.clone()).expect("an answer never fails to read");
        assert_eq!(answer.icon, None, "{garbage}");
    }
}

#[test]
fn activity_without_icon_still_equal_to_todays() {
    // The two new fields default to `None`, so today's activities compare equal.
    let today = Activity {
        kind: ActivityKind::Playing,
        name: "Example Quest".to_owned(),
        started_at: Some(ms(START_MS)),
        steam_app_id: None,
        icon: None,
    };
    assert_eq!(today, quest());
    assert_eq!(
        presence_update("presence_update_activity.json").activities,
        [today]
    );
}

/// The cover picture's made-up hash (#1523).
const COVER: &str = "6a1e5c3b9d07f24e";

fn steam_icon_with_cover() -> GameIcon {
    steam_icon().with_cover(IconHash::parse(COVER).expect("16 lowercase hex"))
}

/// #1523: an `icon` may carry `cover`, read with the icon (a presence and the own lookup).
#[test]
fn icon_with_cover_parses() {
    let presence = presence_update("presence_update_activity_icon_cover.json");
    let icon = presence.activities[0].icon.expect("icon");
    assert_eq!(icon, steam_icon_with_cover());
    assert_eq!(icon.hash.to_string(), HASH);
    assert_eq!(icon.cover.expect("cover").to_string(), COVER);
    let answer: OwnGameIcon =
        serde_json::from_value(fixture("rest", "own_game_icon_cover.json")).expect("answer");
    assert_eq!(answer.icon, Some(steam_icon_with_cover()));
    // An old server's icon has no cover.
    assert_eq!(steam_icon().cover, None);
    assert_eq!(
        presence_update("presence_update_activity_icon.json").activities[0].icon,
        Some(steam_icon())
    );
}

/// #1523: a malformed `cover` is dropped and the icon stays; a malformed icon is still no
/// icon, whatever its cover.
#[test]
fn malformed_cover_is_dropped_icon_stays() {
    for cover in [
        json!(null),
        json!(""),
        json!("6A1E5C3B9D07F24E"),
        json!("6a1e5c3b9d07f24"),
        json!("6a1e5c3b9d07f24e0"),
        json!("../../../x/y.webp"),
        json!("6a1e5c3b9d07f24g"),
        json!(7),
        json!(["6a1e5c3b9d07f24e"]),
        json!({"hash": COVER}),
        json!(true),
    ] {
        let entry = json!({
            "type": 0,
            "name": "Example Quest",
            "started_at": START_MS,
            "icon": {"source": "steam", "hash": HASH, "cover": cover},
        });
        let activity = Activity::from_json(&entry).expect("the activity reads");
        assert_eq!(activity.icon, Some(steam_icon()), "cover {cover}");
        let answer = OwnGameIcon::from_json(&json!({"icon": entry["icon"].clone()}));
        assert_eq!(answer.icon, Some(steam_icon()), "lookup with cover {cover}");
    }
    for icon in [
        json!({"source": "steam", "hash": "bad", "cover": COVER}),
        json!({"source": "epic", "hash": HASH, "cover": COVER}),
        json!({"cover": COVER}),
    ] {
        assert_eq!(GameIcon::from_json(&icon), None, "{icon}");
    }
}

/// The cover is written back only where the server's shape is written (fixtures, the
/// devserver), never in the client's own activity; `Debug` names it without its hash.
#[test]
fn cover_serialises_like_the_server_and_debug_hides_it() {
    assert_eq!(
        serde_json::to_value(steam_icon_with_cover()).expect("json"),
        json!({"source": "steam", "hash": HASH, "cover": COVER})
    );
    assert_eq!(
        serde_json::to_value(steam_icon()).expect("json"),
        json!({"source": "steam", "hash": HASH})
    );
    let mut activity = quest();
    activity.icon = Some(steam_icon_with_cover());
    assert_eq!(
        serde_json::to_value(&activity).expect("json"),
        json!({"type": 0, "name": "Example Quest", "started_at": START_MS})
    );
    let own = OwnGameIcon {
        icon: Some(steam_icon_with_cover()),
    };
    for text in [
        format!("{:?}", steam_icon_with_cover()),
        format!("{:#?}", steam_icon_with_cover()),
        format!("{activity:?}"),
        format!("{own:?}"),
    ] {
        assert!(!has_hex16(&text), "{text}");
        assert!(!text.contains(COVER), "{text}");
    }
    assert_eq!(
        format!("{:?}", steam_icon_with_cover()),
        "GameIcon(Steam, cover)"
    );
    assert_eq!(format!("{activity:?}"), "Activity(Playing, icon)");
}
