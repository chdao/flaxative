//! Permission overrides: the channel Permissions tab (Server administration plan, Task 17;
//! spec §3.7, §6.2 "Overrides").
//!
//! The original: `CT/ChannelPermissionsTab.tsx` (the list, the draft, save, reset, sync),
//! `CT/channel_permissions_tab/{PermissionEditorPanel,SyncWithParentBanner,
//! OverwriteContextMenu,ChannelPermissionsSidebar}.tsx`, `DLG/shared/AddOverridePopout.tsx`
//! and `DLG/shared/AddOverrideMemberSearch.ts` (the add popout), and
//! `feat/channel/commands/ChannelCommands.ts` (`updatePermissionOverwrites`: one PATCH with
//! the whole array).

use flaxative_core::admin::channel;
use flaxative_core::admin::overwrites::{
    self, AddOverrideModel, CHANNEL_ACCESS_UPDATED, CHANNEL_SYNCED, OverwriteEditorModel,
    OverwritesModel, SyncState, UPDATE_FAILED,
};
use flaxative_core::admin::perm_spec::DisabledReason;
use flaxative_core::admin::{
    AdminAction, ChannelTab, FormAction, OverwriteAction, OverwriteTarget, SettingsTabRef, TriState,
};
use flaxative_core::menus::MenuItemKind;
use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId, TimerId,
    UserAction,
};
use fluxer_proto::models::{
    ChannelUpdateRequest, MemberSearchRequest, MemberSearchResponse, PermissionOverwrite,
};
use fluxer_proto::{
    Channel, GatewayEvent, GuildReadyData, LoginResponse, Permissions, ReadyPayload, Snowflake,
    WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The logged-in user (`ready.json`).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The test community.
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
/// Its owner when the user is not.
const OWNER: Snowflake = Snowflake(1_533_492_756_723_935_786);
/// Members with overrides in [`C_TEXT`]; Ada has the nickname "Ada L.".
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const BOB: Snowflake = Snowflake(1_554_240_000_000_000_003);
/// A member without an override, "kara".
const CARA: Snowflake = Snowflake(1_554_240_000_000_000_004);
/// A member the client has not loaded, "karl".
const CARL: Snowflake = Snowflake(1_554_240_000_000_000_005);

/// The user's role, position 1; it holds what each test gives it.
const MY_ROLE: Snowflake = Snowflake(1_533_504_967_690_694_662);
/// "Helpers", position 2.
const LOW: Snowflake = Snowflake(1_533_504_967_690_694_663);
/// "Moderators", position 3, red.
const HIGH: Snowflake = Snowflake(1_533_504_967_690_694_664);

const C_CATEGORY: Snowflake = Snowflake(1_533_700_000_000_000_004);
/// In the category: @everyone denied SEND_MESSAGES, HIGH allowed it, LOW allowed
/// EMBED_LINKS, Ada denied ADD_REACTIONS, Bob allowed ATTACH_FILES.
const C_TEXT: Snowflake = Snowflake(1_533_700_000_000_000_000);
/// In the category, with the category's overrides in another order.
const C_SYNCED: Snowflake = Snowflake(1_533_700_000_000_000_001);
/// No category, no override.
const C_PLAIN: Snowflake = Snowflake(1_533_700_000_000_000_002);
/// No category; HIGH allowed SEND_MESSAGES and CREATE_PUBLIC_THREADS.
const C_THREAD_BITS: Snowflake = Snowflake(1_533_700_000_000_000_003);

const NOW: &str = "2026-11-15T12:00:00.000Z";

fn frame(text: &str) -> Value {
    serde_json::from_str::<Value>(text).expect("fixture")["d"].clone()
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
    app.notif_settings
        .set_clock(Clock::Fixed(NOW.parse().expect("timestamp")));
    let ready: ReadyPayload = serde_json::from_value(frame(READY)).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

fn overwrite(
    id: Snowflake,
    kind: u8,
    allow: Permissions,
    deny: Permissions,
) -> PermissionOverwrite {
    PermissionOverwrite {
        id,
        kind,
        allow,
        deny,
    }
}

/// An override as the server sends it (`ChannelOverwriteResponse`: decimal strings).
fn overwrite_json(ow: &PermissionOverwrite) -> Value {
    json!({
        "id": ow.id.0.to_string(),
        "type": ow.kind,
        "allow": ow.allow.bits().to_string(),
        "deny": ow.deny.bits().to_string()
    })
}

fn category_overwrites() -> Vec<PermissionOverwrite> {
    vec![
        overwrite(GUILD, 0, Permissions::empty(), Permissions::VIEW_CHANNEL),
        overwrite(HIGH, 0, Permissions::VIEW_CHANNEL, Permissions::empty()),
    ]
}

fn text_overwrites() -> Vec<PermissionOverwrite> {
    vec![
        overwrite(BOB, 1, Permissions::ATTACH_FILES, Permissions::empty()),
        overwrite(LOW, 0, Permissions::EMBED_LINKS, Permissions::empty()),
        overwrite(GUILD, 0, Permissions::empty(), Permissions::SEND_MESSAGES),
        overwrite(HIGH, 0, Permissions::SEND_MESSAGES, Permissions::empty()),
        overwrite(ADA, 1, Permissions::empty(), Permissions::ADD_REACTIONS),
    ]
}

/// How the test community looks.
#[derive(Clone, Debug)]
struct Setup {
    /// The user owns it (and holds no role).
    owner: bool,
    /// What [`MY_ROLE`] grants when the user is not the owner.
    permissions: Permissions,
    /// Whether the guild's snapshot carries `threads`.
    threads: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            owner: true,
            permissions: Permissions::empty(),
            threads: false,
        }
    }
}

