//! Member cosmetics wire types against the fixtures in `fixtures/cosmetics` (Member cosmetics
//! plan, Task 16). The fixtures are written from the fork's schemas and mappers on
//! `feature/member-cosmetics` (`CosmeticsSchemas.ts`, `CosmeticsMappers.ts`,
//! `CosmeticsService.ts`), not recorded.

use std::path::PathBuf;

use fluxer_proto::Snowflake;
use fluxer_proto::gateway::{
    Envelope, GATEWAY_FEATURE_MEMBER_COSMETICS, GatewayEvent, Opcode, ReadyPayload,
    TYPED_DISPATCH_NAMES,
};
use fluxer_proto::models::{
    AssetHash, CatalogueLimits, CosmeticsCatalogue, EverywhereAccepted, FontFamily, FontFormat,
    GuildMember, GuildNameplatesUpdate, MemberCosmetics, Nameplate, NameplateBlocklist,
    NameplateCreate, NameplateRename, Patch, ResetCosmetics, SetCosmetics, WellKnown,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const GUILD: &str = "1533494601170563073";
const INSTANCE_PLATE: &str = "1560000000000000101";
const SANS: &str = "1560000000000000201";

fn fixture(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/cosmetics")
        .join(format!("{name}.json"));
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {name}: {e}"))
}

fn other_fixture(dir: &str, name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(dir)
        .join(format!("{name}.json"));
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {name}: {e}"))
}

fn parse<T: DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap_or_else(|e| panic!("does not fit its model: {e}"))
}

fn to(value: &impl Serialize) -> Value {
    serde_json::to_value(value).expect("serialise")
}

fn sf(id: &str) -> Snowflake {
    id.parse().expect("snowflake")
}

/// JSON → model → JSON gives the fixture back.
fn roundtrip<T: DeserializeOwned + Serialize>(name: &str) -> T {
    let original = fixture(name);
    let model: T = parse(original.clone());
    assert_eq!(to(&model), original, "{name} does not round-trip");
    model
}

#[test]
fn member_with_cosmetics_parses() {
    let member: GuildMember = roundtrip("member_with_cosmetics");
    let cosmetics = member.cosmetics.expect("cosmetics");
    let plate = cosmetics.nameplate.expect("nameplate");
    assert_eq!(plate.id, sf(INSTANCE_PLATE));
    assert_eq!(plate.asset.as_str(), "a_1f2e3d4c");
    assert!(plate.asset.is_animated());
    assert_eq!(plate.asset.still(), "1f2e3d4c");
    let font = cosmetics.name_font.expect("name font");
    assert_eq!(font.id, sf(SANS));
    assert_eq!(font.asset.as_str(), "9a8b7c6d");
    assert!(!font.asset.is_animated());
    assert_eq!(font.asset.still(), "9a8b7c6d");
    assert_eq!(font.format, FontFormat::Ttf);
    assert_eq!(font.format.extension(), "ttf");
    assert_eq!(font.family.as_str(), "Cosmetics Sans");
}

#[test]
fn member_without_key_has_none() {
    let mut value = fixture("member_with_cosmetics");
    value.as_object_mut().expect("object").remove("cosmetics");
    let member: GuildMember = parse(value.clone());
    assert_eq!(member.cosmetics, None);
    // Written back without the key.
    assert_eq!(to(&member), value);
    // `null` reads the same.
    value["cosmetics"] = Value::Null;
    let member: GuildMember = parse(value);
    assert_eq!(member.cosmetics, None);
}

