//! Community tags in the store (#1530): the capability (the last live READY's `guild_tags`,
//! under flag banners' liveness rule), the merge rule of a worn tag, `GUILD_TAG_UPDATE`, the
//! chip (the hide bit, the user's switch, the bounds), the tag card, wearing, a community's tag
//! and the Moderation switch on bit 3.
//!
//! Every instance here is a local one (`127.0.0.1:4567`); no effect is carried out.

use flaxative_core::admin::form::{FieldEdit, FormAction};
use flaxative_core::admin::guild::GuildTab;
use flaxative_core::guild_tags::{
    CardAction, CardModel, GuildTagAction, bounded_text, card_model, tag_chip, wear_model,
};
use flaxative_core::{
    AdminAction, ApiRequest, ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect,
    GatewayState, TAGS_NOT_AVAILABLE, UserAction, strip_tag_fields,
};
use fluxer_proto::models::{GuildTagCard, GuildUpdateRequest, NameplateFlags, TagBadge};
use fluxer_proto::{GatewayEvent, LoginResponse, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MESSAGE: &str = include_str!("../../../fixtures/gateway/message_create.json");

/// The `READY` guild, owned by the user.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Another community (not one the user is in).
const OTHER: Snowflake = Snowflake(1_600_000_000_000_000_001);
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const BOB: Snowflake = Snowflake(1_554_240_000_000_000_003);

const TAGS: &[&str] = &["presence_activities", "guild_tags"];
const TAGS_AND_FLAGS: &[&str] = &[
    "presence_activities",
    "member_cosmetics",
    "flag_banners",
    "guild_tags",
];
const NONE: &[&str] = &["presence_activities"];

fn first() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

fn well_known() -> WellKnown {
    let base = first().as_str().trim_end_matches('/').to_owned();
    let ws = base.replacen("http", "ws", 1);
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", &ws)
        .replace("https://fluxer.forked.io", &base);
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    document["features"]["guild_tags"] = json!(true);
    serde_json::from_value(document).expect("well_known document")
}

fn dispatch(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("well-formed dispatch"))
}

fn tag(guild: Snowflake, text: &str) -> Value {
    json!({"guild_id": guild.0.to_string(), "text": text, "badge": {"emoji_name": "🧊"}})
}

/// The fixture's READY of connection `session`, with `features`, Ada wearing the guild's tag
/// and Bob another community's; the guild has its own tag and `bits`.
fn ready_payload(session: &str, features: &[&str], bits: u32) -> Value {
    let mut d = serde_json::from_str::<Value>(READY).expect("ready fixture")["d"].clone();
    d["session_id"] = json!(session);
    d["gateway_features"] = json!(features);
    d["guilds"][0]["properties"]["nameplate_flags"] = json!(bits);
    d["guilds"][0]["properties"]["tag"] =
        json!({"text": "FRKD", "badge": {"emoji_name": "🍴"}, "invite_code": "forked"});
    // Every full copy of a user says, as the server sends them: READY's users, its guilds'
    // members, its DM recipients.
    fn wear(value: &mut Value) {
        match value {
            Value::Object(object) => {
                if object.contains_key("username") {
                    let id = object.get("id").cloned();
                    if id == Some(json!(ADA.0.to_string())) {
                        object.insert("tag".into(), tag(GUILD, "FRKD"));
                    }
                    if id == Some(json!(BOB.0.to_string())) {
                        object.insert("tag".into(), tag(OTHER, "CUBE"));
                    }
                }
                for child in object.values_mut() {
                    wear(child);
                }
            }
            Value::Array(items) => items.iter_mut().for_each(wear),
            _ => {}
        }
    }
    wear(&mut d);
    d
}

fn connect(app: &mut App, session: &str, features: &[&str], bits: u32) -> Vec<Effect> {
    let mut effects = app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: session.to_owned(),
    }));
    effects.extend(app.apply(dispatch("READY", ready_payload(session, features, bits))));
    effects
}

fn act(app: &mut App, action: GuildTagAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::GuildTags(action)))
}

fn logged_in() -> App {
    let mut app = App::new(CoreConfig::new(first()));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login fixture");
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    app
}

fn live(features: &[&str], bits: u32) -> App {
    let mut app = logged_in();
    connect(&mut app, "s1", features, bits);
    app
}

