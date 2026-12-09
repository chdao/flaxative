//! Personal name banners (personal name banners client plan, Task 1): the wire types against
//! the shared fixtures of `fixtures/cosmetics/personal/`, vendored byte for byte from the fork's
//! `packages/constants/fixtures/personal_nameplates/` (its `SOURCE` names the commit), and the
//! client's own READY and discovery fixtures.

use std::path::PathBuf;

use fluxer_proto::Snowflake;
use fluxer_proto::gateway::{GATEWAY_FEATURE_PERSONAL_NAMEPLATES, ReadyPayload};
use fluxer_proto::models::{
    EverywhereAccepted, Guild, GuildMember, GuildUpdateRequest, MyGuildCosmetics, NameplateFlags,
    NameplateRef, Patch, PersonalLimits, PersonalNameplate, PersonalNameplates, PersonalUpload,
    ResetCosmetics, SetCosmetics, WellKnown,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// The personal banner of the shared fixtures, and its picture's hash.
const PERSONAL: &str = "1445000000000000001";
const PERSONAL_2: &str = "1445000000000000002";
const COMMUNITY_PLATE: &str = "1440000000000000002";
const HASH: &str = "5d41402a";
const HASH_2: &str = "7c4a8d09";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn read(path: PathBuf) -> Value {
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn personal(name: &str) -> Value {
    read(root().join("cosmetics/personal").join(name))
}

fn other(dir: &str, name: &str) -> Value {
    read(root().join(dir).join(name))
}

fn parse<T: DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap_or_else(|e| panic!("does not fit its model: {e}"))
}

fn to(value: &impl serde::Serialize) -> Value {
    serde_json::to_value(value).expect("serialise")
}

fn sf(id: &str) -> Snowflake {
    id.parse().expect("snowflake")
}

#[test]
fn member_with_personal_parses() {
    let member: GuildMember = parse(personal("member_with_personal.json"));
    let plate = member
        .cosmetics
        .expect("cosmetics")
        .nameplate
        .expect("nameplate");
    assert!(plate.personal);
    assert_eq!(plate.id, sf(PERSONAL));
    assert_eq!(plate.asset.as_str(), "a_5d41402a");
    // Written back with the key, so a cached member keeps it.
    assert_eq!(to(&plate)["personal"], json!(true));

    let community: GuildMember = parse(other("cosmetics", "member_with_cosmetics.json"));
    let plate = community.cosmetics.unwrap().nameplate.unwrap();
    assert!(!plate.personal);
    // A community banner is written back exactly as today: no `personal` key.
    assert_eq!(to(&plate).get("personal"), None);
}

/// The storage key the fork writes names the same banner and picture as the member fixture:
/// the client builds `nameplates/{id}/{still}` from the ref.
#[test]
fn storage_key_matches_the_member_fixture() {
    let key = std::fs::read_to_string(root().join("cosmetics/personal/storage_key.txt"))
        .expect("storage key");
    let member: GuildMember = parse(personal("member_with_personal.json"));
    let plate = member.cosmetics.unwrap().nameplate.unwrap();
    assert_eq!(
        key.trim_end(),
        format!("nameplates/{}/{}", plate.id, plate.asset.still())
    );
}

#[test]
fn personal_garbage_reads_false() {
    for garbage in [json!("yes"), json!(1), json!(false), Value::Null, json!({})] {
        let plate: NameplateRef =
            parse(json!({"id": PERSONAL, "asset": HASH, "personal": garbage}));
        assert!(!plate.personal, "{garbage}");
        assert_eq!(plate.id, sf(PERSONAL), "{garbage}");
        assert_eq!(plate.asset.as_str(), HASH, "{garbage}");
    }
    let absent: NameplateRef = parse(json!({"id": PERSONAL, "asset": HASH}));
    assert!(!absent.personal);
}

#[test]
fn guild_nameplate_flags_parse_leniently() {
    let guild: Guild = parse(personal("guild_with_nameplate_flags.json"));
    // Bit 0, bit 1 (reserved for #1494) and the unknown bit 4: every bit kept.
    assert_eq!(guild.nameplate_flags.bits(), 0b10011);
    assert!(guild.nameplate_flags.hide_personal());
    assert_eq!(to(&guild)["nameplate_flags"], json!(19));

    let base = personal("guild_with_nameplate_flags.json");
    let mut absent = base.clone();
    absent.as_object_mut().unwrap().remove("nameplate_flags");
    let guild: Guild = parse(absent);
    assert_eq!(guild.nameplate_flags, NameplateFlags::default());
    assert!(!guild.nameplate_flags.hide_personal());
    for garbage in [
        json!("3"),
        json!(-1),
        json!(1.5),
        Value::Null,
        json!(true),
        json!([1]),
        json!(u64::from(u32::MAX) + 1),
    ] {
        let mut value = base.clone();
        value["nameplate_flags"] = garbage.clone();
        let guild: Guild = parse(value);
        assert_eq!(guild.nameplate_flags.bits(), 0, "{garbage}");
        assert_eq!(guild.name, "Banner Club", "{garbage}");
    }
    // Every existing guild fixture still reads 0 and is written back without the key.
    let guild: Guild = parse(other("rest", "guild.json"));
    assert_eq!(guild.nameplate_flags.bits(), 0);
    assert_eq!(to(&guild).get("nameplate_flags"), None);
}

#[test]
fn nameplate_flags_unknown_bits_survive_the_round_trip() {
    let flags: NameplateFlags = parse(json!(0b10110));
    assert!(!flags.hide_personal());
    let hidden = flags.with_hide_personal(true);
    assert_eq!(to(&hidden), json!(0b10111));
    assert!(hidden.hide_personal());
    let shown = parse::<NameplateFlags>(json!(0b10111)).with_hide_personal(false);
    assert_eq!(to(&shown), json!(0b10110));
    // Setting a bit that is already set, or clearing a clear one, changes nothing.
    assert_eq!(hidden.with_hide_personal(true), hidden);
    assert_eq!(flags.with_hide_personal(false), flags);
    assert_eq!(NameplateFlags::HIDE_PERSONAL, 1);
    assert_eq!(NameplateFlags::from_bits(0b110).bits(), 0b110);
}

#[test]
fn guild_update_request_omits_or_carries_nameplate_flags() {
    let request = GuildUpdateRequest {
        name: Some("Renamed".to_owned()),
        ..GuildUpdateRequest::default()
    };
    assert_eq!(
        serde_json::to_string(&request).unwrap(),
        r#"{"name":"Renamed"}"#,
        "today's body, byte for byte"
    );
    let request = GuildUpdateRequest {
        nameplate_flags: Some(NameplateFlags::from_bits(0b111)),
        ..GuildUpdateRequest::default()
    };
    assert_eq!(
        serde_json::to_string(&request).unwrap(),
        r#"{"nameplate_flags":7}"#
    );
    // 0 is a value, not an absence: turning the display back on sends it.
    let request = GuildUpdateRequest {
        nameplate_flags: Some(NameplateFlags::default()),
        ..GuildUpdateRequest::default()
    };
    assert_eq!(
        serde_json::to_string(&request).unwrap(),
        r#"{"nameplate_flags":0}"#
    );
}

#[test]
fn set_cosmetics_personal_patch() {
    let id = sf(PERSONAL);
    let keep = SetCosmetics {
        nameplate_id: Patch::Set(sf(COMMUNITY_PLATE)),
        ..SetCosmetics::default()
    };
    assert_eq!(
        serde_json::to_string(&keep).unwrap(),
        format!(r#"{{"nameplate_id":"{COMMUNITY_PLATE}"}}"#),
        "today's body, byte for byte"
    );
    let set = SetCosmetics {
        personal_nameplate_id: Patch::Set(id),
        ..SetCosmetics::default()
    };
    assert_eq!(to(&set), json!({"personal_nameplate_id": PERSONAL}));
    let clear = SetCosmetics {
        personal_nameplate_id: Patch::Clear,
        ..SetCosmetics::default()
    };
    assert_eq!(to(&clear), json!({"personal_nameplate_id": null}));
    // Read back the same way (the devserver reads the body).
    assert_eq!(parse::<SetCosmetics>(to(&set)), set);
    assert_eq!(parse::<SetCosmetics>(to(&clear)), clear);
    assert!(
        parse::<SetCosmetics>(json!({}))
            .personal_nameplate_id
            .is_keep()
    );
}

#[test]
fn reset_cosmetics_personal_flag() {
    let today = ResetCosmetics {
        nameplate: true,
        name_font: false,
        personal_nameplate: false,
        flag: false,
    };
    assert_eq!(
        serde_json::to_string(&today).unwrap(),
        r#"{"nameplate":true}"#,
        "today's body, byte for byte"
    );
    let personal = ResetCosmetics {
        nameplate: false,
        name_font: false,
        personal_nameplate: true,
        flag: false,
    };
    assert!(!personal.removes_nothing());
    assert_eq!(to(&personal), json!({"personal_nameplate": true}));
    assert_eq!(parse::<ResetCosmetics>(to(&personal)), personal);
    // An empty body is still "remove the banner and the font" (the server's reading); the
    // banner part clears both banner slots on the server, so the personal flag stays false
    // (the flag banner goes too: flag banners).
    let empty: ResetCosmetics = parse(json!({}));
    assert_eq!(
        empty,
        ResetCosmetics {
            nameplate: true,
            name_font: true,
            personal_nameplate: false,
            flag: true,
        }
    );
    let nothing = ResetCosmetics {
        nameplate: false,
        name_font: false,
        personal_nameplate: false,
        flag: false,
    };
    assert!(nothing.removes_nothing());
    assert!(serde_json::to_value(nothing).is_err());
}

#[test]
fn everywhere_hidden_count() {
    let answer: EverywhereAccepted = parse(personal("everywhere_answer.json"));
    assert_eq!(
        answer,
        EverywhereAccepted {
            guild_count: 5,
            skipped_count: 1,
            hidden_count: 1,
        }
    );
    let old: EverywhereAccepted = parse(other("cosmetics", "everywhere_accepted.json"));
    assert_eq!(old.hidden_count, 0);
    // Always written, 0 included: the fork's `CosmeticsEverywhereResponse` requires it.
    let mut written = other("cosmetics", "everywhere_accepted.json");
    written["hidden_count"] = json!(0);
    assert_eq!(to(&old), written);
    for garbage in [json!(-1), json!("1"), Value::Null] {
        let answer: EverywhereAccepted =
            parse(json!({"guild_count": 5, "skipped_count": 1, "hidden_count": garbage}));
        assert_eq!(answer.hidden_count, 0, "{garbage}");
        assert_eq!(answer.guild_count, 5, "{garbage}");
    }
}

#[test]
fn personal_lists_parse_and_skip_bad_entries() {
    let list: PersonalNameplates = parse(personal("my_nameplates.json"));
    assert_eq!(
        list.nameplates
            .iter()
            .map(|plate| (plate.id, plate.asset.as_str(), plate.animated, plate.slot))
            .collect::<Vec<_>>(),
        [
            (sf(PERSONAL), "a_5d41402a", true, 0),
            (sf(PERSONAL_2), HASH_2, false, 1),
        ]
    );
    assert_eq!(list.nameplates[0].worn_in_count, 3);
    assert_eq!(list.nameplates[1].worn_in_count, 0);
    assert_eq!(
        list.limits,
        PersonalLimits {
            max_personal_nameplates: 2,
            // The server's upload limit is 8 MiB since 2026-11-28.
            upload_max_bytes: 8_388_608,
        }
    );

    let good =
        json!({"id": PERSONAL, "asset": HASH, "animated": false, "slot": 0, "worn_in_count": 1});
    let mut bad_hash = good.clone();
    bad_hash["asset"] = json!("../../etc");
    let mut big_slot = good.clone();
    big_slot["slot"] = json!(300);
    let mut no_id = good.clone();
    no_id.as_object_mut().unwrap().remove("id");
    let mut negative_slot = good.clone();
    negative_slot["slot"] = json!(-1);
    let list: PersonalNameplates = parse(json!({
        "nameplates": [bad_hash, big_slot, good, no_id, negative_slot, "nope"],
    }));
    assert_eq!(list.nameplates.len(), 1, "only the good entry is kept");
    assert_eq!(list.nameplates[0].id, sf(PERSONAL));
    // Limits absent: the server's defaults, one banner of at most 4 MiB.
    assert_eq!(list.limits, PersonalLimits::default());
    assert_eq!(
        PersonalLimits::default(),
        PersonalLimits {
            max_personal_nameplates: 1,
            upload_max_bytes: 4 * 1024 * 1024,
        }
    );
    // A bad limit reads as its default, the other limit is kept.
    let list: PersonalNameplates = parse(json!({
        "nameplates": "nope",
        "limits": {"max_personal_nameplates": "lots", "upload_max_bytes": 1024},
    }));
    assert!(list.nameplates.is_empty());
    assert_eq!(list.limits.max_personal_nameplates, 1);
    assert_eq!(list.limits.upload_max_bytes, 1024);
    // A limit of 0 is a value: the user may not upload or show one.
    let list: PersonalNameplates =
        parse(json!({"nameplates": [], "limits": {"max_personal_nameplates": 0}}));
    assert_eq!(list.limits.max_personal_nameplates, 0);
    // Garbage in the optional parts of an entry costs that part, not the entry.
    let list: PersonalNameplates = parse(json!({"nameplates": [
        {"id": PERSONAL, "asset": "a_5d41402a", "animated": "yes", "slot": 0, "worn_in_count": -4}
    ]}));
    assert_eq!(list.nameplates.len(), 1);
    assert!(!list.nameplates[0].animated);
    assert_eq!(list.nameplates[0].worn_in_count, 0);
}

#[test]
fn my_guild_cosmetics_parses() {
    let mine: MyGuildCosmetics = parse(personal("my_guild_cosmetics.json"));
    assert_eq!(
        mine,
        MyGuildCosmetics {
            nameplate_id: Some(sf(COMMUNITY_PLATE)),
            personal_nameplate_id: Some(sf(PERSONAL)),
            name_font_id: None,
            personal_displayed: true,
            flag: None,
            flag_displayed: None,
            preset: None,
            preset_displayed: None,
            personal_presets: Vec::new(),
        }
    );
    let garbage: MyGuildCosmetics = parse(json!({
        "nameplate_id": true,
        "personal_nameplate_id": "nope",
        "name_font_id": [],
        "personal_displayed": "yes",
    }));
    assert_eq!(
        garbage,
        MyGuildCosmetics {
            nameplate_id: None,
            personal_nameplate_id: None,
            name_font_id: None,
            personal_displayed: false,
            flag: None,
            flag_displayed: None,
            preset: None,
            preset_displayed: None,
            personal_presets: Vec::new(),
        }
    );
    assert_eq!(parse::<MyGuildCosmetics>(json!({})), garbage);
}

#[test]
fn capability_flags() {
    let doc: WellKnown = parse(other("instance", "well_known_personal_nameplates.json"));
    assert!(doc.personal_nameplates());
    assert!(doc.member_cosmetics());
    let old: WellKnown = parse(other("rest", "well_known.json"));
    assert!(!old.personal_nameplates());
    let game_icons: WellKnown = parse(other("instance", "well_known_game_icons.json"));
    assert!(!game_icons.personal_nameplates());
    for (flag, expected) in [
        (json!(true), true),
        (json!(false), false),
        (json!("true"), false),
        (json!(1), false),
        (Value::Null, false),
    ] {
        let mut raw = other("instance", "well_known_personal_nameplates.json");
        raw["features"]["personal_nameplates"] = flag.clone();
        assert_eq!(
            parse::<WellKnown>(raw).personal_nameplates(),
            expected,
            "{flag}"
        );
    }

    let ready: ReadyPayload =
        parse(other("gateway", "ready_personal_nameplates.json")["d"].clone());
    assert!(ready.personal_nameplates());
    assert!(ready.member_cosmetics());
    assert_eq!(GATEWAY_FEATURE_PERSONAL_NAMEPLATES, "personal_nameplates");
    // Its guild carries the flags, every bit kept through the READY.
    let guild = ready.guilds[0].properties.as_ref().expect("properties");
    assert_eq!(guild.nameplate_flags.bits(), 0b10);
    // The existing READYs: member cosmetics or game icons, no personal banners.
    let ready_d = other("gateway", "ready.json")["d"].clone();
    assert!(!parse::<ReadyPayload>(ready_d.clone()).personal_nameplates());
    let mut cosmetics = ready_d.clone();
    cosmetics["gateway_features"] = json!(["presence_activities", "member_cosmetics"]);
    let cosmetics: ReadyPayload = parse(cosmetics);
    assert!(cosmetics.member_cosmetics());
    assert!(!cosmetics.personal_nameplates());
    let game_icons: ReadyPayload = parse(other("gateway", "ready_game_icons.json")["d"].clone());
    assert!(!game_icons.personal_nameplates());
}

/// Lesson (b) of the game icons build: no id, hash or URL of a banner in `Debug`.
#[test]
fn debug_prints_no_id_hash_or_url() {
    let list: PersonalNameplates = parse(personal("my_nameplates.json"));
    let mine: MyGuildCosmetics = parse(personal("my_guild_cosmetics.json"));
    let member: GuildMember = parse(personal("member_with_personal.json"));
    let plate = member.cosmetics.clone().unwrap().nameplate.unwrap();
    let upload = PersonalUpload {
        image: "data:image/png;base64,iVBORw0KGgo=".to_owned(),
    };
    let set = SetCosmetics {
        nameplate_id: Patch::Set(sf(COMMUNITY_PLATE)),
        personal_nameplate_id: Patch::Set(sf(PERSONAL)),
        name_font_id: Patch::Keep,
        flag: fluxer_proto::models::Patch::Keep,
        preset: fluxer_proto::models::Patch::Keep,
    };
    let printed = [
        format!("{list:?}"),
        format!("{:?}", list.nameplates[0]),
        format!("{:#?}", list.nameplates[1]),
        format!("{:?}", list.limits),
        format!("{mine:?}"),
        format!("{mine:#?}"),
        format!("{plate:?}"),
        format!("{:?}", member.cosmetics),
        format!("{upload:?}"),
        format!("{set:?}"),
    ];
    for text in &printed {
        for secret in [
            PERSONAL,
            PERSONAL_2,
            COMMUNITY_PLATE,
            HASH,
            HASH_2,
            "data:",
            "http",
            "iVBOR",
        ] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }
    assert_eq!(
        format!("{:?}", list.nameplates[0]),
        "PersonalNameplate(slot 0, animated)"
    );
    assert_eq!(
        format!("{:?}", list.nameplates[1]),
        "PersonalNameplate(slot 1, still)"
    );
    assert_eq!(format!("{upload:?}"), "PersonalUpload(34 bytes)");
}

/// Lesson (h): the shared fixtures are the fork's files, unedited. Each one is listed in
/// `SOURCE` with its SHA-256, and the hash matches.
#[test]
fn fixtures_match_source() {
    let dir = root().join("cosmetics/personal");
    let source = std::fs::read_to_string(dir.join("SOURCE")).expect("SOURCE");
    assert!(
        source.contains("Fork commit: "),
        "SOURCE names the fork commit"
    );
    let listed: Vec<(&str, &str)> = source
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(|line| line.split_once("  ").expect("`<sha256>  <file>`"))
        .collect();
    let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
        .expect("dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .into_string()
                .expect("utf-8")
        })
        .filter(|name| name != "SOURCE")
        .collect();
    on_disk.sort();
    let mut names: Vec<String> = listed.iter().map(|(_, name)| (*name).to_owned()).collect();
    names.sort();
    assert_eq!(
        names, on_disk,
        "every file is listed in SOURCE, and only those"
    );
    for (hash, name) in listed {
        let bytes = std::fs::read(dir.join(name)).expect("file");
        let digest: String = Sha256::digest(&bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(digest, hash, "{name} differs from the vendored file");
    }
}

/// A `PersonalNameplate` built by hand (the devserver and the store make them).
#[test]
fn personal_nameplate_round_trips() {
    let list: PersonalNameplates = parse(personal("my_nameplates.json"));
    assert_eq!(to(&list), personal("my_nameplates.json"));
    let one: PersonalNameplate = parse(to(&list.nameplates[0]));
    assert_eq!(one, list.nameplates[0]);
    let upload = PersonalUpload {
        image: "data:image/png;base64,AA==".to_owned(),
    };
    assert_eq!(to(&upload), json!({"image": "data:image/png;base64,AA=="}));
    let mine: MyGuildCosmetics = parse(personal("my_guild_cosmetics.json"));
    assert_eq!(to(&mine), personal("my_guild_cosmetics.json"));
}
