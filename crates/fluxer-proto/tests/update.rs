//! Update manifest, channels and release versions (Text chat 69, auto-update spec §3.2, §3.5,
//! §4.3), against the fixtures in `fixtures/update/`, shaped like the schema-1 manifest of
//! `docs/superpowers/specs/2026-11-13-fluxer-native-autoupdate-design.md` §3.2.

use std::path::PathBuf;

use fluxer_proto::update::{
    ASSET_NAME_PATTERN, AssetKind, AssetProblem, Channel, MAX_ASSET_SIZE, Manifest, ManifestError,
    PlatformKey, ReleaseVersion, SCHEMA_VERSION, parse_manifest,
};
use proptest::prelude::*;
use serde_json::Value;
use url::Url;

const FEED: &str =
    "https://git.forked.io/charles/fluxer-native/releases/download/update-feed/nightly.json";
const STABLE_FEED: &str =
    "https://git.forked.io/charles/fluxer-native/releases/download/update-feed/stable.json";
const LOOPBACK_FEED: &str = "http://127.0.0.1:8787/_update/feed/nightly.json";

fn bytes(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/update")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn json(name: &str) -> Value {
    serde_json::from_slice(&bytes(name)).expect("fixture is JSON")
}

fn feed(url: &str) -> Url {
    Url::parse(url).expect("feed url")
}

fn parse(name: &str) -> Result<Manifest, ManifestError> {
    parse_manifest(&bytes(name), &feed(FEED), Channel::Nightly)
}

fn parse_value(value: &Value) -> Result<Manifest, ManifestError> {
    parse_manifest(
        &serde_json::to_vec(value).expect("serialise"),
        &feed(FEED),
        Channel::Nightly,
    )
}

fn v(year: u16, mmdd: u16, n: u32) -> ReleaseVersion {
    ReleaseVersion { year, mmdd, n }
}

fn hex32(s: &str) -> [u8; 32] {
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).expect("hex");
    }
    out
}

#[test]
fn nightly_fixture_parses() {
    let m = parse("nightly_v1.json").expect("nightly parses");
    assert_eq!(m.schema, SCHEMA_VERSION);
    assert_eq!(m.channel, Channel::Nightly);
    assert_eq!(m.version, v(2026, 1113, 412));
    assert_eq!(m.commit, "5817ae6c0d4b2f9a1e3c7d8b6a5f4e3d2c1b0a99");
    assert_eq!(m.branch.as_deref(), Some("textchat"));
    assert_eq!(m.published_at, "2026-11-13T18:02:11Z");
    assert_eq!(
        m.notes_url.as_ref().map(Url::as_str),
        Some("https://git.forked.io/charles/fluxer-native/releases/tag/native-2026.1113.412")
    );
    assert_eq!(m.minimum_version, None);
    assert_eq!(m.assets.len(), 2);

    let linux = m.asset_for(&PlatformKey::LinuxX86_64).expect("linux asset");
    assert_eq!(
        linux.name,
        "Fluxer-Native-2026.1113.412-linux-x86_64.AppImage"
    );
    assert_eq!(
        linux.url.as_str(),
        "https://git.forked.io/charles/fluxer-native/releases/download/native-2026.1113.412/Fluxer-Native-2026.1113.412-linux-x86_64.AppImage"
    );
    assert_eq!(
        linux.sha256,
        hex32("5a0d1c9e3b7f2a4c6e8d0b1f3a5c7e9d2b4f6a8c0e1d3b5f7a9c2e4d6b8f0a13")
    );
    assert_eq!(linux.size, 187_654_321);
    assert_eq!(linux.kind, AssetKind::AppImage);
}

#[test]
fn stable_fixture_parses() {
    let m = parse_manifest(
        &bytes("stable_v1.json"),
        &feed(STABLE_FEED),
        Channel::Stable,
    )
    .expect("stable parses");
    assert_eq!(m.channel, Channel::Stable);
    assert_eq!(m.version, v(2026, 1105, 377));
    assert_eq!(m.commit, "0a1b2c3d4e5f");
    assert_eq!(m.branch.as_deref(), Some("main"));
    assert_eq!(m.minimum_version, Some(v(2026, 1001, 1)));
    let linux = m.asset_for(&PlatformKey::LinuxX86_64).expect("linux");
    // Upper-case hex in the feed reads as the same bytes.
    assert_eq!(
        linux.sha256,
        hex32("5a0d1c9e3b7f2a4c6e8d0b1f3a5c7e9d2b4f6a8c0e1d3b5f7a9c2e4d6b8f0a13")
    );
    let windows = m.asset_for(&PlatformKey::WindowsX86_64).expect("windows");
    assert_eq!(windows.kind, AssetKind::Exe);
}

