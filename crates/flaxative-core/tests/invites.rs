//! Invite links (Daily use plan, Task 16a; spec §3.6): the codes found in messages, one
//! `GET` per code, the cards under a message, the accept flow and its error modals, and the
//! accept modal a click on an invite link opens.

use flaxative_core::invites::{
    self, AcceptBody, InviteCard, InviteError, InviteState, invite_accept_modal, invite_codes,
};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    InviteAction, UserAction,
};
use fluxer_proto::models::{InviteResponse, InviteType};
use fluxer_proto::{Endpoints, GatewayEvent, LoginResponse, Message, ReadyPayload, Snowflake};
use fluxer_proto::{WellKnown, errors};
use secrecy::SecretString;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MESSAGE_CREATE: &str = include_str!("../../../fixtures/gateway/message_create.json");
const INVITE_GUILD: &str = include_str!("../../../fixtures/rest/invite_guild.json");
const INVITE_GROUP_DM: &str = include_str!("../../../fixtures/rest/invite_group_dm.json");

/// Guild text channel of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// A guild of the `READY` fixture: the user is a member.
const MY_GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The guild of `invite_guild.json`, which the user is not in.
const FORKED: Snowflake = Snowflake(1_533_494_601_170_563_073);
/// Its `#general`, the invite's channel.
const FORKED_GENERAL: Snowflake = Snowflake(1_533_494_601_355_112_451);
/// The group DM of `invite_group_dm.json`.
const WEEKEND: Snowflake = Snowflake(1_554_246_065_299_914_760);
/// The DM with Ada of the `READY` fixture.
const DM_WITH_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn endpoints() -> Endpoints {
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    well_known.endpoints
}

/// A store that is logged in and has received `READY`.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    // `#general` is open and its history loaded, so the messages posted there are kept.
    app.apply(user(UserAction::SelectGuild(Some(MY_GUILD))));
    app.apply(user(UserAction::SelectChannel(TEXT)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: TEXT,
        before: None,
        items: Vec::new(),
    }));
    app
}

fn guild_invite() -> InviteResponse {
    serde_json::from_str(INVITE_GUILD).expect("invite_guild fixture")
}

fn group_invite() -> InviteResponse {
    serde_json::from_str(INVITE_GROUP_DM).expect("invite_group_dm fixture")
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn invite(action: InviteAction) -> CoreEvent {
    user(UserAction::Invite(action))
}

/// The `GET /invites/{code}` requests among `effects`.
fn fetches(effects: &[Effect]) -> Vec<(EffectId, String)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::FetchInvite { code },
            } => Some((*id, code.clone())),
            _ => None,
        })
        .collect()
}

/// The `POST /invites/{code}` requests among `effects`.
fn accepts(effects: &[Effect]) -> Vec<(EffectId, String)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::AcceptInvite { code },
            } => Some((*id, code.clone())),
            _ => None,
        })
        .collect()
}

fn resolved(app: &mut App, invite: InviteResponse) -> Vec<Effect> {
    app.apply(CoreEvent::Api(ApiResult::Invite {
        code: invite.code.clone(),
        invite: Box::new(invite),
    }))
}

/// A message from the gateway in `#general` of the `READY` guild with `content`.
fn post(app: &mut App, id: u64, content: &str) -> Snowflake {
    let frame: serde_json::Value = serde_json::from_str(MESSAGE_CREATE).expect("fixture");
    let mut message: Message = serde_json::from_value(frame["d"].clone()).expect("message");
    message.id = Snowflake(id);
    message.content = content.to_owned();
    app.apply(CoreEvent::Gateway(GatewayEvent::MessageCreate(Box::new(
        message,
    ))));
    Snowflake(id)
}

fn http(status: u16, code: &str) -> CoreError {
    CoreError::Http {
        status,
        code: Some(code.to_owned()),
        message: String::new(),
    }
}