#[test]
fn garbage_cosmetics_become_none_without_failing_the_member() {
    let cases = fixture("member_garbage_cosmetics");
    let read = |case: &str| -> GuildMember { parse(cases[case].clone()) };

    // `../../x`, and a font of format `woff2`.
    let cosmetics = read("path_asset").cosmetics.expect("the object parses");
    assert_eq!(cosmetics.nameplate, None);
    assert_eq!(cosmetics.name_font, None);
    assert!(cosmetics.is_empty());

    // `a_1f2e?x=1`, and a family of 65 characters.
    let cosmetics = read("query_asset").cosmetics.expect("the object parses");
    assert_eq!(cosmetics, MemberCosmetics::default());

    // A URL for the asset, and a family with a control character.
    let cosmetics = read("url_asset").cosmetics.expect("the object parses");
    assert_eq!(cosmetics, MemberCosmetics::default());

    // 33 hex characters for both hashes.
    let cosmetics = read("long_asset").cosmetics.expect("the object parses");
    assert_eq!(cosmetics, MemberCosmetics::default());

    // `cosmetics` is a string.
    let member = read("string_cosmetics");
    assert_eq!(member.user.id(), sf("1533771692336222210"));
    assert_eq!(member.cosmetics, None);

    // The validators on their own.
    for bad in [
        "../../x",
        "a_1f2e?x=1",
        "https://evil.example/a.webp",
        "0123456789abcdef0123456789abcdef0",
        "1f2e3d4",
        "a_",
        "1F2E3D4C",
        "",
    ] {
        assert_eq!(AssetHash::new(bad), None, "{bad:?}");
    }
    for good in ["1f2e3d4c", "a_1f2e3d4c", "0123456789abcdef0123456789abcdef"] {
        assert!(AssetHash::new(good).is_some(), "{good:?}");
    }
    assert!(FontFamily::new(&"A".repeat(64)).is_some());
    assert!(
        FontFamily::new(&"é".repeat(64)).is_some(),
        "characters, not bytes"
    );
    assert_eq!(FontFamily::new(&"A".repeat(65)), None);
    assert_eq!(FontFamily::new(""), None);
    assert_eq!(FontFamily::new("Cosmetics\nSans"), None);
    // Printable as the server's `isPrintableFamily` (FontValidator.ts): no format (Cf),
    // private-use (Co), noncharacter (Cn) or line/paragraph separator (Zl, Zp) characters, and
    // no whitespace at either end.
    for bad in [
        "Fluxer Sans\u{200b}",
        "Cosmetics\u{202e}Sans",
        "\u{feff}Cosmetics Sans",
        "Cosmetics\u{ad}Sans",
        "Cosmetics\u{e0041}Sans",
        "Cosmetics\u{e000}Sans",
        "Cosmetics\u{10fffd}",
        "Cosmetics\u{fdd0}Sans",
        "Cosmetics\u{fffe}",
        "Cosmetics\u{2028}Sans",
        "Cosmetics\u{2029}Sans",
        " Fluxer Sans",
        "Fluxer Sans ",
        "Fluxer Sans\u{a0}",
        "\u{3000}Fluxer Sans",
        " ",
    ] {
        assert_eq!(FontFamily::new(bad), None, "{bad:?}");
    }
    for good in ["Cosmetics Sans", "Noto Sans CJK 日本", "Ünïcödé  Serif"] {
        assert!(FontFamily::new(good).is_some(), "{good:?}");
    }
    assert!(serde_json::from_value::<FontFormat>(json!("woff2")).is_err());
    assert_eq!(
        serde_json::from_value::<FontFormat>(json!("otf")).expect("otf"),
        FontFormat::Otf
    );
}