#[test]
fn unknown_fields_and_platforms_are_ignored() {
    let m = parse("future_fields.json").expect("future fields parse");
    assert_eq!(m.version, v(2026, 1113, 412));
    assert!(m.asset_for(&PlatformKey::LinuxX86_64).is_some());
    assert!(m.asset_for(&PlatformKey::WindowsX86_64).is_some());
    // A malformed asset under a platform this client does not know never fails the manifest.
    assert!(
        m.asset_for(&PlatformKey::Other("linux-aarch64".into()))
            .is_none()
    );
    // A well-formed one is kept, typed as `Other`, with its unknown kind.
    let darwin = m
        .asset_for(&PlatformKey::Other("darwin-arm64".into()))
        .expect("darwin kept");
    assert_eq!(darwin.kind, AssetKind::Unknown("dmg".into()));
}

#[test]
fn schema_2_is_unsupported() {
    assert_eq!(
        parse("schema_2.json"),
        Err(ManifestError::UnsupportedSchema(2))
    );
}

#[test]
fn bad_sha_is_rejected() {
    assert_eq!(
        parse("bad_sha.json"),
        Err(ManifestError::BadAsset {
            platform: PlatformKey::LinuxX86_64,
            reason: AssetProblem::Sha256,
        })
    );
    let mut short = json("nightly_v1.json");
    short["assets"]["linux-x86_64"]["sha256"] = Value::from("abcd");
    assert!(matches!(
        parse_value(&short),
        Err(ManifestError::BadAsset {
            reason: AssetProblem::Sha256,
            ..
        })
    ));
}

#[test]
fn foreign_origin_is_rejected() {
    assert_eq!(
        parse("foreign_origin.json"),
        Err(ManifestError::BadAsset {
            platform: PlatformKey::WindowsX86_64,
            reason: AssetProblem::Origin,
        })
    );
    // Same host, other port: another origin.
    let mut port = json("nightly_v1.json");
    port["assets"]["linux-x86_64"]["url"] = Value::from("https://git.forked.io:8443/x.AppImage");
    assert!(matches!(
        parse_value(&port),
        Err(ManifestError::BadAsset {
            reason: AssetProblem::Origin,
            ..
        })
    ));
}

#[test]
fn http_only_on_loopback() {
    assert_eq!(
        parse("http_not_loopback.json"),
        Err(ManifestError::BadAsset {
            platform: PlatformKey::LinuxX86_64,
            reason: AssetProblem::Scheme,
        })
    );
    let m = parse_manifest(
        &bytes("http_loopback.json"),
        &feed(LOOPBACK_FEED),
        Channel::Nightly,
    )
    .expect("loopback http parses");
    assert_eq!(
        m.asset_for(&PlatformKey::LinuxX86_64)
            .expect("linux")
            .url
            .as_str(),
        "http://127.0.0.1:8787/_update/assets/Fluxer-Native-2026.1113.412-linux-x86_64.AppImage"
    );
    assert_eq!(
        m.notes_url.as_ref().map(Url::as_str),
        Some("http://127.0.0.1:8787/_update/notes")
    );
    // `localhost` and `[::1]` are loopback too.
    for host in ["localhost:8787", "[::1]:8787"] {
        let mut value = json("http_loopback.json");
        value["notes_url"] = Value::Null;
        for platform in ["linux-x86_64", "windows-x86_64"] {
            let name = value["assets"][platform]["name"]
                .as_str()
                .unwrap()
                .to_owned();
            value["assets"][platform]["url"] =
                Value::from(format!("http://{host}/_update/assets/{name}"));
        }
        let feed_url = feed(&format!("http://{host}/_update/feed/nightly.json"));
        parse_manifest(
            &serde_json::to_vec(&value).unwrap(),
            &feed_url,
            Channel::Nightly,
        )
        .unwrap_or_else(|e| panic!("{host}: {e}"));
    }
    // Other schemes never pass, even on the feed's host.
    let mut ftp = json("nightly_v1.json");
    ftp["assets"]["linux-x86_64"]["url"] = Value::from("ftp://git.forked.io/x.AppImage");
    assert!(matches!(
        parse_value(&ftp),
        Err(ManifestError::BadAsset {
            reason: AssetProblem::Scheme,
            ..
        })
    ));
}