impl Setup {
    fn member(permissions: Permissions) -> Self {
        Self {
            owner: false,
            permissions,
            threads: false,
        }
    }
}

/// A channel as the server sends it (`ChannelResponse`, `S/channel/ChannelSchemas.ts`).
fn channel_json(
    id: Snowflake,
    kind: u16,
    name: &str,
    parent: Option<Snowflake>,
    overwrites: &[PermissionOverwrite],
) -> Value {
    json!({
        "id": id.0.to_string(),
        "guild_id": GUILD.0.to_string(),
        "name": name,
        "type": kind,
        "position": 0,
        "parent_id": parent.map(|id| id.0.to_string()),
        "permission_overwrites": overwrites.iter().map(overwrite_json).collect::<Vec<_>>(),
        "nsfw": false
    })
}

fn snapshot(setup: &Setup) -> GuildReadyData {
    let my_roles: Vec<String> = if setup.owner {
        Vec::new()
    } else {
        vec![MY_ROLE.0.to_string()]
    };
    let member = |id: Snowflake, username: &str, nick: Option<&str>, roles: Vec<String>| {
        json!({
            "user": {
                "id": id.0.to_string(),
                "username": username,
                "discriminator": "0000",
                "global_name": null,
                "avatar": null,
                "avatar_color": null,
                "bot": false,
                "system": false,
                "flags": 0
            },
            "nick": nick,
            "avatar": null,
            "roles": roles,
            "joined_at": "2026-10-02T18:04:11.000Z",
            "mute": false,
            "deaf": false,
            "communication_disabled_until": null
        })
    };
    let role = |id: Snowflake, name: &str, color: u32, position: i32, permissions: Permissions| {
        json!({
            "id": id.0.to_string(),
            "name": name,
            "color": color,
            "position": position,
            "hoist_position": null,
            "permissions": permissions.bits().to_string(),
            "hoist": false,
            "mentionable": false,
            "icon": null,
            "unicode_emoji": null
        })
    };
    let mut synced = category_overwrites();
    synced.reverse();
    let mut snapshot = json!({
        "id": GUILD.0.to_string(),
        "properties": {
            "id": GUILD.0.to_string(),
            "name": "Forked",
            "icon": null,
            "banner": null,
            "owner_id": if setup.owner { ME } else { OWNER }.0.to_string(),
            "system_channel_id": null,
            "system_channel_flags": 0,
            "afk_channel_id": null,
            "afk_timeout": 300,
            "features": [],
            "verification_level": 0,
            "mfa_level": 0,
            "explicit_content_filter": 0,
            "default_message_notifications": 0
        },
        "roles": [
            role(GUILD, "@everyone", 0, 0, Permissions::VIEW_CHANNEL),
            role(MY_ROLE, "Staff", 0, 1, setup.permissions),
            role(LOW, "Helpers", 0x00ff00, 2, Permissions::empty()),
            role(HIGH, "Moderators", 0xff0000, 3, Permissions::empty()),
        ],
        "members": [
            member(ME, "charlie", None, my_roles),
            member(OWNER, "owner", None, Vec::new()),
            member(ADA, "ada", Some("Ada L."), Vec::new()),
            member(BOB, "bob", None, Vec::new()),
            member(CARA, "kara", None, Vec::new()),
        ],
        "channels": [
            channel_json(C_CATEGORY, 4, "Text", None, &category_overwrites()),
            channel_json(C_TEXT, 0, "general", Some(C_CATEGORY), &text_overwrites()),
            channel_json(C_SYNCED, 0, "rules", Some(C_CATEGORY), &synced),
            channel_json(C_PLAIN, 0, "random", None, &[]),
            channel_json(
                C_THREAD_BITS,
                0,
                "threads",
                None,
                &[overwrite(
                    HIGH,
                    0,
                    Permissions::SEND_MESSAGES | Permissions::CREATE_PUBLIC_THREADS,
                    Permissions::empty(),
                )],
            ),
        ],
        "member_count": 12
    });
    if setup.threads {
        snapshot["threads"] = json!([]);
    }
    serde_json::from_value(snapshot).expect("guild snapshot")
}

fn app_with(setup: &Setup) -> App {
    let mut app = ready_app();
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        snapshot(setup),
    ))));
    app
}

fn admin(app: &mut App, action: AdminAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Admin(action)))
}

fn ow(app: &mut App, action: OverwriteAction) -> Vec<Effect> {
    admin(app, AdminAction::Overwrite(action))
}

/// Opens the channel's settings on the Permissions tab.
fn open(app: &mut App, channel_id: Snowflake) {
    admin(
        app,
        AdminAction::OpenChannelSettings {
            channel_id,
            tab: Some(ChannelTab::Permissions),
        },
    );
    assert_eq!(
        app.admin.channel_settings.as_ref().map(|s| s.tab),
        Some(ChannelTab::Permissions),
        "the Permissions tab opened"
    );
}

fn model(app: &App) -> OverwritesModel {
    overwrites::model(app).expect("the Permissions tab is open")
}

fn editor(app: &App) -> OverwriteEditorModel {
    model(app).editor.expect("an override is selected")
}

fn adding(app: &App) -> AddOverrideModel {
    model(app).adding.expect("the add popout is open")
}