#[test]
fn patch_serialises_omitted_null_value() {
    let id = sf(INSTANCE_PLATE);
    assert_eq!(to(&SetCosmetics::default()), json!({}));
    assert_eq!(
        to(&SetCosmetics {
            nameplate_id: Patch::Set(id),
            name_font_id: Patch::Keep,
            personal_nameplate_id: Patch::Keep,
            flag: fluxer_proto::models::Patch::Keep,
            preset: fluxer_proto::models::Patch::Keep,
        }),
        json!({"nameplate_id": INSTANCE_PLATE})
    );
    assert_eq!(
        to(&SetCosmetics {
            nameplate_id: Patch::Clear,
            name_font_id: Patch::Set(sf(SANS)),
            personal_nameplate_id: Patch::Keep,
            flag: fluxer_proto::models::Patch::Keep,
            preset: fluxer_proto::models::Patch::Keep,
        }),
        json!({"nameplate_id": null, "name_font_id": SANS})
    );
    assert_eq!(
        to(&SetCosmetics {
            nameplate_id: Patch::Keep,
            name_font_id: Patch::Clear,
            personal_nameplate_id: Patch::Keep,
            flag: fluxer_proto::models::Patch::Keep,
            preset: fluxer_proto::models::Patch::Keep,
        }),
        json!({"name_font_id": null})
    );
    // And read back the same way.
    let read: SetCosmetics = parse(json!({"nameplate_id": null, "name_font_id": SANS}));
    assert_eq!(read.nameplate_id, Patch::Clear);
    assert_eq!(read.name_font_id, Patch::Set(sf(SANS)));
    let read: SetCosmetics = parse(json!({}));
    assert_eq!(read, SetCosmetics::default());

    // The moderator reset sends only what it removes. The server reads an empty body as
    // "remove both" (CosmeticsController.ts), so a reset that removes nothing is refused
    // rather than written as `{}`, and `{}` reads back as both (and the flag, flag banners).
    let nothing = ResetCosmetics {
        nameplate: false,
        name_font: false,
        personal_nameplate: false,
        flag: false,
    };
    assert!(nothing.removes_nothing());
    assert!(serde_json::to_value(nothing).is_err());
    let both: ResetCosmetics = parse(json!({}));
    assert_eq!(
        both,
        ResetCosmetics {
            nameplate: true,
            name_font: true,
            personal_nameplate: false,
            flag: true,
        }
    );
    let only_font: ResetCosmetics = parse(json!({"name_font": true}));
    assert_eq!(
        only_font,
        ResetCosmetics {
            nameplate: false,
            name_font: true,
            personal_nameplate: false,
            flag: false,
        }
    );
    assert_eq!(
        to(&ResetCosmetics {
            nameplate: true,
            name_font: false,
            personal_nameplate: false,
            flag: false,
        }),
        json!({"nameplate": true})
    );
    assert_eq!(
        to(&ResetCosmetics {
            nameplate: true,
            name_font: true,
            personal_nameplate: false,
            flag: false,
        }),
        json!({"nameplate": true, "name_font": true})
    );

    let create = NameplateCreate {
        name: "Harbour lights".to_owned(),
        image: "data:image/png;base64,AAAA".to_owned(),
    };
    assert_eq!(
        to(&create),
        json!({"name": "Harbour lights", "image": "data:image/png;base64,AAAA"})
    );
    let debug = format!("{create:?}");
    assert!(!debug.contains("base64"), "{debug}");
    assert_eq!(
        to(&NameplateRename {
            name: "Lights".to_owned()
        }),
        json!({"name": "Lights"})
    );
}