#[test]
fn codes_found_in_content_table() {
    let endpoints = endpoints();
    let eleven: String = (0..11)
        .map(|n| format!("https://fluxer.forked.io/invite/code{n:02} "))
        .collect();
    let cases: &[(&str, &[&str])] = &[
        ("no link here", &[]),
        // The discovery invite endpoint, with and without a scheme.
        ("join https://fluxer.forked.io/invite/forked !", &["forked"]),
        ("fluxer.forked.io/invite/abc-123", &["abc-123"]),
        ("http://fluxer.forked.io/invite/abc", &["abc"]),
        // The host and path match without regard to case; the code keeps its case.
        ("HTTPS://Fluxer.Forked.IO/Invite/AbC", &["AbC"]),
        // The web app's `/#` route.
        ("https://fluxer.forked.io/#/invite/hashed", &["hashed"]),
        // Wrapped in `<>`, a link is not embedded.
        ("<https://fluxer.forked.io/invite/hidden>", &[]),
        (
            "<https://fluxer.forked.io/invite/hidden> https://fluxer.forked.io/invite/shown",
            &["shown"],
        ),
        // Deduplicated, in order of appearance; a single character is no code.
        (
            "https://fluxer.forked.io/invite/b https://fluxer.forked.io/invite/aa \
             https://fluxer.forked.io/invite/b2 https://fluxer.forked.io/invite/aa",
            &["aa", "b2"],
        ),
        // 2 to 32 characters of letters, digits and dashes, not followed by another.
        ("https://fluxer.forked.io/invite/x", &[]),
        (
            "https://fluxer.forked.io/invite/abcdefghijklmnopqrstuvwxyz0123456",
            &[],
        ),
        (
            "https://fluxer.forked.io/invite/abcdefghijklmnopqrstuvwxyz012345",
            &["abcdefghijklmnopqrstuvwxyz012345"],
        ),
        ("https://fluxer.forked.io/invite/ok_then", &["ok"]),
        ("https://fluxer.forked.io/invite/ok.", &["ok"]),
        // Another host or another path is not an invite.
        ("https://example.com/invite/nope", &[]),
        ("https://fluxer.forked.io/gift/nope", &[]),
        // Code spans and blocks are not embedded.
        ("`https://fluxer.forked.io/invite/inline`", &[]),
        ("```\nhttps://fluxer.forked.io/invite/block\n```", &[]),
    ];
    for (content, expected) in cases {
        assert_eq!(
            invite_codes(content, &endpoints),
            expected
                .iter()
                .map(|code| (*code).to_owned())
                .collect::<Vec<_>>(),
            "{content:?}"
        );
    }

    // The dedup case above, spelled out.
    assert_eq!(
        invite_codes(
            "https://fluxer.forked.io/invite/bb https://fluxer.forked.io/invite/aa \
             https://fluxer.forked.io/invite/bb https://fluxer.forked.io/invite/aa",
            &endpoints
        ),
        ["bb", "aa"]
    );

    // At most ten per message.
    let codes = invite_codes(&eleven, &endpoints);
    assert_eq!(codes.len(), invites::MAX_CODES);
    assert_eq!(codes.first().map(String::as_str), Some("code00"));
    assert_eq!(codes.last().map(String::as_str), Some("code09"));

    // An instance whose invite endpoint is elsewhere: that base, and the web app's
    // `{host}/invite`.
    let mut other = endpoints.clone();
    other.invite = Some("https://inv.example.org/i/".to_owned());
    other.webapp = "https://chat.example.org".to_owned();
    assert_eq!(
        invite_codes(
            "inv.example.org/i/one chat.example.org/invite/two fluxer.forked.io/invite/three",
            &other
        ),
        ["one", "two"]
    );
    // Without an invite endpoint, only the web app's.
    other.invite = None;
    assert_eq!(
        invite_codes("inv.example.org/i/one chat.example.org/invite/two", &other),
        ["two"]
    );

    // The link of a click.
    assert_eq!(
        invites::link_code("https://fluxer.forked.io/invite/forked", &endpoints),
        Some("forked".to_owned())
    );
    assert_eq!(
        invites::link_code("https://fluxer.forked.io/channels/@me", &endpoints),
        None
    );
}

