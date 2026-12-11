//! Channel and category settings, delete and duplicate (Server administration plan, Task 16;
//! spec §3.6, §6.2 "Channel forms"): the Overview's fields by channel type, the PATCH that
//! carries only the changed fields, the announcement switch's follower check, the delete
//! confirm and what follows it, and "Duplicate channel".
//!
//! The original: `CT/ChannelOverviewTab.tsx`, `CT/channel_overview_tab/*`,
//! `feat/channel/utils/ChannelDeleteModalUtils.ts`, `AM/items/CategoryMenuData.tsx`,
//! `feat/channel/components/modals/ChannelDuplicateModal.tsx`,
//! `feat/channel/utils/ChannelCreateModalUtils.ts` (`duplicateChannel`),
//! `packages/constants/src/GuildConstants.ts` (`getMaxVoiceChannelBitrate`).

use flaxative_core::admin::channel::{
    self, CATEGORY_DELETED, CHANNEL_DELETED, CHANNEL_UPDATED, ChannelOverviewModel, ChannelPage,
    ChannelSettingsModel, DELETE_CATEGORY, DELETE_CHANNEL, RegionChoice, SLOWMODE_STOPS,
};
use flaxative_core::admin::{
    AdminAction, ChannelAdminAction, ChannelSettings, ChannelTab, FieldEdit, FormAction,
    SettingsTabRef,
};
use flaxative_core::chat::Confirm;
use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    UserAction,
};
use fluxer_proto::models::{
    ChannelUpdateRequest, FollowerStats, GuildChannelCreate, PermissionOverwrite,
};
use fluxer_proto::{
    Channel, ChannelType, GatewayEvent, GuildReadyData, LoginResponse, Permissions, ReadyPayload,
    RtcRegion, Snowflake, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The logged-in user (`ready.json`).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The test community (the guild of `guild_update_admin.json`).
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
/// Its owner when the user is not.
const OWNER: Snowflake = Snowflake(1_533_492_756_723_935_786);
/// The user's role; it holds what each test gives it.
const MY_ROLE: Snowflake = Snowflake(1_533_504_967_690_694_662);
/// Channels of the test community.
const C_CATEGORY: Snowflake = Snowflake(1_533_494_601_355_112_450);
const C_TEXT: Snowflake = Snowflake(1_533_494_601_355_112_451);
const C_NEWS: Snowflake = Snowflake(1_533_494_601_355_112_452);
const C_VOICE: Snowflake = Snowflake(1_533_494_601_422_221_316);
const C_LINK: Snowflake = Snowflake(1_533_494_601_422_221_317);
const C_TEXT_2: Snowflake = Snowflake(1_533_494_601_422_221_318);
const C_FORUM: Snowflake = Snowflake(1_533_494_601_422_221_319);
const C_MEDIA: Snowflake = Snowflake(1_533_494_601_422_221_320);
/// The forum's tags.
const TAG_BUG: Snowflake = Snowflake(1_533_494_601_422_221_401);
const TAG_NEWS: Snowflake = Snowflake(1_533_494_601_422_221_402);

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

/// How the test community looks.
#[derive(Clone, Debug)]
struct Setup {
    /// The user owns it (and holds no role).
    owner: bool,
    /// What the user's role grants when they are not the owner.
    permissions: Permissions,
    features: Vec<&'static str>,
    /// The snapshot carries `threads`: threads are active (`ThreadGuilds.isActive`).
    threads: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            owner: true,
            permissions: Permissions::empty(),
            features: vec!["SOME_FUTURE_FEATURE"],
            threads: false,
        }
    }
}

/// The channels of the test community, as the server sends them (`ChannelResponse`,
/// `S/channel/ChannelSchemas.ts`).
fn channels() -> Vec<Value> {
    let base = |id: Snowflake, kind: u16, name: &str, position: i32, parent: Option<Snowflake>| {
        json!({
            "id": id.0.to_string(),
            "guild_id": GUILD.0.to_string(),
            "name": name,
            "type": kind,
            "position": position,
            "parent_id": parent.map(|id| id.0.to_string()),
            "permission_overwrites": [],
            "nsfw": false
        })
    };
    let mut text = base(C_TEXT, 0, "general", 0, Some(C_CATEGORY));
    text["topic"] = json!("Say hi");
    text["rate_limit_per_user"] = json!(10);
    text["permission_overwrites"] = json!([
        {"id": GUILD.0.to_string(), "type": 0, "allow": "0", "deny": "2048"},
        {"id": MY_ROLE.0.to_string(), "type": 1, "allow": "2048", "deny": "0"}
    ]);
    let mut voice = base(C_VOICE, 2, "Lounge", 2, Some(C_CATEGORY));
    voice["bitrate"] = json!(64000);
    voice["user_limit"] = json!(10);
    voice["voice_connection_limit"] = json!(3);
    voice["rtc_region"] = json!("eu-central");
    voice["permission_overwrites"] = json!([
        {"id": GUILD.0.to_string(), "type": 0, "allow": "4398046511104", "deny": "0"}
    ]);
    let mut link = base(C_LINK, 998, "Docs", 3, None);
    link["url"] = json!("https://docs.example.com");
    // A forum as `ThreadParentSettings.ts` sends one: tags, `REQUIRE_TAG` with a bit this
    // client does not model, the default reaction, sort, layout and thread defaults.
    let mut forum = base(C_FORUM, 15, "ideas", 5, None);
    forum["flags"] = json!(16 | (1 << 20));
    forum["available_tags"] = json!([
        {"id": TAG_BUG.0.to_string(), "name": "Bug", "moderated": false,
         "emoji_id": null, "emoji_name": "🐛"},
        {"id": TAG_NEWS.0.to_string(), "name": "News", "moderated": true,
         "emoji_id": null, "emoji_name": null}
    ]);
    forum["default_reaction_emoji"] = json!({"emoji_id": null, "emoji_name": "👍"});
    forum["default_sort_order"] = json!(1);
    forum["default_forum_layout"] = json!(2);
    forum["default_auto_archive_duration"] = json!(1440);
    forum["default_thread_rate_limit_per_user"] = json!(30);
    forum["nsfw_override"] = json!(null);
    forum["content_warning_level"] = json!(0);
    let media = base(C_MEDIA, 16, "clips", 6, None);
    vec![
        base(C_CATEGORY, 4, "Text", 0, None),
        text,
        base(C_NEWS, 5, "news", 1, Some(C_CATEGORY)),
        voice,
        link,
        base(C_TEXT_2, 0, "random", 4, None),
        forum,
        media,
    ]
}

fn guild_json(setup: &Setup) -> Value {
    let mut guild = frame(include_str!(
        "../../../fixtures/gateway/guild_update_admin.json"
    ));
    guild["owner_id"] = json!(if setup.owner { ME } else { OWNER }.0.to_string());
    guild["features"] = json!(setup.features);
    guild
}