fn requests(effects: &[Effect]) -> Vec<(flaxative_core::EffectId, &ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req)),
            _ => None,
        })
        .collect()
}

fn chip_text(app: &App, user: Snowflake, context: Option<Snowflake>) -> Option<String> {
    tag_chip(app, user, None, context).map(|chip| chip.text)
}

#[test]
fn the_capability_follows_the_live_ready_only() {
    let mut app = logged_in();
    assert!(!app.guild_tags_shown(), "discovery alone does not grant it");
    assert!(app.session.guild_tags_advertised);
    connect(&mut app, "s1", TAGS, 0);
    assert!(app.guild_tags_shown() && app.guild_tags_live());
    // A disconnect keeps the chips but sends nothing.
    app.apply(CoreEvent::GatewayState(GatewayState::Disconnected));
    assert!(app.guild_tags_shown() && !app.guild_tags_live());
    // A new connection is not live until its own READY says so.
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "s2".to_owned(),
    }));
    assert!(!app.guild_tags_live());
    // A READY without the feature takes it away.
    connect(&mut app, "s3", NONE, 0);
    assert!(!app.guild_tags_shown());
}

#[test]
fn without_the_capability_a_payload_tag_is_ignored_and_nothing_is_sent() {
    let mut app = live(NONE, 0);
    assert_eq!(
        app.users
            .get(ADA)
            .and_then(|u| u.worn_tag())
            .map(|t| t.text.clone()),
        Some("FRKD".into()),
        "the store keeps what it was sent"
    );
    assert_eq!(chip_text(&app, ADA, Some(GUILD)), None, "but draws nothing");
    assert!(wear_model(&app).is_none());
    for action in [
        GuildTagAction::OpenCard { guild_id: GUILD },
        GuildTagAction::Wear(Some(GUILD)),
        GuildTagAction::Wear(None),
        GuildTagAction::Save {
            guild_id: GUILD,
            text: "CUBE".into(),
            badge: None,
            invite_code: None,
        },
        GuildTagAction::Remove { guild_id: GUILD },
    ] {
        let effects = act(&mut app, action.clone());
        assert!(requests(&effects).is_empty(), "{action:?} sent something");
    }
    // Shown (a READY said so) but no longer live: still nothing leaves.
    let mut app = live(TAGS, 0);
    app.apply(CoreEvent::GatewayState(GatewayState::Disconnected));
    let effects = act(&mut app, GuildTagAction::Wear(Some(GUILD)));
    assert!(requests(&effects).is_empty());
}

#[test]
fn the_gate_refuses_tag_requests_and_strips_bit_3() {
    let mut card = ApiRequest::GuildTagCard { guild_id: GUILD };
    assert!(!strip_tag_fields(&mut card, false));
    assert!(strip_tag_fields(&mut card, true));
    let mut wear =
        ApiRequest::WearGuildTag(fluxer_proto::models::WearGuildTagRequest { guild_id: None });
    assert!(!strip_tag_fields(&mut wear, false));
    // A Moderation PATCH carrying bits 2 and 3: bit 3 goes, bit 2 stays.
    let mut patch = ApiRequest::UpdateGuild {
        guild_id: GUILD,
        request: Box::new(GuildUpdateRequest {
            nameplate_flags: Some(NameplateFlags::from_bits(12)),
            nameplate_flags_mask: Some(12),
            ..GuildUpdateRequest::default()
        }),
        icon: None,
        banner: None,
        sudo: None,
    };
    assert!(strip_tag_fields(&mut patch, false));
    let ApiRequest::UpdateGuild { request, .. } = &patch else {
        unreachable!()
    };
    assert_eq!(request.nameplate_flags_mask, Some(4));
    assert_eq!(request.nameplate_flags.map(NameplateFlags::bits), Some(4));
    // Bit 3 alone: nothing left to send.
    let mut patch = ApiRequest::UpdateGuild {
        guild_id: GUILD,
        request: Box::new(GuildUpdateRequest {
            nameplate_flags: Some(NameplateFlags::from_bits(8)),
            nameplate_flags_mask: Some(8),
            ..GuildUpdateRequest::default()
        }),
        icon: None,
        banner: None,
        sudo: None,
    };
    assert!(!strip_tag_fields(&mut patch, false));
    assert!(TAGS_NOT_AVAILABLE.contains("tags"));
}