#[test]
fn relative_url_resolves_against_the_feed() {
    let m = parse("relative_url.json").expect("relative urls parse");
    assert_eq!(
        m.asset_for(&PlatformKey::LinuxX86_64)
            .expect("linux")
            .url
            .as_str(),
        "https://git.forked.io/charles/fluxer-native/releases/download/native-2026.1113.412/Fluxer-Native-2026.1113.412-linux-x86_64.AppImage"
    );
    // A protocol-relative reference leaves the feed's origin.
    let mut escape = json("relative_url.json");
    escape["assets"]["linux-x86_64"]["url"] = Value::from("//evil.example/x.AppImage");
    assert!(matches!(
        parse_value(&escape),
        Err(ManifestError::BadAsset {
            reason: AssetProblem::Origin,
            ..
        })
    ));
    // Credentials in an asset URL are refused.
    let mut creds = json("nightly_v1.json");
    creds["assets"]["linux-x86_64"]["url"] =
        Value::from("https://user:pw@git.forked.io/x.AppImage");
    assert!(matches!(
        parse_value(&creds),
        Err(ManifestError::BadAsset {
            reason: AssetProblem::Url,
            ..
        })
    ));
}

#[test]
fn unknown_kind_parses_as_unknown() {
    let m = parse("unknown_kind.json").expect("unknown kind parses");
    assert_eq!(
        m.asset_for(&PlatformKey::LinuxX86_64).expect("linux").kind,
        AssetKind::Unknown("flatpak".into())
    );
}

#[test]
fn missing_platform_has_no_asset() {
    let m = parse("missing_platform.json").expect("parses");
    assert!(m.asset_for(&PlatformKey::LinuxX86_64).is_some());
    assert!(m.asset_for(&PlatformKey::WindowsX86_64).is_none());
}

#[test]
fn bad_version_is_rejected() {
    assert_eq!(parse("bad_version.json"), Err(ManifestError::BadVersion));
    let mut min = json("nightly_v1.json");
    min["minimum_version"] = Value::from("0.0.0-dev+abc");
    assert_eq!(parse_value(&min), Err(ManifestError::BadVersion));
    for commit in [
        "5817ae",
        "zz17ae6c",
        "5817ae6c0d4b2f9a1e3c7d8b6a5f4e3d2c1b0a99aa",
        "",
    ] {
        let mut bad = json("nightly_v1.json");
        bad["commit"] = Value::from(commit);
        assert_eq!(parse_value(&bad), Err(ManifestError::BadCommit), "{commit}");
    }
    let mut date = json("nightly_v1.json");
    date["published_at"] = Value::from("yesterday");
    assert!(matches!(parse_value(&date), Err(ManifestError::Json(_))));
}

#[test]
fn oversize_asset_is_rejected() {
    assert_eq!(MAX_ASSET_SIZE, 1 << 30);
    assert_eq!(
        parse("oversize.json"),
        Err(ManifestError::BadAsset {
            platform: PlatformKey::LinuxX86_64,
            reason: AssetProblem::Size,
        })
    );
    for size in [
        Value::from(0),
        Value::from(-1),
        Value::from(1.5),
        Value::from("12"),
    ] {
        let mut bad = json("nightly_v1.json");
        bad["assets"]["linux-x86_64"]["size"] = size.clone();
        assert!(
            matches!(
                parse_value(&bad),
                Err(ManifestError::BadAsset {
                    reason: AssetProblem::Size,
                    ..
                })
            ),
            "{size}"
        );
    }
    let mut max = json("nightly_v1.json");
    max["assets"]["linux-x86_64"]["size"] = Value::from(MAX_ASSET_SIZE);
    assert!(parse_value(&max).is_ok());
}