#[test]
fn one_get_per_code() {
    let mut app = app();
    let effects = app.apply(invite(InviteAction::Resolve("forked".to_owned())));
    let asked = fetches(&effects);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].1, "forked");
    assert_eq!(app.invites.cache.get("forked"), Some(&InviteState::Loading));

    // Asked again while loading, after the answer, or after a failure: no second request.
    assert!(fetches(&app.apply(invite(InviteAction::Resolve("forked".to_owned())))).is_empty());
    resolved(&mut app, guild_invite());
    assert!(matches!(
        app.invites.cache.get("forked"),
        Some(InviteState::Resolved(_))
    ));
    assert!(fetches(&app.apply(invite(InviteAction::Resolve("forked".to_owned())))).is_empty());
    // The accept modal of a known code does not fetch it again either.
    assert!(fetches(&app.apply(invite(InviteAction::OpenModal("forked".to_owned())))).is_empty());

    let effects = app.apply(invite(InviteAction::Resolve("gone".to_owned())));
    let (id, _) = fetches(&effects)[0].clone();
    app.apply(CoreEvent::EffectFailed {
        id,
        error: http(404, errors::UNKNOWN_INVITE),
    });
    assert!(matches!(
        app.invites.cache.get("gone"),
        Some(InviteState::Failed(_))
    ));
    assert!(fetches(&app.apply(invite(InviteAction::Resolve("gone".to_owned())))).is_empty());

    // Logging out forgets the cache.
    app.apply(user(UserAction::Logout));
    assert!(app.invites.cache.is_empty());
}