/// The server's contract: every whole user (a message author, a member, a recipient, a
/// relationship, a profile, a presence's user that has `username`) without the key wears none;
/// a presence's user with only `id` says nothing about the tag.
#[test]
fn absent_means_none_on_every_whole_user() {
    let mut app = live(TAGS, 0);
    assert_eq!(chip_text(&app, ADA, None).as_deref(), Some("FRKD"));
    let presence = |tag: Option<Value>| {
        let mut user = json!({"id": ADA.0.to_string(), "username": "ada", "discriminator": "0000"});
        if let Some(tag) = tag {
            user["tag"] = tag;
        }
        json!({"user": user, "status": "online", "guild_id": GUILD.0.to_string()})
    };
    // A presence with only the id: kept.
    app.apply(dispatch(
        "PRESENCE_UPDATE",
        json!({"user": {"id": ADA.0.to_string()}, "status": "offline", "guild_id": GUILD.0.to_string()}),
    ));
    assert_eq!(chip_text(&app, ADA, None).as_deref(), Some("FRKD"));
    // A whole user without the key: she wears none.
    app.apply(dispatch("PRESENCE_UPDATE", presence(None)));
    assert_eq!(chip_text(&app, ADA, None), None);
    app.apply(dispatch(
        "PRESENCE_UPDATE",
        presence(Some(tag(GUILD, "FRKD"))),
    ));
    assert_eq!(chip_text(&app, ADA, None).as_deref(), Some("FRKD"));
    // `null` is never sent there; read as none all the same.
    app.apply(dispatch("PRESENCE_UPDATE", presence(Some(Value::Null))));
    assert_eq!(chip_text(&app, ADA, None), None);
    app.apply(dispatch(
        "PRESENCE_UPDATE",
        presence(Some(tag(GUILD, "FRKD"))),
    ));
    // A message whose author has no key: she wears none.
    let message = serde_json::from_str::<Value>(MESSAGE).expect("message")["d"].clone();
    app.apply(dispatch("MESSAGE_CREATE", message.clone()));
    assert_eq!(chip_text(&app, ADA, None), None);
    // One that says a tag: that one.
    let mut again = message;
    again["id"] = json!("1554250000000000100");
    again["author"]["tag"] = tag(OTHER, "NEW");
    app.apply(dispatch("MESSAGE_CREATE", again));
    assert_eq!(chip_text(&app, ADA, None).as_deref(), Some("NEW"));
}

/// The server's client rule: a community the client holds renders the chip from its own `tag`
/// (the user's copy may be from before an edit); its `tag: null` draws nothing.
#[test]
fn a_held_community_is_the_authoritative_copy() {
    let mut app = live(TAGS, 0);
    // Ada's copy says FRKD; the guild says FRKD too. Edit the guild (GUILD_UPDATE alone, as a
    // viewer could see it before the users are updated).
    let mut guild =
        serde_json::from_str::<Value>(READY).expect("ready")["d"]["guilds"][0]["properties"]
            .clone();
    guild["tag"] = json!({"text": "NEWT", "badge": null});
    app.apply(dispatch("GUILD_UPDATE", guild.clone()));
    let chip = tag_chip(&app, ADA, None, None).expect("a chip");
    assert_eq!((chip.text.as_str(), chip.badge), ("NEWT", None));
    guild["tag"] = Value::Null;
    app.apply(dispatch("GUILD_UPDATE", guild));
    assert_eq!(chip_text(&app, ADA, None), None, "the guild says none");
    // A community the client does not hold: the user's copy.
    assert_eq!(chip_text(&app, BOB, None).as_deref(), Some("CUBE"));
}

/// The own object: READY, `USER_UPDATE` and `GET /users/@me` say (`null` included); the
/// answer of `PATCH /users/@me` leaves it out, and the one held stays; the wear answer sets it.
#[test]
fn the_own_tag_follows_its_sources() {
    let mut app = live(TAGS, 0);
    let me_value = serde_json::from_str::<Value>(READY).expect("ready")["d"]["user"].clone();
    let mut worn = me_value.clone();
    worn["tag"] = tag(GUILD, "FRKD");
    app.apply(dispatch("USER_UPDATE", worn));
    assert_eq!(wear_model(&app).and_then(|m| m.worn), Some(GUILD));
    let saved: fluxer_proto::UserPrivate = serde_json::from_value(me_value.clone()).expect("me");
    app.apply(CoreEvent::Api(ApiResult::ProfileSaved(Box::new(saved))));
    assert_eq!(wear_model(&app).and_then(|m| m.worn), Some(GUILD), "kept");
    assert_eq!(chip_text(&app, ME, None).as_deref(), Some("FRKD"));
    app.apply(CoreEvent::Api(ApiResult::GuildTagWorn {
        id: flaxative_core::EffectId(999),
        tag: Some(None),
    }));
    assert_eq!(wear_model(&app).and_then(|m| m.worn), None);
    assert_eq!(chip_text(&app, ME, None), None);
    let mut null = me_value;
    null["tag"] = Value::Null;
    app.apply(dispatch("USER_UPDATE", null));
    assert_eq!(chip_text(&app, ME, None), None);
}

