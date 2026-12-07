//! The profile members of `PATCH /guilds/{g}/members/@me` (Community profiles Task 1; spec
//! §3.5, §6.1): absent, `null` and value for every member, the fixtures shaped from the
//! original's `MyGuildMemberUpdateRequest`, a `Debug` that hides the texts, and the
//! per-guild profiles limit key.

use std::path::PathBuf;

use fluxer_proto::limits::{FEATURE_PER_GUILD_PROFILES, default_limit};
use fluxer_proto::models::{
    MEMBER_AVATAR_UNSET, MEMBER_BANNER_UNSET, MEMBER_BIO_MAX, MEMBER_PRONOUNS_MAX,
    MemberProfilePatch,
};
use fluxer_proto::{GuildMember, Snowflake};
use serde_json::{Value, json};

fn rest(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/rest")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).expect("fixture")).expect("json")
}

fn round_trip(patch: &MemberProfilePatch, wire: &Value) {
    assert_eq!(&serde_json::to_value(patch).unwrap(), wire);
    let back: MemberProfilePatch = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(&back, patch, "{wire}");
}

#[test]
fn absent_null_and_value_for_every_member() {
    round_trip(&MemberProfilePatch::default(), &json!({}));
    assert!(MemberProfilePatch::default().is_empty());

    type Set = fn(&mut MemberProfilePatch, bool);
    let members: [(&str, Set, Value); 7] = [
        (
            "nick",
            |p, v| p.nick = Some(v.then(|| "Nick".to_owned())),
            json!("Nick"),
        ),
        (
            "avatar",
            |p, v| p.avatar = Some(v.then(|| "data:image/png;base64,AA==".to_owned())),
            json!("data:image/png;base64,AA=="),
        ),
        (
            "banner",
            |p, v| p.banner = Some(v.then(|| "data:image/gif;base64,AA==".to_owned())),
            json!("data:image/gif;base64,AA=="),
        ),
        (
            "bio",
            |p, v| p.bio = Some(v.then(|| "Bio".to_owned())),
            json!("Bio"),
        ),
        (
            "pronouns",
            |p, v| p.pronouns = Some(v.then(|| "they/them".to_owned())),
            json!("they/them"),
        ),
        (
            "accent_color",
            |p, v| p.accent_color = Some(v.then_some(0x0046_41D9)),
            json!(0x0046_41D9),
        ),
        (
            "profile_flags",
            |p, v| p.profile_flags = Some(v.then_some(MEMBER_AVATAR_UNSET | MEMBER_BANNER_UNSET)),
            json!(3),
        ),
    ];
    for (name, set, value) in members {
        let mut null = MemberProfilePatch::default();
        set(&mut null, false);
        assert!(!null.is_empty(), "{name}: null is a change");
        round_trip(&null, &json!({ name: null }));

        let mut valued = MemberProfilePatch::default();
        set(&mut valued, true);
        assert!(!valued.is_empty(), "{name}");
        round_trip(&valued, &json!({ name: value }));
    }
}

#[test]
fn request_fixture_matches_the_original_shape() {
    let wire = rest("member_profile_patch_request.json");
    let patch: MemberProfilePatch = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(patch.profile_flags, Some(None));
    assert_eq!(patch.banner, None, "an unchanged banner is absent");
    assert!(
        patch
            .avatar
            .as_ref()
            .and_then(Option::as_deref)
            .is_some_and(|uri| uri.starts_with("data:image/png;base64,"))
    );
    assert_eq!(serde_json::to_value(&patch).unwrap(), wire);
}

#[test]
fn response_fixture_is_a_member() {
    let member: GuildMember =
        serde_json::from_value(rest("member_profile_patch_response.json")).unwrap();
    assert_eq!(member.user.id(), Snowflake(1_533_492_756_723_935_786));
    assert_eq!(member.profile_flags, Some(MEMBER_BANNER_UNSET));
    assert!(member.avatar.is_some());
    assert!(member.banner.is_some());
    assert_eq!(member.accent_color, Some(0x0046_41D9));
}

#[test]
fn debug_hides_the_texts() {
    let patch = MemberProfilePatch {
        nick: Some(Some("SecretNick".to_owned())),
        avatar: Some(Some("data:image/png;base64,QUJDRA==".to_owned())),
        banner: Some(None),
        bio: Some(Some("PrivateBio".to_owned())),
        pronouns: Some(Some("xe/xem".to_owned())),
        accent_color: Some(Some(7)),
        profile_flags: None,
    };
    let debug = format!("{patch:?}");
    for hidden in [
        "SecretNick",
        "PrivateBio",
        "xe/xem",
        "data:",
        "base64",
        "QUJDRA",
    ] {
        assert!(!debug.contains(hidden), "{hidden} in {debug}");
    }
    for shown in ["<10 bytes>", "<6 bytes>", "<30 bytes>"] {
        assert!(debug.contains(shown), "{shown} missing from {debug}");
    }
    assert!(debug.contains("null"), "{debug}");
    assert!(debug.contains("absent"), "{debug}");
    assert!(debug.contains("Some(7)"), "{debug}");
}

#[test]
fn the_server_limits() {
    assert_eq!(MEMBER_AVATAR_UNSET, 1);
    assert_eq!(MEMBER_BANNER_UNSET, 2);
    assert_eq!(MEMBER_BIO_MAX, 320);
    assert_eq!(MEMBER_PRONOUNS_MAX, 40);
}

#[test]
fn default_limit_is_off() {
    assert_eq!(FEATURE_PER_GUILD_PROFILES, "feature_per_guild_profiles");
    assert_eq!(default_limit(FEATURE_PER_GUILD_PROFILES), Some(0.0));
}
