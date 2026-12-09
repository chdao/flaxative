//! Preset name banners (spec `docs/superpowers/specs/2026-12-08-flaxative-preset-banners-design.md`
//! §4, §7.1): the wire types against the shared fixtures of `fixtures/cosmetics/presets/`, vendored
//! byte for byte from the fork's `packages/constants/fixtures/preset_banners/` (its `SOURCE` names
//! the commit), and the capability of READY and discovery.

use std::path::PathBuf;

use fluxer_proto::Snowflake;
use fluxer_proto::gateway::{GATEWAY_FEATURE_PRESET_BANNERS, ReadyPayload};
use fluxer_proto::models::{
    CosmeticsCatalogue, FlagCode, GuildMember, MemberCosmetics, MyGuildCosmetics, Patch,
    PresetCode, SetCosmetics, WellKnown,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// The fork's list (`PRESET_BANNER_CODES`), in order, as the plan's Global Constraints write it.
const CODES: [&str; 20] = [
    "borealis",
    "sunset",
    "ocean",
    "ember",
    "forest",
    "dusk",
    "grape",
    "carbon",
    "blueprint",
    "halftone",
    "awning",
    "starfield",
    "topo",
    "synthwave",
    "graphite",
    "crimson",
    "cobalt",
    "emerald",
    "gold",
    "pearl",
];

/// The fork's personal codes (`PERSONAL_PRESET_BANNER_CODES`, `personal_codes.json`).
const PERSONAL_CODES: [&str; 1] = ["spacecity"];

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn text(path: PathBuf) -> String {
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn read(path: PathBuf) -> Value {
    let display = path.display().to_string();
    serde_json::from_str(&text(path)).unwrap_or_else(|e| panic!("parse {display}: {e}"))
}

fn presets(name: &str) -> Value {
    read(root().join("cosmetics/presets").join(name))
}

fn parse<T: DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap_or_else(|e| panic!("does not fit its model: {e}"))
}

fn to(value: &impl Serialize) -> Value {
    serde_json::to_value(value).expect("serialise")
}

fn code(text: &str) -> PresetCode {
    PresetCode::new(text).expect("a preset code")
}

/// `value` as the fork writes its fixtures: pretty, tab-indented.
fn pretty(value: &impl Serialize) -> String {
    let mut bytes = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b"\t");
    let mut writer = serde_json::Serializer::with_formatter(&mut bytes, formatter);
    value.serialize(&mut writer).expect("serialise");
    String::from_utf8(bytes).expect("utf-8")
}

/// JSON `text` without the whitespace between tokens, every key in its place.
fn minified(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut in_string, mut escaped) = (false, false);
    for c in text.chars() {
        if in_string {
            out.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else if !c.is_whitespace() {
            out.push(c);
        }
    }
    out
}

#[test]
fn fixtures_match_source() {
    let dir = root().join("cosmetics/presets");
    let source = text(dir.join("SOURCE"));
    let listed: Vec<(&str, &str)> = source
        .lines()
        .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
        .map(|line| line.split_once("  ").expect("hash  name"))
        .collect();
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .expect("dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .into_string()
                .expect("name")
        })
        .filter(|name| name != "SOURCE")
        .collect();
    files.sort();
    let mut names: Vec<String> = listed.iter().map(|(_, name)| (*name).to_owned()).collect();
    names.sort();
    assert_eq!(files, names, "every fixture is listed in SOURCE");
    assert_eq!(
        files.len(),
        9,
        "the eight files of spec §4.6 and personal_codes.json"
    );
    for (hash, name) in listed {
        let bytes = std::fs::read(dir.join(name)).expect("read");
        let digest: String = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(digest, hash, "{name} changed: rewrite SOURCE");
    }
}

#[test]
fn a_code_has_the_wire_shape() {
    for text in CODES.iter().copied().chain([
        "ab",
        "a1",
        "zz_future",
        "a_______________",
        "abcdefghijklmnop",
    ]) {
        assert_eq!(code(text).as_str(), text);
    }
    for text in [
        "",
        "a",
        "Ocean",
        "OCEAN",
        "1abc",
        "_abc",
        "a-b",
        "a b",
        " ocean",
        "ocean ",
        "abcdefghijklmnopq",
        "océan",
        "ocean\u{200b}",
        "ocean\n",
    ] {
        assert_eq!(PresetCode::new(text), None, "{text:?}");
    }
    // `Copy` and `Hash`: usable as a raster cache key.
    let ocean = code("ocean");
    let copy = ocean;
    let set: std::collections::HashSet<PresetCode> = [ocean, copy, code("gold")].into();
    assert_eq!(set.len(), 2);
    assert_eq!(std::mem::size_of::<PresetCode>(), 16, "16 bytes inline");
}

