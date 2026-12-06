//! The Bans and Invites tabs (Server administration plan, Task 14; spec §3.5, §3.6, §6.2
//! "Bans and invites"): the lists are fetched when their tab opens and follow
//! `GUILD_BAN_ADD|REMOVE` and `INVITE_CREATE|DELETE`; the ban search is the original's
//! client-side match; revoking asks first.
//!
//! The original: `GT/GuildBansTab.tsx`, `AM/BannedUserContextMenu.tsx`,
//! `feat/moderation/components/modals/BanDetailsModal.tsx`, `GT/GuildInvitesTab.tsx`,
//! `CT/ChannelInvitesTab.tsx`, `feat/invite/components/{InviteListItem,InviteDateToggle}.tsx`,
//! `feat/invite/hooks/{useInviteCountdown,useInviteRevoke}.ts`,
//! `feat/invite/state/Invites.ts`.

use std::time::Duration;

use flaxative_core::admin::bans::{self, BanDetailsModel, BansModel, ListState, Notice};
use flaxative_core::admin::invites::{self, DateColumn, InviteListModel, InviteScope};
use flaxative_core::admin::{
    AdminAction, BanListAction, ChannelSettings, ChannelTab, GuildTab, InviteListAction,
    ModerationModal, SettingsTabRef,
};
use flaxative_core::chat::{ClipboardWrite, Confirm};
use flaxative_core::menus::{MenuItemId, MenuItemKind, MenuRow};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    InviteAction, TimerId, UserAction,
};
use fluxer_proto::models::{GuildBan, InviteMetadata};
use fluxer_proto::{
    GatewayEvent, GuildReadyData, LoginResponse, Permissions, ReadyPayload, Snowflake, Timestamp,
    WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const BANS: &str = include_str!("../../../fixtures/rest/bans.json");
const INVITE: &str = include_str!("../../../fixtures/rest/invite_metadata.json");
const BAN_ADD: &str = include_str!("../../../fixtures/gateway/guild_ban_add.json");
const BAN_REMOVE: &str = include_str!("../../../fixtures/gateway/guild_ban_remove.json");
const INVITE_CREATE: &str = include_str!("../../../fixtures/gateway/invite_create.json");
const INVITE_DELETE: &str = include_str!("../../../fixtures/gateway/invite_delete.json");

/// The logged-in user (`ready.json`), who banned both users of `bans.json`.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The test community (the guild of `guild_update_admin.json` and of the invites).
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
const OTHER_GUILD: Snowflake = Snowflake(1_533_494_601_170_563_999);
const OWNER: Snowflake = Snowflake(1_533_492_756_723_935_786);
const MY_ROLE: Snowflake = Snowflake(1_533_504_967_690_694_662);
/// `spammer#1337`, banned for good, with a reason.
const SPAMMER: Snowflake = Snowflake(1_554_240_000_000_000_004);
/// `hothead#0007` ("Hot Head"), banned for a day, no reason.
const HOTHEAD: Snowflake = Snowflake(1_554_240_000_000_000_005);
const C_TEXT: Snowflake = Snowflake(1_533_494_601_355_112_451);
const C_VOICE: Snowflake = Snowflake(1_533_494_601_422_221_316);
const C_CATEGORY: Snowflake = Snowflake(1_533_494_601_422_221_318);
/// The code of `invite_metadata.json`, `invite_create.json` and `invite_delete.json`.
const CODE: &str = "Xk3mQ9aB";

const NOW: &str = "2026-11-15T12:00:00.000Z";

fn frame(text: &str) -> Value {
    serde_json::from_str::<Value>(text).expect("fixture")["d"].clone()
}

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

fn ready_app() -> App {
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
    app.notif_settings.set_clock(Clock::Fixed(at(NOW)));
    let ready: ReadyPayload = serde_json::from_value(frame(READY)).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

fn channel(
    id: Snowflake,
    kind: u16,
    name: &str,
    position: i32,
    parent: Option<Snowflake>,
) -> Value {
    json!({
        "id": id.0.to_string(),
        "guild_id": GUILD.0.to_string(),
        "name": name,
        "topic": null,
        "type": kind,
        "position": position,
        "parent_id": parent.map(|parent| parent.0.to_string()),
        "last_message_id": null,
        "permission_overwrites": [],
        "nsfw": false,
        "rate_limit_per_user": 0
    })
}

/// The test community; the user owns it when `permissions` is `None`, else holds a role
/// granting `permissions`.
fn snapshot(permissions: Option<Permissions>) -> GuildReadyData {
    let mut guild = frame(include_str!(
        "../../../fixtures/gateway/guild_update_admin.json"
    ));
    let owner = permissions.is_none();
    guild["owner_id"] = json!(if owner { ME } else { OWNER }.0.to_string());
    guild["features"] = json!(["INVITES_DISABLED"]);
    guild["member_count"] = json!(12);
    let member = |id: Snowflake, roles: Vec<String>| {
        let (username, global_name) = if id == ME {
            ("charlie".to_owned(), Some("Charlie"))
        } else {
            (format!("user{}", id.0 % 1000), None)
        };
        json!({
            "user": {
                "id": id.0.to_string(),
                "username": username,
                "discriminator": "0000",
                "global_name": global_name,
                "avatar": null,
                "avatar_color": null,
                "bot": false,
                "system": false,
                "flags": 0
            },
            "nick": null,
            "avatar": null,
            "roles": roles,
            "joined_at": "2026-10-02T18:04:11.000Z",
            "mute": false,
            "deaf": false,
            "communication_disabled_until": null
        })
    };
    let role = |id: Snowflake, position: i32, permissions: Permissions| {
        json!({
            "id": id.0.to_string(),
            "name": format!("role-{}", id.0 % 1000),
            "color": 0,
            "position": position,
            "hoist_position": null,
            "permissions": permissions.bits().to_string(),
            "hoist": false,
            "mentionable": false,
            "icon": null,
            "unicode_emoji": null
        })
    };
    let my_roles = if owner {
        Vec::new()
    } else {
        vec![MY_ROLE.0.to_string()]
    };
    serde_json::from_value(json!({
        "id": GUILD.0.to_string(),
        "properties": guild,
        "roles": [
            role(GUILD, 0, Permissions::empty()),
            role(MY_ROLE, 1, permissions.unwrap_or_else(Permissions::empty)),
        ],
        "members": [member(ME, my_roles), member(OWNER, Vec::new())],
        "channels": [
            channel(C_CATEGORY, 4, "Text", 0, None),
            channel(C_TEXT, 0, "general", 1, None),
            channel(C_VOICE, 2, "Lounge", 2, Some(C_CATEGORY)),
        ],
        "member_count": 12
    }))
    .expect("guild snapshot")
}

fn app_with(permissions: Option<Permissions>) -> App {
    let mut app = ready_app();
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        snapshot(permissions),
    ))));
    app
}