fn draft(app: &App) -> Vec<PermissionOverwrite> {
    app.admin
        .channel_settings
        .as_ref()
        .expect("settings open")
        .overwrites
        .draft
        .clone()
}

fn in_draft(app: &App, id: Snowflake) -> Option<PermissionOverwrite> {
    draft(app).into_iter().find(|ow| ow.id == id)
}

fn state_of(app: &App, permission: Permissions) -> (TriState, Option<DisabledReason>) {
    editor(app)
        .groups
        .iter()
        .flat_map(|group| group.rows.iter())
        .find(|row| row.permission == permission)
        .map(|row| (row.state, row.disabled))
        .unwrap_or_else(|| panic!("{permission:?} is listed"))
}

/// The channel PATCH among `effects`.
fn one_update(effects: &[Effect]) -> (EffectId, Snowflake, ChannelUpdateRequest) {
    let all: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req:
                    ApiRequest::UpdateChannel {
                        channel_id,
                        request,
                    },
            } => Some((*id, *channel_id, (**request).clone())),
            _ => None,
        })
        .collect();
    assert_eq!(all.len(), 1, "one channel PATCH in {effects:?}");
    all.into_iter().next().expect("one")
}

fn no_request(effects: &[Effect]) -> bool {
    !effects
        .iter()
        .any(|effect| matches!(effect, Effect::Api { .. }))
}

/// The overrides sorted by id, to compare them as sets.
fn sorted(mut list: Vec<PermissionOverwrite>) -> Vec<PermissionOverwrite> {
    list.sort_by_key(|ow| ow.id);
    list
}

fn store_channel(app: &App, id: Snowflake) -> Channel {
    app.channels.by_id.get(&id).expect("channel").clone()
}

fn with_overwrites(app: &App, id: Snowflake, list: Vec<PermissionOverwrite>) -> Channel {
    let mut channel = store_channel(app, id);
    channel.permission_overwrites = list;
    channel
}

/// The server's answer to the PATCH, then the `CHANNEL_UPDATE` that follows it.
fn answer(app: &mut App, channel: &Channel) {
    app.apply(CoreEvent::Api(ApiResult::ChannelUpdated(Box::new(
        channel.clone(),
    ))));
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelUpdate(Box::new(
        channel.clone(),
    ))));
}

fn unsaved(app: &App) -> bool {
    channel::settings_model(app)
        .expect("settings model")
        .bar
        .is_some()
}

#[test]
fn list_order_roles_members_everyone() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    let model = model(&app);
    let targets: Vec<_> = model.list.iter().map(|row| row.target).collect();
    assert_eq!(
        targets,
        [
            OverwriteTarget::Role(HIGH),
            OverwriteTarget::Role(LOW),
            OverwriteTarget::Member(ADA),
            OverwriteTarget::Member(BOB),
            OverwriteTarget::Role(GUILD),
        ],
        "roles by position, then members, @everyone last"
    );
    let names: Vec<_> = model.list.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(
        names,
        ["Moderators", "Helpers", "Ada L.", "bob", "@everyone"]
    );
    let colors: Vec<_> = model.list.iter().map(|row| row.color).collect();
    assert_eq!(
        colors,
        [Some(0xff0000), Some(0x00ff00), None, None, Some(0)]
    );
    // The first row is selected when the tab opens.
    let selected: Vec<_> = model.list.iter().map(|row| row.selected).collect();
    assert_eq!(selected, [true, false, false, false, false]);
    assert!(model.can_edit);
    let editor = model.editor.expect("editor");
    assert_eq!(editor.target, OverwriteTarget::Role(HIGH));
    assert_eq!(editor.title, "Edit access for Moderators");
    assert_eq!(editor.subtitle, "Configure overrides for this role");

    // Without any override, @everyone is the whole list, neutral.
    open(&mut app, C_PLAIN);
    let model = overwrites::model(&app).expect("model");
    assert_eq!(model.list.len(), 1);
    assert_eq!(model.list[0].target, OverwriteTarget::Role(GUILD));
    assert!(model.list[0].selected);
    let editor = model.editor.expect("editor");
    assert_eq!(editor.subtitle, "Configure base access for this channel");
    assert!(!editor.can_remove);
    assert!(
        editor
            .groups
            .iter()
            .flat_map(|group| &group.rows)
            .all(|row| row.state == TriState::Neutral)
    );
    assert!(!unsaved(&app), "a synthesised @everyone is no change");
}