#[test]
fn asset_name_with_path_separator_is_rejected() {
    assert!(ASSET_NAME_PATTERN.contains("[A-Za-z0-9._+-]{1,128}"));
    let long = "a".repeat(129);
    for name in [
        "../Fluxer.AppImage",
        "dir/Fluxer.AppImage",
        "dir\\Fluxer.AppImage",
        "C:Fluxer.exe",
        ".hidden",
        "",
        "Flüxer.AppImage",
        "a b.AppImage",
        long.as_str(),
    ] {
        let mut bad = json("nightly_v1.json");
        bad["assets"]["linux-x86_64"]["name"] = Value::from(name);
        assert_eq!(
            parse_value(&bad),
            Err(ManifestError::BadAsset {
                platform: PlatformKey::LinuxX86_64,
                reason: AssetProblem::Name,
            }),
            "{name:?}"
        );
    }
    let mut ok = json("nightly_v1.json");
    ok["assets"]["linux-x86_64"]["name"] = Value::from("a".repeat(128));
    assert!(parse_value(&ok).is_ok());
}

#[test]
fn channel_must_match_the_feed() {
    assert_eq!(
        parse_manifest(&bytes("stable_v1.json"), &feed(FEED), Channel::Nightly),
        Err(ManifestError::ChannelMismatch)
    );
    assert_eq!(
        parse_manifest(
            &bytes("nightly_v1.json"),
            &feed(STABLE_FEED),
            Channel::Stable
        ),
        Err(ManifestError::ChannelMismatch)
    );
    let mut beta = json("nightly_v1.json");
    beta["channel"] = Value::from("beta");
    assert_eq!(parse_value(&beta), Err(ManifestError::ChannelMismatch));
}

#[test]
fn malformed_documents_are_json_errors() {
    for doc in [
        &b""[..],
        b"null",
        b"[]",
        b"{",
        b"{\"schema\":\"1\"}",
        b"{\"schema\":1}",
    ] {
        assert!(
            matches!(
                parse_manifest(doc, &feed(FEED), Channel::Nightly),
                Err(ManifestError::Json(_))
            ),
            "{}",
            String::from_utf8_lossy(doc)
        );
    }
    assert_eq!(
        parse_manifest(b"{\"schema\":99999999999}", &feed(FEED), Channel::Nightly),
        Err(ManifestError::UnsupportedSchema(u32::MAX))
    );
}

#[test]
fn release_version_parses_and_displays_zero_padded() {
    let early: ReleaseVersion = "2026.0105.7".parse().expect("parses");
    assert_eq!(early, v(2026, 105, 7));
    assert_eq!(early.to_string(), "2026.0105.7");
    let late: ReleaseVersion = "2026.1113.412".parse().expect("parses");
    assert_eq!(late, v(2026, 1113, 412));
    assert_eq!(late.to_string(), "2026.1113.412");
    // serde uses the same string form.
    assert_eq!(serde_json::to_string(&early).unwrap(), "\"2026.0105.7\"");
    assert_eq!(
        serde_json::from_str::<ReleaseVersion>("\"2026.1113.412\"").unwrap(),
        late
    );
}

#[test]
fn release_version_rejects_dev_versions() {
    for bad in [
        "0.0.0-dev+5817ae6c0d4b",
        "0.1.0",
        "2026.113.412",
        "2026.01130.412",
        "26.1113.412",
        "2026.1113",
        "2026.1113.",
        "2026.1113.412.1",
        " 2026.1113.412",
        "2026.1113.412 ",
        "2026.1113.+412",
        "2026.1113.-1",
        "2026.1313.1",
        "2026.1100.1",
        "2026.1132.1",
        "2026.0000.1",
        "2026.1113.99999999999",
        "\u{663}\u{660}\u{662}\u{666}.1113.1",
        "",
    ] {
        assert!(bad.parse::<ReleaseVersion>().is_err(), "{bad:?}");
    }
}