/// The own object: `null` is none; without the key (the server could not read tags) the tag
/// held stays, on READY, `USER_UPDATE` and `GET /users/@me` alike.
#[test]
fn the_own_user_keeps_its_tag_when_the_key_is_missing() {
    let mut app = live(TAGS, 0);
    let mut me = serde_json::from_str::<Value>(READY).expect("ready")["d"]["user"].clone();
    me["tag"] = tag(GUILD, "FRKD");
    app.apply(dispatch("USER_UPDATE", me.clone()));
    assert_eq!(chip_text(&app, ME, None).as_deref(), Some("FRKD"));
    assert_eq!(wear_model(&app).and_then(|model| model.worn), Some(GUILD));
    let mut without = me.clone();
    without.as_object_mut().expect("user").remove("tag");
    app.apply(dispatch("USER_UPDATE", without.clone()));
    assert_eq!(
        chip_text(&app, ME, None).as_deref(),
        Some("FRKD"),
        "USER_UPDATE"
    );
    let fetched: fluxer_proto::UserPrivate = serde_json::from_value(without.clone()).expect("me");
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(fetched))));
    assert_eq!(
        chip_text(&app, ME, None).as_deref(),
        Some("FRKD"),
        "GET /users/@me"
    );
    assert_eq!(
        app.session
            .user()
            .and_then(|user| user.worn_tag())
            .map(|tag| tag.guild_id),
        Some(GUILD)
    );
    // A READY of a new connection without the key: kept too.
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "s2".to_owned(),
    }));
    let mut ready = ready_payload("s2", TAGS, 0);
    ready["user"].as_object_mut().expect("user").remove("tag");
    app.apply(dispatch("READY", ready));
    assert_eq!(chip_text(&app, ME, None).as_deref(), Some("FRKD"), "READY");
    // `null`: none.
    let mut null = me;
    null["tag"] = Value::Null;
    app.apply(dispatch("USER_UPDATE", null));
    assert_eq!(chip_text(&app, ME, None), None);
    assert!(
        app.session
            .user()
            .and_then(|user| user.worn_tag())
            .is_none()
    );
}

/// Settings → My Profile asks `GET /users/@me/guild-tag` (live only), and its answer is the
/// selector's choice even while `USER_UPDATE` says `null` (a hidden profile: others see none).
#[test]
fn the_profile_selector_reads_the_user_s_choice() {
    use flaxative_core::SettingsTab;
    let mut app = live(TAGS, 0);
    let effects = app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::MyProfile,
    ))));
    let asked: Vec<_> = requests(&effects)
        .into_iter()
        .filter(|(_, req)| matches!(req, ApiRequest::OwnGuildTag))
        .collect();
    let [(id, _)] = asked.as_slice() else {
        panic!("one GET /users/@me/guild-tag: {effects:?}");
    };
    // Another tab asks nothing.
    let effects = app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::AccountSecurity,
    ))));
    assert!(
        !requests(&effects)
            .iter()
            .any(|(_, req)| matches!(req, ApiRequest::OwnGuildTag))
    );
    // The profile is hidden: the own user says null.
    let mut me = serde_json::from_str::<Value>(READY).expect("ready")["d"]["user"].clone();
    me["tag"] = Value::Null;
    app.apply(dispatch("USER_UPDATE", me));
    assert_eq!(wear_model(&app).and_then(|model| model.worn), None);
    assert_eq!(chip_text(&app, ME, None), None, "as others see it");
    let worn: fluxer_proto::models::UserTag =
        serde_json::from_value(tag(GUILD, "FRKD")).expect("tag");
    app.apply(CoreEvent::Api(ApiResult::OwnGuildTag {
        id: *id,
        tag: Some(Some(worn)),
    }));
    assert_eq!(wear_model(&app).and_then(|model| model.worn), Some(GUILD));
    // An answer nobody asked for is dropped.
    app.apply(CoreEvent::Api(ApiResult::OwnGuildTag {
        id: flaxative_core::EffectId(424_242),
        tag: Some(None),
    }));
    assert_eq!(wear_model(&app).and_then(|model| model.worn), Some(GUILD));
    // The wear answer is the new choice.
    app.apply(CoreEvent::Api(ApiResult::GuildTagWorn {
        id: flaxative_core::EffectId(999),
        tag: Some(None),
    }));
    assert_eq!(wear_model(&app).and_then(|model| model.worn), None);
    // Not live: nothing is asked.
    app.apply(CoreEvent::GatewayState(GatewayState::Disconnected));
    let effects = app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::MyProfile,
    ))));
    assert!(requests(&effects).is_empty());
    // Without the capability neither.
    let mut plain = live(NONE, 0);
    let effects = plain.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::MyProfile,
    ))));
    assert!(
        !requests(&effects)
            .iter()
            .any(|(_, req)| matches!(req, ApiRequest::OwnGuildTag))
    );
}