#[test]
fn add_starts_neutral_and_hides_present_targets() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    assert!(overwrites::model(&app).expect("model").adding.is_none());
    // "Add override" opens the popout with an empty search.
    ow(&mut app, OverwriteAction::SearchTargets(String::new()));
    let popout = adding(&app);
    assert_eq!(popout.query, "");
    let roles: Vec<_> = popout.roles.iter().map(|role| role.id).collect();
    assert_eq!(roles, [MY_ROLE], "HIGH, LOW and @everyone already have one");
    let members: Vec<_> = popout.members.iter().map(|member| member.user_id).collect();
    assert_eq!(
        members,
        [ME, CARA, OWNER],
        "cached members without an override, by name"
    );
    assert!(!popout.searching);

    // Typing filters the roles too.
    ow(&mut app, OverwriteAction::SearchTargets("sta".to_owned()));
    assert_eq!(adding(&app).roles.len(), 1);
    ow(&mut app, OverwriteAction::SearchTargets("zzz".to_owned()));
    assert!(adding(&app).roles.is_empty());

    let effects = ow(
        &mut app,
        OverwriteAction::Add(OverwriteTarget::Role(MY_ROLE)),
    );
    assert!(no_request(&effects), "nothing is sent before Save");
    assert_eq!(
        in_draft(&app, MY_ROLE),
        Some(overwrite(
            MY_ROLE,
            0,
            Permissions::empty(),
            Permissions::empty()
        ))
    );
    let model = model(&app);
    assert!(model.adding.is_none(), "picking closes the popout");
    assert_eq!(
        model.editor.as_ref().map(|editor| editor.target),
        Some(OverwriteTarget::Role(MY_ROLE)),
        "the new override is selected"
    );
    assert!(
        model
            .editor
            .expect("editor")
            .groups
            .iter()
            .flat_map(|group| &group.rows)
            .all(|row| row.state == TriState::Neutral)
    );
    assert!(unsaved(&app), "a new override is a change");

    // Added: hidden from the popout. A member override is type 1.
    ow(&mut app, OverwriteAction::SearchTargets(String::new()));
    assert!(adding(&app).roles.is_empty());
    ow(
        &mut app,
        OverwriteAction::Add(OverwriteTarget::Member(CARA)),
    );
    assert_eq!(
        in_draft(&app, CARA),
        Some(overwrite(
            CARA,
            1,
            Permissions::empty(),
            Permissions::empty()
        ))
    );
    ow(&mut app, OverwriteAction::SearchTargets(String::new()));
    assert!(!adding(&app).members.iter().any(|m| m.user_id == CARA));
    // Adding a present target again changes nothing.
    let before = draft(&app);
    ow(&mut app, OverwriteAction::Add(OverwriteTarget::Role(HIGH)));
    assert_eq!(draft(&app), before);
    // Escape closes the popout.
    admin(&mut app, AdminAction::CloseModal);
    assert!(self::model(&app).adding.is_none());
}

fn search_answer(seq: u64, users: &[(Snowflake, &str)]) -> ApiResult {
    let members: Vec<Value> = users
        .iter()
        .map(|(id, username)| {
            json!({
                "id": format!("{}:{}", GUILD.0, id.0),
                "guild_id": GUILD.0.to_string(),
                "user_id": id.0.to_string(),
                "username": username,
                "discriminator": "0000",
                "global_name": null,
                "nickname": null,
                "role_ids": [],
                "joined_at": 1_763_100_000,
                "supplemental": {
                    "join_source_type": null,
                    "source_invite_code": null,
                    "inviter_id": null
                },
                "is_bot": false
            })
        })
        .collect();
    let response: MemberSearchResponse = serde_json::from_value(json!({
        "guild_id": GUILD.0.to_string(),
        "members": members,
        "page_result_count": users.len(),
        "total_result_count": users.len(),
        "indexing": false
    }))
    .expect("member search answer");
    ApiResult::MembersFound {
        guild_id: GUILD,
        seq,
        response: Box::new(response),
    }
}

fn timer(effects: &[Effect]) -> Option<(TimerId, std::time::Duration)> {
    effects.iter().find_map(|effect| match effect {
        Effect::Schedule { id, after } => Some((*id, *after)),
        _ => None,
    })
}

fn search_request(effects: &[Effect]) -> (Snowflake, u64, MemberSearchRequest) {
    let all: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req:
                    ApiRequest::SearchMembers {
                        guild_id,
                        seq,
                        request,
                    },
                ..
            } => Some((*guild_id, *seq, (**request).clone())),
            _ => None,
        })
        .collect();
    assert_eq!(all.len(), 1, "one member search in {effects:?}");
    all.into_iter().next().expect("one")
}

#[test]
fn member_search_merges_cache_and_server() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    // The community is not fully loaded (5 of 12 members): a typed name also asks the
    // server, 300 ms after the last key.
    let effects = ow(&mut app, OverwriteAction::SearchTargets("ka".to_owned()));
    assert!(no_request(&effects), "debounced");
    let (first, after) = timer(&effects).expect("a debounce timer");
    assert_eq!(after, std::time::Duration::from_millis(300));
    let effects = ow(&mut app, OverwriteAction::SearchTargets("kar".to_owned()));
    let (second, _) = timer(&effects).expect("a new debounce timer");
    assert!(adding(&app).searching);
    let names: Vec<_> = adding(&app).members.iter().map(|m| m.user_id).collect();
    assert_eq!(names, [CARA], "the cache answers at once");
    // The first timer is stale.
    assert!(no_request(&app.apply(CoreEvent::Timer(first))));
    let effects = app.apply(CoreEvent::Timer(second));
    let (guild_id, seq, request) = search_request(&effects);
    assert_eq!(guild_id, GUILD);
    assert_eq!(request.query.as_deref(), Some("kar"));
    assert_eq!(request.limit, 25);
    assert_eq!(request.offset, 0);
    // A stale answer is dropped.
    app.apply(CoreEvent::Api(search_answer(seq + 1, &[(CARL, "karlos")])));
    assert!(adding(&app).searching);
    // The server's order ranks first; a member it found that is not cached is listed too,
    // one already overridden is not.
    app.apply(CoreEvent::Api(search_answer(
        seq,
        &[(CARL, "karl"), (CARA, "kara"), (ADA, "ada")],
    )));
    let popout = adding(&app);
    assert!(!popout.searching);
    let found: Vec<_> = popout
        .members
        .iter()
        .map(|m| (m.user_id, m.name.as_str()))
        .collect();
    assert_eq!(found, [(CARL, "karl"), (CARA, "kara")]);
    // Picking a member the server found adds a member override.
    ow(
        &mut app,
        OverwriteAction::Add(OverwriteTarget::Member(CARL)),
    );
    assert_eq!(
        in_draft(&app, CARL),
        Some(overwrite(
            CARL,
            1,
            Permissions::empty(),
            Permissions::empty()
        ))
    );
    let row = model(&app)
        .list
        .into_iter()
        .find(|row| row.target == OverwriteTarget::Member(CARL))
        .expect("Carl's row");
    assert_eq!(row.name, "karl", "named from the search");

    // Emptying the search cancels it.
    ow(&mut app, OverwriteAction::SearchTargets("ka".to_owned()));
    let effects = ow(&mut app, OverwriteAction::SearchTargets("  ".to_owned()));
    assert!(timer(&effects).is_none());
    assert!(!adding(&app).searching);
}