fn snapshot(setup: &Setup) -> GuildReadyData {
    let my_roles: Vec<String> = if setup.owner {
        Vec::new()
    } else {
        vec![MY_ROLE.0.to_string()]
    };
    let member = |id: Snowflake, roles: Vec<String>| {
        json!({
            "user": {
                "id": id.0.to_string(),
                "username": format!("user{}", id.0 % 1000),
                "discriminator": "0000",
                "global_name": null,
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
    let mut snapshot = json!({
        "id": GUILD.0.to_string(),
        "properties": guild_json(setup),
        "roles": [
            role(GUILD, 0, Permissions::empty()),
            role(MY_ROLE, 1, setup.permissions),
        ],
        "members": [member(ME, my_roles), member(OWNER, Vec::new())],
        "channels": channels(),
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

fn open(app: &mut App, channel_id: Snowflake) -> Vec<Effect> {
    admin(
        app,
        AdminAction::OpenChannelSettings {
            channel_id,
            tab: Some(ChannelTab::Overview),
        },
    )
}

fn edit(app: &mut App, field: FieldEdit) -> Vec<Effect> {
    admin(app, AdminAction::Form(FormAction::Edit(field)))
}

fn save(app: &mut App) -> Vec<Effect> {
    admin(app, AdminAction::Form(FormAction::Save))
}

fn channel_action(app: &mut App, action: ChannelAdminAction) -> Vec<Effect> {
    admin(app, AdminAction::Channel(action))
}

fn settings(app: &App) -> &ChannelSettings {
    app.admin.channel_settings.as_ref().expect("settings open")
}

fn model(app: &App) -> ChannelSettingsModel {
    channel::settings_model(app).expect("settings model")
}

fn overview(app: &App) -> ChannelOverviewModel {
    match model(app).page {
        ChannelPage::Overview(page) => *page,
        other => panic!("not the Overview: {other:?}"),
    }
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

fn no_update(effects: &[Effect]) -> bool {
    !effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Api {
                req: ApiRequest::UpdateChannel { .. },
                ..
            }
        )
    })
}

fn one_create(effects: &[Effect]) -> (EffectId, Snowflake, GuildChannelCreate) {
    let all: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::CreateGuildChannel { guild_id, request },
            } => Some((*id, *guild_id, request.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(all.len(), 1, "one channel POST in {effects:?}");
    all.into_iter().next().expect("one")
}

fn store_channel(app: &App, id: Snowflake) -> Channel {
    app.channels.by_id.get(&id).expect("channel").clone()
}

/// The server's answer to a PATCH and the `CHANNEL_UPDATE` that follows it.
fn answer(app: &mut App, channel: &Channel) {
    app.apply(CoreEvent::Api(ApiResult::ChannelUpdated(Box::new(
        channel.clone(),
    ))));
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelUpdate(Box::new(
        channel.clone(),
    ))));
}

fn refuse(app: &mut App, id: EffectId, code: &str, message: &str) {
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some(code.to_owned()),
            message: message.to_owned(),
        },
    });
}

fn regions() -> Vec<RtcRegion> {
    serde_json::from_str(include_str!("../../../fixtures/rest/rtc_regions.json"))
        .expect("rtc_regions fixture")
}

/// Which fields the Overview shows, by kind.
#[derive(Debug, PartialEq, Eq)]
struct Shown {
    name_label: Option<&'static str>,
    url: bool,
    topic: bool,
    slowmode: bool,
    announcement: bool,
    voice: bool,
    region: bool,
}

fn shown(page: &ChannelOverviewModel) -> Shown {
    Shown {
        name_label: page.name.as_ref().map(|name| name.label),
        url: page.url.is_some(),
        topic: page.topic.is_some(),
        slowmode: page.slowmode.is_some(),
        announcement: page.announcement.is_some(),
        voice: page.voice.is_some(),
        region: page.region.is_some(),
    }
}

#[test]
fn overview_fields_by_type() {
    let channel = |label| Shown {
        name_label: Some(label),
        url: false,
        topic: false,
        slowmode: false,
        announcement: false,
        voice: false,
        region: false,
    };
    let text = Shown {
        topic: true,
        slowmode: true,
        announcement: true,
        ..channel("Channel name")
    };
    for (id, expected) in [
        (C_TEXT, text),
        (
            C_NEWS,
            Shown {
                topic: true,
                slowmode: true,
                announcement: true,
                ..channel("Channel name")
            },
        ),
        (
            C_VOICE,
            Shown {
                topic: true,
                slowmode: true,
                voice: true,
                region: true,
                ..channel("Channel name")
            },
        ),
        (
            C_LINK,
            Shown {
                url: true,
                ..channel("Channel name")
            },
        ),
        (C_CATEGORY, channel("Category name")),
    ] {
        let mut app = app_with(&Setup::default());
        open(&mut app, id);
        assert_eq!(shown(&overview(&app)), expected, "{id:?}");
    }

    // The values are the channel's (`remoteValues`).
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    let page = overview(&app);
    let name = page.name.expect("name");
    assert_eq!(name.value, "general");
    assert_eq!(name.placeholder, "general");
    assert_eq!(page.topic.as_deref(), Some("Say hi"));
    assert_eq!(page.slowmode, Some(10));
    assert_eq!(page.announcement, Some(false));
    let model = model(&app);
    assert_eq!(model.title, "Overview");
    assert_eq!(model.sidebar_title, "general");
    assert_eq!(
        model.nav,
        vec![
            ChannelTab::Overview,
            ChannelTab::Permissions,
            ChannelTab::Invites
        ]
    );
    assert_eq!(model.danger, Some(DELETE_CHANNEL));
    assert_eq!(model.bar, None);

    let mut app = app_with(&Setup::default());
    open(&mut app, C_CATEGORY);
    let model = channel::settings_model(&app).expect("model");
    assert_eq!(
        model.nav,
        vec![ChannelTab::Overview, ChannelTab::Permissions]
    );
    assert_eq!(model.danger, Some(DELETE_CATEGORY));
    let page = overview(&app);
    assert_eq!(page.name.expect("name").placeholder, "My category");

    let mut app = app_with(&Setup::default());
    open(&mut app, C_LINK);
    assert_eq!(
        overview(&app).url.as_deref(),
        Some("https://docs.example.com")
    );

    // A forum opens on its Overview (`ForumOverviewTab`): the name, the post guidelines
    // and the post slowmode, the 18+ and content warning sections; Overview, Permissions
    // and Invites in the sidebar. Without threads the forum fields are not there.
    let mut app = app_with(&Setup::default());
    open(&mut app, C_FORUM);
    assert_eq!(settings(&app).tab, ChannelTab::Overview);
    assert_eq!(model_tab(&app), ChannelTab::Overview);
    assert_eq!(
        channel::settings_model(&app).expect("model").nav,
        vec![
            ChannelTab::Overview,
            ChannelTab::Permissions,
            ChannelTab::Invites
        ]
    );
    let page = overview(&app);
    assert!(page.forum.is_none());
    assert!(page.age_restriction.is_some());
    assert!(page.content_warning.is_some());
    let page = overview(&app);
    assert!(page.name.is_some());
    assert!(page.topic.is_some());
    assert!(page.slowmode.is_some());
    assert_eq!(page.announcement, None);
    assert_eq!(page.url, None);
    assert!(page.voice.is_none());
}

fn model_tab(app: &App) -> ChannelTab {
    model(app).tab
}

#[test]
fn open_needs_a_tab_and_falls_back_to_the_first() {
    // Nothing to open without a permission.
    let mut app = app_with(&Setup {
        owner: false,
        permissions: Permissions::VIEW_CHANNEL,
        ..Setup::default()
    });
    assert!(open(&mut app, C_TEXT).is_empty());
    assert!(app.admin.channel_settings.is_none());

    // MANAGE_ROLES alone: the Permissions tab, whatever was asked.
    let mut app = app_with(&Setup {
        owner: false,
        permissions: Permissions::VIEW_CHANNEL | Permissions::MANAGE_ROLES,
        ..Setup::default()
    });
    open(&mut app, C_TEXT);
    assert_eq!(settings(&app).tab, ChannelTab::Permissions);
    assert_eq!(model(&app).danger, None);
}

#[test]
fn name_normalised_unless_flexible() {
    // The name travels as typed and the server normalises it (as #663's create does); its
    // answer becomes the field, so the form is clean.
    for (features, stored) in [
        (vec![], "my-channel"),
        (vec!["TEXT_CHANNEL_FLEXIBLE_NAMES"], "My Channel"),
    ] {
        let mut app = app_with(&Setup {
            features,
            ..Setup::default()
        });
        open(&mut app, C_TEXT);
        edit(&mut app, FieldEdit::Name("My Channel".to_owned()));
        let (_, channel_id, request) = one_update(&save(&mut app));
        assert_eq!(channel_id, C_TEXT);
        assert_eq!(
            request,
            ChannelUpdateRequest {
                name: Some("My Channel".to_owned()),
                ..ChannelUpdateRequest::default()
            }
        );
        let mut updated = store_channel(&app, C_TEXT);
        updated.name = Some(stored.to_owned());
        answer(&mut app, &updated);
        assert!(!settings(&app).overview.dirty());
        assert_eq!(settings(&app).overview.draft.name, stored);
        assert_eq!(app.admin.toast.as_deref(), Some(CHANNEL_UPDATED));
    }

    // At most 100 characters; an empty name is refused before anything is sent.
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    edit(&mut app, FieldEdit::Name("x".repeat(150)));
    assert_eq!(settings(&app).overview.draft.name.chars().count(), 100);
    edit(&mut app, FieldEdit::Name(String::new()));
    assert!(no_update(&save(&mut app)));
    assert_eq!(
        model(&app).bar.expect("bar").error.as_deref(),
        Some("Please fill out this field.")
    );
}

#[test]
fn slowmode_stops() {
    assert_eq!(
        SLOWMODE_STOPS,
        [
            0, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 21600
        ]
    );
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    for (asked, kept) in [
        (300, 300),
        (21_600, 21_600),
        (7, 5),
        (8, 10),
        (100_000, 21_600),
        (0, 0),
    ] {
        edit(&mut app, FieldEdit::Slowmode(asked));
        assert_eq!(overview(&app).slowmode, Some(kept), "{asked}");
    }
    edit(&mut app, FieldEdit::Slowmode(120));
    let (_, _, request) = one_update(&save(&mut app));
    assert_eq!(
        request,
        ChannelUpdateRequest {
            rate_limit_per_user: Some(120),
            ..ChannelUpdateRequest::default()
        }
    );

    // A link channel and a category have no slowmode: the edit changes nothing.
    let mut app = app_with(&Setup::default());
    open(&mut app, C_LINK);
    edit(&mut app, FieldEdit::Slowmode(60));
    assert!(!settings(&app).overview.dirty());
}

#[test]
fn bitrate_max_by_feature_and_sent_in_bits() {
    for (features, max) in [
        (vec![], 96_000),
        (vec!["AUDIO_BITRATE_128_KBPS"], 128_000),
        (vec!["AUDIO_BITRATE_256_KBPS"], 256_000),
        (
            vec!["AUDIO_BITRATE_384_KBPS", "AUDIO_BITRATE_128_KBPS"],
            384_000,
        ),
    ] {
        let owned: Vec<String> = features.iter().map(|&f| f.to_owned()).collect();
        assert_eq!(channel::max_bitrate(&owned), max, "{features:?}");
        let mut app = app_with(&Setup {
            features,
            ..Setup::default()
        });
        open(&mut app, C_VOICE);
        let voice = overview(&app).voice.expect("voice");
        assert_eq!(voice.bitrate, 64_000);
        assert_eq!(voice.max_bitrate, max);
        assert_eq!(voice.user_limit, 10);
        assert_eq!(voice.connection_limit, 3);
        // Clamped to the guild's maximum and to 8 kbps, whole kbps.
        edit(&mut app, FieldEdit::Bitrate(1_000_000));
        assert_eq!(overview(&app).voice.expect("voice").bitrate, max);
        edit(&mut app, FieldEdit::Bitrate(1_000));
        assert_eq!(overview(&app).voice.expect("voice").bitrate, 8_000);
    }

    let mut app = app_with(&Setup::default());
    open(&mut app, C_VOICE);
    edit(&mut app, FieldEdit::Bitrate(80_400));
    edit(&mut app, FieldEdit::UserLimit(150));
    edit(&mut app, FieldEdit::ConnectionLimit(0));
    let (_, _, request) = one_update(&save(&mut app));
    assert_eq!(
        request,
        ChannelUpdateRequest {
            bitrate: Some(80_000),
            user_limit: Some(99),
            voice_connection_limit: Some(1),
            ..ChannelUpdateRequest::default()
        }
    );

    // A channel stored above the guild's maximum shows the maximum.
    let mut app = app_with(&Setup::default());
    let mut loud = store_channel(&app, C_VOICE);
    loud.bitrate = Some(256_000);
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelUpdate(Box::new(
        loud,
    ))));
    open(&mut app, C_VOICE);
    assert_eq!(overview(&app).voice.expect("voice").bitrate, 96_000);
}