#[test]
fn guild_tag_update_changes_every_wearer_and_removes_on_null() {
    let mut app = live(TAGS, 0);
    let mut me = serde_json::from_str::<Value>(READY).expect("ready")["d"]["user"].clone();
    me["tag"] = tag(GUILD, "FRKD");
    app.apply(dispatch("USER_UPDATE", me));
    app.apply(dispatch(
        "GUILD_TAG_UPDATE",
        json!({"guild_id": GUILD.0.to_string(),
            "tag": {"text": "FORK", "badge": {"emoji_id": "77", "emoji_name": "fork"}}}),
    ));
    for user in [ADA, ME] {
        let chip = tag_chip(&app, user, None, None).expect("a chip");
        assert_eq!(chip.text, "FORK");
        assert!(matches!(chip.badge, Some(TagBadge::Custom { id, .. }) if id == Snowflake(77)));
    }
    assert_eq!(
        app.session
            .user()
            .and_then(|me| me.worn_tag())
            .map(|t| t.text.clone()),
        Some("FORK".into())
    );
    assert_eq!(
        app.guilds.by_id[&GUILD]
            .guild
            .tag
            .as_ref()
            .map(|t| t.text.clone()),
        Some("FORK".into())
    );
    // Bob wears another community's: untouched.
    assert_eq!(chip_text(&app, BOB, None).as_deref(), Some("CUBE"));
    // Removed: nobody wears it any more.
    app.apply(dispatch(
        "GUILD_TAG_UPDATE",
        json!({"guild_id": GUILD.0.to_string(), "tag": null}),
    ));
    assert_eq!(chip_text(&app, ADA, None), None);
    assert_eq!(chip_text(&app, ME, None), None);
    assert!(app.guilds.by_id[&GUILD].guild.tag.is_none());
    assert_eq!(chip_text(&app, BOB, None).as_deref(), Some("CUBE"));
}

#[test]
fn the_hide_bit_keeps_only_the_community_s_own_tag() {
    let app = live(TAGS, NameplateFlags::HIDE_OTHER_TAGS);
    // Inside the community: its own tag yes, another's no.
    assert_eq!(chip_text(&app, ADA, Some(GUILD)).as_deref(), Some("FRKD"));
    assert_eq!(chip_text(&app, BOB, Some(GUILD)), None);
    // Outside it (a DM, another community): both.
    assert_eq!(chip_text(&app, BOB, None).as_deref(), Some("CUBE"));
    assert_eq!(chip_text(&app, BOB, Some(OTHER)).as_deref(), Some("CUBE"));
    // Without the bit: both everywhere.
    let app = live(TAGS, NameplateFlags::HIDE_FLAGS);
    assert_eq!(chip_text(&app, BOB, Some(GUILD)).as_deref(), Some("CUBE"));
}