fn owner_app() -> App {
    app_with(None)
}

fn admin(app: &mut App, action: AdminAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Admin(action)))
}

fn open(app: &mut App, tab: GuildTab) -> Vec<Effect> {
    admin(
        app,
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(tab),
        },
    )
}

fn dispatch(app: &mut App, fixture: &str) -> Vec<Effect> {
    let value: Value = serde_json::from_str(fixture).expect("fixture");
    let t = value["t"].as_str().expect("dispatch name").to_owned();
    let event = GatewayEvent::from_dispatch(&t, value["d"].clone()).expect("dispatch");
    app.apply(CoreEvent::Gateway(event))
}

fn requests(effects: &[Effect]) -> Vec<(EffectId, ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req.clone())),
            _ => None,
        })
        .collect()
}

/// The one request of `effects`.
fn one_request(effects: &[Effect]) -> (EffectId, ApiRequest) {
    let mut all = requests(effects);
    assert_eq!(all.len(), 1, "one request in {effects:?}");
    all.remove(0)
}

fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

fn fail(app: &mut App, id: EffectId) {
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 500,
            code: None,
            message: String::new(),
        },
    });
}

fn bans_fixture() -> Vec<GuildBan> {
    GuildBan::list_from_value(serde_json::from_str(BANS).expect("bans fixture"))
}

fn bans_answer(app: &mut App, bans: Vec<GuildBan>) -> Vec<Effect> {
    app.apply(CoreEvent::Api(ApiResult::Bans {
        guild_id: GUILD,
        bans,
    }))
}

/// The Bans tab open with `bans.json` loaded.
fn bans_loaded() -> App {
    let mut app = owner_app();
    open(&mut app, GuildTab::Bans);
    bans_answer(&mut app, bans_fixture());
    app
}

fn bans_model(app: &App) -> BansModel {
    bans::model(app).expect("bans model")
}

fn ban_rows(app: &App) -> Vec<Snowflake> {
    match bans_model(app).state {
        ListState::Rows(rows) => rows.iter().map(|row| row.user.id).collect(),
        other => panic!("no rows: {other:?}"),
    }
}

fn search(app: &mut App, query: &str) -> Vec<Snowflake> {
    admin(
        app,
        AdminAction::Bans(BanListAction::Search(query.to_owned())),
    );
    ban_rows(app)
}

/// An invite like `invite_metadata.json`, with its own code, channel, expiry and uses.
fn invite(
    code: &str,
    channel: Snowflake,
    expires: Option<&str>,
    uses: u32,
    max: u32,
) -> InviteMetadata {
    let mut value: Value = serde_json::from_str(INVITE).expect("invite fixture");
    value["code"] = json!(code);
    value["channel"]["id"] = json!(channel.0.to_string());
    value["expires_at"] = json!(expires);
    value["uses"] = json!(uses);
    value["max_uses"] = json!(max);
    serde_json::from_value(value).expect("invite")
}

fn guild_invites(app: &mut App, invites: Vec<InviteMetadata>) -> Vec<Effect> {
    app.apply(CoreEvent::Api(ApiResult::GuildInvites {
        guild_id: GUILD,
        invites,
    }))
}

fn invites_model(app: &App, scope: InviteScope) -> InviteListModel {
    invites::list_model(app, scope).expect("invites model")
}