#[test]
fn tri_state_sets_allow_and_deny_bits_exclusively() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    ow(
        &mut app,
        OverwriteAction::Select(OverwriteTarget::Role(HIGH)),
    );
    let set =
        |app: &mut App, permission, state| ow(app, OverwriteAction::Set { permission, state });
    assert_eq!(
        state_of(&app, Permissions::SEND_MESSAGES).0,
        TriState::Allow
    );
    let effects = set(&mut app, Permissions::SEND_MESSAGES, TriState::Deny);
    assert!(no_request(&effects));
    let high = in_draft(&app, HIGH).expect("HIGH");
    assert_eq!(high.allow, Permissions::empty());
    assert_eq!(high.deny, Permissions::SEND_MESSAGES);
    assert_eq!(state_of(&app, Permissions::SEND_MESSAGES).0, TriState::Deny);
    set(&mut app, Permissions::ATTACH_FILES, TriState::Allow);
    let high = in_draft(&app, HIGH).expect("HIGH");
    assert_eq!(high.allow, Permissions::ATTACH_FILES);
    assert_eq!(high.deny, Permissions::SEND_MESSAGES);
    set(&mut app, Permissions::SEND_MESSAGES, TriState::Allow);
    set(&mut app, Permissions::ATTACH_FILES, TriState::Neutral);
    let high = in_draft(&app, HIGH).expect("HIGH");
    assert_eq!(high.allow, Permissions::SEND_MESSAGES);
    assert_eq!(high.deny, Permissions::empty());
    assert!(
        !unsaved(&app),
        "back to the server's value: nothing to save"
    );

    // @everyone without an override gets one when a permission is set.
    open(&mut app, C_PLAIN);
    set(&mut app, Permissions::EMBED_LINKS, TriState::Deny);
    assert_eq!(
        in_draft(&app, GUILD),
        Some(overwrite(
            GUILD,
            0,
            Permissions::empty(),
            Permissions::EMBED_LINKS
        ))
    );
    // A permission the channel's lists do not show is not set.
    let before = draft(&app);
    set(&mut app, Permissions::BAN_MEMBERS, TriState::Allow);
    assert_eq!(draft(&app), before);
}

#[test]
fn blocked_switch_changes_nothing() {
    let mut app = app_with(&Setup::member(
        Permissions::VIEW_CHANNEL | Permissions::MANAGE_CHANNELS | Permissions::MANAGE_ROLES,
    ));
    open(&mut app, C_TEXT);
    ow(
        &mut app,
        OverwriteAction::Select(OverwriteTarget::Role(LOW)),
    );
    assert_eq!(
        state_of(&app, Permissions::ATTACH_FILES),
        (
            TriState::Neutral,
            Some(DisabledReason::CannotGrantWhatYouLack)
        )
    );
    let before = draft(&app);
    let effects = ow(
        &mut app,
        OverwriteAction::Set {
            permission: Permissions::ATTACH_FILES,
            state: TriState::Allow,
        },
    );
    assert!(no_request(&effects));
    assert_eq!(draft(&app), before);
    assert!(!unsaved(&app));
    // What the user holds can be set.
    ow(
        &mut app,
        OverwriteAction::Set {
            permission: Permissions::VIEW_CHANNEL,
            state: TriState::Deny,
        },
    );
    assert_eq!(
        in_draft(&app, LOW).map(|ow| ow.deny),
        Some(Permissions::VIEW_CHANNEL)
    );
}