#[test]
fn catalogue_and_event_round_trip() {
    let catalogue: CosmeticsCatalogue = roundtrip("catalogue");
    assert_eq!(catalogue.nameplates.len(), 2);
    assert!(catalogue.nameplates.iter().all(|p| p.guild_id.is_none()));
    assert!(catalogue.nameplates[0].animated);
    assert_eq!(catalogue.fonts.len(), 2);
    assert_eq!(catalogue.fonts[1].format, FontFormat::Otf);
    assert_eq!(catalogue.limits, CatalogueLimits::default());

    let list: Vec<Nameplate> = roundtrip("guild_nameplates");
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].guild_id, Some(sf(GUILD)));
    assert_eq!(list[0].worn_by, Some(3));
    assert!(list[0].user.is_some());
    assert!(list[1].asset.is_animated());

    // Read as sent; written back with `hidden_count` (personal name banners: the fork's
    // schema requires it).
    let accepted: EverywhereAccepted = parse(fixture("everywhere_accepted"));
    assert_eq!(
        accepted,
        EverywhereAccepted {
            guild_count: 4,
            skipped_count: 1,
            hidden_count: 0,
        }
    );

    let blocklist: NameplateBlocklist = roundtrip("blocklist");
    assert_eq!(
        blocklist.nameplate_ids,
        [sf(INSTANCE_PLATE), sf("1560000000000000302")]
    );

    // The event, through the gateway.
    assert!(TYPED_DISPATCH_NAMES.contains(&"GUILD_NAMEPLATES_UPDATE"));
    let frame: Envelope = parse(fixture("guild_nameplates_update"));
    assert_eq!(frame.op, Opcode::Dispatch);
    let d = frame.d.expect("d");
    let event =
        GatewayEvent::from_dispatch(frame.t.as_deref().expect("t"), d.clone()).expect("typed");
    let GatewayEvent::GuildNameplatesUpdate(update) = event else {
        panic!("not GuildNameplatesUpdate: {event:?}");
    };
    assert_eq!(update.guild_id, sf(GUILD));
    assert_eq!(update.nameplates.len(), 1);
    assert_eq!(to(&update), d);

    // A banner that does not parse costs that banner, in the event and in the catalogue.
    let mut noisy = d;
    noisy["nameplates"].as_array_mut().expect("list").push(
        json!({"id": "1", "guild_id": null, "name": "x", "asset": "../x", "animated": false}),
    );
    let update: GuildNameplatesUpdate = parse(noisy);
    assert_eq!(update.nameplates.len(), 1);
    let mut noisy = fixture("catalogue");
    noisy["fonts"][0]["format"] = json!("woff2");
    noisy["limits"] = json!("big");
    let catalogue: CosmeticsCatalogue = parse(noisy);
    assert_eq!(catalogue.fonts.len(), 1);
    assert_eq!(catalogue.limits, CatalogueLimits::default());
}

#[test]
fn well_known_member_cosmetics_absent_is_false() {
    let base = other_fixture("rest", "well_known");
    let with = |features: Value| -> WellKnown {
        let mut value = base.clone();
        value["features"] = features;
        parse(value)
    };
    let mut absent = base.clone();
    absent.as_object_mut().expect("object").remove("features");
    assert!(!parse::<WellKnown>(absent).member_cosmetics());
    assert!(!parse::<WellKnown>(base.clone()).member_cosmetics());
    assert!(!with(json!({})).member_cosmetics());
    assert!(!with(json!({"member_cosmetics": false})).member_cosmetics());
    assert!(!with(json!({"member_cosmetics": "yes"})).member_cosmetics());
    assert!(with(json!({"member_cosmetics": true})).member_cosmetics());

    // READY replaces it: only a listed `member_cosmetics` says yes.
    let ready_d = other_fixture("gateway", "ready")["d"].clone();
    let ready = |features: Value| -> ReadyPayload {
        let mut value = ready_d.clone();
        value["gateway_features"] = features;
        parse(value)
    };
    assert!(
        ready(json!([
            "presence_activities",
            GATEWAY_FEATURE_MEMBER_COSMETICS
        ]))
        .member_cosmetics()
    );
    assert!(!ready(json!(["presence_activities"])).member_cosmetics());
    assert!(!ready(Value::Null).member_cosmetics());
    assert!(!parse::<ReadyPayload>(ready_d.clone()).member_cosmetics());
}

#[test]
fn no_deny_unknown_fields_on_member() {
    let mut value = fixture("member_with_cosmetics");
    value["cosmetics"]["source_guild_id"] = json!(GUILD);
    value["cosmetics"]["nameplate"]["extra"] = json!(1);
    value["cosmetics"]["name_font"]["extra"] = json!({"nested": true});
    value["unknown_member_key"] = json!("ignored");
    let member: GuildMember = parse(value);
    let cosmetics = member.cosmetics.as_ref().expect("cosmetics");
    assert!(cosmetics.nameplate.is_some());
    assert!(cosmetics.name_font.is_some());
    // And nothing unknown is written back.
    assert_eq!(to(&member), fixture("member_with_cosmetics"));
}