fn invite_codes(app: &App, scope: InviteScope) -> Vec<String> {
    match invites_model(app, scope).state {
        ListState::Rows(rows) => rows.into_iter().map(|row| row.code).collect(),
        other => panic!("no rows: {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------
// Bans

#[test]
fn bans_fetch_on_open_and_states() {
    let mut app = owner_app();
    let effects = open(&mut app, GuildTab::Bans);
    let (id, request) = one_request(&effects);
    assert!(matches!(request, ApiRequest::FetchBans { guild_id } if guild_id == GUILD));
    let model = bans_model(&app);
    assert_eq!(model.state, ListState::Loading);
    assert_eq!(model.title, bans::BANNED_USERS);
    assert_eq!(model.subtitle, bans::BANS_SUBTITLE);

    // Nothing else is asked while the tab stays open.
    assert!(requests(&admin(&mut app, AdminAction::DismissError)).is_empty());

    // The answer lists every ban, in the server's order.
    bans_answer(&mut app, bans_fixture());
    assert_eq!(ban_rows(&app), vec![SPAMMER, HOTHEAD]);
    let model = bans_model(&app);
    assert_eq!(model.empty_text, None);
    let ListState::Rows(rows) = model.state else {
        panic!("rows")
    };
    assert_eq!(rows[0].name, "spammer");
    assert_eq!(rows[0].tag, "spammer#1337");
    assert_eq!(rows[0].reason.as_deref(), Some("Posting scam links"));
    assert_eq!(rows[0].expires, None);
    assert_eq!(rows[1].name, "Hot Head");
    assert_eq!(rows[1].expires, Some(at("2026-11-16T10:00:00.000Z")));

    // Another tab, then back: the original fetches again on every mount.
    open(&mut app, GuildTab::Overview);
    assert!(bans::model(&app).is_none());
    let effects = admin(
        &mut app,
        AdminAction::SelectTab(SettingsTabRef::Guild(GuildTab::Bans)),
    );
    let (id_again, _) = one_request(&effects);
    assert_ne!(id, id_again);
    assert_eq!(bans_model(&app).state, ListState::Loading);

    // A failure shows the original's error and an empty list.
    fail(&mut app, id_again);
    assert_eq!(
        bans_model(&app).state,
        ListState::Failed(Notice {
            title: Some(bans::COULDNT_LOAD_BANS),
            description: bans::TRY_AGAIN_IN_A_MOMENT,
        })
    );

    // No bans at all: the original's empty slate.
    let mut app = owner_app();
    open(&mut app, GuildTab::Bans);
    bans_answer(&mut app, Vec::new());
    let model = bans_model(&app);
    assert_eq!(model.state, ListState::Rows(Vec::new()));
    assert_eq!(
        model.empty_text,
        Some(Notice {
            title: Some(bans::NO_BANNED_USERS),
            description: bans::NO_BANNED_USERS_TEXT,
        })
    );

    // Without BAN_MEMBERS the tab does not open and nothing is fetched.
    let mut app = app_with(Some(Permissions::MANAGE_GUILD));
    let effects = open(&mut app, GuildTab::Bans);
    assert!(requests(&effects).is_empty());
    assert!(bans::model(&app).is_none());

    // With BAN_MEMBERS only, it does.
    let mut app = app_with(Some(Permissions::BAN_MEMBERS));
    let (_, request) = one_request(&open(&mut app, GuildTab::Bans));
    assert!(matches!(request, ApiRequest::FetchBans { .. }));
}

#[test]
fn ban_search_fields() {
    let mut app = bans_loaded();
    // Display name, username, tag and reason (`GuildBansTab.tsx` match-sorter keys).
    assert_eq!(search(&mut app, "hot head"), vec![HOTHEAD]);
    assert_eq!(search(&mut app, "hothead"), vec![HOTHEAD]);
    assert_eq!(search(&mut app, "#0007"), vec![HOTHEAD]);
    assert_eq!(search(&mut app, "1337"), vec![SPAMMER]);
    assert_eq!(search(&mut app, "scam"), vec![SPAMMER]);
    // Case does not matter.
    assert_eq!(search(&mut app, "SPAM"), vec![SPAMMER]);
    // Equal ranks keep the better key first: "o" is inside "Hot Head" (the display name,
    // first key) and inside "Posting scam links" (the reason, last key).
    assert_eq!(search(&mut app, "o"), vec![HOTHEAD, SPAMMER]);
    // Only the users with a field that matches.
    assert_eq!(search(&mut app, "s"), vec![SPAMMER]);
    // In-order letters (match-sorter's `MATCHES`): h…t…d.
    assert_eq!(search(&mut app, "htd"), vec![HOTHEAD]);
    assert_eq!(bans_model(&app).search, "htd");

    // Nothing matches: the search notice, not the empty slate.
    assert!(search(&mut app, "zzz").is_empty());
    assert_eq!(
        bans_model(&app).empty_text,
        Some(Notice {
            title: None,
            description: bans::NO_BANS_MATCH,
        })
    );

    // An empty query keeps the server's order.
    assert_eq!(search(&mut app, ""), vec![SPAMMER, HOTHEAD]);

    // The search starts empty when the tab opens again.
    search(&mut app, "scam");
    open(&mut app, GuildTab::Overview);
    open(&mut app, GuildTab::Bans);
    bans_answer(&mut app, bans_fixture());
    assert_eq!(bans_model(&app).search, "");
    assert_eq!(ban_rows(&app), vec![SPAMMER, HOTHEAD]);
}

#[test]
fn ban_details_model() {
    let mut app = bans_loaded();
    let menu = bans::row_menu(&app, SPAMMER);
    let rows: Vec<(String, bool)> = menu
        .flatten()
        .into_iter()
        .filter_map(|row| match row {
            MenuRow::Item(item) => Some((item.label.clone(), item.danger)),
            MenuRow::Separator => None,
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            (bans::VIEW_DETAILS.to_owned(), false),
            (bans::REVOKE_BAN.to_owned(), true)
        ]
    );
    assert_eq!(menu.groups.len(), 2, "two groups, as the original");
    assert_eq!(menu.groups[0][0].id, MenuItemId::VIEW_BAN_DETAILS);
    assert_eq!(menu.groups[1][0].id, MenuItemId::REVOKE_BAN);
    let MenuItemKind::Action(UserAction::Admin(AdminAction::Bans(BanListAction::Details(user)))) =
        &menu.groups[0][0].kind
    else {
        panic!("view details row")
    };
    assert_eq!(*user, SPAMMER);
    assert!(matches!(
        &menu.groups[1][0].kind,
        MenuItemKind::Action(UserAction::Admin(AdminAction::Bans(BanListAction::Revoke {
            user_id,
            confirmed: false
        }))) if *user_id == SPAMMER
    ));
    // No menu for a user who is not in the list.
    assert!(bans::row_menu(&app, ME).is_empty());

    admin(&mut app, AdminAction::Bans(BanListAction::Details(SPAMMER)));
    assert_eq!(
        app.admin.moderation,
        Some(ModerationModal::BanDetails {
            guild_id: GUILD,
            user_id: SPAMMER
        })
    );
    let details: BanDetailsModel = bans::details_model(&app).expect("details");
    assert_eq!(details.title, bans::BAN_DETAILS);
    assert_eq!(details.name, "spammer");
    assert_eq!(details.tag, "spammer#1337");
    assert_eq!(details.reason.as_deref(), Some("Posting scam links"));
    assert_eq!(details.banned_on, "Nov 14, 2026");
    assert_eq!(details.expires, None);
    assert_eq!(details.banned_by.as_deref(), Some("Charlie"));
    assert!(details.can_revoke);
    // The day is the system's (#1001): ten hours west of UTC, 09:30 UTC is still the 13th.
    app.apply(CoreEvent::SystemUtcOffset { minutes: -600 });
    let details = bans::details_model(&app).expect("details");
    assert_eq!(details.banned_on, "Nov 13, 2026");
    app.apply(CoreEvent::SystemUtcOffset { minutes: 0 });

    admin(&mut app, AdminAction::CloseModal);
    assert_eq!(app.admin.moderation, None);
    assert!(bans::details_model(&app).is_none());

    // No reason, an expiry, a moderator the client does not know.
    let mut list = bans_fixture();
    list[1].moderator_id = Snowflake(42);
    bans_answer(&mut app, list);
    admin(&mut app, AdminAction::Bans(BanListAction::Details(HOTHEAD)));
    let details = bans::details_model(&app).expect("details");
    assert_eq!(details.reason, None);
    assert_eq!(details.expires.as_deref(), Some("Nov 16, 2026"));
    assert_eq!(details.banned_by, None);

    // Details of a user who is not banned open nothing.
    admin(&mut app, AdminAction::CloseModal);
    admin(&mut app, AdminAction::Bans(BanListAction::Details(ME)));
    assert_eq!(app.admin.moderation, None);
}

#[test]
fn revoke_ban_confirms_then_unbans() {
    let mut app = bans_loaded();
    let effects = admin(
        &mut app,
        AdminAction::Bans(BanListAction::Revoke {
            user_id: SPAMMER,
            confirmed: false,
        }),
    );
    assert!(requests(&effects).is_empty());
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::RevokeBan {
            guild_id: GUILD,
            user_id: SPAMMER
        })
    );
    assert_eq!(
        bans::revoke_confirm_text(&app, SPAMMER).as_deref(),
        Some(
            "Are you sure you want to revoke the ban for spammer? They will be able to rejoin the community."
        )
    );

    let effects = admin(
        &mut app,
        AdminAction::Bans(BanListAction::Revoke {
            user_id: SPAMMER,
            confirmed: true,
        }),
    );
    assert_eq!(app.chat.confirm, None);
    let (_, request) = one_request(&effects);
    assert!(matches!(
        request,
        ApiRequest::UnbanMember { guild_id, user_id } if guild_id == GUILD && user_id == SPAMMER
    ));

    // The answer: the original's toast, and the list is fetched again.
    let effects = app.apply(CoreEvent::Api(ApiResult::MemberUnbanned {
        guild_id: GUILD,
        user_id: SPAMMER,
    }));
    assert_eq!(app.admin.toast.as_deref(), Some("Revoked ban for spammer"));
    let (_, request) = one_request(&effects);
    assert!(matches!(request, ApiRequest::FetchBans { guild_id } if guild_id == GUILD));

    // From the details modal: the confirm opens and the details close.
    let mut app = bans_loaded();
    admin(&mut app, AdminAction::Bans(BanListAction::Details(HOTHEAD)));
    admin(
        &mut app,
        AdminAction::Bans(BanListAction::Revoke {
            user_id: HOTHEAD,
            confirmed: false,
        }),
    );
    assert_eq!(app.admin.moderation, None);
    assert!(
        matches!(app.chat.confirm, Some(Confirm::RevokeBan { user_id, .. }) if user_id == HOTHEAD)
    );

    // A refusal: the original's error, the row stays.
    let effects = admin(
        &mut app,
        AdminAction::Bans(BanListAction::Revoke {
            user_id: HOTHEAD,
            confirmed: true,
        }),
    );
    let (id, _) = one_request(&effects);
    fail(&mut app, id);
    assert_eq!(
        app.admin.error.as_deref(),
        Some("Couldn't revoke ban. Try again in a moment.")
    );
    assert_eq!(ban_rows(&app), vec![SPAMMER, HOTHEAD]);

    // A user who is not in the list cannot be revoked from here.
    let effects = admin(
        &mut app,
        AdminAction::Bans(BanListAction::Revoke {
            user_id: ME,
            confirmed: true,
        }),
    );
    assert!(requests(&effects).is_empty());
}

#[test]
fn ban_events_update_list() {
    let mut app = bans_loaded();
    // A ban made elsewhere: the list is fetched again (the event carries only the id).
    let effects = dispatch(&mut app, BAN_ADD);
    let (_, request) = one_request(&effects);
    assert!(matches!(request, ApiRequest::FetchBans { guild_id } if guild_id == GUILD));
    // The rows stay on screen while it loads.
    assert_eq!(ban_rows(&app), vec![SPAMMER, HOTHEAD]);

    // A revoked ban leaves the list at once.
    dispatch(&mut app, BAN_REMOVE);
    assert_eq!(ban_rows(&app), vec![HOTHEAD]);

    // Events of another guild change nothing.
    let mut app = bans_loaded();
    let other = |name: &str| {
        GatewayEvent::from_dispatch(
            name,
            json!({"guild_id": OTHER_GUILD.0.to_string(), "user": {"id": HOTHEAD.0.to_string()}}),
        )
        .expect("dispatch")
    };
    assert!(requests(&app.apply(CoreEvent::Gateway(other("GUILD_BAN_ADD")))).is_empty());
    app.apply(CoreEvent::Gateway(other("GUILD_BAN_REMOVE")));
    assert_eq!(ban_rows(&app), vec![SPAMMER, HOTHEAD]);

    // With the tab closed, nothing is fetched.
    let mut app = owner_app();
    assert!(requests(&dispatch(&mut app, BAN_ADD)).is_empty());
}

// ---------------------------------------------------------------------------------------
// Invites

#[test]
fn guild_and_channel_invite_lists() {
    // Community: GET /guilds/{id}/invites when the tab opens.
    let mut app = owner_app();
    let (_, request) = one_request(&open(&mut app, GuildTab::Invites));
    assert!(matches!(request, ApiRequest::FetchGuildInvites { guild_id } if guild_id == GUILD));
    let model = invites_model(&app, InviteScope::Guild);
    assert_eq!(model.state, ListState::Loading);
    assert_eq!(model.subtitle, invites::GUILD_INVITES_SUBTITLE);
    assert!(model.paused, "the guild has INVITES_DISABLED");
    assert!(model.can_pause);
    assert!(
        !model.can_create,
        "invites are not made from the community tab"
    );
    assert!(invites::list_model(&app, InviteScope::Channel).is_none());

    guild_invites(
        &mut app,
        vec![
            invite("aaaa", C_TEXT, None, 3, 10),
            invite("bbbb", C_VOICE, Some("2026-11-21T09:30:00.000Z"), 1_234, 0),
        ],
    );
    let model = invites_model(&app, InviteScope::Guild);
    assert_eq!(model.empty_text, None);
    let ListState::Rows(rows) = model.state else {
        panic!("rows")
    };
    assert_eq!(rows.len(), 2);
    let first = &rows[0];
    assert_eq!(first.code, "aaaa");
    assert_eq!(first.inviter_name, "Charlie");
    let endpoints = app.session.endpoints.as_ref().expect("endpoints");
    assert_eq!(
        first.link.as_deref(),
        Some(flaxative_core::invites::invite_url(endpoints, "aaaa").as_str())
    );
    let cell = first.channel.as_ref().expect("channel column");
    assert_eq!(cell.name, "general");
    assert_eq!(cell.category.as_deref(), Some(invites::NO_CATEGORY));
    let cell = rows[1].channel.as_ref().expect("channel column");
    assert_eq!(cell.name, "Lounge");
    assert_eq!(cell.category.as_deref(), Some("Text"));

    // A failure: the slate with "Try again", which fetches again.
    let mut app = owner_app();
    let (id, _) = one_request(&open(&mut app, GuildTab::Invites));
    fail(&mut app, id);
    assert_eq!(
        invites_model(&app, InviteScope::Guild).state,
        ListState::Failed(Notice {
            title: Some(invites::FAILED_TO_LOAD_INVITES),
            description: invites::GUILD_LOAD_FAILED_TEXT,
        })
    );
    let (_, request) = one_request(&admin(
        &mut app,
        AdminAction::Invites(InviteListAction::Retry),
    ));
    assert!(matches!(request, ApiRequest::FetchGuildInvites { .. }));
    assert_eq!(
        invites_model(&app, InviteScope::Guild).state,
        ListState::Loading
    );

    // No invites: the community's empty slate.
    guild_invites(&mut app, Vec::new());
    assert_eq!(
        invites_model(&app, InviteScope::Guild).empty_text,
        Some(Notice {
            title: Some(invites::NO_INVITE_LINKS),
            description: invites::GUILD_NO_INVITES_TEXT,
        })
    );

    // Channel: GET /channels/{id}/invites when its Invites tab is open (Server
    // administration 16 opens the screen; here it is set up directly).
    let mut app = owner_app();
    app.admin.channel_settings = Some(ChannelSettings::new(C_TEXT, ChannelTab::Invites));
    let (_, request) = one_request(&admin(&mut app, AdminAction::DismissError));
    assert!(
        matches!(request, ApiRequest::FetchChannelInvites { channel_id } if channel_id == C_TEXT)
    );
    let model = invites_model(&app, InviteScope::Channel);
    assert_eq!(model.state, ListState::Loading);
    assert_eq!(model.subtitle, invites::CHANNEL_INVITES_SUBTITLE);
    assert_eq!(model.channel_id, Some(C_TEXT));
    assert!(model.can_create);
    assert!(model.can_pause);
    app.apply(CoreEvent::Api(ApiResult::ChannelInvites {
        channel_id: C_TEXT,
        invites: vec![invite("cccc", C_TEXT, None, 0, 0)],
    }));
    let ListState::Rows(rows) = invites_model(&app, InviteScope::Channel).state else {
        panic!("rows")
    };
    assert_eq!(rows.len(), 1);
    assert!(
        rows[0].channel.is_none(),
        "no channel column in a channel's tab"
    );

    // A channel tab's failure and empty texts are its own.
    let mut app = owner_app();
    app.admin.channel_settings = Some(ChannelSettings::new(C_TEXT, ChannelTab::Invites));
    let (id, _) = one_request(&admin(&mut app, AdminAction::DismissError));
    fail(&mut app, id);
    assert_eq!(
        invites_model(&app, InviteScope::Channel).state,
        ListState::Failed(Notice {
            title: Some(invites::FAILED_TO_LOAD_INVITES),
            description: invites::CHANNEL_LOAD_FAILED_TEXT,
        })
    );
    admin(&mut app, AdminAction::Invites(InviteListAction::Retry));
    app.apply(CoreEvent::Api(ApiResult::ChannelInvites {
        channel_id: C_TEXT,
        invites: Vec::new(),
    }));
    assert_eq!(
        invites_model(&app, InviteScope::Channel).empty_text,
        Some(Notice {
            title: Some(invites::NO_INVITE_LINKS),
            description: invites::CHANNEL_NO_INVITES_TEXT,
        })
    );

    // Without MANAGE_GUILD the pause switch is not shown in a channel's tab.
    let mut app = app_with(Some(
        Permissions::MANAGE_CHANNELS | Permissions::CREATE_INSTANT_INVITE,
    ));
    app.admin.channel_settings = Some(ChannelSettings::new(C_TEXT, ChannelTab::Invites));
    admin(&mut app, AdminAction::DismissError);
    assert!(!invites_model(&app, InviteScope::Channel).can_pause);
}

#[test]
fn uses_and_expiry_columns() {
    let mut app = owner_app();
    open(&mut app, GuildTab::Invites);
    guild_invites(
        &mut app,
        vec![
            invite("limited", C_TEXT, Some("2026-11-21T09:30:05.000Z"), 3, 10),
            invite("open", C_TEXT, Some("2026-11-15T13:02:03.000Z"), 1_234, 0),
            invite("never", C_TEXT, None, 0, 0),
        ],
    );
    let model = invites_model(&app, InviteScope::Guild);
    assert_eq!(model.date_column, DateColumn::Expires);
    let ListState::Rows(rows) = model.state else {
        panic!("rows")
    };
    // Uses: "uses / max" with a limit, else the count (`formatNumber`).
    assert_eq!(rows[0].uses_text, "3 / 10");
    assert_eq!(rows[1].uses_text, "1,234");
    assert_eq!(rows[2].uses_text, "0");
    assert_eq!((rows[0].uses, rows[0].max_uses), (3, 10));
    // Expires: the countdown `DD:HH:MM:SS` with days, `HH:MM:SS` without, "Never".
    let countdown = rows[0].expires.as_ref().expect("countdown");
    assert_eq!(countdown.text, "05:21:30:05");
    assert!(countdown.monospace);
    assert_eq!(rows[0].date_text, "05:21:30:05");
    assert!(rows[0].date_monospace);
    assert_eq!(rows[1].date_text, "01:02:03");
    assert_eq!(rows[2].expires, None);
    assert_eq!(rows[2].date_text, invites::NEVER);
    assert!(!rows[2].date_monospace);

    // The clock moves: the countdown follows it.
    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-15T13:02:00.000Z")));
    let ListState::Rows(rows) = invites_model(&app, InviteScope::Guild).state else {
        panic!("rows")
    };
    assert_eq!(rows[1].date_text, "00:00:03");

    // An invite that has run out is dropped (`Invites.filterAlive`), on the next tick or
    // when an answer brings it.
    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-15T13:02:03.000Z")));
    guild_invites(
        &mut app,
        vec![
            invite("limited", C_TEXT, Some("2026-11-21T09:30:05.000Z"), 3, 10),
            invite("open", C_TEXT, Some("2026-11-15T13:02:03.000Z"), 1_234, 0),
            invite("never", C_TEXT, None, 0, 0),
        ],
    );
    assert_eq!(
        invite_codes(&app, InviteScope::Guild),
        vec!["limited", "never"]
    );
}

#[test]
fn date_toggle() {
    let mut app = owner_app();
    open(&mut app, GuildTab::Invites);
    guild_invites(
        &mut app,
        vec![
            // Created 2026-11-14T09:30: 1 day and 2½ hours before NOW.
            invite("aaaa", C_TEXT, None, 0, 0),
        ],
    );
    assert_eq!(
        invites_model(&app, InviteScope::Guild).date_column,
        DateColumn::Expires
    );
    admin(
        &mut app,
        AdminAction::Invites(InviteListAction::ShowCreatedDate(true)),
    );
    let model = invites_model(&app, InviteScope::Guild);
    assert_eq!(model.date_column, DateColumn::Created);
    let ListState::Rows(rows) = model.state else {
        panic!("rows")
    };
    // `formatShortRelativeTime`: the age in its largest whole unit.
    assert_eq!(rows[0].date_text, "1d");
    assert!(!rows[0].date_monospace);
    assert_eq!(rows[0].created, at("2026-11-14T09:30:00.000Z"));
    assert_eq!(invites::short_relative_time(at(NOW), at(NOW)), "now");
    assert_eq!(
        invites::short_relative_time(at("2026-11-15T11:58:30.000Z"), at(NOW)),
        "1m"
    );
    assert_eq!(
        invites::short_relative_time(at("2026-11-15T09:00:00.000Z"), at(NOW)),
        "3h"
    );
    assert_eq!(
        invites::short_relative_time(at("2026-11-01T12:00:00.000Z"), at(NOW)),
        "2w"
    );
    assert_eq!(
        invites::short_relative_time(at("2026-08-15T12:00:00.000Z"), at(NOW)),
        "3mo"
    );
    assert_eq!(
        invites::short_relative_time(at("2024-11-15T12:00:00.000Z"), at(NOW)),
        "2y"
    );

    admin(
        &mut app,
        AdminAction::Invites(InviteListAction::ShowCreatedDate(false)),
    );
    assert_eq!(
        invites_model(&app, InviteScope::Guild).date_column,
        DateColumn::Expires
    );

    // The toggle starts unchecked each time the tab opens.
    admin(
        &mut app,
        AdminAction::Invites(InviteListAction::ShowCreatedDate(true)),
    );
    open(&mut app, GuildTab::Overview);
    open(&mut app, GuildTab::Invites);
    assert_eq!(
        invites_model(&app, InviteScope::Guild).date_column,
        DateColumn::Expires
    );
}

#[test]
fn revoke_invite_confirms() {
    let mut app = owner_app();
    open(&mut app, GuildTab::Invites);
    guild_invites(&mut app, vec![invite(CODE, C_TEXT, None, 0, 0)]);

    let effects = admin(
        &mut app,
        AdminAction::Invites(InviteListAction::Revoke {
            code: CODE.to_owned(),
            confirmed: false,
        }),
    );
    assert!(requests(&effects).is_empty());
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::RevokeInvite {
            code: CODE.to_owned()
        })
    );

    let effects = admin(
        &mut app,
        AdminAction::Invites(InviteListAction::Revoke {
            code: CODE.to_owned(),
            confirmed: true,
        }),
    );
    assert_eq!(app.chat.confirm, None);
    let (id, request) = one_request(&effects);
    assert!(matches!(request, ApiRequest::DeleteInvite { ref code } if code == CODE));

    // A refusal: the original's error; the invite stays.
    fail(&mut app, id);
    assert_eq!(
        app.admin.error.as_deref(),
        Some("Couldn't revoke invite. The link may still work. Try again in a moment.")
    );
    assert_eq!(invite_codes(&app, InviteScope::Guild), vec![CODE]);

    // The answer drops it.
    admin(
        &mut app,
        AdminAction::Invites(InviteListAction::Revoke {
            code: CODE.to_owned(),
            confirmed: true,
        }),
    );
    app.apply(CoreEvent::Api(ApiResult::InviteDeleted {
        code: CODE.to_owned(),
    }));
    assert!(invite_codes(&app, InviteScope::Guild).is_empty());

    // A code that is not listed is not revoked from here.
    let effects = admin(
        &mut app,
        AdminAction::Invites(InviteListAction::Revoke {
            code: "nope".to_owned(),
            confirmed: true,
        }),
    );
    assert!(requests(&effects).is_empty());

    // Copy: the invite link to the clipboard and the original's toast.
    let mut app = owner_app();
    open(&mut app, GuildTab::Invites);
    guild_invites(&mut app, vec![invite(CODE, C_TEXT, None, 0, 0)]);
    let effects = admin(
        &mut app,
        AdminAction::Invites(InviteListAction::Copy {
            code: CODE.to_owned(),
        }),
    );
    let endpoints = app.session.endpoints.as_ref().expect("endpoints");
    let link = flaxative_core::invites::invite_url(endpoints, CODE);
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Clipboard(ClipboardWrite::Text(text)) if *text == link)),
        "{effects:?}"
    );
    assert_eq!(
        app.admin.toast.as_deref(),
        Some(invites::COPIED_TO_CLIPBOARD)
    );
}