#[test]
fn set_all_skips_what_the_user_cannot_set() {
    let held = Permissions::VIEW_CHANNEL
        | Permissions::MANAGE_CHANNELS
        | Permissions::MANAGE_ROLES
        | Permissions::EMBED_LINKS;
    let mut app = app_with(&Setup::member(held));
    open(&mut app, C_TEXT);
    ow(
        &mut app,
        OverwriteAction::Select(OverwriteTarget::Role(LOW)),
    );
    ow(&mut app, OverwriteAction::SetAll(TriState::Deny));
    let low = in_draft(&app, LOW).expect("LOW");
    assert_eq!(low.deny, held, "only what the user holds here");
    assert_eq!(low.allow, Permissions::empty());
    assert_eq!(editor(&app).set_all, None, "the rows differ");
    ow(&mut app, OverwriteAction::SetAll(TriState::Neutral));
    let low = in_draft(&app, LOW).expect("LOW");
    assert_eq!(
        (low.allow, low.deny),
        (Permissions::empty(), Permissions::empty())
    );

    // The owner sets every row; the header shows the common state.
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    ow(
        &mut app,
        OverwriteAction::Select(OverwriteTarget::Role(LOW)),
    );
    ow(&mut app, OverwriteAction::SetAll(TriState::Allow));
    let editor = editor(&app);
    assert_eq!(editor.set_all, Some(TriState::Allow));
    assert!(editor.set_all_enabled);
    let every: Permissions = editor
        .groups
        .iter()
        .flat_map(|group| &group.rows)
        .fold(Permissions::empty(), |all, row| all | row.permission);
    assert_eq!(in_draft(&app, LOW).map(|ow| ow.allow), Some(every));
    // The header row follows the permission search.
    ow(&mut app, OverwriteAction::Search("send".to_owned()));
    let editor = self::editor(&app);
    assert_eq!(editor.search, "send");
    assert!(
        editor
            .groups
            .iter()
            .flat_map(|group| &group.rows)
            .any(|row| row.permission == Permissions::SEND_MESSAGES)
    );
    assert!(
        !editor
            .groups
            .iter()
            .flat_map(|group| &group.rows)
            .any(|row| row.permission == Permissions::CONNECT)
    );
}

#[test]
fn remove_not_for_everyone() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    ow(
        &mut app,
        OverwriteAction::Select(OverwriteTarget::Role(GUILD)),
    );
    assert!(!editor(&app).can_remove);
    let before = draft(&app);
    ow(
        &mut app,
        OverwriteAction::Remove(OverwriteTarget::Role(GUILD)),
    );
    assert_eq!(draft(&app), before);

    ow(
        &mut app,
        OverwriteAction::Select(OverwriteTarget::Role(LOW)),
    );
    assert!(editor(&app).can_remove);
    ow(
        &mut app,
        OverwriteAction::Remove(OverwriteTarget::Role(LOW)),
    );
    assert!(in_draft(&app, LOW).is_none());
    // The row that took its place is selected.
    assert_eq!(editor(&app).target, OverwriteTarget::Member(ADA));
    assert!(unsaved(&app));
    // A removed new override leaves nothing to save.
    open(&mut app, C_PLAIN);
    ow(&mut app, OverwriteAction::Add(OverwriteTarget::Member(BOB)));
    assert!(unsaved(&app));
    ow(
        &mut app,
        OverwriteAction::Remove(OverwriteTarget::Member(BOB)),
    );
    assert!(!unsaved(&app));
    assert_eq!(editor(&app).target, OverwriteTarget::Role(GUILD));
}

#[test]
fn row_menu_rows() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    let labels = |target| {
        overwrites::row_menu(&app, target)
            .flatten()
            .iter()
            .filter_map(|row| match row {
                flaxative_core::menus::MenuRow::Item(item) => {
                    Some((item.label.clone(), item.danger))
                }
                flaxative_core::menus::MenuRow::Separator => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        labels(OverwriteTarget::Role(LOW)),
        [
            ("Copy role ID".to_owned(), false),
            ("Delete role".to_owned(), true)
        ]
    );
    assert_eq!(
        labels(OverwriteTarget::Member(ADA)),
        [
            ("Copy user ID".to_owned(), false),
            ("Delete user".to_owned(), true)
        ]
    );
    // @everyone: its id, never a delete row (#777 item 6).
    assert_eq!(
        labels(OverwriteTarget::Role(GUILD)),
        [("Copy role ID".to_owned(), false)]
    );
    let menu = overwrites::row_menu(&app, OverwriteTarget::Role(LOW));
    let copy = menu
        .groups
        .iter()
        .flatten()
        .find(|item| item.label == "Copy role ID")
        .expect("Copy role ID");
    assert!(matches!(
        copy.kind,
        MenuItemKind::Action(UserAction::CopyId(flaxative_core::IdKind::Role, id)) if id == LOW
    ));
    let menu = overwrites::row_menu(&app, OverwriteTarget::Role(LOW));
    let delete = menu
        .groups
        .iter()
        .flatten()
        .find(|item| item.label == "Delete role")
        .expect("Delete role");
    let MenuItemKind::Action(UserAction::Admin(AdminAction::Overwrite(action))) = &delete.kind
    else {
        panic!("Delete role sends an override action");
    };
    assert_eq!(*action, OverwriteAction::Remove(OverwriteTarget::Role(LOW)));
    // Without the right to edit, no delete row.
    let mut app = app_with(&Setup::member(
        Permissions::VIEW_CHANNEL | Permissions::MANAGE_ROLES,
    ));
    open(&mut app, C_TEXT);
    assert_eq!(
        labels_of(&app, OverwriteTarget::Role(LOW)),
        ["Copy role ID".to_owned()]
    );
}

#[test]
fn save_sends_whole_array_without_empty_everyone() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_PLAIN);
    ow(&mut app, OverwriteAction::Add(OverwriteTarget::Role(LOW)));
    let effects = ow(
        &mut app,
        OverwriteAction::Set {
            permission: Permissions::SEND_MESSAGES,
            state: TriState::Allow,
        },
    );
    assert!(no_request(&effects));
    let effects = admin(&mut app, AdminAction::Form(FormAction::Save));
    let (_, channel_id, request) = one_update(&effects);
    assert_eq!(channel_id, C_PLAIN);
    assert_eq!(
        request,
        ChannelUpdateRequest {
            permission_overwrites: Some(vec![overwrite(
                LOW,
                0,
                Permissions::SEND_MESSAGES,
                Permissions::empty()
            )]),
            ..ChannelUpdateRequest::default()
        },
        "only the overrides, and no 0/0 @everyone"
    );
    let bar = channel::settings_model(&app)
        .expect("model")
        .bar
        .expect("bar");
    assert!(bar.saving);
    // A second Save while the first is out sends nothing.
    assert!(no_request(&admin(
        &mut app,
        AdminAction::Form(FormAction::Save)
    )));
    let saved = with_overwrites(&app, C_PLAIN, request.permission_overwrites.expect("list"));
    answer(&mut app, &saved);
    assert!(!unsaved(&app));
    assert_eq!(app.admin.toast.as_deref(), Some(CHANNEL_ACCESS_UPDATED));

    // In C_TEXT, @everyone emptied is left out, the rest is the whole array.
    open(&mut app, C_TEXT);
    ow(
        &mut app,
        OverwriteAction::Select(OverwriteTarget::Role(GUILD)),
    );
    ow(
        &mut app,
        OverwriteAction::Set {
            permission: Permissions::SEND_MESSAGES,
            state: TriState::Neutral,
        },
    );
    let effects = admin(&mut app, AdminAction::Form(FormAction::Save));
    let (_, _, request) = one_update(&effects);
    let mut expected = text_overwrites();
    expected.retain(|ow| ow.id != GUILD);
    assert_eq!(
        sorted(request.permission_overwrites.expect("list")),
        sorted(expected)
    );
}

