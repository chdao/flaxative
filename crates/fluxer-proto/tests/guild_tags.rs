//! Community tags (#1530): the wire types of the contract of 2026-11-30 (user `tag`, guild
//! `tag`, the tag card, `GUILD_TAG_UPDATE`, the requests), read leniently and written back,
//! the capability flags, `nameplate_flags` bit 3 and the client's copy of the text rule.

use fluxer_proto::Snowflake;
use fluxer_proto::gateway::{GATEWAY_FEATURE_GUILD_TAGS, GatewayEvent, ReadyPayload};
use fluxer_proto::models::{
    Guild, GuildTag, GuildTagCard, GuildTagRequest, GuildTagUpdate, NameplateFlags, TagBadge,
    TagTextError, UserPartial, UserPrivate, UserTag, WearGuildTagRequest, WellKnown,
    check_tag_text,
};
use fluxer_proto::models::{GuildMember, WearGuildTagResponse};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/guild_tags")
}

/// A vendored fixture of the fork (`fixtures/guild_tags/`).
fn fixture(name: &str) -> Value {
    let path = root().join(name);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {name}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {name}: {e}"))
}

fn user(tag: Option<Value>) -> UserPartial {
    let mut value = json!({"id": "10", "username": "ada", "discriminator": "0001"});
    if let Some(tag) = tag {
        value["tag"] = tag;
    }
    serde_json::from_value(value).expect("a user")
}

#[test]
fn a_user_carries_a_tag_with_each_kind_of_badge() {
    let unicode = user(Some(json!({"guild_id": "7", "text": "CUBE",
        "badge": {"emoji_name": "🧊"}})));
    let tag = unicode.worn_tag().expect("a tag");
    assert_eq!(tag.guild_id, Snowflake(7));
    assert_eq!(tag.text, "CUBE");
    assert_eq!(tag.badge, Some(TagBadge::Unicode("🧊".into())));

    let custom = user(Some(json!({"guild_id": "7", "text": "RUNR",
        "badge": {"emoji_id": "99", "emoji_name": "runner", "animated": true}})));
    assert_eq!(
        custom.worn_tag().and_then(|tag| tag.badge.clone()),
        Some(TagBadge::Custom {
            id: Snowflake(99),
            name: Some("runner".into()),
            animated: true
        })
    );

    let none = user(Some(json!({"guild_id": "7", "text": "BET", "badge": null})));
    assert_eq!(none.worn_tag().map(|tag| tag.badge.is_none()), Some(true));
}

#[test]
fn absent_null_and_malformed_tags_are_told_apart() {
    assert_eq!(user(None).tag, None, "absent: the payload does not say");
    assert_eq!(user(Some(Value::Null)).tag, Some(None), "null: no tag");
    for garbage in [
        json!(5),
        json!("CUBE"),
        json!({"text": "CUBE"}),
        json!({"guild_id": "not an id", "text": "CUBE"}),
        json!({"guild_id": "7"}),
        json!({"guild_id": "7", "text": ""}),
        json!({"guild_id": "7", "text": 12}),
        json!({"guild_id": "7", "text": "x".repeat(300)}),
    ] {
        let read = user(Some(garbage.clone()));
        assert_eq!(
            read.tag,
            Some(None),
            "{garbage} reads as no tag, the user stays"
        );
        assert_eq!(read.username, "ada");
    }
}

#[test]
fn a_badge_that_cannot_be_read_costs_the_badge_only() {
    for badge in [
        json!({"emoji_id": "nope"}),
        json!({"emoji_name": "smile"}),
        json!({"emoji_name": ""}),
        json!({"emoji_name": "🧊".repeat(40)}),
        json!({"emoji_name": "🧊\u{0007}"}),
        json!([1, 2]),
        json!("🧊"),
    ] {
        let read = user(Some(
            json!({"guild_id": "7", "text": "CUBE", "badge": badge}),
        ));
        let tag = read.worn_tag().expect("the tag stays");
        assert_eq!(tag.badge, None, "{badge}");
    }
    // A custom badge keeps its id; a name that is too long or not printable is not kept.
    let read = user(Some(json!({"guild_id": "7", "text": "CUBE",
        "badge": {"emoji_id": "9", "emoji_name": "n".repeat(200)}})));
    assert_eq!(
        read.worn_tag().and_then(|tag| tag.badge.clone()),
        Some(TagBadge::Custom {
            id: Snowflake(9),
            name: None,
            animated: false
        })
    );
}