#[test]
fn card_states() {
    let mut app = app();
    let message = post(
        &mut app,
        1_554_250_000_000_000_100,
        "come https://fluxer.forked.io/invite/forked and https://fluxer.forked.io/invite/w33kend \
         and https://fluxer.forked.io/invite/gone and https://fluxer.forked.io/invite/new1",
    );
    // Not asked for yet, or asked for and not answered: a loading card.
    app.apply(invite(InviteAction::Resolve("forked".to_owned())));
    let effects = app.apply(invite(InviteAction::Resolve("gone".to_owned())));
    let (gone, _) = fetches(&effects)[0].clone();
    let cards = invites::cards(&app, TEXT, message);
    let codes: Vec<&str> = cards.iter().map(|card| card.code.as_str()).collect();
    assert_eq!(codes, ["forked", "w33kend", "gone", "new1"]);
    assert!(cards.iter().all(|card| card.card == InviteCard::Loading));

    resolved(&mut app, guild_invite());
    resolved(&mut app, group_invite());
    app.apply(CoreEvent::EffectFailed {
        id: gone,
        error: http(404, errors::UNKNOWN_INVITE),
    });
    let cards = invites::cards(&app, TEXT, message);

    // A guild the user is not in: "Join community".
    let InviteCard::Guild(guild) = &cards[0].card else {
        panic!("guild card: {:?}", cards[0]);
    };
    assert_eq!(guild.guild_id, FORKED);
    assert_eq!(guild.name, "Forked");
    assert_eq!(guild.online, 4);
    assert_eq!(guild.members, 12);
    assert_eq!(guild.online_text, "4 online");
    assert_eq!(guild.members_text, "12 members");
    assert_eq!(guild.notice, None);
    assert_eq!(guild.button.label, "Join community");
    assert!(guild.button.enabled);

    // A group DM the user is not in: "Join group", the invite's member count.
    let InviteCard::Group(group) = &cards[1].card else {
        panic!("group card: {:?}", cards[1]);
    };
    assert_eq!(group.channel_id, WEEKEND);
    assert_eq!(group.title, "Weekend plans");
    assert_eq!(
        group.inviter.as_ref().map(|user| user.username.as_str()),
        Some("charlie")
    );
    assert_eq!(group.members_text, "3 members");
    assert_eq!(group.button.label, "Join group");
    assert!(group.button.enabled);

    // An unknown or expired invite.
    assert_eq!(cards[2].card, InviteCard::Unknown);
    assert_eq!(invites::UNKNOWN_INVITE_TITLE, "Unknown invite");
    assert_eq!(invites::UNKNOWN_INVITE_HELP, "Try asking for a new invite.");
    assert_eq!(invites::UNKNOWN_INVITE_BUTTON, "Invite unavailable");
    // Never asked for: loading.
    assert_eq!(cards[3].card, InviteCard::Loading);

    // A guild the user is in: "Go to community".
    let mut mine = guild_invite();
    mine.code = "mine".to_owned();
    mine.guild.as_mut().expect("guild").id = MY_GUILD;
    resolved(&mut app, mine);
    // Invites paused, not a member: disabled, with the notice; raid detected: its notice.
    let mut paused = guild_invite();
    paused.code = "paused".to_owned();
    paused.guild.as_mut().expect("guild").features = vec!["INVITES_DISABLED".to_owned()];
    resolved(&mut app, paused);
    let mut raid = guild_invite();
    raid.code = "raid".to_owned();
    raid.guild.as_mut().expect("guild").features =
        vec!["INVITES_DISABLED".to_owned(), "RAID_DETECTED".to_owned()];
    resolved(&mut app, raid);
    // An unnamed group DM the user is already in: "Already joined", disabled, local count.
    let mut joined = group_invite();
    joined.code = "joined".to_owned();
    joined.channel.id = DM_WITH_ADA;
    joined.channel.name = None;
    joined.channel.recipients.clear();
    resolved(&mut app, joined);
    // A type this client does not know, and a guild invite without its guild: unknown.
    let mut odd = guild_invite();
    odd.code = "odd".to_owned();
    odd.r#type = InviteType::Unknown(7);
    resolved(&mut app, odd);
    let mut headless = guild_invite();
    headless.code = "headless".to_owned();
    headless.guild = None;
    resolved(&mut app, headless);

    let message = post(
        &mut app,
        1_554_250_000_000_000_101,
        "fluxer.forked.io/invite/mine fluxer.forked.io/invite/paused fluxer.forked.io/invite/raid \
         fluxer.forked.io/invite/joined fluxer.forked.io/invite/odd fluxer.forked.io/invite/headless",
    );
    let cards = invites::cards(&app, TEXT, message);
    let InviteCard::Guild(mine) = &cards[0].card else {
        panic!("guild card: {:?}", cards[0]);
    };
    assert_eq!(mine.button.label, "Go to community");
    assert!(mine.button.enabled);
    let InviteCard::Guild(paused) = &cards[1].card else {
        panic!("guild card: {:?}", cards[1]);
    };
    assert_eq!(paused.button.label, "Invites disabled");
    assert!(!paused.button.enabled);
    assert_eq!(
        paused.notice.as_deref(),
        Some("Invites are paused for this community.")
    );
    let InviteCard::Guild(raid) = &cards[2].card else {
        panic!("guild card: {:?}", cards[2]);
    };
    assert_eq!(
        raid.notice.as_deref(),
        Some("Fluxer detected a potential raid, so new users can't join right now.")
    );
    let InviteCard::Group(joined) = &cards[3].card else {
        panic!("group card: {:?}", cards[3]);
    };
    assert_eq!(joined.title, "Unnamed group");
    assert_eq!(joined.button.label, "Already joined");
    assert!(!joined.button.enabled);
    // Ada and the user.
    assert_eq!(joined.members, 2);
    assert_eq!(joined.members_text, "2 members");
    assert_eq!(cards[4].card, InviteCard::Unknown);
    assert_eq!(cards[5].card, InviteCard::Unknown);

    // One member, and big numbers.
    let mut big = guild_invite();
    big.code = "big".to_owned();
    big.member_count = 1;
    big.presence_count = Some(12_345);
    resolved(&mut app, big);
    let message = post(
        &mut app,
        1_554_250_000_000_000_102,
        "fluxer.forked.io/invite/big",
    );
    let InviteCard::Guild(big) = &invites::cards(&app, TEXT, message)[0].card else {
        panic!("guild card");
    };
    assert_eq!(big.members_text, "1 member");
    assert_eq!(big.online_text, "12,345 online");

    // A message without links, or one the store does not have: no cards.
    let plain = post(&mut app, 1_554_250_000_000_000_103, "hello");
    assert!(invites::cards(&app, TEXT, plain).is_empty());
    assert!(invites::cards(&app, TEXT, Snowflake(42)).is_empty());
}