#[test]
fn the_user_s_switch_hides_every_chip() {
    let mut app = App::new(CoreConfig::new(first()));
    app.apply(CoreEvent::Persisted(
        flaxative_core::PersistResult::Loaded {
            token: None,
            settings: flaxative_core::LocalSettings::new(
                uuid::Uuid::from_u128(7),
                "status-token-fixture".to_owned(),
            ),
            cached_ready: None,
        },
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login fixture");
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    connect(&mut app, "s1", TAGS, 0);
    assert_eq!(chip_text(&app, ADA, None).as_deref(), Some("FRKD"));
    app.apply(CoreEvent::User(UserAction::SetShowCommunityTags(false)));
    assert_eq!(chip_text(&app, ADA, None), None);
    assert!(flaxative_core::guild_tags::badges_shown(&app).is_empty());
    app.apply(CoreEvent::User(UserAction::SetShowCommunityTags(true)));
    assert_eq!(chip_text(&app, ADA, None).as_deref(), Some("FRKD"));
}

#[test]
fn the_text_is_bounded_and_cleaned() {
    for (raw, shown) in [
        ("CUBE", Some("CUBE")),
        ("ABCDEFGHIJKLMNOPQRSTUVWXYZABCDEFGHIJKLMN", Some("ABCD")),
        ("\u{202E}EBUC", Some("EBUC")),
        ("A\u{200B}B\u{200D}C", Some("ABC")),
        ("A\u{0007}B\nC", Some("ABC")),
        ("\u{0301}AB", Some("AB")),
        ("E\u{0301}TE\u{0301}", Some("E\u{0301}TE\u{0301}")),
        (
            "Z\u{0301}\u{0302}\u{0303}\u{0304}",
            Some("Z\u{0301}\u{0302}"),
        ),
        ("東京大学院", Some("東京大学")),
        ("\u{200B}\u{202E}", None),
        ("   ", None),
    ] {
        assert_eq!(bounded_text(raw).as_deref(), shown, "{raw:?}");
    }
}

#[test]
fn the_tag_card_is_fetched_once_and_answers_each_state() {
    let mut app = live(TAGS, 0);
    let effects = act(&mut app, GuildTagAction::OpenCard { guild_id: OTHER });
    let sent = requests(&effects);
    assert!(
        matches!(sent.as_slice(), [(_, ApiRequest::GuildTagCard { guild_id })] if *guild_id == OTHER)
    );
    let id = sent[0].0;
    assert_eq!(card_model(&app, OTHER), Some(CardModel::Loading));
    // Opening it again while it loads asks nothing.
    assert!(requests(&act(&mut app, GuildTagAction::OpenCard { guild_id: OTHER })).is_empty());
    let card: GuildTagCard = serde_json::from_value(json!({
        "guild_id": OTHER.0.to_string(), "name": "Cubers", "icon": null,
        "tag": {"text": "CUBE", "badge": {"emoji_name": "🧊"}}, "invite_code": "cube"}))
    .expect("card");
    app.apply(CoreEvent::Api(ApiResult::GuildTagCard {
        id,
        guild_id: OTHER,
        card: Box::new(card.clone()),
    }));
    let Some(CardModel::Ready(ready)) = card_model(&app, OTHER) else {
        panic!("not ready");
    };
    assert_eq!(ready.action, Some(CardAction::Join("cube".into())));
    assert_eq!(ready.chip.text, "CUBE");
    // Cached: asked once per session.
    assert!(requests(&act(&mut app, GuildTagAction::OpenCard { guild_id: OTHER })).is_empty());
    // The tag event drops it; the next opening asks again.
    app.apply(dispatch(
        "GUILD_TAG_UPDATE",
        json!({"guild_id": OTHER.0.to_string(), "tag": null}),
    ));
    let effects = act(&mut app, GuildTagAction::OpenCard { guild_id: OTHER });
    let id = requests(&effects)[0].0;
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 404,
            code: Some("UNKNOWN_GUILD_TAG".into()),
            message: "Unknown guild tag".into(),
        },
    });
    assert_eq!(card_model(&app, OTHER), Some(CardModel::NotFound));
    // A community the user is in: "Go to community", invite or not.
    let effects = act(&mut app, GuildTagAction::OpenCard { guild_id: GUILD });
    let id = requests(&effects)[0].0;
    let mut mine = card;
    mine.guild_id = GUILD;
    app.apply(CoreEvent::Api(ApiResult::GuildTagCard {
        id,
        guild_id: GUILD,
        card: Box::new(mine),
    }));
    let Some(CardModel::Ready(ready)) = card_model(&app, GUILD) else {
        panic!("not ready");
    };
    assert_eq!(ready.action, Some(CardAction::GoTo(GUILD)));
    // Another failure: Failed, and asked again on the next opening.
    let third = Snowflake(1_600_000_000_000_000_003);
    let id = requests(&act(&mut app, GuildTagAction::OpenCard { guild_id: third }))[0].0;
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Other("offline".into()),
    });
    assert_eq!(card_model(&app, third), Some(CardModel::Failed));
    assert_eq!(
        requests(&act(&mut app, GuildTagAction::OpenCard { guild_id: third })).len(),
        1
    );
}

