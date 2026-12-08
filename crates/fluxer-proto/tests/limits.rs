//! Instance limits (`WellKnown.limits`) and their resolution, against the fixtures in
//! `fixtures/instance` (Screen share plan, Task 7; spec §3.3, §5).

use std::collections::BTreeSet;
use std::path::PathBuf;

use fluxer_proto::WellKnown;
use fluxer_proto::limits::{
    FEATURE_HIGHER_VIDEO_QUALITY, LimitConfig, LimitFilter, LimitRule, MAX_SCREEN_SHARE_BITRATE,
    Traits, default_limit, resolve,
};
use serde_json::{Value, json};

fn fixture(dir: &str, name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(dir)
        .join(name);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {name}: {e}"))
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

fn traits(items: &[&str]) -> Traits {
    set(items)
}

#[test]
fn limits_resolve_rules_with_filters() {
    // The discovery wire format (version 2 with a defaults hash): every rule is expanded over
    // the built-in defaults, as `expandWireFormat` does.
    let wire: LimitConfig =
        serde_json::from_value(fixture("instance", "limits_wire.json")).expect("wire limits");
    assert!(wire.is_wire_format());
    assert_eq!(wire.trait_definitions, ["premium", "supporter"]);
    assert_eq!(wire.rules.len(), 3);
    let none = set(&[]);

    // No traits: the unfiltered rule resets both keys to their defaults.
    assert_eq!(
        resolve(&wire, FEATURE_HIGHER_VIDEO_QUALITY, &traits(&[]), &none),
        Some(0.0)
    );
    assert_eq!(
        resolve(&wire, MAX_SCREEN_SHARE_BITRATE, &traits(&[]), &none),
        Some(9_000_000.0)
    );
    // `premium` matches the trait filter: the higher of the current and the rule's value.
    assert_eq!(
        resolve(
            &wire,
            FEATURE_HIGHER_VIDEO_QUALITY,
            &traits(&["premium"]),
            &none
        ),
        Some(1.0)
    );
    assert_eq!(
        resolve(
            &wire,
            MAX_SCREEN_SHARE_BITRATE,
            &traits(&["premium"]),
            &none
        ),
        Some(20_000_000.0)
    );
    // Traits compare without case, guild features exactly.
    assert_eq!(
        resolve(
            &wire,
            FEATURE_HIGHER_VIDEO_QUALITY,
            &traits(&["PREMIUM"]),
            &none
        ),
        Some(1.0)
    );
    assert_eq!(
        resolve(
            &wire,
            MAX_SCREEN_SHARE_BITRATE,
            &traits(&[]),
            &set(&["PARTNERED"])
        ),
        Some(12_000_000.0)
    );
    assert_eq!(
        resolve(
            &wire,
            MAX_SCREEN_SHARE_BITRATE,
            &traits(&[]),
            &set(&["partnered"])
        ),
        Some(9_000_000.0)
    );
    // Both filters match: the maximum wins, whatever the order.
    assert_eq!(
        resolve(
            &wire,
            MAX_SCREEN_SHARE_BITRATE,
            &traits(&["premium"]),
            &set(&["PARTNERED"])
        ),
        Some(20_000_000.0)
    );
    // A key the client has no default for and no rule sets is unknown.
    assert_eq!(resolve(&wire, "max_unheard_of", &traits(&[]), &none), None);
    // Guild-scoped keys are not resolved for a user.
    assert_eq!(
        resolve(&wire, "max_guild_emojis", &traits(&[]), &none),
        None
    );

    // The snapshot format (rules carry `limits`, not expanded): filtered rules are applied
    // after unfiltered ones, the more specific last, and only raise a value.
    let snapshot: LimitConfig = serde_json::from_value(fixture("instance", "limits_snapshot.json"))
        .expect("snapshot limits");
    assert!(!snapshot.is_wire_format());
    assert_eq!(
        resolve(&snapshot, MAX_SCREEN_SHARE_BITRATE, &traits(&[]), &none),
        Some(6_000_000.0)
    );
    assert_eq!(
        resolve(
            &snapshot,
            MAX_SCREEN_SHARE_BITRATE,
            &traits(&["premium"]),
            &none
        ),
        Some(15_000_000.0)
    );
    assert_eq!(
        resolve(
            &snapshot,
            MAX_SCREEN_SHARE_BITRATE,
            &traits(&["premium"]),
            &set(&["BOOSTED"])
        ),
        Some(15_000_000.0),
        "a filtered rule never lowers a value"
    );
    assert_eq!(
        resolve(&snapshot, FEATURE_HIGHER_VIDEO_QUALITY, &traits(&[]), &none),
        Some(0.0),
        "no rule sets it: the default"
    );

    // Order: rules sort by specificity, stable; an unfiltered rule later in the list still
    // applies before a filtered one, and the last unfiltered rule wins.
    let config = LimitConfig {
        version: None,
        trait_definitions: vec!["premium".to_owned()],
        rules: vec![
            LimitRule {
                id: "premium".to_owned(),
                filters: Some(LimitFilter {
                    traits: Some(vec!["premium".to_owned()]),
                    guild_features: None,
                }),
                limits: Some([(MAX_SCREEN_SHARE_BITRATE.to_owned(), 3_000_000.0)].into()),
                overrides: None,
            },
            LimitRule {
                id: "a".to_owned(),
                filters: None,
                limits: Some([(MAX_SCREEN_SHARE_BITRATE.to_owned(), 2_000_000.0)].into()),
                overrides: None,
            },
            LimitRule {
                id: "b".to_owned(),
                filters: Some(LimitFilter::default()),
                limits: Some([(MAX_SCREEN_SHARE_BITRATE.to_owned(), 1_000_000.0)].into()),
                overrides: None,
            },
        ],
        defaults_hash: None,
    };
    assert_eq!(
        resolve(&config, MAX_SCREEN_SHARE_BITRATE, &traits(&[]), &none),
        Some(1_000_000.0),
        "empty filters are no filters; the later unfiltered rule wins"
    );
    assert_eq!(
        resolve(
            &config,
            MAX_SCREEN_SHARE_BITRATE,
            &traits(&["premium"]),
            &none
        ),
        Some(3_000_000.0)
    );

    // Invalid values (negative) are skipped, as `isValidLimitValue` does.
    let negative: LimitConfig = serde_json::from_value(json!({
        "traitDefinitions": [],
        "rules": [{"id": "x", "limits": {"max_screen_share_bitrate": -1}}]
    }))
    .expect("negative");
    assert_eq!(
        resolve(&negative, MAX_SCREEN_SHARE_BITRATE, &traits(&[]), &none),
        default_limit(MAX_SCREEN_SHARE_BITRATE)
    );
    assert_eq!(default_limit(MAX_SCREEN_SHARE_BITRATE), Some(9_000_000.0));
    assert_eq!(default_limit(FEATURE_HIGHER_VIDEO_QUALITY), Some(0.0));
}

#[test]
fn limit_values_that_are_not_numbers_are_dropped() {
    let config: LimitConfig = serde_json::from_value(json!({
        "version": 2,
        "traitDefinitions": [],
        "rules": [{"id": "x", "overrides": {
            "max_screen_share_bitrate": "fast",
            "feature_higher_video_quality": 1,
            "x_field_from_the_future": {"nested": [1]}
        }}],
        "defaultsHash": "h"
    }))
    .expect("lenient values");
    let overrides = config.rules[0].overrides.as_ref().expect("overrides");
    assert_eq!(overrides.len(), 1);
    assert_eq!(overrides.get(FEATURE_HIGHER_VIDEO_QUALITY), Some(&1.0));
    // Integers are written back as integers, so the document round-trips.
    assert_eq!(
        serde_json::to_value(&config).expect("json")["rules"][0]["overrides"],
        json!({"feature_higher_video_quality": 1})
    );
}

#[test]
fn well_known_without_limits_still_parses() {
    let full: WellKnown = serde_json::from_value(fixture("rest", "well_known.json")).expect("full");
    let limits = full.limits.as_ref().expect("the fixture has limits");
    assert!(limits.is_wire_format());
    assert_eq!(
        limits.defaults_hash.as_deref(),
        Some("fixture-defaults-hash")
    );

    let mut without = fixture("rest", "well_known.json");
    without.as_object_mut().expect("object").remove("limits");
    let parsed: WellKnown = serde_json::from_value(without.clone()).expect("without limits");
    assert_eq!(parsed.limits, None);
    assert!(
        serde_json::to_value(&parsed)
            .expect("json")
            .get("limits")
            .is_none()
    );

    // Limits the client cannot read cost only the limits, never the discovery document.
    for broken in [
        json!(null),
        json!("nope"),
        json!({"rules": 7}),
        json!([1, 2]),
    ] {
        let mut document = without.clone();
        document["limits"] = broken.clone();
        let parsed: WellKnown = serde_json::from_value(document)
            .unwrap_or_else(|e| panic!("limits {broken} broke discovery: {e}"));
        assert_eq!(parsed.limits, None, "{broken}");
    }
}

/// Camera backgrounds (#993): the gallery's limit defaults to one custom background, the
/// original's `LimitResolver.resolve({key: 'max_custom_backgrounds', fallback: 1})`
/// (`BackgroundImageGalleryModal.tsx:460`).
#[test]
fn max_custom_backgrounds_defaults_to_one() {
    use fluxer_proto::limits::MAX_CUSTOM_BACKGROUNDS;
    assert_eq!(MAX_CUSTOM_BACKGROUNDS, "max_custom_backgrounds");
    assert_eq!(default_limit("max_custom_backgrounds"), Some(1.0));
}