#[test]
fn region_only_user_sees_region_alone() {
    let mut app = app_with(&Setup {
        owner: false,
        permissions: Permissions::VIEW_CHANNEL | Permissions::UPDATE_RTC_REGION,
        ..Setup::default()
    });
    // The regions are asked for when the voice channel's settings open.
    let effects = open(&mut app, C_VOICE);
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::FetchRtcRegions { channel_id },
                ..
            } if *channel_id == C_VOICE
        )),
        "{effects:?}"
    );
    let model = model(&app);
    assert_eq!(model.nav, vec![ChannelTab::Overview]);
    assert_eq!(model.danger, None);
    let page = overview(&app);
    assert_eq!(
        shown(&page),
        Shown {
            name_label: None,
            url: false,
            topic: false,
            slowmode: false,
            announcement: false,
            voice: false,
            region: true,
        }
    );
    let region = page.region.expect("region");
    assert!(region.loading);
    assert_eq!(region.value.as_deref(), Some("eu-central"));

    app.apply(CoreEvent::Api(ApiResult::RtcRegions {
        channel_id: C_VOICE,
        regions: regions(),
    }));
    let region = overview(&app).region.expect("region");
    assert!(!region.loading);
    // "Automatic" first, then the regions by name.
    assert_eq!(
        region.options,
        vec![
            RegionChoice {
                id: None,
                name: "Automatic".to_owned(),
                emoji: None,
            },
            RegionChoice {
                id: Some("eu-central".to_owned()),
                name: "Europe".to_owned(),
                emoji: Some("🇪🇺".to_owned()),
            },
            RegionChoice {
                id: Some("us-east".to_owned()),
                name: "US East".to_owned(),
                emoji: Some("🇺🇸".to_owned()),
            },
        ]
    );

    // Only the region changes; the other fields are not theirs to edit.
    edit(&mut app, FieldEdit::Name("Renamed".to_owned()));
    edit(&mut app, FieldEdit::Bitrate(8_000));
    assert!(!settings(&app).overview.dirty());
    edit(&mut app, FieldEdit::Region(None));
    let (_, _, request) = one_update(&save(&mut app));
    assert_eq!(
        request,
        ChannelUpdateRequest {
            rtc_region: Some(None),
            ..ChannelUpdateRequest::default()
        }
    );

    // Regions that do not load: the error, and "Automatic" alone.
    let mut app = app_with(&Setup::default());
    let effects = open(&mut app, C_VOICE);
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::FetchRtcRegions { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("regions asked");
    refuse(&mut app, id, "UNKNOWN", "");
    let region = overview(&app).region.expect("region");
    assert!(!region.loading);
    assert_eq!(region.options.len(), 1);
    assert_eq!(
        app.admin.error.as_deref(),
        Some("Couldn't load voice regions")
    );
}