/// Shared with Text chat 70's `version_key_orders_like_release_version` (jq `version_key`).
pub const ORDER_TABLE: &[&str] = &[
    "2025.1231.999",
    "2026.0105.1",
    "2026.0105.7",
    "2026.0105.412",
    "2026.0930.3",
    "2026.1001.2",
    "2026.1113.411",
    "2026.1113.412",
    "2026.1114.1",
    "2027.0101.0",
];

#[test]
fn release_versions_order_by_year_date_then_run() {
    let parsed: Vec<ReleaseVersion> = ORDER_TABLE.iter().map(|s| s.parse().unwrap()).collect();
    for pair in parsed.windows(2) {
        assert!(pair[0] < pair[1], "{} < {}", pair[0], pair[1]);
    }
    assert!(v(2026, 1113, 412) == v(2026, 1113, 412));
}

fn release_version() -> impl Strategy<Value = ReleaseVersion> {
    (0u16..=9999, 1u16..=12, 1u16..=31, any::<u32>()).prop_map(|(year, month, day, n)| {
        ReleaseVersion {
            year,
            mmdd: month * 100 + day,
            n,
        }
    })
}

proptest! {
    #[test]
    fn version_roundtrip_proptest(a in release_version(), b in release_version()) {
        prop_assert_eq!(a.to_string().parse::<ReleaseVersion>(), Ok(a));
        prop_assert_eq!(a.cmp(&b), (a.year, a.mmdd, a.n).cmp(&(b.year, b.mmdd, b.n)));
    }

    #[test]
    fn velopack_version_has_no_leading_zeros_and_round_trips(
        a in release_version(),
        b in release_version(),
    ) {
        let s = a.velopack_version();
        for part in s.split('.') {
            prop_assert!(part == "0" || !part.starts_with('0'), "{}", s);
        }
        prop_assert_eq!(ReleaseVersion::from_velopack_version(&s), Some(a));
        let (sa, sb) = (s, b.velopack_version());
        let key = |s: &str| -> Vec<u64> { s.split('.').map(|p| p.parse().unwrap()).collect() };
        prop_assert_eq!(key(&sa).cmp(&key(&sb)), a.cmp(&b));
    }

    #[test]
    fn parse_manifest_never_panics_proptest(data in proptest::collection::vec(any::<u8>(), 0..512)) {
        let _ = parse_manifest(&data, &feed(FEED), Channel::Nightly);
    }

    #[test]
    fn parse_manifest_never_panics_on_odd_fields_proptest(
        field in prop::sample::select(vec![
            "/schema", "/channel", "/version", "/commit", "/branch", "/published_at",
            "/notes_url", "/minimum_version", "/assets", "/assets/linux-x86_64",
            "/assets/linux-x86_64/name", "/assets/linux-x86_64/url",
            "/assets/linux-x86_64/sha256", "/assets/linux-x86_64/size",
            "/assets/linux-x86_64/kind",
        ]),
        replacement in prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::from),
            any::<i64>().prop_map(Value::from),
            any::<u64>().prop_map(Value::from),
            any::<f64>().prop_map(Value::from),
            ".{0,80}".prop_map(Value::from),
            Just(serde_json::json!([])),
            Just(serde_json::json!({})),
        ],
    ) {
        let mut value = json("nightly_v1.json");
        if let Some(slot) = value.pointer_mut(field) {
            *slot = replacement;
        }
        let _ = parse_value(&value);
    }
}

#[test]
fn velopack_version_examples() {
    assert_eq!(v(2026, 105, 412).velopack_version(), "2026.105.412");
    assert_eq!(v(2026, 1113, 412).velopack_version(), "2026.1113.412");
    assert_eq!(
        ReleaseVersion::from_velopack_version("2026.105.412"),
        Some(v(2026, 105, 412))
    );
    for bad in [
        "2026.0105.412",
        "2026.105",
        "2026.105.412.0",
        "2026.105.412-beta",
        "2026.1300.1",
        "2026.100.1",
        "2026.132.1",
        "+2026.105.1",
        "2026.105.01",
        "12026.105.1",
        "",
    ] {
        assert_eq!(ReleaseVersion::from_velopack_version(bad), None, "{bad:?}");
    }
}