/// Hostile-server review of member cosmetics, finding 4: the strings a server sends with
/// banners and fonts are cut to the fork's limits (`NAMEPLATE_NAME_MAX` 32 for a banner name;
/// `FONT_DISPLAY_NAME_MAX` 64, `FONT_LICENCE_MAX` 64, `FONT_ATTRIBUTION_MAX` 256 of
/// `CosmeticsSchemas.ts`) and lose their control and format characters (bidi overrides and
/// isolates included) when read; a licence URL that is not http(s) is dropped.
#[test]
fn server_strings_are_capped_and_stripped_when_read() {
    use fluxer_proto::models::{
        CosmeticFont, FONT_ATTRIBUTION_MAX, FONT_DISPLAY_NAME_MAX, FONT_LICENCE_MAX,
        NAMEPLATE_NAME_MAX,
    };
    assert_eq!(
        (
            NAMEPLATE_NAME_MAX,
            FONT_DISPLAY_NAME_MAX,
            FONT_LICENCE_MAX,
            FONT_ATTRIBUTION_MAX
        ),
        (32, 64, 64, 256)
    );
    let huge = "é".repeat(4 * 1024 * 1024);
    let plate: Nameplate = parse(json!({
        "id": INSTANCE_PLATE, "guild_id": null, "asset": "0123456789abcdef",
        "name": format!("Evil\u{202E}txt.exe\u{2066}\u{0}\u{200F}{huge}"),
    }));
    assert!(
        plate.name.starts_with("Eviltxt.exe"),
        "{:?}",
        plate.name.chars().take(20).collect::<String>()
    );
    assert_eq!(plate.name.chars().count(), NAMEPLATE_NAME_MAX);
    assert!(
        !plate
            .name
            .contains(['\u{202E}', '\u{2066}', '\u{0}', '\u{200F}'])
    );

    let font: CosmeticFont = parse(json!({
        "id": SANS, "display_name": format!("\u{2067}Sans{huge}"), "family": "Cosmetics Sans",
        "asset": "0123456789abcdef", "format": "ttf",
        "licence": format!("OFL-1.1\u{202D}{huge}"),
        "licence_url": "javascript:alert(1)",
        "attribution": format!("made by\u{2069} \u{7}someone{huge}"),
    }));
    assert!(font.display_name.starts_with("Sans"));
    assert_eq!(font.display_name.chars().count(), FONT_DISPLAY_NAME_MAX);
    assert!(font.licence.starts_with("OFL-1.1é"));
    assert_eq!(font.licence.chars().count(), FONT_LICENCE_MAX);
    assert!(font.attribution.starts_with("made by someone"));
    assert_eq!(font.attribution.chars().count(), FONT_ATTRIBUTION_MAX);
    assert_eq!(font.licence_url, "", "not http(s): dropped");

    for (url, kept) in [
        ("https://openfontlicense.org/", true),
        ("http://example.org/OFL.txt", true),
        ("file:///etc/passwd", false),
        ("data:text/html,x", false),
        ("https://exa\u{202E}mple.org", false),
        ("not a url", false),
    ] {
        let font: CosmeticFont = parse(json!({
            "id": SANS, "display_name": "Sans", "family": "Cosmetics Sans",
            "asset": "0123456789abcdef", "format": "ttf", "licence": "OFL-1.1",
            "licence_url": url, "attribution": "x",
        }));
        assert_eq!(font.licence_url.is_empty(), !kept, "{url:?}");
    }
    let long = format!("https://example.org/{}", "a".repeat(3000));
    let font: CosmeticFont = parse(json!({
        "id": SANS, "display_name": "Sans", "family": "Cosmetics Sans",
        "asset": "0123456789abcdef", "format": "ttf", "licence": "OFL-1.1",
        "licence_url": long, "attribution": "x",
    }));
    assert_eq!(
        font.licence_url, "",
        "over FONT_LICENCE_URL_MAX (2048): dropped"
    );
}