#[test]
fn visits_enabled_joins_instead_of_preview() {
    let mut app = app();
    let mut visit = guild_invite();
    visit.guild.as_mut().expect("guild").visits_enabled = true;
    resolved(&mut app, visit);
    let message = post(
        &mut app,
        1_554_250_000_000_000_110,
        "https://fluxer.forked.io/invite/forked",
    );

    // The original says "Preview" and starts a visit; this client joins (spec §17 Q11).
    let cards = invites::cards(&app, TEXT, message);
    let InviteCard::Guild(card) = &cards[0].card else {
        panic!("guild card: {:?}", cards[0]);
    };
    assert_eq!(card.button.label, "Join community");
    app.apply(invite(InviteAction::OpenModal("forked".to_owned())));
    let model = invite_accept_modal(&app);
    let Some(AcceptBody::Guild { button, .. }) = model.modal.map(|modal| modal.body) else {
        panic!("guild modal");
    };
    assert_eq!(button.label, "Join community");

    let effects = app.apply(invite(InviteAction::Accept("forked".to_owned())));
    assert_eq!(accepts(&effects).len(), 1, "{effects:?}");
    assert!(
        !effects
            .iter()
            .any(|effect| format!("{effect:?}").contains("visit")),
        "no visit request: {effects:?}"
    );
}

#[test]
fn accept_flow_branches() {
    // Not yet fetched: fetch first, then accept and open the invite's channel.
    let mut app = app();
    let effects = app.apply(invite(InviteAction::Accept("forked".to_owned())));
    assert!(accepts(&effects).is_empty());
    assert_eq!(fetches(&effects).len(), 1);
    let effects = resolved(&mut app, guild_invite());
    let accepted = accepts(&effects);
    assert_eq!(accepted.len(), 1);
    assert_eq!(accepted[0].1, "forked");
    // A second click while the request is out does nothing.
    assert!(accepts(&app.apply(invite(InviteAction::Accept("forked".to_owned())))).is_empty());
    app.apply(CoreEvent::Api(ApiResult::InviteAccepted {
        code: "forked".to_owned(),
        invite: Box::new(guild_invite()),
    }));
    assert_eq!(app.ui.selected_guild, Some(FORKED));
    assert_eq!(app.ui.selected_channel, Some(FORKED_GENERAL));

    // Already a member: no request, straight to the channel.
    let mut app = self::app();
    app.apply(user(UserAction::SelectGuild(None)));
    let mut mine = guild_invite();
    mine.guild.as_mut().expect("guild").id = MY_GUILD;
    mine.channel.id = TEXT;
    resolved(&mut app, mine);
    let effects = app.apply(invite(InviteAction::Accept("forked".to_owned())));
    assert!(accepts(&effects).is_empty());
    assert_eq!(app.ui.selected_guild, Some(MY_GUILD));
    assert_eq!(app.ui.selected_channel, Some(TEXT));

    // A category or link channel: the guild root.
    for kind in [
        fluxer_proto::ChannelType::GuildCategory,
        fluxer_proto::ChannelType::GuildLink,
    ] {
        let mut app = self::app();
        let mut category = guild_invite();
        category.channel.r#type = kind;
        resolved(&mut app, category.clone());
        let effects = app.apply(invite(InviteAction::Accept("forked".to_owned())));
        assert_eq!(accepts(&effects).len(), 1);
        app.apply(CoreEvent::Api(ApiResult::InviteAccepted {
            code: "forked".to_owned(),
            invite: Box::new(category),
        }));
        assert_eq!(app.ui.selected_guild, Some(FORKED));
        assert_ne!(app.ui.selected_channel, Some(FORKED_GENERAL));
    }

    // A group DM: accept, then open it among the DMs; the modal closes.
    let mut app = self::app();
    app.apply(user(UserAction::SelectGuild(Some(MY_GUILD))));
    resolved(&mut app, group_invite());
    app.apply(invite(InviteAction::OpenModal("w33kend".to_owned())));
    let effects = app.apply(invite(InviteAction::Accept("w33kend".to_owned())));
    assert_eq!(accepts(&effects).len(), 1);
    assert!(
        invite_accept_modal(&app)
            .modal
            .is_some_and(|modal| modal.accepting)
    );
    app.apply(CoreEvent::Api(ApiResult::InviteAccepted {
        code: "w33kend".to_owned(),
        invite: Box::new(group_invite()),
    }));
    assert_eq!(app.ui.selected_guild, None);
    assert_eq!(app.ui.selected_channel, Some(WEEKEND));
    assert!(app.invites.modal.is_none());

    // An invite of a type this client does not know: nothing is sent, nothing shown.
    let mut app = self::app();
    let mut odd = guild_invite();
    odd.r#type = InviteType::Unknown(9);
    resolved(&mut app, odd);
    let effects = app.apply(invite(InviteAction::Accept("forked".to_owned())));
    assert!(accepts(&effects).is_empty());
    assert!(invite_accept_modal(&app).error.is_none());
}