#[test]
fn announcement_off_fetches_stats_and_confirms() {
    // Turning it on: the type goes with the save.
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    channel_action(
        &mut app,
        ChannelAdminAction::SetAnnouncement {
            on: true,
            confirmed: false,
        },
    );
    assert_eq!(overview(&app).announcement, Some(true));
    let (_, _, request) = one_update(&save(&mut app));
    assert_eq!(request.r#type, Some(ChannelType::GuildAnnouncement));

    // Turning it off: the follower count first, then the confirm, then the PATCH.
    let mut app = app_with(&Setup::default());
    open(&mut app, C_NEWS);
    channel_action(
        &mut app,
        ChannelAdminAction::SetAnnouncement {
            on: false,
            confirmed: false,
        },
    );
    edit(&mut app, FieldEdit::Topic("Read me".to_owned()));
    let effects = save(&mut app);
    assert!(no_update(&effects));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::FetchFollowerStats { channel_id },
                ..
            } if *channel_id == C_NEWS
        )),
        "{effects:?}"
    );
    assert!(model(&app).bar.expect("bar").saving);
    let stats: FollowerStats =
        serde_json::from_str(include_str!("../../../fixtures/rest/follower_stats.json"))
            .expect("follower_stats fixture");
    let effects = app.apply(CoreEvent::Api(ApiResult::FollowerStats {
        channel_id: C_NEWS,
        stats,
    }));
    assert!(no_update(&effects));
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::AnnouncementOff {
            channel_id: C_NEWS,
            followers: 3,
        })
    );
    assert_eq!(
        channel::announcement_off_text(3),
        "3 channels follow this channel. Converting it to a text channel removes those follows."
    );
    assert!(!model(&app).bar.expect("bar").saving);
    let (_, _, request) = one_update(&channel_action(
        &mut app,
        ChannelAdminAction::SetAnnouncement {
            on: false,
            confirmed: true,
        },
    ));
    assert_eq!(app.chat.confirm, None);
    assert_eq!(
        request,
        ChannelUpdateRequest {
            topic: Some(Some("Read me".to_owned())),
            r#type: Some(ChannelType::GuildText),
            ..ChannelUpdateRequest::default()
        }
    );

    // No follower: no confirm.
    let mut app = app_with(&Setup::default());
    open(&mut app, C_NEWS);
    channel_action(
        &mut app,
        ChannelAdminAction::SetAnnouncement {
            on: false,
            confirmed: false,
        },
    );
    save(&mut app);
    let effects = app.apply(CoreEvent::Api(ApiResult::FollowerStats {
        channel_id: C_NEWS,
        stats: FollowerStats::default(),
    }));
    assert_eq!(one_update(&effects).2.r#type, Some(ChannelType::GuildText));
    assert_eq!(app.chat.confirm, None);

    // A count that does not load: the confirm without a number.
    let mut app = app_with(&Setup::default());
    open(&mut app, C_NEWS);
    channel_action(
        &mut app,
        ChannelAdminAction::SetAnnouncement {
            on: false,
            confirmed: false,
        },
    );
    let effects = save(&mut app);
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::FetchFollowerStats { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("stats asked");
    refuse(&mut app, id, "UNKNOWN", "");
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::AnnouncementOff {
            channel_id: C_NEWS,
            followers: 0,
        })
    );
    assert_eq!(
        channel::announcement_off_text(0),
        "Converting this channel to a text channel removes every channel that follows it."
    );
    assert_eq!(
        channel::announcement_off_text(1),
        "1 channel follows this channel. Converting it to a text channel removes those follows."
    );
}

#[test]
fn save_sends_only_changed_fields() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_VOICE);
    assert!(edit(&mut app, FieldEdit::Name("Hangout".to_owned())).is_empty());
    edit(&mut app, FieldEdit::UserLimit(0));
    assert!(model(&app).bar.is_some());
    let (_, channel_id, request) = one_update(&save(&mut app));
    assert_eq!(channel_id, C_VOICE);
    assert_eq!(
        request,
        ChannelUpdateRequest {
            name: Some("Hangout".to_owned()),
            user_limit: Some(0),
            ..ChannelUpdateRequest::default()
        }
    );
    assert!(model(&app).bar.expect("bar").saving);
    // A second press while the save is out sends nothing.
    assert!(no_update(&save(&mut app)));

    // Clearing the topic sends `null`; the server refuses "".
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    edit(&mut app, FieldEdit::Topic(String::new()));
    let (_, _, request) = one_update(&save(&mut app));
    assert_eq!(request.topic, Some(None));

    // Reset restores; nothing changed sends nothing.
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    edit(&mut app, FieldEdit::Topic("x".repeat(2000)));
    assert_eq!(settings(&app).overview.draft.topic.chars().count(), 1024);
    admin(&mut app, AdminAction::Form(FormAction::Reset));
    assert!(!settings(&app).overview.dirty());
    assert!(no_update(&save(&mut app)));

    // A refusal keeps the draft and shows the server's message.
    let mut app = app_with(&Setup::default());
    open(&mut app, C_LINK);
    edit(&mut app, FieldEdit::Url("not a url".to_owned()));
    assert!(no_update(&save(&mut app)));
    assert_eq!(
        model(&app).bar.expect("bar").error.as_deref(),
        Some("Please enter a URL.")
    );
    edit(
        &mut app,
        FieldEdit::Url("https://wiki.example.com".to_owned()),
    );
    let (id, _, request) = one_update(&save(&mut app));
    assert_eq!(request.url.as_deref(), Some("https://wiki.example.com"));
    refuse(
        &mut app,
        id,
        "MISSING_PERMISSIONS",
        "You don't have the permissions required to perform this action.",
    );
    let bar = model(&app).bar.expect("bar");
    assert!(!bar.saving);
    assert_eq!(
        bar.error.as_deref(),
        Some("You don't have the permissions required to perform this action.")
    );
    assert_eq!(
        overview(&app).url.as_deref(),
        Some("https://wiki.example.com")
    );
}

#[test]
fn channel_update_resyncs_clean_form() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    let mut renamed = store_channel(&app, C_TEXT);
    renamed.name = Some("lobby".to_owned());
    renamed.topic = Some("New topic".to_owned());
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelUpdate(Box::new(
        renamed.clone(),
    ))));
    assert_eq!(overview(&app).name.expect("name").value, "lobby");
    assert!(!settings(&app).overview.dirty());

    // A dirty form keeps what the user changed and follows the rest.
    edit(&mut app, FieldEdit::Name("mine".to_owned()));
    renamed.name = Some("theirs".to_owned());
    renamed.topic = Some("Their topic".to_owned());
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelUpdate(Box::new(
        renamed.clone(),
    ))));
    let page = overview(&app);
    assert_eq!(page.name.expect("name").value, "mine");
    assert_eq!(page.topic.as_deref(), Some("Their topic"));

    // Leaving while dirty flashes and stays.
    let flash = model(&app).bar.expect("bar").flash;
    admin(&mut app, AdminAction::CloseSettings);
    admin(
        &mut app,
        AdminAction::SelectTab(SettingsTabRef::Channel(ChannelTab::Permissions)),
    );
    assert_eq!(settings(&app).tab, ChannelTab::Overview);
    assert_eq!(model(&app).bar.expect("bar").flash, flash + 2);
    admin(&mut app, AdminAction::Form(FormAction::Reset));
    admin(
        &mut app,
        AdminAction::SelectTab(SettingsTabRef::Channel(ChannelTab::Invites)),
    );
    assert_eq!(settings(&app).tab, ChannelTab::Invites);
    assert_eq!(model(&app).page, ChannelPage::Invites);
    admin(&mut app, AdminAction::CloseSettings);
    assert!(app.admin.channel_settings.is_none());

    // A bulk update (a reorder elsewhere) re-syncs too.
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    let mut moved = store_channel(&app, C_TEXT);
    moved.name = Some("moved".to_owned());
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelUpdateBulk {
        channels: vec![moved],
    }));
    assert_eq!(overview(&app).name.expect("name").value, "moved");
}