#[test]
fn a_user_round_trips_with_and_without_a_tag() {
    for value in [
        json!({"id": "10", "username": "ada", "discriminator": "0001", "flags": 0}),
        json!({"id": "10", "username": "ada", "discriminator": "0001", "flags": 0,
            "tag": null}),
        json!({"id": "10", "username": "ada", "discriminator": "0001", "flags": 0,
            "tag": {"guild_id": "7", "text": "CUBE", "badge": {"emoji_name": "🧊"}}}),
        json!({"id": "10", "username": "ada", "discriminator": "0001", "flags": 0,
            "tag": {"guild_id": "7", "text": "RUNR",
                "badge": {"emoji_id": "99", "emoji_name": "runner"}}}),
    ] {
        let read: UserPartial = serde_json::from_value(value.clone()).expect("read");
        let written = serde_json::to_value(&read).expect("write");
        let again: UserPartial = serde_json::from_value(written).expect("read again");
        assert_eq!(read, again);
        assert_eq!(read.tag.is_some(), value.get("tag").is_some());
    }
}

#[test]
fn the_private_user_carries_the_worn_tag_into_its_partial() {
    let me: UserPrivate = serde_json::from_value(json!({
        "id": "10", "username": "ada", "discriminator": "0001",
        "tag": {"guild_id": "7", "text": "CUBE", "badge": null}}))
    .expect("me");
    assert_eq!(
        me.partial().worn_tag().map(|t| t.text.as_str()),
        Some("CUBE")
    );
    let without: UserPrivate = serde_json::from_value(json!({
        "id": "10", "username": "ada", "discriminator": "0001"}))
    .expect("me");
    assert_eq!(without.partial().tag, None);
}

#[test]
fn debug_names_no_guild_text_emoji_or_invite() {
    let tag = UserTag {
        guild_id: Snowflake(123_456_789),
        text: "SECR".into(),
        badge: Some(TagBadge::Unicode("🧊".into())),
    };
    let user = UserPartial {
        tag: Some(Some(Box::new(tag.clone()))),
        ..user(None)
    };
    let guild_tag = GuildTag {
        text: "SECR".into(),
        badge: Some(TagBadge::Custom {
            id: Snowflake(424_242),
            name: Some("hidden".into()),
            animated: false,
        }),
        invite_code: Some("invitecode".into()),
    };
    let card = GuildTagCard {
        guild_id: Snowflake(123_456_789),
        name: "Secret club".into(),
        icon: Some("abcdef0123".into()),
        tag: guild_tag.clone(),
        invite_code: Some("invitecode".into()),
    };
    let request = GuildTagRequest {
        text: "SECR".into(),
        badge: guild_tag.badge.clone(),
        invite_code: Some("invitecode".into()),
    };
    let wear = WearGuildTagRequest {
        guild_id: Some(Snowflake(123_456_789)),
    };
    for debug in [
        format!("{tag:?}"),
        format!("{user:?}"),
        format!("{guild_tag:?}"),
        format!("{card:?}"),
        format!("{request:?}"),
        format!("{wear:?}"),
    ] {
        for secret in [
            "123456789",
            "SECR",
            "🧊",
            "424242",
            "hidden",
            "invitecode",
            "Secret",
        ] {
            assert!(!debug.contains(secret), "{debug} names {secret}");
        }
    }
}