#[test]
fn accept_errors_to_modals() {
    let cases: Vec<(CoreError, Option<InviteError>, &str, &str)> = vec![
        (
            http(403, errors::USER_BANNED_FROM_GUILD),
            Some(InviteError::Banned),
            "You're banned",
            "You are banned from this community and cannot join.",
        ),
        (
            http(403, errors::USER_IP_BANNED_FROM_GUILD),
            Some(InviteError::IpBanned),
            "Your IP is banned",
            "Your IP address is banned from this community and you cannot join.",
        ),
        (
            http(400, errors::TEMPORARY_INVITE_REQUIRES_PRESENCE),
            Some(InviteError::GatewayRequired),
            "Gateway connection required",
            "Temporary invites need a live connection. Check yours and try again.",
        ),
        (
            http(403, errors::INVITES_DISABLED),
            Some(InviteError::InvitesDisabled { raid: false }),
            "Invites paused",
            "Admins paused invites — you can't join right now.",
        ),
        (
            http(403, errors::FEATURE_TEMPORARILY_DISABLED),
            Some(InviteError::FeatureDisabled),
            "Feature temporarily disabled",
            "This feature is paused. Try again later.",
        ),
        // Only a 403 is the feature modal; otherwise the generic one.
        (
            http(400, errors::FEATURE_TEMPORARILY_DISABLED),
            Some(InviteError::Failed),
            "Couldn't join community",
            "Try again in a moment.",
        ),
        (
            http(400, errors::MAX_GUILD_MEMBERS),
            Some(InviteError::AtCapacity),
            "Community at capacity",
            "This community has reached its maximum member limit and is not accepting new members at this time.",
        ),
        (
            http(400, errors::MAX_GUILDS),
            Some(InviteError::TooManyCommunities { max: 200 }),
            "Too many communities",
            "You've reached the maximum number of communities you can join (200 communities). Leave a community before joining another one.",
        ),
        (
            http(403, invites::GUILD_VISIT_AGE_RESTRICTED),
            Some(InviteError::AdultsOnly),
            "Couldn't join community",
            "This community is for adults only.",
        ),
        (
            http(500, "INTERNAL_SERVER_ERROR"),
            Some(InviteError::Failed),
            "Couldn't join community",
            "Try again in a moment.",
        ),
        (
            CoreError::RateLimited {
                retry_after: std::time::Duration::from_secs(5),
            },
            Some(InviteError::Failed),
            "Couldn't join community",
            "Try again in a moment.",
        ),
        // No answer at all: the original shows nothing.
        (CoreError::Network("offline".to_owned()), None, "", ""),
    ];
    for (error, expected, title, body) in cases {
        let mut app = app();
        resolved(&mut app, guild_invite());
        app.apply(invite(InviteAction::OpenModal("forked".to_owned())));
        let effects = app.apply(invite(InviteAction::Accept("forked".to_owned())));
        let (id, _) = accepts(&effects)[0].clone();
        app.apply(CoreEvent::EffectFailed {
            id,
            error: error.clone(),
        });
        let model = invite_accept_modal(&app);
        assert_eq!(
            model.error.as_ref().map(|error| error.kind.clone()),
            expected,
            "{error:?}"
        );
        if let Some(shown) = &model.error {
            assert_eq!(shown.title, title);
            assert_eq!(shown.message, body);
        }
        // The accept modal stays, no longer accepting.
        let modal = model.modal.expect("accept modal stays open");
        assert!(!modal.accepting);
        // Closing dismisses the error first, then the accept modal.
        app.apply(invite(InviteAction::Close));
        assert!(invite_accept_modal(&app).error.is_none());
        if expected.is_some() {
            assert!(invite_accept_modal(&app).modal.is_some());
            app.apply(invite(InviteAction::Close));
        }
        assert!(invite_accept_modal(&app).modal.is_none());
    }

    // A raid: the raid text of the invites-paused modal.
    let mut app = app();
    let mut raid = guild_invite();
    raid.guild.as_mut().expect("guild").features = vec!["RAID_DETECTED".to_owned()];
    resolved(&mut app, raid);
    let effects = app.apply(invite(InviteAction::Accept("forked".to_owned())));
    let (id, _) = accepts(&effects)[0].clone();
    app.apply(CoreEvent::EffectFailed {
        id,
        error: http(403, errors::INVITES_DISABLED),
    });
    let shown = invite_accept_modal(&app).error.expect("error modal");
    assert_eq!(shown.kind, InviteError::InvitesDisabled { raid: true });
    assert_eq!(
        shown.message,
        "Fluxer spotted a possible raid here. Invites are paused — try again later."
    );

    // An unknown invite: the card turns unknown, and the generic modal shows.
    let mut app = self::app();
    let effects = app.apply(invite(InviteAction::Accept("gone".to_owned())));
    let (id, _) = fetches(&effects)[0].clone();
    app.apply(CoreEvent::EffectFailed {
        id,
        error: http(404, errors::UNKNOWN_INVITE),
    });
    assert_eq!(
        invite_accept_modal(&app).error.map(|error| error.kind),
        Some(InviteError::Failed)
    );
    assert!(matches!(
        app.invites.cache.get("gone"),
        Some(InviteState::Failed(_))
    ));
    // Accepting an invite that turned out unknown when accepted marks it so too.
    let mut app = self::app();
    resolved(&mut app, guild_invite());
    let effects = app.apply(invite(InviteAction::Accept("forked".to_owned())));
    let (id, _) = accepts(&effects)[0].clone();
    app.apply(CoreEvent::EffectFailed {
        id,
        error: http(404, errors::UNKNOWN_INVITE),
    });
    assert!(matches!(
        app.invites.cache.get("forked"),
        Some(InviteState::Failed(_))
    ));
}