#[test]
fn delete_channel_confirms_then_selects_first_channel() {
    let mut app = app_with(&Setup::default());
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(C_TEXT)));
    assert_eq!(app.ui.selected_channel, Some(C_TEXT));
    open(&mut app, C_TEXT);

    // The danger row asks first; nothing is sent.
    let effects = channel_action(
        &mut app,
        ChannelAdminAction::Delete {
            channel_id: C_TEXT,
            confirmed: false,
        },
    );
    assert!(effects.is_empty());
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::DeleteChannel { channel_id: C_TEXT })
    );
    let confirm = channel::delete_confirm(&app, C_TEXT).expect("confirm text");
    assert_eq!(confirm.title, DELETE_CHANNEL);
    assert_eq!(confirm.button, DELETE_CHANNEL);
    assert_eq!(
        confirm.body,
        "Are you sure you want to delete general? This cannot be undone."
    );

    let effects = channel_action(
        &mut app,
        ChannelAdminAction::Delete {
            channel_id: C_TEXT,
            confirmed: true,
        },
    );
    assert_eq!(app.chat.confirm, None);
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::DeleteChannel { id },
                ..
            } if *id == C_TEXT
        )),
        "{effects:?}"
    );
    app.apply(CoreEvent::Api(ApiResult::ChannelDeleted { id: C_TEXT }));
    assert_eq!(app.admin.toast.as_deref(), Some(CHANNEL_DELETED));
    let gone = store_channel(&app, C_TEXT);
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelDelete(Box::new(
        gone,
    ))));
    assert!(app.admin.channel_settings.is_none());
    // The guild's first channel by position that is no category or link.
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, Some(C_NEWS));

    // A channel that is not open: the selection stays.
    let random = store_channel(&app, C_TEXT_2);
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelDelete(Box::new(
        random,
    ))));
    assert_eq!(app.ui.selected_channel, Some(C_NEWS));

    // A dirty form flashes instead of asking.
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    edit(&mut app, FieldEdit::Topic("changed".to_owned()));
    channel_action(
        &mut app,
        ChannelAdminAction::Delete {
            channel_id: C_TEXT,
            confirmed: false,
        },
    );
    assert_eq!(app.chat.confirm, None);
    assert_eq!(model(&app).bar.expect("bar").flash, 1);

    // A refusal says why.
    let mut app = app_with(&Setup::default());
    let effects = channel_action(
        &mut app,
        ChannelAdminAction::Delete {
            channel_id: C_TEXT,
            confirmed: true,
        },
    );
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::DeleteChannel { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("delete sent");
    refuse(&mut app, id, "MISSING_PERMISSIONS", "");
    assert_eq!(
        app.admin.error.as_deref(),
        Some("You don't have permission to delete this channel.")
    );

    // Without MANAGE_CHANNELS nothing happens.
    let mut app = app_with(&Setup {
        owner: false,
        permissions: Permissions::VIEW_CHANNEL,
        ..Setup::default()
    });
    assert!(
        channel_action(
            &mut app,
            ChannelAdminAction::Delete {
                channel_id: C_TEXT,
                confirmed: true,
            },
        )
        .is_empty()
    );
    assert_eq!(app.chat.confirm, None);
}

#[test]
fn delete_category_counts_children() {
    let mut app = app_with(&Setup::default());
    channel_action(
        &mut app,
        ChannelAdminAction::Delete {
            channel_id: C_CATEGORY,
            confirmed: false,
        },
    );
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::DeleteChannel {
            channel_id: C_CATEGORY
        })
    );
    let confirm = channel::delete_confirm(&app, C_CATEGORY).expect("confirm");
    assert_eq!(confirm.title, DELETE_CATEGORY);
    assert_eq!(confirm.button, DELETE_CATEGORY);
    // general, news and Lounge.
    assert_eq!(
        confirm.body,
        "Are you sure you want to delete the category \"Text\"? All 3 channels inside will be moved to the top of the channel list."
    );

    // One child, then none.
    for id in [C_NEWS, C_VOICE] {
        let gone = store_channel(&app, id);
        app.apply(CoreEvent::Gateway(GatewayEvent::ChannelDelete(Box::new(
            gone,
        ))));
    }
    assert_eq!(
        channel::delete_confirm(&app, C_CATEGORY)
            .expect("confirm")
            .body,
        "Are you sure you want to delete the category \"Text\"? The channel inside will be moved to the top of the channel list."
    );
    let gone = store_channel(&app, C_TEXT);
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelDelete(Box::new(
        gone,
    ))));
    assert_eq!(
        channel::delete_confirm(&app, C_CATEGORY)
            .expect("confirm")
            .body,
        "Delete the category \"Text\"? Can't be undone."
    );

    let effects = channel_action(
        &mut app,
        ChannelAdminAction::Delete {
            channel_id: C_CATEGORY,
            confirmed: true,
        },
    );
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::Api {
            req: ApiRequest::DeleteChannel { id },
            ..
        } if *id == C_CATEGORY
    )));
    app.apply(CoreEvent::Api(ApiResult::ChannelDeleted { id: C_CATEGORY }));
    assert_eq!(app.admin.toast.as_deref(), Some(CATEGORY_DELETED));
}