#[test]
fn save_failure_keeps_the_draft_and_explains() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    ow(
        &mut app,
        OverwriteAction::Remove(OverwriteTarget::Member(BOB)),
    );
    let edited = draft(&app);
    let (id, _, _) = one_update(&admin(&mut app, AdminAction::Form(FormAction::Save)));
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 403,
            code: Some("MISSING_PERMISSIONS".to_owned()),
            message: String::new(),
        },
    });
    assert_eq!(draft(&app), edited);
    assert_eq!(app.admin.error.as_deref(), Some(UPDATE_FAILED));
    let bar = channel::settings_model(&app)
        .expect("model")
        .bar
        .expect("still unsaved");
    assert!(!bar.saving);
    // "Reset" restores the server's overrides and selects @everyone.
    admin(&mut app, AdminAction::Form(FormAction::Reset));
    assert_eq!(draft(&app), text_overwrites());
    assert!(!unsaved(&app));
    assert_eq!(editor(&app).target, OverwriteTarget::Role(GUILD));
}

#[test]
fn leaving_while_dirty_flashes() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    ow(
        &mut app,
        OverwriteAction::Remove(OverwriteTarget::Member(BOB)),
    );
    let flash = app.admin.channel_settings.as_ref().expect("open").flash;
    admin(
        &mut app,
        AdminAction::SelectTab(SettingsTabRef::Channel(ChannelTab::Overview)),
    );
    let settings = app.admin.channel_settings.as_ref().expect("open");
    assert_eq!(settings.tab, ChannelTab::Permissions);
    assert_eq!(settings.flash, flash + 1);
    admin(&mut app, AdminAction::CloseSettings);
    assert!(app.admin.channel_settings.is_some());
}

#[test]
fn thread_bits_masked_when_inactive() {
    for threads in [false, true] {
        let mut app = app_with(&Setup {
            threads,
            ..Setup::default()
        });
        open(&mut app, C_THREAD_BITS);
        ow(
            &mut app,
            OverwriteAction::Select(OverwriteTarget::Role(HIGH)),
        );
        ow(
            &mut app,
            OverwriteAction::Set {
                permission: Permissions::EMBED_LINKS,
                state: TriState::Allow,
            },
        );
        let (_, _, request) = one_update(&admin(&mut app, AdminAction::Form(FormAction::Save)));
        let sent = request.permission_overwrites.expect("list");
        let expected = if threads {
            Permissions::SEND_MESSAGES
                | Permissions::CREATE_PUBLIC_THREADS
                | Permissions::EMBED_LINKS
        } else {
            Permissions::SEND_MESSAGES | Permissions::EMBED_LINKS
        };
        assert_eq!(
            sent,
            [overwrite(HIGH, 0, expected, Permissions::empty())],
            "threads {threads}"
        );
    }
}

#[test]
fn synced_is_set_equality() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_SYNCED);
    let model = model(&app);
    assert_eq!(
        model.sync,
        Some(SyncState::Synced),
        "same overrides, another order"
    );
    assert_eq!(model.category.as_deref(), Some("Text"));
    assert_eq!(
        overwrites::sync_text(SyncState::Synced, "Text"),
        "This channel is synced with the parent category Text."
    );
    assert_eq!(
        overwrites::sync_text(SyncState::NotSynced, "Text"),
        "This channel is not synced with the parent category Text."
    );
    open(&mut app, C_TEXT);
    assert_eq!(self::model(&app).sync, Some(SyncState::NotSynced));
    open(&mut app, C_PLAIN);
    assert_eq!(self::model(&app).sync, None, "no category, no banner");
    // A category has no banner either.
    open(&mut app, C_CATEGORY);
    assert_eq!(self::model(&app).sync, None);
}