/// Review Focus 1: a member payload without `preset` is read and written exactly as before.
#[test]
fn a_member_without_a_preset_is_serialised_as_before() {
    for name in [
        "cosmetics/member_with_cosmetics.json",
        "cosmetics/personal/member_with_personal.json",
        "cosmetics/flags/member_with_flag.json",
        "cosmetics/flags/member_with_subdivision_flag.json",
        "cosmetics/flags/wear_response.json",
        // And the fork's member wearing a preset, written back as the fork wrote it.
        "cosmetics/presets/member_with_preset.json",
        "cosmetics/presets/wear_response.json",
    ] {
        let file = text(root().join(name));
        let raw: Value = serde_json::from_str(&file).expect("json");
        let member: GuildMember = parse(raw.clone());
        let cosmetics = member.cosmetics.clone().expect("cosmetics");
        if !name.contains("presets") {
            assert_eq!(cosmetics.preset, None, "{name}");
            assert_eq!(to(&cosmetics).get("preset"), None, "{name}");
        }
        // Byte for byte but for layout: the object as this client writes it, keys in the same
        // order, is the fixture's (the files differ in indentation and inline objects).
        let written = serde_json::to_string(&cosmetics).expect("serialise");
        assert!(
            minified(&file).contains(&format!("\"cosmetics\":{written}")),
            "{name}: {written}"
        );
        // The member as a whole reads back to the same value.
        assert_eq!(to(&cosmetics), raw["cosmetics"], "{name}");
        let again: GuildMember = parse(to(&member));
        assert_eq!(again.cosmetics, member.cosmetics, "{name}");
    }
}

#[test]
fn the_fork_member_wears_only_the_preset() {
    let member: GuildMember = parse(presets("member_with_preset.json"));
    let cosmetics = member.cosmetics.expect("cosmetics");
    assert_eq!(cosmetics.preset, Some(code("ocean")));
    assert!(cosmetics.nameplate.is_none() && cosmetics.name_font.is_none());
    assert!(cosmetics.flag.is_none());
    assert!(!cosmetics.is_empty());
    // The answer of a save: the banner is the fallback, kept beside the preset.
    let answer: GuildMember = parse(presets("wear_response.json"));
    let cosmetics = answer.cosmetics.expect("cosmetics");
    assert_eq!(cosmetics.preset, Some(code("ocean")));
    assert!(cosmetics.nameplate.is_some());
}

#[test]
fn hostile_presets_read_as_none() {
    for bad in [
        json!(7),
        json!({}),
        json!([]),
        json!("OCEAN"),
        json!(null),
        json!(true),
        json!(""),
        json!("a"),
        json!("ocean-blue"),
        json!("abcdefghijklmnopq"),
        json!({"code": "ocean"}),
        json!(["ocean"]),
    ] {
        let value = json!({
            "nameplate": {"id": "1440000000000000002", "asset": "5d41402a"},
            "name_font": null,
            "flag": "CA",
            "preset": bad,
        });
        let cosmetics: MemberCosmetics = parse(value);
        assert_eq!(cosmetics.preset, None, "{bad}");
        // The rest of the member is kept.
        assert!(cosmetics.nameplate.is_some(), "{bad}");
        assert_eq!(cosmetics.flag, FlagCode::new("CA"), "{bad}");
    }
    // A well-formed code no client knows yet is carried (it draws the fallback).
    let future: MemberCosmetics =
        parse(json!({"nameplate": null, "name_font": null, "preset": "zz_future"}));
    assert_eq!(future.preset, Some(code("zz_future")));
    assert_eq!(to(&future)["preset"], json!("zz_future"));
    // A hostile preset in a whole member costs only the preset.
    let mut raw = presets("member_with_preset.json");
    raw["cosmetics"]["preset"] = json!({"evil": [1, 2, 3]});
    let member: GuildMember = parse(raw);
    assert_eq!(member.user.id(), Snowflake(1_440_000_000_000_000_010));
    let cosmetics = member.cosmetics.expect("cosmetics");
    assert_eq!(cosmetics.preset, None);
    assert!(cosmetics.is_empty());
}