#[test]
fn duplicate_copies_fields_and_overwrites() {
    let mut app = app_with(&Setup::default());
    assert!(
        channel_action(
            &mut app,
            ChannelAdminAction::OpenDuplicate {
                channel_id: C_VOICE
            },
        )
        .is_empty()
    );
    let modal = channel::duplicate_model(&app).expect("modal");
    assert_eq!(modal.name, "Lounge");
    assert_eq!(
        modal.helper,
        "The new voice channel will reuse the permissions, user limit, and bitrate from #Lounge."
    );
    let (id, guild_id, request) = one_create(&channel_action(
        &mut app,
        ChannelAdminAction::Duplicate {
            channel_id: C_VOICE,
            name: "Lounge 2".to_owned(),
        },
    ));
    assert_eq!(guild_id, GUILD);
    assert_eq!(
        request,
        GuildChannelCreate {
            name: "Lounge 2".to_owned(),
            url: None,
            r#type: ChannelType::GuildVoice,
            parent_id: Some(C_CATEGORY),
            bitrate: Some(64_000),
            user_limit: Some(10),
            voice_connection_limit: Some(3),
            permission_overwrites: vec![PermissionOverwrite {
                id: GUILD,
                kind: 0,
                allow: Permissions::USE_SOUNDBOARD,
                deny: Permissions::empty(),
            }],
        }
    );
    assert!(channel::duplicate_model(&app).expect("modal").submitting);
    // The answer closes the modal.
    let mut created = store_channel(&app, C_VOICE);
    created.id = Snowflake(1_533_494_601_422_221_400);
    created.name = Some("Lounge 2".to_owned());
    let _ = id;
    app.apply(CoreEvent::Api(ApiResult::GuildChannelCreated(Box::new(
        created,
    ))));
    assert!(channel::duplicate_model(&app).is_none());

    // A text channel: its overrides, its category, no voice fields.
    let mut app = app_with(&Setup::default());
    channel_action(
        &mut app,
        ChannelAdminAction::OpenDuplicate { channel_id: C_TEXT },
    );
    assert_eq!(
        channel::duplicate_model(&app).expect("modal").helper,
        "The new channel will reuse the permissions from #general."
    );
    let (_, _, request) = one_create(&channel_action(
        &mut app,
        ChannelAdminAction::Duplicate {
            channel_id: C_TEXT,
            name: "general-2".to_owned(),
        },
    ));
    assert_eq!(request.r#type, ChannelType::GuildText);
    assert_eq!(request.parent_id, Some(C_CATEGORY));
    assert_eq!((request.bitrate, request.user_limit), (None, None));
    assert_eq!(request.voice_connection_limit, None);
    assert_eq!(
        request.permission_overwrites,
        vec![
            PermissionOverwrite {
                id: GUILD,
                kind: 0,
                allow: Permissions::empty(),
                deny: Permissions::SEND_MESSAGES,
            },
            PermissionOverwrite {
                id: MY_ROLE,
                kind: 1,
                allow: Permissions::SEND_MESSAGES,
                deny: Permissions::empty(),
            },
        ]
    );

    // A link channel: its URL.
    let mut app = app_with(&Setup::default());
    let (_, _, request) = one_create(&channel_action(
        &mut app,
        ChannelAdminAction::Duplicate {
            channel_id: C_LINK,
            name: "Docs".to_owned(),
        },
    ));
    assert_eq!(request.url.as_deref(), Some("https://docs.example.com"));
    assert_eq!(request.parent_id, None);

    // An empty name is refused in the modal; a category is not duplicated.
    let mut app = app_with(&Setup::default());
    channel_action(
        &mut app,
        ChannelAdminAction::OpenDuplicate { channel_id: C_TEXT },
    );
    let effects = channel_action(
        &mut app,
        ChannelAdminAction::Duplicate {
            channel_id: C_TEXT,
            name: String::new(),
        },
    );
    assert!(effects.is_empty());
    assert_eq!(
        channel::duplicate_model(&app)
            .expect("modal")
            .error
            .as_deref(),
        Some("Please fill out this field.")
    );
    let mut app = app_with(&Setup::default());
    assert!(
        channel_action(
            &mut app,
            ChannelAdminAction::OpenDuplicate {
                channel_id: C_CATEGORY
            },
        )
        .is_empty()
    );
    assert!(channel::duplicate_model(&app).is_none());

    // Without MANAGE_CHANNELS nothing opens.
    let mut app = app_with(&Setup {
        owner: false,
        permissions: Permissions::VIEW_CHANNEL,
        ..Setup::default()
    });
    channel_action(
        &mut app,
        ChannelAdminAction::OpenDuplicate { channel_id: C_TEXT },
    );
    assert!(channel::duplicate_model(&app).is_none());
}

#[test]
fn shift_duplicate_skips_modal() {
    let mut app = app_with(&Setup::default());
    let (_, _, request) = one_create(&channel_action(
        &mut app,
        ChannelAdminAction::Duplicate {
            channel_id: C_TEXT,
            name: "general".to_owned(),
        },
    ));
    assert_eq!(request.name, "general");
    assert!(channel::duplicate_model(&app).is_none());
    // A second press while the first is out sends nothing.
    assert!(
        channel_action(
            &mut app,
            ChannelAdminAction::Duplicate {
                channel_id: C_TEXT,
                name: "general".to_owned(),
            },
        )
        .is_empty()
    );
}

#[test]
fn limit_error_texts() {
    for (code, message, shown) in [
        (
            "MAX_GUILD_CHANNELS",
            "",
            "You've reached the maximum of 500 community channels.",
        ),
        (
            "MAX_CATEGORY_CHANNELS",
            "",
            "You've reached the maximum of 50 category channels.",
        ),
        (
            "MAX_GUILD_CHANNELS",
            "You've reached the maximum of 200 community channels.",
            "You've reached the maximum of 200 community channels.",
        ),
        (
            "SOMETHING_ELSE",
            "",
            "An unexpected error occurred. Try again.",
        ),
    ] {
        // In the modal: under the name.
        let mut app = app_with(&Setup::default());
        channel_action(
            &mut app,
            ChannelAdminAction::OpenDuplicate { channel_id: C_TEXT },
        );
        let (id, _, _) = one_create(&channel_action(
            &mut app,
            ChannelAdminAction::Duplicate {
                channel_id: C_TEXT,
                name: "general-2".to_owned(),
            },
        ));
        refuse(&mut app, id, code, message);
        let modal = channel::duplicate_model(&app).expect("modal stays");
        assert_eq!(modal.error.as_deref(), Some(shown), "{code}");
        assert!(!modal.submitting);

        // With Shift: the error.
        let mut app = app_with(&Setup::default());
        let (id, _, _) = one_create(&channel_action(
            &mut app,
            ChannelAdminAction::Duplicate {
                channel_id: C_TEXT,
                name: "general".to_owned(),
            },
        ));
        refuse(&mut app, id, code, message);
        assert_eq!(app.admin.error.as_deref(), Some(shown), "{code}");
    }
}

#[test]
fn settings_close_when_channel_deleted() {
    let mut app = app_with(&Setup::default());
    open(&mut app, C_VOICE);
    edit(&mut app, FieldEdit::UserLimit(5));
    let gone = store_channel(&app, C_VOICE);
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelDelete(Box::new(
        gone,
    ))));
    assert!(app.admin.channel_settings.is_none());
    assert!(channel::settings_model(&app).is_none());

    // They close too when the user loses every tab, and move to a tab still allowed.
    let setup = Setup {
        owner: false,
        permissions: Permissions::VIEW_CHANNEL
            | Permissions::MANAGE_CHANNELS
            | Permissions::MANAGE_ROLES,
        ..Setup::default()
    };
    let mut app = app_with(&setup);
    open(&mut app, C_TEXT);
    let lose = |app: &mut App, permissions: Permissions| {
        let role = json!({
            "id": MY_ROLE.0.to_string(),
            "name": "role",
            "color": 0,
            "position": 1,
            "hoist_position": null,
            "permissions": permissions.bits().to_string(),
            "hoist": false,
            "mentionable": false,
            "icon": null,
            "unicode_emoji": null
        });
        app.apply(CoreEvent::Gateway(GatewayEvent::GuildRoleUpdate {
            guild_id: GUILD,
            role: serde_json::from_value(role).expect("role"),
        }));
    };
    lose(
        &mut app,
        Permissions::VIEW_CHANNEL | Permissions::MANAGE_ROLES,
    );
    assert_eq!(settings(&app).tab, ChannelTab::Permissions);
    lose(&mut app, Permissions::VIEW_CHANNEL);
    assert!(app.admin.channel_settings.is_none());
}

/// A custom emoji token travels verbatim in the update (the server keeps it); the 100
/// character limit never cuts one in half: a token the cut would split goes whole.
#[test]
fn a_name_emoji_token_travels_verbatim() {
    let token = "<a:party:1554247100000000002>";
    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    edit(&mut app, FieldEdit::Name(format!("{token} lobby")));
    let (_, _, request) = one_update(&save(&mut app));
    assert_eq!(request.name, Some(format!("{token} lobby")));

    let mut app = app_with(&Setup::default());
    open(&mut app, C_TEXT);
    edit(
        &mut app,
        FieldEdit::Name(format!("{}{token}", "a".repeat(90))),
    );
    assert_eq!(settings(&app).overview.draft.name, "a".repeat(90));
}

// Forum and media channels (`ForumOverviewTab.tsx`, `ForumTagSettings.tsx`,
// `ForumTagEditModal.tsx`, `ThreadDefaultsSection.tsx`, `AgeRestrictionSection.tsx`,
// `ContentWarningSection.tsx`).

fn threads() -> Setup {
    Setup {
        threads: true,
        ..Setup::default()
    }
}

fn forum_page(app: &App) -> flaxative_core::admin::forum_settings::ForumModel {
    overview(app).forum.expect("the forum fields")
}

fn emoji(name: &str) -> fluxer_proto::models::DefaultReaction {
    fluxer_proto::models::DefaultReaction {
        emoji_id: None,
        emoji_name: Some(name.to_owned()),
    }
}

/// The forum fields show where threads are active, with the forum's values
/// (`remoteValuesFor`); a media channel has the download switch instead of the layout. The
/// other kinds have none of the forum, 18+ or content warning sections here.
#[test]
fn forum_fields_follow_the_forum() {
    use fluxer_proto::{ForumLayout, ForumSortOrder};
    let mut app = app_with(&threads());
    open(&mut app, C_FORUM);
    let forum = forum_page(&app);
    assert!(!forum.media);
    assert_eq!(
        forum
            .tags
            .iter()
            .map(|tag| tag.name.as_str())
            .collect::<Vec<_>>(),
        ["Bug", "News"]
    );
    assert!(forum.can_add_tag);
    assert!(forum.require_tag);
    assert_eq!(forum.default_reaction, Some(emoji("👍")));
    assert_eq!(forum.sort_order, ForumSortOrder::CreationTime);
    assert_eq!(forum.layout, Some(ForumLayout::Grid));
    assert_eq!(forum.hide_media_download, None);
    assert_eq!(forum.auto_archive, 1440);
    assert_eq!(forum.thread_slowmode, 30);

    let mut app = app_with(&threads());
    open(&mut app, C_MEDIA);
    let media = forum_page(&app);
    assert!(media.media);
    assert!(media.tags.is_empty());
    assert!(!media.require_tag);
    assert_eq!(media.default_reaction, None);
    assert_eq!(media.sort_order, ForumSortOrder::LatestActivity);
    assert_eq!(media.layout, None);
    assert_eq!(media.hide_media_download, Some(false));
    // `DEFAULT_THREAD_AUTO_ARCHIVE_DURATION` when the channel has none.
    assert_eq!(media.auto_archive, 4320);
    assert_eq!(media.thread_slowmode, 0);

    for id in [C_TEXT, C_VOICE, C_LINK, C_CATEGORY] {
        let mut app = app_with(&threads());
        open(&mut app, id);
        let page = overview(&app);
        assert!(page.forum.is_none(), "{id:?}");
        assert!(page.age_restriction.is_none(), "{id:?}");
        assert!(page.content_warning.is_none(), "{id:?}");
    }

    // Without MANAGE_CHANNELS nothing of it shows (nor can the Overview open).
    let mut app = app_with(&Setup {
        owner: false,
        permissions: Permissions::VIEW_CHANNEL | Permissions::MANAGE_ROLES,
        ..threads()
    });
    open(&mut app, C_FORUM);
    assert_ne!(settings(&app).tab, ChannelTab::Overview);
}