#[test]
fn sync_with_category_replaces_and_saves() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    let effects = ow(&mut app, OverwriteAction::SyncWithCategory);
    let (_, channel_id, request) = one_update(&effects);
    assert_eq!(channel_id, C_TEXT);
    assert_eq!(
        request,
        ChannelUpdateRequest {
            permission_overwrites: Some(category_overwrites()),
            ..ChannelUpdateRequest::default()
        }
    );
    assert_eq!(draft(&app), category_overwrites());
    let synced = with_overwrites(&app, C_TEXT, category_overwrites());
    answer(&mut app, &synced);
    assert_eq!(app.admin.toast.as_deref(), Some(CHANNEL_SYNCED));
    assert_eq!(model(&app).sync, Some(SyncState::Synced));
    assert!(!unsaved(&app));

    // A refused sync puts the draft back.
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    ow(
        &mut app,
        OverwriteAction::Remove(OverwriteTarget::Member(BOB)),
    );
    let edited = draft(&app);
    let (id, _, _) = one_update(&ow(&mut app, OverwriteAction::SyncWithCategory));
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 500,
            code: None,
            message: String::new(),
        },
    });
    assert_eq!(draft(&app), edited);
    assert_eq!(app.admin.error.as_deref(), Some(UPDATE_FAILED));
    // Without a category there is nothing to sync with.
    open(&mut app, C_PLAIN);
    assert!(no_request(&ow(&mut app, OverwriteAction::SyncWithCategory)));
}

#[test]
fn view_only_without_manage_channels() {
    let mut app = app_with(&Setup::member(
        Permissions::VIEW_CHANNEL | Permissions::MANAGE_ROLES | Permissions::SEND_MESSAGES,
    ));
    open(&mut app, C_TEXT);
    let model = model(&app);
    assert!(!model.can_edit);
    let editor = model.editor.expect("the overrides are shown");
    assert!(!editor.set_all_enabled);
    assert!(
        editor
            .groups
            .iter()
            .flat_map(|group| &group.rows)
            .all(|row| row.disabled == Some(DisabledReason::NeedManageChannels))
    );
    let before = draft(&app);
    let actions = [
        OverwriteAction::Set {
            permission: Permissions::SEND_MESSAGES,
            state: TriState::Deny,
        },
        OverwriteAction::SetAll(TriState::Allow),
        OverwriteAction::Remove(OverwriteTarget::Role(LOW)),
        OverwriteAction::SearchTargets(String::new()),
        OverwriteAction::Add(OverwriteTarget::Role(MY_ROLE)),
        OverwriteAction::SyncWithCategory,
    ];
    for action in actions {
        let effects = ow(&mut app, action.clone());
        assert!(no_request(&effects), "{action:?} sends nothing");
        assert_eq!(draft(&app), before, "{action:?} changes nothing");
    }
    assert!(self::model(&app).adding.is_none());
    assert!(no_request(&admin(
        &mut app,
        AdminAction::Form(FormAction::Save)
    )));
    // Looking around still works.
    ow(
        &mut app,
        OverwriteAction::Select(OverwriteTarget::Member(ADA)),
    );
    assert_eq!(self::editor(&app).target, OverwriteTarget::Member(ADA));

    // Without MANAGE_ROLES the tab is not there.
    let mut app = app_with(&Setup::member(
        Permissions::VIEW_CHANNEL | Permissions::MANAGE_CHANNELS,
    ));
    admin(
        &mut app,
        AdminAction::OpenChannelSettings {
            channel_id: C_TEXT,
            tab: Some(ChannelTab::Permissions),
        },
    );
    assert!(overwrites::model(&app).is_none());
}

#[test]
fn channel_update_resyncs_clean_draft_only() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    let first = vec![overwrite(
        LOW,
        0,
        Permissions::ATTACH_FILES,
        Permissions::empty(),
    )];
    let changed = with_overwrites(&app, C_TEXT, first.clone());
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelUpdate(Box::new(
        changed,
    ))));
    assert_eq!(draft(&app), first, "a clean draft follows the server");
    // The selected override went away: the first row is selected.
    assert_eq!(editor(&app).target, OverwriteTarget::Role(LOW));

    ow(
        &mut app,
        OverwriteAction::Set {
            permission: Permissions::EMBED_LINKS,
            state: TriState::Deny,
        },
    );
    let edited = draft(&app);
    let second = with_overwrites(&app, C_TEXT, text_overwrites());
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelUpdateBulk {
        channels: vec![second],
    }));
    assert_eq!(draft(&app), edited, "a dirty draft is never overwritten");
    assert!(unsaved(&app));
}

#[test]
fn deleted_role_drops_its_override_from_draft() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    ow(
        &mut app,
        OverwriteAction::Select(OverwriteTarget::Role(LOW)),
    );
    ow(
        &mut app,
        OverwriteAction::Set {
            permission: Permissions::ATTACH_FILES,
            state: TriState::Allow,
        },
    );
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildRoleDelete {
        guild_id: GUILD,
        role_id: LOW,
    }));
    assert!(in_draft(&app, LOW).is_none());
    assert!(
        !model(&app)
            .list
            .iter()
            .any(|row| row.target == OverwriteTarget::Role(LOW))
    );
    assert_eq!(editor(&app).target, OverwriteTarget::Role(HIGH));
    assert!(!unsaved(&app), "the only change went with the role");
}

fn labels_of(app: &App, target: OverwriteTarget) -> Vec<String> {
    overwrites::row_menu(app, target)
        .flatten()
        .iter()
        .filter_map(|row| match row {
            flaxative_core::menus::MenuRow::Item(item) => Some(item.label.clone()),
            flaxative_core::menus::MenuRow::Separator => None,
        })
        .collect()
}