#[test]
fn a_guild_carries_its_tag_and_bit_3() {
    let guild: Guild = serde_json::from_value(json!({
        "id": "7", "name": "Cubers", "owner_id": "1", "nameplate_flags": 8,
        "tag": {"text": "CUBE", "badge": {"emoji_name": "🧊"}, "invite_code": "cube-club"}}))
    .expect("guild");
    assert!(guild.nameplate_flags.hide_other_tags());
    assert!(!guild.nameplate_flags.hide_flags());
    let tag = guild.tag.clone().expect("a tag");
    assert_eq!(tag.text, "CUBE");
    assert_eq!(tag.invite_code.as_deref(), Some("cube-club"));
    let again: Guild =
        serde_json::from_value(serde_json::to_value(&guild).expect("write")).expect("read");
    assert_eq!(again, guild);

    // Unreadable tags and invite codes cost themselves only.
    let guild: Guild = serde_json::from_value(json!({
        "id": "7", "name": "Cubers", "owner_id": "1", "tag": {"badge": null}}))
    .expect("guild");
    assert_eq!(guild.tag, None);
    let guild: Guild = serde_json::from_value(json!({
        "id": "7", "name": "Cubers", "owner_id": "1",
        "tag": {"text": "CUBE", "badge": null, "invite_code": "../../x"}}))
    .expect("guild");
    assert_eq!(guild.tag.and_then(|tag| tag.invite_code), None);
}

#[test]
fn bit_3_is_set_and_cleared_alone() {
    let flags = NameplateFlags::from_bits(1 | 4 | 16);
    assert_eq!(flags.with_hide_other_tags(true).bits(), 1 | 4 | 8 | 16);
    assert_eq!(
        flags.with_hide_other_tags(true).with_hide_other_tags(false),
        flags
    );
    assert_eq!(NameplateFlags::HIDE_OTHER_TAGS, 8);
}

#[test]
fn the_tag_card_reads_with_and_without_an_invite() {
    let card: GuildTagCard = serde_json::from_value(json!({
        "guild_id": "7", "name": "Cubers", "icon": "abcdef01",
        "tag": {"text": "CUBE", "badge": {"emoji_name": "🧊"}}, "invite_code": "cube"}))
    .expect("card");
    assert_eq!(card.invite_code.as_deref(), Some("cube"));
    assert_eq!(card.tag.text, "CUBE");
    let again: GuildTagCard =
        serde_json::from_value(serde_json::to_value(&card).expect("write")).expect("read");
    assert_eq!(again, card);
    let card: GuildTagCard = serde_json::from_value(json!({
        "guild_id": "7", "name": "Cubers", "icon": null,
        "tag": {"text": "CUBE", "badge": null}}))
    .expect("card");
    assert_eq!(card.invite_code, None);
    assert!(serde_json::from_value::<GuildTagCard>(json!({"guild_id": "7"})).is_err());
}

#[test]
fn guild_tag_update_is_typed_and_lenient() {
    let event = GatewayEvent::from_dispatch(
        "GUILD_TAG_UPDATE",
        json!({"guild_id": "7", "tag": {"text": "CUBE", "badge": null}}),
    )
    .expect("typed");
    let GatewayEvent::GuildTagUpdate(update) = event else {
        panic!("not a tag update: {event:?}");
    };
    assert_eq!(update.guild_id, Snowflake(7));
    assert_eq!(update.tag.map(|tag| tag.text), Some("CUBE".into()));
    for removed in [
        json!({"guild_id": "7", "tag": null}),
        json!({"guild_id": "7"}),
        json!({"guild_id": "7", "tag": 5}),
    ] {
        let GatewayEvent::GuildTagUpdate(GuildTagUpdate { tag, .. }) =
            GatewayEvent::from_dispatch("GUILD_TAG_UPDATE", removed).expect("typed")
        else {
            panic!("not a tag update");
        };
        assert_eq!(tag, None);
    }
    assert!(GatewayEvent::from_dispatch("GUILD_TAG_UPDATE", json!({"tag": null})).is_err());
}