/// Each forum field is a draft change sent with "Save changes" (`ForumOverviewForm.onSubmit`):
/// the flags whole with the bits the client does not model kept, the reaction `null` once
/// removed; a choice the original does not offer changes nothing.
#[test]
fn forum_fields_patch() {
    use fluxer_proto::{ForumLayout, ForumSortOrder};
    let mut app = app_with(&threads());
    open(&mut app, C_FORUM);
    edit(&mut app, FieldEdit::RequireTag(false));
    edit(&mut app, FieldEdit::DefaultReaction(None));
    edit(
        &mut app,
        FieldEdit::SortOrder(ForumSortOrder::LatestActivity),
    );
    edit(&mut app, FieldEdit::Layout(ForumLayout::List));
    edit(&mut app, FieldEdit::AutoArchive(10_080));
    // 50 s lands on the nearest stop.
    edit(&mut app, FieldEdit::ThreadSlowmode(50));
    // A media channel's switch, a layout and a duration the original does not offer: nothing.
    edit(&mut app, FieldEdit::HideMediaDownload(true));
    edit(&mut app, FieldEdit::Layout(ForumLayout::Default));
    edit(&mut app, FieldEdit::AutoArchive(100));
    let forum = forum_page(&app);
    assert_eq!(forum.layout, Some(ForumLayout::List));
    assert_eq!(forum.auto_archive, 10_080);
    assert_eq!(forum.hide_media_download, None);
    let (_, channel_id, request) = one_update(&save(&mut app));
    assert_eq!(channel_id, C_FORUM);
    assert_eq!(
        request,
        ChannelUpdateRequest {
            flags: Some(1 << 20),
            default_reaction_emoji: Some(None),
            default_sort_order: Some(ForumSortOrder::LatestActivity),
            default_forum_layout: Some(ForumLayout::List),
            default_auto_archive_duration: Some(10_080),
            default_thread_rate_limit_per_user: Some(60),
            ..ChannelUpdateRequest::default()
        }
    );

    // A picked reaction travels as the original names it.
    let mut app = app_with(&threads());
    open(&mut app, C_FORUM);
    edit(&mut app, FieldEdit::DefaultReaction(Some(emoji("🔥"))));
    let (_, _, request) = one_update(&save(&mut app));
    assert_eq!(
        request,
        ChannelUpdateRequest {
            default_reaction_emoji: Some(Some(emoji("🔥"))),
            ..ChannelUpdateRequest::default()
        }
    );
    assert_eq!(
        serde_json::to_value(&request).expect("serialises"),
        json!({"default_reaction_emoji": {"emoji_id": null, "emoji_name": "🔥"}})
    );

    // A media channel: the download switch sets its flag; no layout is ever sent.
    let mut app = app_with(&threads());
    open(&mut app, C_MEDIA);
    edit(&mut app, FieldEdit::Layout(ForumLayout::List));
    edit(&mut app, FieldEdit::HideMediaDownload(true));
    edit(&mut app, FieldEdit::RequireTag(true));
    let (_, _, request) = one_update(&save(&mut app));
    assert_eq!(
        request,
        ChannelUpdateRequest {
            flags: Some(16 | (1 << 15)),
            ..ChannelUpdateRequest::default()
        }
    );

    // Without threads the forum fields cannot change.
    let mut app = app_with(&Setup::default());
    open(&mut app, C_FORUM);
    edit(&mut app, FieldEdit::RequireTag(false));
    assert!(no_update(&save(&mut app)));
}

/// The 18+ section (`AgeRestrictionSection`): the "same as" choice follows the category's
/// own setting, else the community's, and says what that is now; the choice is
/// `nsfw_override` (`null` for "same as").
#[test]
fn age_restriction_choices_and_patch() {
    let mut app = app_with(&threads());
    open(&mut app, C_FORUM);
    let age = overview(&app).age_restriction.expect("18+ section");
    assert_eq!(age.label, "Who can open this channel");
    assert_eq!(age.value, None);
    let texts: Vec<(Option<bool>, &str, &str)> = age
        .choices
        .iter()
        .map(|choice| {
            (
                choice.value,
                choice.label.as_str(),
                choice.description.as_str(),
            )
        })
        .collect();
    assert_eq!(
        texts,
        [
            (
                None,
                "Same as the community",
                "Not 18+ right now. Changes when the community setting changes."
            ),
            (
                Some(true),
                "18+",
                "Members see an 18+ notice before they open it. Members under 18 can't open it."
            ),
            (Some(false), "Not 18+", "Members of any age can open it."),
        ]
    );

    // An 18+ community.
    app.guilds.by_id.get_mut(&GUILD).expect("guild").guild.nsfw = true;
    let age = overview(&app).age_restriction.expect("18+ section");
    assert_eq!(
        age.choices[0].description,
        "18+ right now. Changes when the community setting changes."
    );
    assert_eq!(
        age.choices[2].description,
        "Adults open it without the 18+ notice. Members under 18 can't open any channel in an 18+ community."
    );

    // In a category that says "not 18+".
    let forum = app.channels.by_id.get_mut(&C_FORUM).expect("forum");
    forum.parent_id = Some(C_CATEGORY);
    app.channels
        .by_id
        .get_mut(&C_CATEGORY)
        .expect("category")
        .nsfw_override = Some(false);
    let age = overview(&app).age_restriction.expect("18+ section");
    assert_eq!(age.choices[0].label, "Same as the Text category");
    assert_eq!(
        age.choices[0].description,
        "Not 18+ right now. Changes when the category changes. Members under 18 can't open any channel in an 18+ community."
    );

    edit(&mut app, FieldEdit::AgeRestriction(Some(true)));
    assert_eq!(
        overview(&app).age_restriction.expect("18+").value,
        Some(true)
    );
    let (_, _, request) = one_update(&save(&mut app));
    assert_eq!(
        request,
        ChannelUpdateRequest {
            nsfw_override: Some(Some(true)),
            ..ChannelUpdateRequest::default()
        }
    );
    let mut answered = store_channel(&app, C_FORUM);
    answered.nsfw_override = Some(true);
    answer(&mut app, &answered);
    assert!(!settings(&app).overview.saving);
    edit(&mut app, FieldEdit::AgeRestriction(None));
    let (_, _, request) = one_update(&save(&mut app));
    assert_eq!(
        serde_json::to_value(&request).expect("serialises"),
        json!({"nsfw_override": null})
    );
}