#[test]
fn invite_events_update_list() {
    let mut app = owner_app();
    open(&mut app, GuildTab::Invites);
    guild_invites(&mut app, vec![invite("aaaa", C_TEXT, None, 0, 0)]);
    // INVITE_CREATE adds it (`Invites.handleInviteCreate`), once.
    dispatch(&mut app, INVITE_CREATE);
    assert_eq!(invite_codes(&app, InviteScope::Guild), vec!["aaaa", CODE]);
    dispatch(&mut app, INVITE_CREATE);
    assert_eq!(invite_codes(&app, InviteScope::Guild), vec!["aaaa", CODE]);
    // INVITE_DELETE drops it.
    dispatch(&mut app, INVITE_DELETE);
    assert_eq!(invite_codes(&app, InviteScope::Guild), vec!["aaaa"]);

    // A channel's list takes only its own channel's invites.
    let mut app = owner_app();
    app.admin.channel_settings = Some(ChannelSettings::new(C_VOICE, ChannelTab::Invites));
    admin(&mut app, AdminAction::DismissError);
    app.apply(CoreEvent::Api(ApiResult::ChannelInvites {
        channel_id: C_VOICE,
        invites: Vec::new(),
    }));
    dispatch(&mut app, INVITE_CREATE);
    assert!(invite_codes(&app, InviteScope::Channel).is_empty());
    // One made in this channel (by the invite modal) is listed.
    app.apply(CoreEvent::Api(ApiResult::InviteCreated {
        channel_id: C_VOICE,
        invite: Box::new(invite("vvvv", C_VOICE, None, 0, 0)),
    }));
    assert_eq!(invite_codes(&app, InviteScope::Channel), vec!["vvvv"]);

    // Another guild's invite does not reach the community list.
    let mut app = owner_app();
    open(&mut app, GuildTab::Invites);
    guild_invites(&mut app, Vec::new());
    let mut value = frame(INVITE_CREATE);
    value["guild"]["id"] = json!(OTHER_GUILD.0.to_string());
    let event = GatewayEvent::from_dispatch("INVITE_CREATE", value).expect("dispatch");
    app.apply(CoreEvent::Gateway(event));
    assert!(invite_codes(&app, InviteScope::Guild).is_empty());
}