#[test]
fn accept_modal_states() {
    let mut app = app();
    assert!(invite_accept_modal(&app).modal.is_none());

    // Opening it fetches the invite; until then it loads.
    let effects = app.apply(invite(InviteAction::OpenModal("forked".to_owned())));
    let (id, _) = fetches(&effects)[0].clone();
    let modal = invite_accept_modal(&app).modal.expect("modal");
    assert_eq!(modal.code, "forked");
    assert_eq!(modal.body, AcceptBody::Loading);
    resolved(&mut app, guild_invite());
    let _ = id;
    let Some(AcceptBody::Guild {
        heading,
        name,
        online_text,
        members_text,
        notice,
        button,
        ..
    }) = invite_accept_modal(&app).modal.map(|modal| modal.body)
    else {
        panic!("guild modal");
    };
    assert_eq!(heading, "You've been invited to join");
    assert_eq!(name, "Forked");
    assert_eq!(online_text, "4 online");
    assert_eq!(members_text, "12 members");
    assert_eq!(notice, None);
    assert_eq!(button.label, "Join community");
    assert!(button.enabled);

    // Invites paused: "Invites paused", disabled, with the modal's notice.
    let mut app = self::app();
    let mut paused = guild_invite();
    paused.guild.as_mut().expect("guild").features = vec!["INVITES_DISABLED".to_owned()];
    resolved(&mut app, paused);
    app.apply(invite(InviteAction::OpenModal("forked".to_owned())));
    let Some(AcceptBody::Guild { notice, button, .. }) =
        invite_accept_modal(&app).modal.map(|modal| modal.body)
    else {
        panic!("guild modal");
    };
    assert_eq!(button.label, "Invites paused");
    assert!(!button.enabled);
    assert_eq!(
        notice.as_deref(),
        Some("This community has paused invites. You can try again later.")
    );

    // A group DM.
    let mut app = self::app();
    resolved(&mut app, group_invite());
    app.apply(invite(InviteAction::OpenModal("w33kend".to_owned())));
    let Some(AcceptBody::Group {
        heading,
        inviter,
        members_text,
        button,
        ..
    }) = invite_accept_modal(&app).modal.map(|modal| modal.body)
    else {
        panic!("group modal");
    };
    assert_eq!(heading, "You've been invited to join a group DM by");
    assert_eq!(
        inviter.map(|user| user.username),
        Some("charlie".to_owned())
    );
    assert_eq!(members_text, "3 members");
    assert_eq!(button.label, "Join group DM");

    // Unknown.
    let mut app = self::app();
    let effects = app.apply(invite(InviteAction::OpenModal("gone".to_owned())));
    let (id, _) = fetches(&effects)[0].clone();
    app.apply(CoreEvent::EffectFailed {
        id,
        error: http(404, errors::UNKNOWN_INVITE),
    });
    assert_eq!(
        invite_accept_modal(&app).modal.map(|modal| modal.body),
        Some(AcceptBody::NotFound)
    );
    assert_eq!(invites::INVITE_NOT_FOUND_TITLE, "Invite not found");
    assert_eq!(
        invites::INVITE_NOT_FOUND_TEXT,
        "This invite may have expired or been deleted."
    );
}