/// The content warning section (`ContentWarningSection`): the community's or the
/// category's warning shows while the channel has none of its own; the switch gives it one,
/// whose text is sent trimmed (empty is `null`, the default text).
#[test]
fn content_warning_inherited_and_own() {
    use fluxer_proto::ContentWarningLevel;
    let mut app = app_with(&threads());
    open(&mut app, C_FORUM);
    let warning = overview(&app).content_warning.expect("content warning");
    assert_eq!(warning.inherited, None);
    assert_eq!(warning.switch_label, "Show a content warning");
    assert!(!warning.on);
    assert_eq!(warning.text, None);

    // The community warns, without text of its own.
    let guild = &mut app.guilds.by_id.get_mut(&GUILD).expect("guild").guild;
    guild.content_warning_level = ContentWarningLevel::ContentWarning;
    let warning = overview(&app).content_warning.expect("content warning");
    let inherited = warning.inherited.expect("the community's");
    assert_eq!(inherited.source, "Members see the community's warning.");
    assert_eq!(inherited.text, "This contains sensitive content.");
    assert_eq!(
        inherited.remove,
        "To remove it, turn it off in the community settings."
    );
    assert_eq!(warning.switch_label, "Use different text in this channel");

    // The category warns, with its text.
    let forum = app.channels.by_id.get_mut(&C_FORUM).expect("forum");
    forum.parent_id = Some(C_CATEGORY);
    let category = app.channels.by_id.get_mut(&C_CATEGORY).expect("category");
    category.content_warning_level = ContentWarningLevel::ContentWarning;
    category.content_warning_text = Some("Spoilers.".to_owned());
    let inherited = overview(&app)
        .content_warning
        .expect("content warning")
        .inherited
        .expect("the category's");
    assert_eq!(inherited.source, "Members see the Text category's warning.");
    assert_eq!(inherited.text, "Spoilers.");
    assert_eq!(
        inherited.remove,
        "To remove it, turn it off in the Text category."
    );

    // Its own: the inherited one gives way to the text field.
    edit(&mut app, FieldEdit::ContentWarning(true));
    edit(
        &mut app,
        FieldEdit::ContentWarningText(format!("  Gore.{}", "x".repeat(300))),
    );
    let warning = overview(&app).content_warning.expect("content warning");
    assert_eq!(warning.inherited, None);
    assert!(warning.on);
    assert_eq!(
        warning.text.as_ref().map(|text| text.chars().count()),
        Some(200)
    );
    edit(
        &mut app,
        FieldEdit::ContentWarningText("  Gore.  ".to_owned()),
    );
    let (_, _, request) = one_update(&save(&mut app));
    assert_eq!(
        request,
        ChannelUpdateRequest {
            content_warning_level: Some(ContentWarningLevel::ContentWarning),
            content_warning_text: Some(Some("Gore.".to_owned())),
            ..ChannelUpdateRequest::default()
        }
    );
    let mut answered = store_channel(&app, C_FORUM);
    answered.content_warning_level = ContentWarningLevel::ContentWarning;
    answered.content_warning_text = Some("Gore.".to_owned());
    answer(&mut app, &answered);
    edit(&mut app, FieldEdit::ContentWarningText("   ".to_owned()));
    edit(&mut app, FieldEdit::ContentWarning(false));
    let (_, _, request) = one_update(&save(&mut app));
    assert_eq!(
        serde_json::to_value(&request).expect("serialises"),
        json!({"content_warning_level": 0, "content_warning_text": null})
    );
}

fn tag_action(app: &mut App, action: ChannelAdminAction) -> Vec<Effect> {
    channel_action(app, action)
}

fn tag_editor(app: &App) -> flaxative_core::admin::forum_settings::TagEditorModel {
    channel::tag_editor_model(app).expect("tag editor open")
}

/// The one tag request among `effects`.
fn one_tag_request(effects: &[Effect]) -> (EffectId, ApiRequest) {
    let all: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => matches!(
                req,
                ApiRequest::CreateForumTag { .. }
                    | ApiRequest::UpdateForumTag { .. }
                    | ApiRequest::DeleteForumTag { .. }
            )
            .then(|| (*id, req.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(all.len(), 1, "one tag request in {effects:?}");
    all.into_iter().next().expect("one")
}

/// The tag editor (`ForumTagEditModal`): "Add tag" opens it empty, a pencil with the tag's
/// values; "Save" sends the name trimmed with every field, "Delete tag" the delete; the
/// forum coming back closes it, a refusal keeps it open with the toast.
#[test]
fn tag_editor_create_update_delete() {
    use flaxative_core::admin::channel::TagEdit;
    use flaxative_core::admin::forum_settings::TagBusy;
    use fluxer_proto::models::ForumTagRequest;
    let mut app = app_with(&threads());
    open(&mut app, C_FORUM);

    tag_action(&mut app, ChannelAdminAction::OpenTagEditor { tag_id: None });
    let editor = tag_editor(&app);
    assert_eq!(editor.title, "Create tag");
    assert!(!editor.can_delete);
    assert!(!editor.can_save, "no name yet");
    assert!(tag_action(&mut app, ChannelAdminAction::SaveTag).is_empty());
    tag_action(
        &mut app,
        ChannelAdminAction::EditTag(TagEdit::Name(format!("  Question{}", "?".repeat(60)))),
    );
    assert_eq!(tag_editor(&app).name.chars().count(), 50);
    tag_action(
        &mut app,
        ChannelAdminAction::EditTag(TagEdit::Name("  Question  ".to_owned())),
    );
    tag_action(
        &mut app,
        ChannelAdminAction::EditTag(TagEdit::Emoji(Some(emoji("❓")))),
    );
    tag_action(
        &mut app,
        ChannelAdminAction::EditTag(TagEdit::Moderated(true)),
    );
    let (_, request) = one_tag_request(&tag_action(&mut app, ChannelAdminAction::SaveTag));
    let ApiRequest::CreateForumTag { channel_id, tag } = request else {
        panic!("a create: {request:?}");
    };
    assert_eq!(channel_id, C_FORUM);
    assert_eq!(
        tag,
        ForumTagRequest {
            name: "Question".to_owned(),
            moderated: true,
            emoji_id: None,
            emoji_name: Some("❓".to_owned()),
        }
    );
    assert_eq!(tag_editor(&app).busy, Some(TagBusy::Save));
    assert!(!tag_editor(&app).can_save);
    let forum = store_channel(&app, C_FORUM);
    app.apply(CoreEvent::Api(ApiResult::ForumTagsChanged(Box::new(
        forum.clone(),
    ))));
    assert!(channel::tag_editor_model(&app).is_none());

    // A pencil: the tag's values; "Delete tag" sends the delete. A refusal keeps the
    // editor with the toast; "Cancel" closes it.
    tag_action(
        &mut app,
        ChannelAdminAction::OpenTagEditor {
            tag_id: Some(TAG_NEWS),
        },
    );
    let editor = tag_editor(&app);
    assert_eq!(editor.title, "Edit tag");
    assert_eq!(editor.name, "News");
    assert!(editor.moderated);
    assert_eq!(editor.emoji, None);
    assert!(editor.can_delete);
    let (id, request) = one_tag_request(&tag_action(&mut app, ChannelAdminAction::DeleteTag));
    assert!(
        matches!(request, ApiRequest::DeleteForumTag { channel_id, tag_id }
            if channel_id == C_FORUM && tag_id == TAG_NEWS),
        "{request:?}"
    );
    refuse(&mut app, id, "UNKNOWN_TAG", "Unknown tag");
    assert_eq!(tag_editor(&app).busy, None);
    assert_eq!(
        app.admin.toast.as_deref(),
        Some("Couldn't save the tag: Unknown tag")
    );
    tag_action(
        &mut app,
        ChannelAdminAction::EditTag(TagEdit::Moderated(false)),
    );
    let (_, request) = one_tag_request(&tag_action(&mut app, ChannelAdminAction::SaveTag));
    let ApiRequest::UpdateForumTag {
        channel_id,
        tag_id,
        tag,
    } = request
    else {
        panic!("an update: {request:?}");
    };
    assert_eq!((channel_id, tag_id), (C_FORUM, TAG_NEWS));
    assert_eq!(
        tag,
        ForumTagRequest {
            name: "News".to_owned(),
            moderated: false,
            emoji_id: None,
            emoji_name: None,
        }
    );
    admin(&mut app, AdminAction::CloseModal);
    assert!(channel::tag_editor_model(&app).is_none());

    // A forum with 20 tags takes no more; a tag it does not have opens nothing.
    let forum = app.channels.by_id.get_mut(&C_FORUM).expect("forum");
    let tag = forum.available_tags[0].clone();
    forum.available_tags = (0..20)
        .map(|n| fluxer_proto::models::ForumTag {
            id: Snowflake(TAG_BUG.0 + 100 + n),
            ..tag.clone()
        })
        .collect();
    assert!(!forum_page(&app).can_add_tag);
    tag_action(&mut app, ChannelAdminAction::OpenTagEditor { tag_id: None });
    assert!(channel::tag_editor_model(&app).is_none());
    tag_action(
        &mut app,
        ChannelAdminAction::OpenTagEditor {
            tag_id: Some(Snowflake(42)),
        },
    );
    assert!(channel::tag_editor_model(&app).is_none());
}