#[test]
fn countdown_ticks_only_while_open() {
    let mut app = owner_app();
    open(&mut app, GuildTab::Invites);
    // Only invites that never expire: no tick.
    let effects = guild_invites(&mut app, vec![invite("never", C_TEXT, None, 0, 0)]);
    assert!(timers(&effects).is_empty());

    // An expiring invite arrives: a tick every second.
    let effects = dispatch(&mut app, INVITE_CREATE);
    let ticks = timers(&effects);
    assert_eq!(ticks.len(), 1, "{effects:?}");
    assert_eq!(ticks[0].1, Duration::from_secs(1));
    // Not twice while one is pending.
    assert!(timers(&admin(&mut app, AdminAction::DismissError)).is_empty());

    let effects = app.apply(CoreEvent::Timer(ticks[0].0));
    let next = timers(&effects);
    assert_eq!(next.len(), 1);

    // The invite runs out: the tick drops it, and with nothing left to count, stops.
    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-21T09:30:00.000Z")));
    let effects = app.apply(CoreEvent::Timer(next[0].0));
    assert_eq!(invite_codes(&app, InviteScope::Guild), vec!["never"]);
    assert!(timers(&effects).is_empty());

    // Closed while counting: the pending tick ends the ticking.
    let mut app = owner_app();
    open(&mut app, GuildTab::Invites);
    let effects = guild_invites(
        &mut app,
        vec![invite(
            "soon",
            C_TEXT,
            Some("2026-11-21T09:30:00.000Z"),
            0,
            0,
        )],
    );
    let ticks = timers(&effects);
    assert_eq!(ticks.len(), 1);
    admin(&mut app, AdminAction::CloseSettings);
    assert!(app.admin.guild_settings.is_none());
    let effects = app.apply(CoreEvent::Timer(ticks[0].0));
    assert!(timers(&effects).is_empty());

    // Someone else's timer is not ours.
    let mut app = owner_app();
    open(&mut app, GuildTab::Invites);
    guild_invites(
        &mut app,
        vec![invite(
            "soon",
            C_TEXT,
            Some("2026-11-21T09:30:00.000Z"),
            0,
            0,
        )],
    );
    assert!(timers(&app.apply(CoreEvent::Timer(TimerId(9_999_999)))).is_empty());
}

#[test]
fn create_invite_opens_existing_modal() {
    let mut app = owner_app();
    app.admin.channel_settings = Some(ChannelSettings::new(C_TEXT, ChannelTab::Invites));
    admin(&mut app, AdminAction::DismissError);
    let model = invites_model(&app, InviteScope::Channel);
    assert!(model.can_create);
    // "Create invite" is the invite modal Daily use built (`InviteModal.tsx`).
    app.apply(CoreEvent::User(UserAction::Invite(InviteAction::Create {
        channel_id: C_TEXT,
    })));
    let create = app.invites.create.as_ref().expect("invite modal open");
    assert_eq!(create.channel_id, C_TEXT);

    // Without CREATE_INSTANT_INVITE it is disabled.
    let mut app = app_with(Some(Permissions::MANAGE_CHANNELS));
    app.admin.channel_settings = Some(ChannelSettings::new(C_TEXT, ChannelTab::Invites));
    admin(&mut app, AdminAction::DismissError);
    assert!(!invites_model(&app, InviteScope::Channel).can_create);
}