#[test]
fn invite_link_click_opens_modal_not_warning() {
    let mut app = app();
    let effects = app.apply(user(UserAction::OpenExternal {
        url: "https://fluxer.forked.io/invite/forked".to_owned(),
    }));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenUrl(_))),
        "{effects:?}"
    );
    assert_eq!(app.chat.link_warning, None);
    assert_eq!(
        app.invites.modal.as_ref().map(|modal| modal.code.as_str()),
        Some("forked")
    );
    assert_eq!(fetches(&effects).len(), 1);

    // Another link still warns (or opens, when trusted).
    let effects = app.apply(user(UserAction::OpenExternal {
        url: "https://example.com/invite/forked".to_owned(),
    }));
    assert!(fetches(&effects).is_empty());
    assert!(app.chat.link_warning.is_some());
    assert_eq!(
        app.invites.modal.as_ref().map(|modal| modal.code.as_str()),
        Some("forked")
    );
}

proptest::proptest! {
    /// Whatever a message says, finding its codes never panics and keeps to the rules.
    #[test]
    fn arbitrary_content_never_panics(content in "(\\PC|fluxer\\.forked\\.io/(#/)?invite/|[<>`]){0,40}") {
        let codes = invite_codes(&content, &endpoints());
        proptest::prop_assert!(codes.len() <= invites::MAX_CODES);
        for code in &codes {
            proptest::prop_assert!((2..=32).contains(&code.len()));
            proptest::prop_assert!(code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
        }
    }
}

/// #632: a guild card carries the invite's embed splash and its size (for the card's aspect
/// ratio), the size only with a splash and only when both sides are positive.
#[test]
fn guild_card_carries_the_embed_splash() {
    let mut app = app();
    let message = post(
        &mut app,
        1_554_250_000_000_000_101,
        "come https://fluxer.forked.io/invite/forked",
    );
    let card = |app: &mut App, splash: Option<&str>, size: (Option<u32>, Option<u32>)| {
        let mut invite = guild_invite();
        let guild = invite.guild.as_mut().expect("a guild");
        guild.embed_splash = splash.map(str::to_owned);
        (guild.embed_splash_width, guild.embed_splash_height) = size;
        resolved(app, invite);
        let cards = invites::cards(app, TEXT, message);
        let InviteCard::Guild(guild) = &cards[0].card else {
            panic!("guild card: {:?}", cards[0]);
        };
        (guild.embed_splash.clone(), guild.embed_splash_size)
    };
    assert_eq!(
        card(&mut app, Some("0a1b2c3d4e5f6a7b"), (Some(1920), Some(1080))),
        (Some("0a1b2c3d4e5f6a7b".to_owned()), Some((1920, 1080)))
    );
    assert_eq!(
        card(&mut app, Some("0a1b2c3d4e5f6a7b"), (Some(1920), Some(0))),
        (Some("0a1b2c3d4e5f6a7b".to_owned()), None)
    );
    assert_eq!(card(&mut app, None, (Some(1920), Some(1080))), (None, None));
}