#[test]
fn requests_are_written_as_the_contract_says() {
    let request = GuildTagRequest {
        text: "CUBE".into(),
        badge: Some(TagBadge::Custom {
            id: Snowflake(99),
            name: Some("cube".into()),
            animated: false,
        }),
        invite_code: None,
    };
    assert_eq!(
        serde_json::to_value(&request).expect("write"),
        json!({"text": "CUBE", "badge": {"emoji_id": "99"}, "invite_code": null})
    );
    let unicode = GuildTagRequest {
        badge: Some(TagBadge::Unicode("🧊".into())),
        invite_code: Some("cube".into()),
        ..request
    };
    assert_eq!(
        serde_json::to_value(&unicode).expect("write"),
        json!({"text": "CUBE", "badge": {"emoji_name": "🧊"}, "invite_code": "cube"})
    );
    assert_eq!(
        serde_json::to_value(WearGuildTagRequest { guild_id: None }).expect("write"),
        json!({"guild_id": null})
    );
    assert_eq!(
        serde_json::to_value(WearGuildTagRequest {
            guild_id: Some(Snowflake(7))
        })
        .expect("write"),
        json!({"guild_id": "7"})
    );
}

#[test]
fn the_capability_comes_from_ready_and_discovery() {
    let ready = |features: Value| -> ReadyPayload {
        let file: Value = serde_json::from_str(include_str!(
            "../../../fixtures/gateway/ready_personal_nameplates.json"
        ))
        .expect("ready fixture");
        let mut value = file["d"].clone();
        value["gateway_features"] = features;
        serde_json::from_value(value).expect("ready")
    };
    assert!(ready(json!([GATEWAY_FEATURE_GUILD_TAGS])).guild_tags());
    assert!(!ready(json!(["flag_banners"])).guild_tags());
    assert!(!ready(json!("guild_tags")).guild_tags());
    let known = |features: Value| -> WellKnown {
        let mut value: Value = serde_json::from_str(include_str!(
            "../../../fixtures/instance/well_known_personal_nameplates.json"
        ))
        .expect("well-known fixture");
        value["features"] = features;
        serde_json::from_value(value).expect("well-known")
    };
    assert!(known(json!({"guild_tags": true})).guild_tags());
    assert!(!known(json!({"guild_tags": "yes"})).guild_tags());
    assert!(!known(json!({})).guild_tags());
}

/// The server's rule, as the client checks it, on the fork's own table: every accepted input is
/// accepted, every refused one refused for the same reason.
#[test]
fn the_text_rule_matches_the_server_table() {
    let table = fixture("text_validation.json");
    for row in table["accepted"].as_array().expect("accepted") {
        let input = row["input"].as_str().expect("input");
        assert_eq!(check_tag_text(input), Ok(()), "{input:?} ({})", row["note"]);
    }
    for row in table["refused"].as_array().expect("refused") {
        let input = row["input"].as_str().expect("input");
        let reason = row["reason"].as_str().expect("reason");
        assert_eq!(
            check_tag_text(input).map_err(TagTextError::reason),
            Err(reason),
            "{input:?} ({})",
            row["note"]
        );
    }
    // The task's own examples.
    for accepted in ["CUBE", "ab", "東京", "Ω1", "ÉTÉ"] {
        assert_eq!(check_tag_text(accepted), Ok(()), "{accepted}");
    }
    for (refused, why) in [
        ("", TagTextError::Empty),
        ("ABCDE", TagTextError::TooManyGraphemes),
        ("A B", TagTextError::NotLetterOrDigit),
        ("🧊", TagTextError::NotLetterOrDigit),
        ("a.b", TagTextError::NotLetterOrDigit),
        ("AB\u{200B}", TagTextError::InvisibleOrFormat),
        ("\u{202E}AB", TagTextError::InvisibleOrFormat),
        ("\u{0301}", TagTextError::NotLetterOrDigit),
        ("A\u{0007}", TagTextError::InvisibleOrFormat),
        // The checks run in the server's order: graphemes, then enclosing and overlay marks
        // anywhere, then each grapheme in turn (its base, its length, its marks).
        ("ABCDE\u{20DD}", TagTextError::TooManyGraphemes),
        ("a.\u{0336}", TagTextError::EnclosingOrOverlayMark),
        ("A\u{A670}", TagTextError::EnclosingOrOverlayMark),
        ("1\u{20E3}", TagTextError::EnclosingOrOverlayMark),
        (
            "a\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}\u{0301}.",
            TagTextError::GraphemeTooLong,
        ),
        (
            "\u{05E9}\u{05B8}\u{05BC}\u{05C1}\u{05B0}",
            TagTextError::TooManyMarks,
        ),
    ] {
        assert_eq!(check_tag_text(refused), Err(why), "{refused:?}");
    }
}