#[test]
fn a_card_without_an_invite_has_no_join() {
    let mut app = live(TAGS, 0);
    let id = requests(&act(&mut app, GuildTagAction::OpenCard { guild_id: OTHER }))[0].0;
    let card: GuildTagCard = serde_json::from_value(json!({
        "guild_id": OTHER.0.to_string(), "name": "Cubers",
        "tag": {"text": "CUBE", "badge": null}}))
    .expect("card");
    app.apply(CoreEvent::Api(ApiResult::GuildTagCard {
        id,
        guild_id: OTHER,
        card: Box::new(card),
    }));
    let Some(CardModel::Ready(ready)) = card_model(&app, OTHER) else {
        panic!("not ready");
    };
    assert_eq!(ready.action, None);
}

#[test]
fn wearing_sends_the_choice_and_reports_a_refusal() {
    let mut app = live(TAGS, 0);
    let model = wear_model(&app).expect("the section");
    assert_eq!(model.options.len(), 1, "the one community with a tag");
    assert_eq!(model.options[0].chip.text, "FRKD");
    assert!(model.live);
    let effects = act(&mut app, GuildTagAction::Wear(Some(GUILD)));
    let sent = requests(&effects);
    let [(id, ApiRequest::WearGuildTag(body))] = sent.as_slice() else {
        panic!("one wear request: {sent:?}");
    };
    assert_eq!(
        serde_json::to_value(body).expect("body"),
        json!({"guild_id": GUILD.0.to_string()})
    );
    assert_eq!(wear_model(&app).and_then(|m| m.pending), Some(Some(GUILD)));
    // A second choice while it is out is not sent.
    assert!(requests(&act(&mut app, GuildTagAction::Wear(None))).is_empty());
    app.apply(CoreEvent::EffectFailed {
        id: *id,
        error: CoreError::Http {
            status: 404,
            code: Some("UNKNOWN_GUILD".into()),
            message: "Unknown guild".into(),
        },
    });
    let model = wear_model(&app).expect("the section");
    assert_eq!(model.pending, None);
    assert_eq!(
        model.error.as_deref(),
        Some(flaxative_core::guild_tags::WEAR_NOT_MEMBER)
    );
    assert_eq!(model.worn, None, "nothing partly saved");
    // "None": `{guild_id: null}`; the answer's user is taken.
    let effects = act(&mut app, GuildTagAction::Wear(None));
    let sent = requests(&effects);
    let [(id, ApiRequest::WearGuildTag(body))] = sent.as_slice() else {
        panic!("one wear request");
    };
    assert_eq!(
        serde_json::to_value(body).expect("body"),
        json!({"guild_id": null})
    );
    app.apply(CoreEvent::Api(ApiResult::GuildTagWorn {
        id: *id,
        tag: Some(None),
    }));
    assert_eq!(wear_model(&app).and_then(|m| m.pending), None);
}