#[test]
fn platform_key_current_matches_cfg() {
    let expected = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some(PlatformKey::LinuxX86_64)
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some(PlatformKey::WindowsX86_64)
    } else {
        None
    };
    assert_eq!(PlatformKey::current(), expected);
    assert_eq!(
        serde_json::to_string(&PlatformKey::LinuxX86_64).unwrap(),
        "\"linux-x86_64\""
    );
    assert_eq!(
        serde_json::from_str::<PlatformKey>("\"windows-x86_64\"").unwrap(),
        PlatformKey::WindowsX86_64
    );
    assert_eq!(
        serde_json::from_str::<PlatformKey>("\"linux-aarch64\"").unwrap(),
        PlatformKey::Other("linux-aarch64".into())
    );
    assert_eq!(PlatformKey::WindowsX86_64.to_string(), "windows-x86_64");
}

#[test]
fn channels_serialise_lowercase() {
    assert_eq!(Channel::ALL, [Channel::Nightly, Channel::Stable]);
    assert_eq!(Channel::Nightly.to_string(), "nightly");
    assert_eq!(Channel::Stable.to_string(), "stable");
    assert_eq!(
        serde_json::to_string(&Channel::Stable).unwrap(),
        "\"stable\""
    );
    assert_eq!(
        serde_json::from_str::<Channel>("\"nightly\"").unwrap(),
        Channel::Nightly
    );
    assert!(serde_json::from_str::<Channel>("\"beta\"").is_err());
}

#[test]
fn velopack_kind_parses_and_its_extra_object_is_ignored() {
    let m = parse("nightly_v1.json").expect("parses");
    let windows = m.asset_for(&PlatformKey::WindowsX86_64).expect("windows");
    assert_eq!(windows.kind, AssetKind::Velopack);
    assert_eq!(windows.name, "Flaxative-2026.1113.412-win-x64-Setup.exe");
    assert_eq!(windows.size, 98_765_432);
    // A malformed `velopack` object changes nothing: the client never reads it.
    let mut odd = json("nightly_v1.json");
    odd["assets"]["windows-x86_64"]["velopack"] = Value::from("not an object");
    let again = parse_value(&odd).expect("still parses");
    assert_eq!(again.asset_for(&PlatformKey::WindowsX86_64), Some(windows));
    for (wire, kind) in [
        ("appimage", AssetKind::AppImage),
        ("exe", AssetKind::Exe),
        ("zip", AssetKind::Zip),
        ("velopack", AssetKind::Velopack),
    ] {
        assert_eq!(
            serde_json::from_value::<AssetKind>(Value::from(wire)).unwrap(),
            kind
        );
        assert_eq!(serde_json::to_value(&kind).unwrap(), Value::from(wire));
    }
}

#[test]
fn errors_never_carry_urls() {
    let mut odd = json("nightly_v1.json");
    odd["published_at"] = Value::from(12);
    odd["schema"] = Value::from(1);
    let error = parse_value(&odd).unwrap_err();
    let text = error.to_string();
    assert!(!text.contains("http"), "{text}");
    let mut bad_branch = json("nightly_v1.json");
    bad_branch["branch"] = Value::from("https://secret.example/?token=abc");
    bad_branch["version"] = Value::from(7);
    let text = parse_value(&bad_branch).unwrap_err().to_string();
    assert!(!text.contains("secret"), "{text}");
}

// --- The changelog (`changelog`, CHANGELOG.md through tools/release/changelog.jq) -------------

mod changelog {
    use fluxer_proto::update::{
        ChangeKind, ChangelogEntry, MAX_CHANGELOG_ENTRIES, MAX_CHANGELOG_TEXT,
        MAX_CHANGELOG_VERSIONS, parse_changelog,
    };
    use serde_json::json;

    use super::*;

    fn entry(kind: ChangeKind, text: &str, issue: Option<u32>) -> ChangelogEntry {
        ChangelogEntry {
            kind,
            text: text.to_owned(),
            issue,
        }
    }