/// What NFKC folds into a letter, as the client counts it: the first distinct accents of a
/// Latin, Greek or Cyrillic letter, at most two; nothing on other scripts.
#[test]
fn composed_marks_follow_nfkc_where_the_client_can_tell() {
    use fluxer_proto::models::composed_marks;
    assert_eq!(composed_marks("e\u{0323}\u{0302}"), 2, "ệ");
    assert_eq!(composed_marks("a\u{0301}\u{0301}"), 1, "á and an acute");
    assert_eq!(composed_marks("\u{03B1}\u{0301}"), 1, "ά");
    assert_eq!(
        composed_marks("\u{05E9}\u{05B8}"),
        0,
        "Hebrew is not composed"
    );
    assert_eq!(composed_marks("A"), 0);
    assert_eq!(composed_marks(""), 0);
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

/// Every object of the fork's fixtures reads as the contract says, and the request bodies the
/// client writes are the fixtures' exactly.
#[test]
fn the_fork_fixtures_read_and_write() {
    let tag: GuildTag = serde_json::from_value(fixture("guild_tag.json")).expect("guild tag");
    assert_eq!(tag.text, "CUBE");
    assert_eq!(tag.invite_code.as_deref(), Some("cubehq"));
    assert!(
        matches!(tag.badge, Some(TagBadge::Custom { id, .. }) if id == Snowflake(1_530_000_000_000_000_100))
    );
    let unicode: GuildTag =
        serde_json::from_value(fixture("guild_tag_unicode_badge.json")).expect("unicode");
    assert_eq!(unicode.text, "東京");
    assert_eq!(unicode.badge, Some(TagBadge::Unicode("🧊".into())));
    assert_eq!(unicode.invite_code, None);
    let none: GuildTag = serde_json::from_value(fixture("guild_tag_no_badge.json")).expect("none");
    assert_eq!((none.text.as_str(), none.badge), ("Ω1", None));

    let guild: Guild = serde_json::from_value(fixture("guild_with_tag.json")).expect("guild");
    assert!(guild.nameplate_flags.hide_other_tags());
    assert_eq!(guild.tag, Some(tag.clone()));
    let without: Guild =
        serde_json::from_value(fixture("guild_without_tag.json")).expect("guild without");
    assert_eq!(without.tag, None);

    let user: UserPartial = serde_json::from_value(fixture("user_with_tag.json")).expect("user");
    let worn = user.worn_tag().expect("worn");
    assert_eq!(worn.guild_id, Snowflake(1_530_000_000_000_000_001));
    assert_eq!(worn.text, "CUBE");
    let member: GuildMember =
        serde_json::from_value(fixture("member_with_tag.json")).expect("member");
    assert_eq!(
        member.user.full().and_then(UserPartial::worn_tag),
        Some(worn)
    );

    let card: GuildTagCard = serde_json::from_value(fixture("tag_card.json")).expect("card");
    assert_eq!(card.invite_code.as_deref(), Some("cubehq"));
    assert_eq!(card.name, "Cube Club");
    let card: GuildTagCard =
        serde_json::from_value(fixture("tag_card_without_invite.json")).expect("card");
    assert_eq!((card.invite_code, card.icon), (None, None));

    for (name, removed) in [
        ("guild_tag_update_event.json", false),
        ("guild_tag_update_removed_event.json", true),
    ] {
        let GatewayEvent::GuildTagUpdate(update) =
            GatewayEvent::from_dispatch("GUILD_TAG_UPDATE", fixture(name)).expect("typed")
        else {
            panic!("{name} is not a tag update");
        };
        assert_eq!(update.tag.is_none(), removed, "{name}");
    }

    let worn: WearGuildTagResponse =
        serde_json::from_value(fixture("wear_response.json")).expect("wear answer");
    assert_eq!(worn.tag.map(|tag| tag.text), Some("CUBE".into()));
    let cleared: WearGuildTagResponse =
        serde_json::from_value(fixture("wear_cleared_response.json")).expect("cleared");
    assert_eq!(cleared.tag, None);

    // What the client sends, as the fork's fixtures.
    let set = GuildTagRequest {
        text: "CUBE".into(),
        badge: tag.badge.clone(),
        invite_code: Some("cubehq".into()),
    };
    assert_eq!(
        serde_json::to_value(&set).expect("write"),
        fixture("set_tag_request.json")
    );
    let set = GuildTagRequest {
        text: "東京".into(),
        badge: Some(TagBadge::Unicode("🧊".into())),
        invite_code: None,
    };
    assert_eq!(
        serde_json::to_value(&set).expect("write"),
        fixture("set_tag_unicode_request.json")
    );
    assert_eq!(
        serde_json::to_value(WearGuildTagRequest {
            guild_id: Some(Snowflake(1_530_000_000_000_000_001))
        })
        .expect("write"),
        fixture("wear_request.json")
    );
    assert_eq!(
        serde_json::to_value(WearGuildTagRequest { guild_id: None }).expect("write"),
        fixture("wear_clear_request.json")
    );

    // The capability's two sources.
    let mut known: Value = serde_json::from_str(include_str!(
        "../../../fixtures/instance/well_known_personal_nameplates.json"
    ))
    .expect("well-known");
    known["features"]["guild_tags"] = fixture("discovery_features.json")["guild_tags"].clone();
    assert!(
        serde_json::from_value::<WellKnown>(known)
            .expect("well-known")
            .guild_tags()
    );
    let file: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/ready_personal_nameplates.json"
    ))
    .expect("ready");
    let mut d = file["d"].clone();
    d["gateway_features"] = fixture("ready_gateway_features.json")["gateway_features"].clone();
    assert!(
        serde_json::from_value::<ReadyPayload>(d)
            .expect("ready")
            .guild_tags()
    );
}