#[test]
fn wear_request_shapes() {
    // Set: byte for byte the fork's body.
    let set = SetCosmetics {
        nameplate_id: Patch::Set(Snowflake(1_420_000_000_000_000_501)),
        preset: Patch::Set(code("ocean")),
        ..SetCosmetics::default()
    };
    let file = text(root().join("cosmetics/presets/wear_request.json"));
    assert_eq!(format!("{}\n", pretty(&set)), file);
    assert_eq!(parse::<SetCosmetics>(presets("wear_request.json")), set);
    // Clear.
    let clear = SetCosmetics {
        preset: Patch::Clear,
        ..SetCosmetics::default()
    };
    assert_eq!(to(&clear), json!({"preset": null}));
    assert_eq!(parse::<SetCosmetics>(json!({"preset": null})), clear);
    assert!(!clear.changes_nothing());
    // Keep: no key, so a request without a preset is today's.
    let keep = SetCosmetics {
        nameplate_id: Patch::Clear,
        ..SetCosmetics::default()
    };
    assert_eq!(to(&keep), json!({"nameplate_id": null}));
    assert!(SetCosmetics::default().changes_nothing());
    assert_eq!(parse::<SetCosmetics>(json!({})), SetCosmetics::default());
    // A preset over a worn flag: the flag goes as `null` beside it.
    let over_flag = SetCosmetics {
        flag: Patch::Clear,
        preset: Patch::Set(code("gold")),
        ..SetCosmetics::default()
    };
    assert_eq!(to(&over_flag), json!({"flag": null, "preset": "gold"}));
    assert_eq!(
        pretty(&over_flag),
        "{\n\t\"flag\": null,\n\t\"preset\": \"gold\"\n}"
    );
    // Without its preset: what a server without preset banners gets.
    assert_eq!(
        to(&set.without_preset()),
        json!({"nameplate_id": "1420000000000000501"})
    );
    assert!(clear.without_preset().changes_nothing());
    assert_eq!(over_flag.without_preset().preset, Patch::Keep);
    assert_eq!(over_flag.without_preset().flag, Patch::Clear);
}

/// Personal presets (personal presets spec 2026-12-09): the codes the requester may wear, on
/// their own choices in a community and on the instance catalogue. Absent,
/// `null` or not a list: none; an entry that is not a code is dropped; none is not written.
#[test]
fn personal_presets_are_read_leniently() {
    let mine: MyGuildCosmetics = parse(json!({
        "personal_displayed": true, "preset": "spacecity", "preset_displayed": true,
        "personal_presets": ["spacecity", 7, "Not A Code", null, "zz_future"],
    }));
    assert_eq!(mine.preset, Some(code("spacecity")));
    assert_eq!(
        mine.personal_presets,
        [code("spacecity"), code("zz_future")]
    );
    assert_eq!(
        to(&mine)["personal_presets"],
        json!(["spacecity", "zz_future"])
    );
    // `Debug` counts them, never names them.
    let text = format!("{mine:?}");
    assert!(
        !text.contains("spacecity") && text.contains("personal_presets: 2"),
        "{text}"
    );

    for absent in [
        json!({}),
        json!({"personal_presets": null}),
        json!({"personal_presets": "spacecity"}),
    ] {
        let none: MyGuildCosmetics = parse(absent);
        assert!(none.personal_presets.is_empty());
        assert_eq!(to(&none).get("personal_presets"), None);
    }

    // The catalogue (`GET /cosmetics/catalogue`) lists them too, read the same way.
    let catalogue: CosmeticsCatalogue = parse(json!({
        "nameplates": [], "fonts": [],
        "limits": {"max_guild_nameplates": 20, "upload_max_bytes": 4_194_304},
        "personal_presets": ["spacecity", 7, "Not A Code"],
    }));
    assert_eq!(catalogue.personal_presets, [code("spacecity")]);
    assert_eq!(to(&catalogue)["personal_presets"], json!(["spacecity"]));
    for absent in [
        json!({"nameplates": [], "fonts": []}),
        json!({"nameplates": [], "fonts": [], "personal_presets": null}),
        json!({"nameplates": [], "fonts": [], "personal_presets": {"spacecity": true}}),
    ] {
        let old: CosmeticsCatalogue = parse(absent);
        assert!(old.personal_presets.is_empty());
        assert_eq!(to(&old).get("personal_presets"), None);
    }

    // The fork's own: an empty list (a user who owns no personal code) reads as none.
    let fixture: MyGuildCosmetics = parse(presets("my_guild_cosmetics.json"));
    assert!(fixture.personal_presets.is_empty());
}

#[test]
fn my_guild_cosmetics_carries_the_preset() {
    let mine: MyGuildCosmetics = parse(presets("my_guild_cosmetics.json"));
    assert_eq!(mine.preset, Some(code("ocean")));
    assert_eq!(mine.preset_displayed, Some(true));
    assert_eq!(mine.flag, None);
    // A server without preset banners: no key, `None` both.
    let old: MyGuildCosmetics = parse(
        json!({"nameplate_id": null, "personal_nameplate_id": null, "name_font_id": null, "personal_displayed": false}),
    );
    assert_eq!((old.preset, old.preset_displayed), (None, None));
    assert_eq!(to(&old).get("preset"), None);
    assert_eq!(to(&old).get("preset_displayed"), None);
    // Unreadable: `None`, the rest kept.
    let odd: MyGuildCosmetics = parse(json!({
        "nameplate_id": "1420000000000000501", "personal_nameplate_id": null, "name_font_id": null,
        "personal_displayed": true, "preset": 12, "preset_displayed": "yes",
    }));
    assert_eq!((odd.preset, odd.preset_displayed), (None, None));
    assert!(odd.nameplate_id.is_some() && odd.personal_displayed);
}

