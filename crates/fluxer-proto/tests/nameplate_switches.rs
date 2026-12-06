//! The community banner switches (#1541): `nameplate_flags` bit 1 (`HIDE_EXTERNAL`, "Show
//! banners from other communities") and bit 4 (`NO_WEAR_ELSEWHERE`, "Let members wear this
//! community's banners elsewhere"), the capability `nameplate_switches_external` (discovery and
//! READY), and the PATCH bodies, against the fork's fixtures (`fixtures/nameplate_switches/`).

use fluxer_proto::gateway::{GATEWAY_FEATURE_NAMEPLATE_SWITCHES, ReadyPayload};
use fluxer_proto::models::{GuildUpdateRequest, NameplateFlags, WellKnown};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/nameplate_switches")
}

/// A vendored fixture of the fork (`fixtures/nameplate_switches/`).
fn fixture(name: &str) -> Value {
    let path = root().join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {name}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {name}: {e}"))
}

fn ready(features: Value) -> ReadyPayload {
    let file: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/ready_personal_nameplates.json"
    ))
    .expect("ready fixture");
    let mut value = file["d"].clone();
    value["gateway_features"] = features;
    serde_json::from_value(value).expect("ready")
}

fn known(features: Value) -> WellKnown {
    let mut value: Value = serde_json::from_str(include_str!(
        "../../../fixtures/instance/well_known_personal_nameplates.json"
    ))
    .expect("well-known fixture");
    value["features"] = features;
    serde_json::from_value(value).expect("well-known")
}

#[test]
fn the_bits_and_their_switches() {
    assert_eq!(NameplateFlags::HIDE_EXTERNAL, 2);
    assert_eq!(NameplateFlags::NO_WEAR_ELSEWHERE, 16);
    let flags = NameplateFlags::from_bits(0b1_0110);
    assert!(flags.hide_external());
    assert!(flags.no_wear_elsewhere());
    assert!(flags.hide_flags());
    assert!(!flags.hide_personal());
    // Each switch changes its own bit only; unknown bits survive.
    let unknown = NameplateFlags::from_bits(1 << 20);
    assert_eq!(
        unknown.with_hide_external(true).bits(),
        (1 << 20) | NameplateFlags::HIDE_EXTERNAL
    );
    assert_eq!(
        unknown.with_no_wear_elsewhere(true).bits(),
        (1 << 20) | NameplateFlags::NO_WEAR_ELSEWHERE
    );
    assert_eq!(flags.with_hide_external(false).bits(), 0b1_0100);
    assert_eq!(flags.with_no_wear_elsewhere(false).bits(), 0b0_0110);
}

#[test]
fn the_capability_comes_from_ready_and_discovery() {
    assert!(ready(json!([GATEWAY_FEATURE_NAMEPLATE_SWITCHES])).nameplate_switches());
    assert!(!ready(json!(["flag_banners", "guild_tags"])).nameplate_switches());
    assert!(!ready(json!("nameplate_switches_external")).nameplate_switches());
    assert!(known(json!({"nameplate_switches_external": true})).nameplate_switches());
    assert!(!known(json!({"nameplate_switches_external": "yes"})).nameplate_switches());
    assert!(!known(json!({})).nameplate_switches());
    // The fork's own fixtures.
    assert!(
        ready(fixture("ready_gateway_features.json")["gateway_features"].clone())
            .nameplate_switches()
    );
    assert!(known(fixture("discovery_features.json")).nameplate_switches());
}

/// The PATCH bodies the client writes are the fork's fixtures exactly.
#[test]
fn the_patch_bodies_match_the_fixtures() {
    let patch = |flags: u32, mask: u32| GuildUpdateRequest {
        nameplate_flags: Some(NameplateFlags::from_bits(flags)),
        nameplate_flags_mask: Some(mask),
        ..GuildUpdateRequest::default()
    };
    let write = |request: GuildUpdateRequest| serde_json::to_value(request).expect("write");
    assert_eq!(
        write(patch(2, 2)),
        fixture("patch_hide_external_request.json")
    );
    assert_eq!(
        write(patch(16, 16)),
        fixture("patch_keep_inside_request.json")
    );
    assert_eq!(write(patch(0, 18)), fixture("patch_both_off_request.json"));
}

#[test]
fn fixtures_match_source() {
    let dir = root();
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