/// Unicode 15.1's conjunct rule (GB9c), as the server's `Intl.Segmenter` (ICU 78, Unicode 17)
/// applies it: in Devanagari, Bengali, Gujarati, Oriya, Telugu and Malayalam (and Myanmar,
/// Khmer and others since), a consonant after a virama is in the same grapheme. Tamil, Kannada
/// and Gurmukhi viramas do not join. The answers are those of Node's segmenter.
#[test]
fn conjuncts_are_one_character_as_the_server_counts_them() {
    use fluxer_proto::models::clusters;
    for (text, expected) in [
        ("क्षत्रिय", vec!["क्ष", "त्रि", "य"]),
        ("ক্ষত্রিয়", vec!["ক্ষ", "ত্রি", "য়"]),
        ("ક્ષત્રિય", vec!["ક્ષ", "ત્રિ", "ય"]),
        ("କ୍ଷତ୍ରିୟ", vec!["କ୍ଷ", "ତ୍ରି", "ୟ"]),
        ("క్షత్రియ", vec!["క్ష", "త్రి", "య"]),
        ("ക്ഷത്രിയ", vec!["ക്ഷ", "ത്രി", "യ"]),
        ("ក្សត្រ", vec!["ក្ស", "ត្រ"]),
        ("क्ष्म", vec!["क्ष्म"]),
        // Not joined: Tamil and Kannada, a virama alone, a virama after a non-consonant.
        ("க்ஷ", vec!["க்", "ஷ"]),
        ("ಕ್ಷ", vec!["ಕ್", "ಷ"]),
        ("्क", vec!["्", "क"]),
        ("a्क", vec!["a्", "क"]),
    ] {
        assert_eq!(clusters(text), expected, "{text:?}");
    }
    for accepted in ["क्षत्रिय", "ক্ষত্রিয়", "ક્ષત્રિય", "କ୍ଷତ୍ରିୟ", "క్షత్రియ", "ക്ഷത്രിയ"]
    {
        assert_eq!(check_tag_text(accepted), Ok(()), "{accepted:?}");
    }
    assert_eq!(
        check_tag_text("க்ஷத்ரிய"),
        Err(TagTextError::TooManyGraphemes)
    );
}