#[test]
fn a_community_tag_is_saved_only_when_valid_and_removed() {
    let mut app = live(TAGS, 0);
    for refused in ["", "TOOLONG", "a b", "🧊"] {
        let effects = act(
            &mut app,
            GuildTagAction::Save {
                guild_id: GUILD,
                text: refused.into(),
                badge: None,
                invite_code: None,
            },
        );
        assert!(requests(&effects).is_empty(), "{refused:?} was sent");
    }
    // A Hindi tag with conjuncts: three characters on the server (GB9c), so it is sent.
    let effects = act(
        &mut app,
        GuildTagAction::Save {
            guild_id: GUILD,
            text: "क्षत्रिय".into(),
            badge: None,
            invite_code: None,
        },
    );
    let sent = requests(&effects);
    let [(id, ApiRequest::SetGuildTag { .. })] = sent.as_slice() else {
        panic!("the conjunct tag is sent: {sent:?}");
    };
    app.apply(CoreEvent::EffectFailed {
        id: *id,
        error: CoreError::Http {
            status: 400,
            code: None,
            message: "Invalid tag".into(),
        },
    });
    let effects = act(
        &mut app,
        GuildTagAction::Save {
            guild_id: GUILD,
            text: "ÉTÉ".into(),
            badge: Some(TagBadge::Unicode("☀️".into())),
            invite_code: Some("forked".into()),
        },
    );
    let sent = requests(&effects);
    let [(id, ApiRequest::SetGuildTag { guild_id, request })] = sent.as_slice() else {
        panic!("one save");
    };
    assert_eq!(*guild_id, GUILD);
    assert_eq!(
        serde_json::to_value(&**request).expect("body"),
        json!({"text": "ÉTÉ", "badge": {"emoji_name": "☀️"}, "invite_code": "forked"})
    );
    assert!(app.guild_tags.saving(GUILD));
    app.apply(CoreEvent::EffectFailed {
        id: *id,
        error: CoreError::Http {
            status: 400,
            code: None,
            message: "Invalid tag".into(),
        },
    });
    assert_eq!(
        app.guild_tags.save_error.clone(),
        Some((GUILD, flaxative_core::guild_tags::SAVE_REFUSED.into()))
    );
    let effects = act(&mut app, GuildTagAction::Remove { guild_id: GUILD });
    let sent = requests(&effects);
    let [(id, ApiRequest::RemoveGuildTag { .. })] = sent.as_slice() else {
        panic!("one removal");
    };
    app.apply(CoreEvent::Api(ApiResult::GuildTagSaved {
        id: *id,
        guild_id: GUILD,
    }));
    assert!(!app.guild_tags.saving(GUILD));
    assert_eq!(app.guild_tags.save_error, None);
}

fn moderation(features: &[&str], bits: u32) -> App {
    let mut app = live(features, bits);
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Moderation),
        },
    )));
    app
}

fn moderation_tab(app: &App) -> flaxative_core::admin::guild::ModerationModel {
    let model = flaxative_core::admin::guild::settings_model(app).expect("settings open");
    let flaxative_core::admin::guild::GuildPage::Moderation(page) = model.page else {
        panic!("not the Moderation tab");
    };
    page
}

fn save_form(app: &mut App, edit: FieldEdit) -> Vec<Value> {
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Form(
        FormAction::Edit(edit),
    ))));
    let effects = app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Form(
        FormAction::Save,
    ))));
    requests(&effects)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::UpdateGuild { request, .. } => {
                Some(serde_json::to_value(&**request).expect("patch"))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn the_moderation_switch_sends_bit_3_with_the_mask() {
    let mut app = moderation(TAGS, 0b1_0001);
    assert_eq!(moderation_tab(&app).other_tags.map(|s| s.on), Some(true));
    assert_eq!(
        save_form(&mut app, FieldEdit::ShowOtherTags(false)),
        [json!({"nameplate_flags": 8, "nameplate_flags_mask": 8})]
    );
    let mut app = moderation(TAGS_AND_FLAGS, 0b1000);
    assert_eq!(moderation_tab(&app).other_tags.map(|s| s.on), Some(false));
    assert_eq!(
        save_form(&mut app, FieldEdit::ShowOtherTags(true)),
        [json!({"nameplate_flags": 0, "nameplate_flags_mask": 8})]
    );
    // Without the feature: no switch, and an edit of it is not taken.
    let mut app = moderation(NONE, 0);
    assert_eq!(moderation_tab(&app).other_tags, None);
    assert!(save_form(&mut app, FieldEdit::ShowOtherTags(false)).is_empty());
}

#[test]
fn debug_of_the_chip_and_actions_names_nothing() {
    let app = live(TAGS, 0);
    let chip = tag_chip(&app, ADA, None, None).expect("a chip");
    let debug = format!(
        "{chip:?} {:?} {:?}",
        GuildTagAction::Wear(Some(GUILD)),
        GuildTagAction::Save {
            guild_id: GUILD,
            text: "FRKD".into(),
            badge: Some(TagBadge::Unicode("🍴".into())),
            invite_code: Some("forked".into()),
        }
    );
    for secret in ["FRKD", &GUILD.0.to_string(), "🍴", "forked", "Forked"] {
        assert!(!debug.contains(secret), "{debug} names {secret}");
    }
}
