//! Flag banners (#1528): the wire types against the shared fixtures of
//! `fixtures/cosmetics/flags/`, vendored byte for byte from the fork's
//! `packages/constants/fixtures/flag_banners/` (its `SOURCE` names the commit, on a branch not
//! yet merged), the vendored OpenAPI's `FlagBannerCodeType`, and the capability flags of READY
//! and discovery.

use std::path::PathBuf;

use fluxer_proto::Snowflake;
use fluxer_proto::gateway::{GATEWAY_FEATURE_FLAG_BANNERS, ReadyPayload};
use fluxer_proto::models::{
    FlagCode, Guild, GuildMember, MemberCosmetics, MyGuildCosmetics, NameplateFlags, Patch,
    ResetCosmetics, SetCosmetics, WellKnown,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn read(path: PathBuf) -> Value {
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn flags(name: &str) -> Value {
    read(root().join("cosmetics/flags").join(name))
}

fn parse<T: DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap_or_else(|e| panic!("does not fit its model: {e}"))
}

fn to(value: &impl serde::Serialize) -> Value {
    serde_json::to_value(value).expect("serialise")
}

fn code(text: &str) -> FlagCode {
    FlagCode::new(text).expect("a flag code")
}

#[test]
fn fixtures_match_source() {
    let dir = root().join("cosmetics/flags");
    let source = std::fs::read_to_string(dir.join("SOURCE")).expect("SOURCE");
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
fn country_and_subdivision_codes_parse() {
    for text in [
        "CA", "US", "JP", "EU", "UN", "CA-QC", "US-MD", "GB-SCT", "FR-75C",
    ] {
        assert_eq!(code(text).as_str(), text);
    }
    assert_eq!(code("CA-QC").country(), "CA");
    assert!(code("CA-QC").is_subdivision());
    assert!(!code("CA").is_subdivision());
}

#[test]
fn codes_of_another_shape_are_refused() {
    for text in [
        "", "C", "ca", "Ca", "CAN", "C1", "CA-", "CA-qc", "CA-QCXX", "CA_QC", "CAQC", "-QC",
        "CA-Q-", " CA", "CA ", "🇨🇦", "ÇA",
    ] {
        assert_eq!(FlagCode::new(text), None, "{text:?}");
    }
    // Shape only: membership is the server's check.
    assert!(FlagCode::new("CA-XX").is_some());
    assert!(FlagCode::new("ZZ").is_some());
}

#[test]
fn debug_never_names_the_code() {
    let text = format!("{:?}", code("JP"));
    assert!(!text.contains("JP"), "{text}");
    let cosmetics = MemberCosmetics {
        flag: Some(code("CA-QC")),
        ..MemberCosmetics::default()
    };
    let text = format!("{cosmetics:?}");
    assert!(!text.contains("CA") && !text.contains("QC"), "{text}");
    let choice = SetCosmetics {
        flag: Patch::Set(code("US")),
        ..SetCosmetics::default()
    };
    let text = format!("{choice:?}");
    assert!(text.contains("flag: set") && !text.contains("US"), "{text}");
}

#[test]
fn member_with_flag_parses_and_round_trips() {
    let member: GuildMember = parse(flags("member_with_flag.json"));
    let cosmetics = member.cosmetics.expect("cosmetics");
    assert_eq!(cosmetics.flag, Some(code("CA")));
    // The banner is kept: it is the fallback.
    assert!(cosmetics.nameplate.is_some());
    let back = to(&cosmetics);
    assert_eq!(back["flag"], json!("CA"));
    let again: MemberCosmetics = parse(back);
    assert_eq!(again, cosmetics);

    // A flag alone: the server still sends `cosmetics`, both other parts null.
    let member: GuildMember = parse(flags("member_with_subdivision_flag.json"));
    let cosmetics = member.cosmetics.expect("cosmetics");
    assert_eq!(cosmetics.flag, Some(code("CA-QC")));
    assert!(cosmetics.nameplate.is_none() && cosmetics.name_font.is_none());
    assert!(!cosmetics.is_empty());
    let answer: GuildMember = parse(flags("wear_response.json"));
    assert_eq!(answer.cosmetics.and_then(|c| c.flag), Some(code("CA")));
}

#[test]
fn my_guild_cosmetics_carries_the_flag() {
    let mine: MyGuildCosmetics = parse(flags("my_guild_cosmetics.json"));
    assert_eq!(mine.flag, Some(code("CA")));
    assert_eq!(mine.flag_displayed, Some(true));
    // A server without flag banners: no key, `None` both.
    let old: MyGuildCosmetics = parse(
        json!({"nameplate_id": null, "personal_nameplate_id": null, "name_font_id": null, "personal_displayed": false}),
    );
    assert_eq!((old.flag, old.flag_displayed), (None, None));
    assert!(!format!("{mine:?}").contains("CA"));
}

/// The codes the server takes (`FlagBannerCodeType`) all have the client's shape.
#[test]
fn every_server_code_parses() {
    let spec = read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("spec/openapi.json"));
    let codes = spec["components"]["schemas"]["FlagBannerCodeType"]["enum"]
        .as_array()
        .expect("FlagBannerCodeType");
    assert_eq!(codes.len(), 249 + 2 + 2);
    for value in codes {
        let text = value.as_str().expect("string");
        assert_eq!(code(text).as_str(), text);
    }
    assert!(codes.contains(&json!("CA-QC")) && codes.contains(&json!("US-MD")));
}

#[test]
fn a_bad_flag_costs_only_the_flag() {
    for bad in [
        json!("ca"),
        json!("CAN"),
        json!(124),
        json!(null),
        json!({"code": "CA"}),
        json!(["CA"]),
        json!("CA-QC-1"),
    ] {
        let value = json!({
            "nameplate": {"id": "1440000000000000002", "asset": "5d41402a"},
            "name_font": null,
            "flag": bad,
        });
        let cosmetics: MemberCosmetics = parse(value);
        assert_eq!(cosmetics.flag, None, "{bad}");
        assert!(cosmetics.nameplate.is_some(), "{bad}");
    }
    // Without the key, a member is written back exactly as before: no `flag`.
    let cosmetics: MemberCosmetics = parse(json!({"nameplate": null, "name_font": null}));
    assert_eq!(to(&cosmetics).get("flag"), None);
    assert!(cosmetics.is_empty());
    let only_flag = MemberCosmetics {
        flag: Some(code("FR")),
        ..MemberCosmetics::default()
    };
    assert!(!only_flag.is_empty());
}

#[test]
fn wear_requests_set_clear_and_keep_the_flag() {
    let set = SetCosmetics {
        nameplate_id: Patch::Set(Snowflake(1_420_000_000_000_000_501)),
        flag: Patch::Set(code("CA")),
        ..SetCosmetics::default()
    };
    assert_eq!(to(&set), flags("wear_request.json"));
    assert_eq!(parse::<SetCosmetics>(flags("wear_request.json")), set);
    let clear = SetCosmetics {
        flag: Patch::Clear,
        ..SetCosmetics::default()
    };
    assert_eq!(to(&clear), json!({"flag": null}));
    assert_eq!(parse::<SetCosmetics>(json!({"flag": null})), clear);
    // Kept: no key, so a request without a flag is today's.
    let keep = SetCosmetics {
        nameplate_id: Patch::Clear,
        ..SetCosmetics::default()
    };
    assert_eq!(to(&keep), json!({"nameplate_id": null}));
    assert!(SetCosmetics::default().changes_nothing());
    assert!(!clear.changes_nothing());
    assert_eq!(parse::<SetCosmetics>(json!({})), SetCosmetics::default());
    // Without its flag: what a server without flag banners gets.
    assert_eq!(
        to(&set.without_flag()),
        json!({"nameplate_id": "1420000000000000501"})
    );
}

#[test]
fn reset_takes_off_the_flag() {
    let reset = ResetCosmetics {
        nameplate: false,
        name_font: false,
        personal_nameplate: false,
        flag: true,
    };
    assert!(!reset.removes_nothing());
    assert_eq!(to(&reset), json!({"flag": true}));
    assert_eq!(parse::<ResetCosmetics>(json!({"flag": true})), reset);
    // An empty body removes everything, the flag included; `nameplate` alone does not.
    let empty: ResetCosmetics = parse(json!({}));
    assert!(empty.nameplate && empty.name_font && empty.flag);
    let banner: ResetCosmetics = parse(json!({"nameplate": true}));
    assert!(!banner.flag);
}

#[test]
fn guild_bit_two_hides_flags_and_keeps_the_rest() {
    let guild: Guild = parse(flags("guild_with_nameplate_flags_4.json"));
    assert!(guild.nameplate_flags.hide_flags());
    assert!(!guild.nameplate_flags.hide_personal());
    let guild: Guild = parse(flags("guild_with_nameplate_flags_5.json"));
    assert!(guild.nameplate_flags.hide_flags());
    assert!(guild.nameplate_flags.hide_personal());
    let shown = guild.nameplate_flags.with_hide_flags(false);
    assert_eq!(shown.bits(), NameplateFlags::HIDE_PERSONAL);
    let hidden = NameplateFlags::from_bits(2 | 16).with_hide_flags(true);
    assert_eq!(hidden.bits(), 2 | 4 | 16);
    assert!(!NameplateFlags::from_bits(1).hide_flags());
}

/// The fork's file `name` as this client writes `value`: pretty, tab-indented, a newline at the
/// end, byte for byte.
fn written_as(value: &impl serde::Serialize, name: &str) {
    let mut bytes = Vec::new();
    let formatter = serde_json::ser::PrettyFormatter::with_indent(b"\t");
    let mut writer = serde_json::Serializer::with_formatter(&mut bytes, formatter);
    value.serialize(&mut writer).expect("serialise");
    bytes.push(b'\n');
    let file = std::fs::read(root().join("cosmetics/flags").join(name)).expect("fixture");
    assert_eq!(
        String::from_utf8_lossy(&bytes),
        String::from_utf8_lossy(&file),
        "{name}"
    );
}

/// The community switches' PATCH bodies: the legacy one (no mask, bit 0 alone), a flag-only
/// change and both switches, as the fork's fixtures have them.
#[test]
fn guild_patch_bodies_match_the_fork_byte_for_byte() {
    use fluxer_proto::models::GuildUpdateRequest;
    let patch = |flags: u32, mask: Option<u32>| GuildUpdateRequest {
        nameplate_flags: Some(NameplateFlags::from_bits(flags)),
        nameplate_flags_mask: mask,
        ..GuildUpdateRequest::default()
    };
    written_as(&patch(0, None), "patch_legacy_request.json");
    written_as(&patch(4, Some(4)), "patch_hide_flags_request.json");
    written_as(&patch(5, Some(5)), "patch_both_request.json");
}

#[test]
fn ready_and_discovery_advertise_flag_banners() {
    let mut ready = read(root().join("gateway/ready_personal_nameplates.json"));
    let payload: ReadyPayload = parse(ready["d"].clone());
    assert!(!payload.flag_banners());
    let features = ready["d"]["gateway_features"]
        .as_array_mut()
        .expect("gateway_features");
    features.push(json!(GATEWAY_FEATURE_FLAG_BANNERS));
    let payload: ReadyPayload = parse(ready["d"].clone());
    assert!(payload.flag_banners());

    // The fork's READY list.
    let mut d = ready["d"].clone();
    d["gateway_features"] = flags("ready_gateway_features.json")["gateway_features"].clone();
    assert!(parse::<ReadyPayload>(d).flag_banners());

    let mut known = read(root().join("instance/well_known_personal_nameplates.json"));
    let document: WellKnown = parse(known.clone());
    assert!(!document.flag_banners());
    // The fork's discovery features.
    for (key, value) in flags("discovery_features.json")
        .as_object()
        .expect("features")
    {
        known["features"][key] = value.clone();
    }
    assert!(parse::<WellKnown>(known.clone()).flag_banners());
    known["features"]["flag_banners"] = json!("yes");
    assert!(!parse::<WellKnown>(known).flag_banners());
}