#[test]
fn ready_and_discovery_capability() {
    let mut ready = read(root().join("gateway/ready_personal_nameplates.json"));
    let payload: ReadyPayload = parse(ready["d"].clone());
    assert!(!payload.preset_banners());
    let features = ready["d"]["gateway_features"]
        .as_array_mut()
        .expect("gateway_features");
    features.push(json!(GATEWAY_FEATURE_PRESET_BANNERS));
    let payload: ReadyPayload = parse(ready["d"].clone());
    assert!(payload.preset_banners());

    // The fork's READY list: every opt-in, `preset_banners` last.
    let mut d = ready["d"].clone();
    d["gateway_features"] = presets("ready_gateway_features.json")["gateway_features"].clone();
    let payload: ReadyPayload = parse(d);
    assert!(payload.preset_banners() && payload.flag_banners());
    assert_eq!(
        payload.gateway_features.last().map(String::as_str),
        Some(GATEWAY_FEATURE_PRESET_BANNERS)
    );

    let mut known = read(root().join("instance/well_known_personal_nameplates.json"));
    assert!(!parse::<WellKnown>(known.clone()).preset_banners());
    for (key, value) in presets("discovery_features.json")
        .as_object()
        .expect("features")
    {
        known["features"][key] = value.clone();
    }
    assert!(parse::<WellKnown>(known.clone()).preset_banners());
    known["features"]["preset_banners"] = json!("yes");
    assert!(!parse::<WellKnown>(known.clone()).preset_banners());
    known["features"]["preset_banners"] = json!(false);
    assert!(!parse::<WellKnown>(known).preset_banners());
}

#[test]
fn a_ready_without_gateway_features_says_no() {
    let mut ready = read(root().join("gateway/ready_personal_nameplates.json"));
    let d = ready["d"].as_object_mut().expect("d");
    d.remove("gateway_features");
    let payload: ReadyPayload = parse(ready["d"].clone());
    assert!(!payload.preset_banners());
    for odd in [
        json!(null),
        json!("preset_banners"),
        json!({"preset_banners": true}),
        json!([1, ["preset_banners"]]),
    ] {
        ready["d"]["gateway_features"] = odd.clone();
        assert!(
            !parse::<ReadyPayload>(ready["d"].clone()).preset_banners(),
            "{odd}"
        );
    }
}

#[test]
fn debug_never_prints_the_code() {
    let text = format!("{:?}", code("synthwave"));
    assert_eq!(text, "PresetCode(..)");
    let cosmetics = MemberCosmetics {
        preset: Some(code("starfield")),
        ..MemberCosmetics::default()
    };
    let text = format!("{cosmetics:?}");
    assert!(!text.contains("starfield"), "{text}");
    let choice = SetCosmetics {
        preset: Patch::Set(code("emerald")),
        ..SetCosmetics::default()
    };
    let text = format!("{choice:?}");
    assert!(
        text.contains("preset: set") && !text.contains("emerald"),
        "{text}"
    );
    let mine: MyGuildCosmetics = parse(presets("my_guild_cosmetics.json"));
    let text = format!("{mine:?}");
    assert!(
        text.contains("preset: true") && !text.contains("ocean"),
        "{text}"
    );
}

/// The fork's list (`codes.json`) is the plan's, in order, and every code parses.
#[test]
fn every_server_code_parses() {
    let codes = presets("codes.json");
    let codes: Vec<&str> = codes
        .as_array()
        .expect("a list")
        .iter()
        .map(|value| value.as_str().expect("a string"))
        .collect();
    assert_eq!(codes, CODES);
    for text in &codes {
        assert_eq!(code(text).as_str(), *text);
    }
    // The personal codes (`personal_codes.json`, personal presets spec 2026-12-09) parse too,
    // apart from the twenty.
    let personal = presets("personal_codes.json");
    let personal: Vec<&str> = personal
        .as_array()
        .expect("a list")
        .iter()
        .map(|value| value.as_str().expect("a string"))
        .collect();
    assert_eq!(personal, PERSONAL_CODES);
    for text in &personal {
        assert_eq!(code(text).as_str(), *text);
        assert!(!CODES.contains(text), "{text} is shared too");
    }
    // The vendored OpenAPI's enum is the twenty, then the personal ones.
    let spec = read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("spec/openapi.json"));
    let schema = &spec["components"]["schemas"]["PresetBannerCodeType"]["enum"];
    let every: Vec<&str> = CODES.iter().chain(PERSONAL_CODES.iter()).copied().collect();
    assert_eq!(schema, &json!(every));
}