    #[test]
    fn fixture_changelog_parses_newest_first() {
        let manifest = parse("nightly_changelog.json").expect("valid");
        let versions: Vec<ReleaseVersion> = manifest.changelog.iter().map(|v| v.version).collect();
        assert_eq!(versions, [v(2026, 1113, 412), v(2026, 1112, 400)]);
        assert_eq!(
            manifest.changelog[0].entries,
            [
                entry(
                    ChangeKind::Highlight,
                    "Community banners per community",
                    Some(1541)
                ),
                entry(
                    ChangeKind::Fix,
                    "Voice moves keep the connection",
                    Some(1540)
                ),
                entry(ChangeKind::Other, "A new tray icon", None),
            ]
        );
    }

    #[test]
    fn missing_or_malformed_changelog_is_empty_never_an_error() {
        assert!(
            parse("nightly_v1.json")
                .expect("valid")
                .changelog
                .is_empty()
        );
        let mut value = json("nightly_v1.json");
        for bad in [
            json!("text"),
            json!(42),
            json!({"version": "2026.1113.412"}),
            json!([1, "x", null]),
            json!([{"version": "1.2.3", "entries": [{"text": "a"}]}]),
            json!([{"version": "2026.1113.412", "entries": "a"}]),
            json!([{"version": "2026.1113.412", "entries": [{"text": 5}, {"kind": "fix"}]}]),
        ] {
            value["changelog"] = bad.clone();
            let manifest = parse_value(&value).expect("a bad changelog never fails the manifest");
            assert!(manifest.changelog.is_empty(), "{bad}");
        }
    }

    #[test]
    fn text_is_cleaned_and_capped() {
        let long = "word ".repeat(200);
        let parsed = parse_changelog(&json!([{"version": "2026.1113.412", "entries": [
            {"kind": "fix", "text": "\u{feff}a\u{7}b\nc\t d\u{202e}e\u{2066}f\u{200b}\u{200d}\u{61c}  "},
            {"kind": "highlight", "text": long},
            {"kind": "weird", "text": "   "},
            {"kind": "weird", "text": "kept as other", "issue": 0},
            {"text": "big issue", "issue": 10_000_000_u64},
            {"text": "string issue", "issue": "1541"},
            {"text": "ok issue", "issue": 9_999_999},
        ]}]));
        let entries = &parsed[0].entries;
        assert_eq!(entries[0].text, "a b c def");
        assert_eq!(entries[1].text.chars().count(), MAX_CHANGELOG_TEXT);
        assert!(entries[1].text.ends_with('…'));
        // The blank line is gone; an unknown kind is Other; a bad issue is dropped, not the line.
        assert_eq!(entries[2], entry(ChangeKind::Other, "kept as other", None));
        assert_eq!(entries[3].issue, None);
        assert_eq!(entries[4].issue, None);
        assert_eq!(entries[5].issue, Some(9_999_999));
        assert_eq!(entries.len(), 6);
    }

    #[test]
    fn counts_are_capped_and_versions_deduplicated() {
        let lines: Vec<Value> = (0..100)
            .map(|i| json!({"text": format!("line {i}")}))
            .collect();
        let mut versions: Vec<Value> = (1..=100)
            .map(|n| json!({"version": format!("2026.1201.{n}"), "entries": lines}))
            .collect();
        // A second copy of the newest version: the first one counts.
        versions.push(json!({"version": "2026.1201.100", "entries": [{"text": "dup"}]}));
        let parsed = parse_changelog(&Value::Array(versions));
        assert_eq!(parsed.len(), MAX_CHANGELOG_VERSIONS);
        assert_eq!(parsed[0].version, v(2026, 1201, 100));
        assert_eq!(parsed[0].entries.len(), MAX_CHANGELOG_ENTRIES);
        assert_eq!(parsed[0].entries[0].text, "line 0");
        assert_eq!(parsed.last().map(|v| v.version), Some(v(2026, 1201, 41)));
    }

    proptest! {
        #[test]
        fn any_changelog_value_never_panics(text in ".{0,400}", issue in any::<i64>(), version in "[0-9.]{0,16}") {
            let parsed = parse_changelog(&json!([{"version": version, "entries": [{"kind": "fix", "text": text, "issue": issue}]}]));
            for v in parsed {
                for e in v.entries {
                    prop_assert!(!e.text.is_empty());
                    prop_assert!(e.text.chars().count() <= MAX_CHANGELOG_TEXT);
                    prop_assert!(!e.text.chars().any(char::is_control));
                }
            }
        }
    }
}
