//! Member cosmetics moderation (Member cosmetics plan Task 32; spec §5.8, §6.3): the
//! Moderation tab's "Banners from other communities" (`MANAGE_GUILD`), and the member menu's
//! "Block this banner here" (`MANAGE_GUILD`, a banner from elsewhere) and "Reset banner and
//! font" (`MANAGE_NICKNAMES`, over a member the user ranks above, as the server's
//! `checkTargetMember`). None of it shows while the account's server has no member
//! cosmetics.
//!
//! Every store here is on a local instance (`127.0.0.1:4567`, the devserver's address), and
//! no effect of these tests is carried out.

use flaxative_core::admin::AdminAction;
use flaxative_core::admin::guild::GuildTab;
use flaxative_core::cosmetics::CosmeticsError;
use flaxative_core::menus::user::{
    BLOCK_NAMEPLATE_HERE, RESET_MEMBER_COSMETICS, UserMenuContext, cosmetics_rows, user as menu,
};
use flaxative_core::menus::{MenuItemKind, MenuModel};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect, UserAction,
};
use flaxative_ui::screens::entity_settings::guild::moderation::BLOCKED_BANNERS;
use flaxative_ui::screens::entity_settings::guild::moderation::{
    self, Message, RATE_LIMITED_ERROR, blocked_banners,
};
use fluxer_proto::models::CosmeticsCatalogue;
use fluxer_proto::{GatewayEvent, LoginResponse, Permissions, Snowflake, WellKnown};
use serde_json::{Value, json};
use url::Url;

mod headless;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const CATALOGUE: &str = include_str!("../../../fixtures/cosmetics/catalogue.json");

/// The `READY` guild, "Forked".
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The logged-in user (charlie), with the Moderators role.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// ada: the owner, in the variants where the user does not own the guild.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// bob: no role, below the user.
const BOB: Snowflake = Snowflake(1_554_240_000_000_000_003);
/// dora: a member with the Seniors role, above the user's Moderators.
const DORA: Snowflake = Snowflake(1_554_240_000_000_000_008);
/// The Moderators role.
const MODERATORS: &str = "1554245932155928576";
/// "Seniors", a role above Moderators.
const SENIORS: &str = "1554245932155928599";
/// "Harbour lights", a banner of another community; "Fireflies", another of it.
const HARBOUR: Snowflake = Snowflake(1_560_000_000_000_000_301);
const FIREFLIES: Snowflake = Snowflake(1_560_000_000_000_000_302);
/// "Aurora", an instance banner of the catalogue.
const AURORA: Snowflake = Snowflake(1_560_000_000_000_000_101);
/// A banner of "Forked" itself.
const OWN: Snowflake = Snowflake(1_560_000_000_000_000_401);
/// A font of the catalogue.
const FONT: &str = "1560000000000000201";

fn instance() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

/// The discovery document with every endpoint on the local instance and
/// `features.member_cosmetics` as `cosmetics` says.
fn well_known(cosmetics: bool) -> WellKnown {
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", "ws://127.0.0.1:4567")
        .replace("https://fluxer.forked.io", "http://127.0.0.1:4567");
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    document["features"]["member_cosmetics"] = json!(cosmetics);
    serde_json::from_value(document).expect("well_known document")
}

/// A banner the member wears.
fn wearing(nameplate: Option<Snowflake>, font: bool) -> Value {
    let mut cosmetics = json!({});
    if let Some(id) = nameplate {
        cosmetics["nameplate"] = json!({"id": id.0.to_string(), "asset": "c0ffee12"});
    }
    if font {
        cosmetics["name_font"] = json!({
            "id": FONT, "asset": "9a8b7c6d", "format": "ttf", "family": "Cosmetics Sans",
        });
    }
    cosmetics
}

/// The `READY` fixture, `member_cosmetics` in `gateway_features` when `cosmetics`. ada wears
/// "Harbour lights" and a font, bob "Harbour lights", dora (Seniors, above Moderators) a
/// font; the user wears nothing. With `permissions`, ada owns the guild and the user has
/// exactly those through Moderators; without, the user owns it.
fn ready(cosmetics: bool, permissions: Option<Permissions>) -> CoreEvent {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let mut d = frame["d"].clone();
    let features: &[&str] = if cosmetics {
        &["presence_activities", "member_cosmetics"]
    } else {
        &["presence_activities"]
    };
    d["gateway_features"] = json!(features);
    let guild = &mut d["guilds"][0];
    let roles = guild["roles"].as_array_mut().expect("roles");
    roles.push(json!({
        "id": SENIORS, "name": "Seniors", "color": 0, "position": 2, "hoist": false,
        "mentionable": false, "permissions": "0",
    }));
    if let Some(permissions) = permissions {
        for role in roles.iter_mut() {
            role["permissions"] = if role["id"] == json!(MODERATORS) {
                json!(permissions.bits().to_string())
            } else {
                json!("0")
            };
        }
        guild["properties"]["owner_id"] = json!(ADA.0.to_string());
    }
    let members = guild["members"].as_array_mut().expect("members");
    let mut dora = members
        .iter()
        .find(|member| member["user"]["id"] == json!(BOB.0.to_string()))
        .cloned()
        .expect("bob");
    dora["user"]["id"] = json!(DORA.0.to_string());
    dora["user"]["username"] = json!("dora");
    dora["roles"] = json!([SENIORS]);
    dora["cosmetics"] = wearing(None, true);
    members.push(dora);
    for member in members.iter_mut() {
        if member["user"]["id"] == json!(ADA.0.to_string()) {
            member["cosmetics"] = wearing(Some(HARBOUR), true);
        } else if member["user"]["id"] == json!(BOB.0.to_string()) {
            member["cosmetics"] = wearing(Some(HARBOUR), false);
        }
    }
    CoreEvent::Gateway(GatewayEvent::from_dispatch("READY", d).expect("READY"))
}

/// A store after `READY`, on an instance with member cosmetics when `cosmetics`, with the
/// user's `permissions` in the guild (`None`: the owner's).
fn app(cosmetics: bool, permissions: Option<Permissions>) -> App {
    let mut app = App::new(CoreConfig::new(instance()));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: secrecy::SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(cosmetics))));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login fixture");
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    app.apply(ready(cosmetics, permissions));
    assert_eq!(app.session.user().map(|user| user.id), Some(ME));
    assert_eq!(app.cosmetics_supported(), cosmetics);
    app
}

/// Community settings of the guild opened on Moderation, and its blocklist answered.
fn moderation_open(app: &mut App, blocked: &[Snowflake]) -> Vec<Effect> {
    let effects = app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Moderation),
        },
    )));
    // The fetch's id (none without the capability, or once the list is known).
    let fetch = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::NameplateBlocklist(_),
            } => Some(*id),
            _ => None,
        })
        .unwrap_or(UNASKED);
    app.apply(CoreEvent::Api(ApiResult::NameplateBlocklist {
        id: fetch,
        guild_id: GUILD,
        nameplate_ids: blocked.to_vec(),
    }));
    effects
}

/// The effect id of a blocklist answer the store did not ask for (a later one): newer than
/// every save.
const UNASKED: flaxative_core::EffectId = flaxative_core::EffectId(u64::MAX);

fn member_menu(app: &App, user: Snowflake) -> MenuModel {
    menu(
        app,
        UserMenuContext {
            user_id: user,
            guild_id: Some(GUILD),
            channel_id: None,
            message: None,
        },
    )
}

/// The action of the row `label` of `model`, if it has one, as its `Debug` (`UserAction` has
/// no `PartialEq`).
fn row_action(model: &MenuModel, label: &str) -> Option<String> {
    model
        .groups
        .iter()
        .flatten()
        .find(|item| item.label == label)
        .map(|item| match &item.kind {
            MenuItemKind::Action(action) => debug(action),
            other => panic!("{label:?} is not an action row: {other:?}"),
        })
}

fn debug<T: std::fmt::Debug>(value: &T) -> String {
    format!("{value:?}")
}

fn cosmetics_requests(effects: &[Effect]) -> Vec<ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } if req.is_cosmetics() => Some(req.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn blocked_list_editable_with_manage_guild() {
    let mut app = app(true, Some(Permissions::MANAGE_GUILD));
    let effects = moderation_open(&mut app, &[FIREFLIES, HARBOUR]);
    // Opening the settings asked for the list.
    assert_eq!(
        debug(&cosmetics_requests(&effects)),
        debug(&vec![ApiRequest::NameplateBlocklist(GUILD)])
    );
    let blocked = blocked_banners(&app, GUILD).expect("the section, with MANAGE_GUILD");
    assert_eq!(blocked.guild_id, GUILD);
    let named = |blocked: &moderation::BlockedBanners| -> Vec<(Snowflake, Option<String>)> {
        blocked
            .rows
            .iter()
            .map(|row| (row.id, row.name.clone()))
            .collect()
    };
    assert_eq!(named(&blocked), vec![(HARBOUR, None), (FIREFLIES, None)]);
    assert_eq!(blocked.error, None);

    // "Remove" saves the list without it.
    let actions = moderation::update(Message::Unblock(HARBOUR), &app);
    assert_eq!(
        debug(&actions),
        debug(&vec![UserAction::SetNameplateBlocklist {
            guild: GUILD,
            ids: vec![FIREFLIES],
        }])
    );
    let effects = app.apply(CoreEvent::User(actions[0].clone()));
    assert_eq!(
        debug(&cosmetics_requests(&effects)),
        debug(&vec![ApiRequest::SetNameplateBlocklist {
            guild_id: GUILD,
            nameplate_ids: vec![FIREFLIES],
        }])
    );
    // A banner the list does not hold changes nothing.
    assert!(moderation::update(Message::Unblock(AURORA), &app).is_empty());

    // A refused save is said under the list.
    let failed = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, req } if req.is_cosmetics() => Some(*id),
            _ => None,
        })
        .expect("the save");
    clock_at(&mut app, 0);
    app.apply(CoreEvent::EffectFailed {
        id: failed,
        error: CoreError::RateLimited {
            retry_after: std::time::Duration::from_secs(40),
        },
    });
    assert!(matches!(
        app.cosmetics.moderation_error(GUILD),
        Some(&CosmeticsError::RateLimited {
            retry_after: Some(wait),
            ..
        }) if wait == std::time::Duration::from_secs(40)
    ));
    assert_eq!(
        blocked_banners(&app, GUILD).and_then(|blocked| blocked.error),
        Some("You're doing that too often. Try again in 40 seconds.".to_owned())
    );
    clock_at(&mut app, 36_000);
    assert_eq!(
        blocked_banners(&app, GUILD).and_then(|blocked| blocked.error),
        Some("You're doing that too often. Try again in a few seconds.".to_owned())
    );
    // Without a wait, the sentence of before.
    let effects = app.apply(CoreEvent::User(actions[0].clone()));
    let failed = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, req } if req.is_cosmetics() => Some(*id),
            _ => None,
        })
        .expect("the save");
    app.apply(CoreEvent::EffectFailed {
        id: failed,
        error: CoreError::RateLimited {
            retry_after: std::time::Duration::ZERO,
        },
    });
    assert_eq!(
        blocked_banners(&app, GUILD).and_then(|blocked| blocked.error),
        Some(RATE_LIMITED_ERROR.to_owned())
    );

    // A banner a list of the store names is shown by its name.
    let catalogue: CosmeticsCatalogue = serde_json::from_str(CATALOGUE).expect("catalogue");
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue)));
    app.apply(CoreEvent::Api(ApiResult::NameplateBlocklist {
        id: UNASKED,
        guild_id: GUILD,
        nameplate_ids: vec![AURORA],
    }));
    let blocked = blocked_banners(&app, GUILD).expect("the section");
    assert_eq!(named(&blocked), vec![(AURORA, Some("Aurora".to_owned()))]);

    // Without MANAGE_GUILD there is no section (and the tab is not offered either).
    let app = app_without_manage_guild();
    assert_eq!(blocked_banners(&app, GUILD), None);
}

/// The blocklist saves `effects` carry.
fn saved_lists(effects: &[Effect]) -> Vec<Vec<Snowflake>> {
    cosmetics_requests(effects)
        .into_iter()
        .filter_map(|req| match req {
            ApiRequest::SetNameplateBlocklist { nameplate_ids, .. } => Some(nameplate_ids),
            _ => None,
        })
        .collect()
}

/// "Remove" while a save is on its way builds on the list that save sent, as a block does:
/// neither a removal nor a block sent before the answer is undone.
#[test]
fn unblock_builds_on_the_save_in_flight() {
    // Two removals before the first answer: the second does not block the first again.
    let mut store = app(true, Some(Permissions::MANAGE_GUILD));
    moderation_open(&mut store, &[FIREFLIES, HARBOUR]);
    let mut sent = Vec::new();
    for id in [HARBOUR, FIREFLIES] {
        for action in moderation::update(Message::Unblock(id), &store) {
            sent.extend(saved_lists(&store.apply(CoreEvent::User(action))));
        }
    }
    assert_eq!(sent, vec![vec![FIREFLIES], vec![]]);
    // The first is already gone from what was sent: removing it again sends nothing.
    assert!(moderation::update(Message::Unblock(HARBOUR), &store).is_empty());

    // A block, then a removal before its answer: the block is kept.
    let mut store = app(true, Some(Permissions::MANAGE_GUILD));
    moderation_open(&mut store, &[FIREFLIES]);
    let effects = store.apply(CoreEvent::User(UserAction::BlockNameplateHere {
        guild: GUILD,
        nameplate: HARBOUR,
    }));
    assert_eq!(saved_lists(&effects), vec![vec![FIREFLIES, HARBOUR]]);
    let mut sent = Vec::new();
    for action in moderation::update(Message::Unblock(FIREFLIES), &store) {
        sent.extend(saved_lists(&store.apply(CoreEvent::User(action))));
    }
    assert_eq!(sent, vec![vec![HARBOUR]]);
}

fn app_without_manage_guild() -> App {
    app(
        true,
        Some(Permissions::MANAGE_NICKNAMES | Permissions::MANAGE_EXPRESSIONS),
    )
}

#[test]
fn hidden_when_unsupported() {
    // The owner, on a server without member cosmetics: no section, no request, no rows.
    let mut app = app(false, None);
    let effects = moderation_open(&mut app, &[HARBOUR]);
    assert!(cosmetics_requests(&effects).is_empty());
    assert_eq!(blocked_banners(&app, GUILD), None);
    assert!(app.cosmetics.blocklists.is_empty());
    for member in [ADA, BOB, DORA, ME] {
        assert!(cosmetics_rows(&app, GUILD, member).is_empty());
        let model = member_menu(&app, member);
        assert_eq!(row_action(&model, BLOCK_NAMEPLATE_HERE), None);
        assert_eq!(row_action(&model, RESET_MEMBER_COSMETICS), None);
    }
    // The page draws only its own sections.
    assert!(!page_texts(&app).iter().any(|text| text == BLOCKED_BANNERS));
}

/// The texts of the open community settings, tall enough for the whole page.
fn page_texts(app: &App) -> Vec<String> {
    use flaxative_ui::screens::entity_settings::guild;
    let model = guild::model(app).expect("community settings are open");
    let media = flaxative_ui::screens::main::media::State::default();
    let state = guild::State::default();
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 2400.0));
    let mut frame = harness.frame(guild::view(app, &model, &state, &media));
    harness.texts(&mut frame)
}

/// Clicks the last text `label` of the open community settings; what the screen tells the
/// store.
fn click_last(app: &App, label: &str) -> Vec<UserAction> {
    use flaxative_ui::screens::entity_settings::guild;
    let model = guild::model(app).expect("community settings are open");
    let media = flaxative_ui::screens::main::media::State::default();
    let mut state = guild::State::default();
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 2400.0));
    let messages = {
        let mut frame = harness.frame(guild::view(app, &model, &state, &media));
        let at = harness
            .placed(&mut frame)
            .into_iter()
            .rev()
            .find(|(text, _)| text == label)
            .map(|(_, bounds)| bounds.center())
            .unwrap_or_else(|| panic!("no text {label:?}"));
        harness.click(&mut frame, at, iced::mouse::Button::Left)
    };
    messages
        .into_iter()
        .flat_map(|message| guild::update(&mut state, message, app))
        .collect()
}

#[test]
fn blocked_list_drawn_and_remove_clicked() {
    use flaxative_ui::screens::entity_settings::guild::moderation::{
        NO_BLOCKED_BANNERS, REMOVE_BLOCKED_BANNER,
    };
    let mut app = app(true, None);
    moderation_open(&mut app, &[]);
    let texts = page_texts(&app);
    let title = texts
        .iter()
        .position(|text| text == BLOCKED_BANNERS)
        .expect("the section");
    assert!(texts[title..].iter().any(|text| text == NO_BLOCKED_BANNERS));

    app.apply(CoreEvent::Api(ApiResult::NameplateBlocklist {
        id: UNASKED,
        guild_id: GUILD,
        nameplate_ids: vec![HARBOUR, FIREFLIES],
    }));
    let texts = page_texts(&app);
    let title = texts
        .iter()
        .position(|text| text == BLOCKED_BANNERS)
        .expect("the section");
    let section: Vec<&str> = texts[title..].iter().map(String::as_str).collect();
    assert!(
        section.contains(&HARBOUR.0.to_string().as_str()),
        "{section:?}"
    );
    assert!(
        section.contains(&FIREFLIES.0.to_string().as_str()),
        "{section:?}"
    );
    assert_eq!(
        section
            .iter()
            .filter(|text| **text == REMOVE_BLOCKED_BANNER)
            .count(),
        2
    );
    // The last "Remove" is the second row's: Fireflies (the ids sorted).
    assert_eq!(
        debug(&click_last(&app, REMOVE_BLOCKED_BANNER)),
        debug(&vec![UserAction::SetNameplateBlocklist {
            guild: GUILD,
            ids: vec![HARBOUR],
        }])
    );
}

#[test]
fn block_here_shown_for_a_worn_external_banner_with_manage_guild() {
    let mut app = app(true, Some(Permissions::MANAGE_GUILD));
    // bob wears "Harbour lights", from another community.
    assert_eq!(
        row_action(&member_menu(&app, BOB), BLOCK_NAMEPLATE_HERE),
        Some(debug(&UserAction::BlockNameplateHere {
            guild: GUILD,
            nameplate: HARBOUR,
        }))
    );
    // dora wears only a font: nothing to block.
    assert_eq!(
        row_action(&member_menu(&app, DORA), BLOCK_NAMEPLATE_HERE),
        None
    );
    // Once the community blocks it, the row is gone.
    moderation_open(&mut app, &[HARBOUR]);
    assert_eq!(
        row_action(&member_menu(&app, BOB), BLOCK_NAMEPLATE_HERE),
        None
    );

    // A banner of the community itself is not one from elsewhere; the reset still is
    // offered (the owner may reset anyone).
    let app = app_with_own_banner_worn();
    let model = member_menu(&app, BOB);
    assert_eq!(row_action(&model, BLOCK_NAMEPLATE_HERE), None);
    assert!(row_action(&model, RESET_MEMBER_COSMETICS).is_some());
    // The row needs MANAGE_GUILD.
    let app = app_without_manage_guild();
    assert_eq!(
        row_action(&member_menu(&app, BOB), BLOCK_NAMEPLATE_HERE),
        None
    );
}

/// The owner's store, bob wearing [`OWN`], a banner of "Forked" whose list the store holds
/// (`GUILD_NAMEPLATES_UPDATE`).
fn app_with_own_banner_worn() -> App {
    let mut app = app(true, None);
    let update = json!({
        "guild_id": GUILD.0.to_string(),
        "nameplates": [{
            "id": OWN.0.to_string(), "guild_id": GUILD.0.to_string(), "name": "Forked flag",
            "asset": "0badf00d", "animated": false,
        }],
    });
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("GUILD_NAMEPLATES_UPDATE", update).expect("update"),
    ));
    let member = app
        .guilds
        .by_id
        .get(&GUILD)
        .and_then(|record| record.members.get(&BOB))
        .cloned()
        .expect("bob");
    let mut member = serde_json::to_value(member).expect("member");
    member["cosmetics"] = wearing(Some(OWN), false);
    member["guild_id"] = json!(GUILD.0.to_string());
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("GUILD_MEMBER_UPDATE", member).expect("member update"),
    ));
    assert!(
        app.guilds.by_id[&GUILD].members[&BOB]
            .cosmetics
            .as_ref()
            .and_then(|cosmetics| cosmetics.nameplate.as_ref())
            .is_some_and(|plate| plate.id == OWN)
    );
    app
}

#[test]
fn reset_shown_with_manage_nicknames_when_member_has_cosmetics() {
    let app = app(true, Some(Permissions::MANAGE_NICKNAMES));
    // bob (no role, below the user) wears a banner.
    assert_eq!(
        row_action(&member_menu(&app, BOB), RESET_MEMBER_COSMETICS),
        Some(debug(&UserAction::ResetMemberCosmetics {
            guild: GUILD,
            user: BOB,
        }))
    );
    // The owner, and a member above the user, are not the user's to reset: the server's
    // `checkTargetMember` would refuse it (review of Task 21).
    assert_eq!(
        row_action(&member_menu(&app, ADA), RESET_MEMBER_COSMETICS),
        None
    );
    assert_eq!(
        row_action(&member_menu(&app, DORA), RESET_MEMBER_COSMETICS),
        None
    );
    // The user wears nothing: nothing to reset.
    assert_eq!(
        row_action(&member_menu(&app, ME), RESET_MEMBER_COSMETICS),
        None
    );
    // Without MANAGE_NICKNAMES, no row.
    let app = self::app(true, Some(Permissions::MANAGE_GUILD));
    assert_eq!(
        row_action(&member_menu(&app, BOB), RESET_MEMBER_COSMETICS),
        None
    );
    // The owner may reset anyone wearing something, the member above the user included.
    let app = self::app(true, None);
    for member in [ADA, BOB, DORA] {
        assert_eq!(
            row_action(&member_menu(&app, member), RESET_MEMBER_COSMETICS),
            Some(debug(&UserAction::ResetMemberCosmetics {
                guild: GUILD,
                user: member,
            })),
            "{member:?}"
        );
    }
}

#[test]
fn cosmetics_rows_make_their_own_group_after_moderation() {
    let app = app(true, None);
    let model = member_menu(&app, BOB);
    let labels: Vec<Vec<&str>> = model
        .groups
        .iter()
        .map(|group| group.iter().map(|item| item.label.as_str()).collect())
        .collect();
    let group = labels
        .iter()
        .position(|group| group.contains(&BLOCK_NAMEPLATE_HERE))
        .expect("the cosmetics group");
    assert_eq!(
        labels[group],
        vec![BLOCK_NAMEPLATE_HERE, RESET_MEMBER_COSMETICS]
    );
    assert!(labels[group - 1].contains(&"Kick member"), "{labels:?}");
}

/// The drawn row of `label` in `model`, as `menus::Message::Pick` names it.
fn row_index(model: &MenuModel, label: &str) -> usize {
    model
        .flatten()
        .iter()
        .position(
            |row| matches!(row, flaxative_core::menus::MenuRow::Item(item) if item.label == label),
        )
        .unwrap_or_else(|| panic!("no row {label:?}"))
}

/// The member menu of `user` opened, and its row `label` clicked: what the store is told.
fn pick_in_menu(
    state: &mut flaxative_ui::screens::main::menus::State,
    app: &App,
    user: Snowflake,
    label: &str,
) -> Vec<UserAction> {
    use flaxative_ui::screens::main::menus::{self, Target};
    let context = UserMenuContext {
        user_id: user,
        guild_id: Some(GUILD),
        channel_id: None,
        message: None,
    };
    menus::update(
        state,
        menus::Message::Open {
            target: Target::User(context),
            position: iced::Point::ORIGIN,
        },
        app,
        false,
    );
    let row = row_index(&member_menu(app, user), label);
    menus::update(state, menus::Message::Pick(row), app, false)
}

fn effect_ids(effects: &[Effect]) -> Vec<flaxative_core::EffectId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } if req.is_cosmetics() => Some(*id),
            _ => None,
        })
        .collect()
}

/// UI review findings 5 and 6: "Block this banner here" asks first, with the generic
/// confirm; Cancel sends nothing; the confirm's button sends it, and its result shows as the
/// menus' toast on the main screen: done once the community's blocklist holds it.
#[test]
fn block_here_asks_first_and_says_when_it_is_done() {
    use flaxative_ui::screens::main::menus::{self, cosmetics as menu_cosmetics};
    use flaxative_ui::screens::main::message_actions::confirm;
    let mut store = app(true, Some(Permissions::MANAGE_GUILD));
    let mut state = menus::State::default();
    // The click asks first.
    assert!(pick_in_menu(&mut state, &store, BOB, BLOCK_NAMEPLATE_HERE).is_empty());
    let shown = menu_cosmetics::confirm_model(&state, &store).expect("the confirm");
    assert_eq!(shown.title, BLOCK_NAMEPLATE_HERE);
    assert_eq!(shown.body, menu_cosmetics::BLOCK_CONFIRM_BODY);
    assert_eq!(shown.primary, menu_cosmetics::BLOCK_CONFIRM_BUTTON);
    assert!(shown.danger);
    // Drawn over the main screen.
    {
        let mut harness = headless::Harness::new();
        let mut frame = harness.frame(menus::over(iced::widget::space().into(), &state, &store, 0));
        let texts = harness.texts(&mut frame);
        for expected in [
            BLOCK_NAMEPLATE_HERE,
            menu_cosmetics::BLOCK_CONFIRM_BODY,
            menu_cosmetics::BLOCK_CONFIRM_BUTTON,
            "Cancel",
        ] {
            assert!(
                texts.iter().any(|text| text == expected),
                "{expected:?} in {texts:?}"
            );
        }
    }
    // Cancel: nothing sent, the confirm closed.
    let cancel = menus::update(
        &mut state,
        menus::Message::CosmeticsConfirm(confirm::Message::Cancel),
        &store,
        false,
    );
    assert!(cancel.is_empty());
    assert_eq!(menu_cosmetics::confirm_model(&state, &store), None);

    // Again, and confirmed: the block is sent.
    assert!(pick_in_menu(&mut state, &store, BOB, BLOCK_NAMEPLATE_HERE).is_empty());
    let sent = menus::update(
        &mut state,
        menus::Message::CosmeticsConfirm(confirm::Message::Confirm),
        &store,
        false,
    );
    assert_eq!(
        debug(&sent),
        debug(&vec![UserAction::BlockNameplateHere {
            guild: GUILD,
            nameplate: HARBOUR,
        }])
    );
    assert_eq!(menu_cosmetics::confirm_model(&state, &store), None);
    let mut effects = Vec::new();
    for action in sent {
        effects.extend(store.apply(CoreEvent::User(action)));
    }
    // Nothing to say while it is on its way (the store first fetches the list).
    state.follow_cosmetics(&store);
    state.sync(1_000);
    assert_eq!(state.toast(1_000), None);
    assert_eq!(effect_ids(&effects).len(), 1, "the blocklist's fetch");
    let fetch = effect_ids(&effects)[0];
    let effects = store.apply(CoreEvent::Api(ApiResult::NameplateBlocklist {
        id: fetch,
        guild_id: GUILD,
        nameplate_ids: vec![],
    }));
    assert_eq!(saved_lists(&effects), vec![vec![HARBOUR]]);
    let save = effect_ids(&effects)[0];
    state.follow_cosmetics(&store);
    assert_eq!(state.toast(1_000), None);
    store.apply(CoreEvent::Api(ApiResult::NameplateBlocklistSaved {
        id: save,
        guild_id: GUILD,
        nameplate_ids: vec![HARBOUR],
    }));
    state.follow_cosmetics(&store);
    state.sync(1_001);
    assert_eq!(state.toast(1_001), Some(menu_cosmetics::BLOCKED_TOAST));
    // Said once.
    state.sync(1_010);
    state.follow_cosmetics(&store);
    state.sync(1_010);
    assert_eq!(state.toast(1_010), None);
}

/// "Reset banner and font" asks first too; a refusal shows with the server's reason.
#[test]
fn reset_asks_first_and_says_why_it_was_refused() {
    use flaxative_ui::screens::main::menus::{self, cosmetics as menu_cosmetics};
    use flaxative_ui::screens::main::message_actions::confirm;
    let mut store = app(true, Some(Permissions::MANAGE_NICKNAMES));
    let mut state = menus::State::default();
    assert!(pick_in_menu(&mut state, &store, BOB, RESET_MEMBER_COSMETICS).is_empty());
    let shown = menu_cosmetics::confirm_model(&state, &store).expect("the confirm");
    assert_eq!(shown.title, RESET_MEMBER_COSMETICS);
    assert_eq!(
        shown.body,
        menu_cosmetics::reset_confirm_body(Some(
            &flaxative_core::selectors::members::display_name(&store, BOB, Some(GUILD))
        ))
    );
    assert_eq!(shown.primary, menu_cosmetics::RESET_CONFIRM_BUTTON);
    let sent = menus::update(
        &mut state,
        menus::Message::CosmeticsConfirm(confirm::Message::Confirm),
        &store,
        false,
    );
    assert_eq!(
        debug(&sent),
        debug(&vec![UserAction::ResetMemberCosmetics {
            guild: GUILD,
            user: BOB,
        }])
    );
    let mut effects = Vec::new();
    for action in sent {
        effects.extend(store.apply(CoreEvent::User(action)));
    }
    let id = effect_ids(&effects)[0];
    store.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 403,
            code: Some("MISSING_PERMISSIONS".to_owned()),
            message: "Missing permissions".to_owned(),
        },
    });
    state.follow_cosmetics(&store);
    state.sync(2_000);
    assert_eq!(
        state.toast(2_000),
        Some(menu_cosmetics::reset_refused("Missing permissions").as_str())
    );

    // Confirmed again and taken: done once the member wears nothing.
    assert!(pick_in_menu(&mut state, &store, BOB, RESET_MEMBER_COSMETICS).is_empty());
    let sent = menus::update(
        &mut state,
        menus::Message::CosmeticsConfirm(confirm::Message::Confirm),
        &store,
        false,
    );
    for action in sent {
        store.apply(CoreEvent::User(action));
    }
    state.follow_cosmetics(&store);
    state.sync(2_010);
    assert_eq!(state.toast(2_010), None);
    let member = store
        .guilds
        .by_id
        .get(&GUILD)
        .and_then(|record| record.members.get(&BOB))
        .cloned()
        .expect("bob");
    let mut member = serde_json::to_value(member).expect("member");
    member["cosmetics"] = json!({});
    member["guild_id"] = json!(GUILD.0.to_string());
    store.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("GUILD_MEMBER_UPDATE", member).expect("member update"),
    ));
    state.follow_cosmetics(&store);
    state.sync(2_011);
    assert_eq!(state.toast(2_011), Some(menu_cosmetics::RESET_TOAST));
}

/// UI review finding 7: "Banners from other communities" names each banner and shows its
/// still picture where a list of the store knows it (here the catalogue's "Aurora"), and says
/// "Unknown banner", its id muted under it, where none does: never a bare id as the name.
#[test]
fn blocked_banners_show_their_name_and_picture_else_unknown_banner() {
    let mut app = app(true, None);
    moderation_open(&mut app, &[AURORA, HARBOUR]);
    let catalogue: CosmeticsCatalogue = serde_json::from_str(CATALOGUE).expect("catalogue");
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue)));
    let blocked = blocked_banners(&app, GUILD).expect("the section");
    let aurora = blocked
        .rows
        .iter()
        .find(|row| row.id == AURORA)
        .expect("Aurora");
    assert_eq!(aurora.name.as_deref(), Some("Aurora"));
    let still = aurora
        .banner
        .as_ref()
        .expect("Aurora's pictures")
        .still_1x
        .clone();
    let harbour = blocked
        .rows
        .iter()
        .find(|row| row.id == HARBOUR)
        .expect("Harbour lights");
    assert_eq!(harbour.name, None);
    assert_eq!(harbour.banner, None);
    // The stills shown are asked for with the other banners.
    let media = flaxative_ui::screens::main::media::State::default();
    assert_eq!(moderation::wanted(&app, &media), vec![still.clone()]);
    let model = flaxative_ui::screens::main::model(&app);
    let local = flaxative_ui::Local::default();
    let (asked, _) = flaxative_ui::screens::main::media::banners_to_request(&model, &app, &local);
    assert!(asked.contains(&still), "{asked:?}");
    {
        // Only the page's texts, which these tests read off Windows, use it.
        use flaxative_ui::screens::entity_settings::guild::moderation::UNKNOWN_BANNER;
        let texts = page_texts(&app);
        let title = texts
            .iter()
            .position(|text| text == BLOCKED_BANNERS)
            .expect("the section");
        let section = &texts[title..];
        assert!(section.iter().any(|text| text == "Aurora"), "{section:?}");
        assert!(
            section.iter().any(|text| text == UNKNOWN_BANNER),
            "{section:?}"
        );
        // Each id once, muted under its name.
        for id in [AURORA, HARBOUR] {
            let id = id.0.to_string();
            assert_eq!(
                section.iter().filter(|text| **text == id).count(),
                1,
                "{section:?}"
            );
        }
    }
}

/// UI review finding 7: opening Moderation (with the capability and `MANAGE_GUILD`) asks the
/// store for the catalogue and the community lists that name the blocked banners
/// (`OpenCosmeticsPicker`), once per opening.
#[test]
fn opening_moderation_fetches_the_banners_names() {
    use flaxative_core::admin::SettingsTabRef;
    use flaxative_ui::screens::entity_settings::guild;
    let fetch = debug(&vec![UserAction::OpenCosmeticsPicker(GUILD)]);
    let mut app = app(true, Some(Permissions::MANAGE_GUILD));
    let mut state = guild::State::default();
    moderation_open(&mut app, &[HARBOUR]);
    assert_eq!(debug(&state.sync(&app)), fetch);
    assert!(state.sync(&app).is_empty(), "asked once");
    // Another tab, then Moderation again: asked again.
    for tab in [GuildTab::Overview, GuildTab::Moderation] {
        app.apply(CoreEvent::User(UserAction::Admin(AdminAction::SelectTab(
            SettingsTabRef::Guild(tab),
        ))));
        let told = state.sync(&app);
        if tab == GuildTab::Moderation {
            assert_eq!(debug(&told), fetch);
        } else {
            assert!(told.is_empty());
        }
    }
    // Not without MANAGE_GUILD, nor without the capability.
    for mut app in [app_without_manage_guild(), self::app(false, None)] {
        let mut state = guild::State::default();
        moderation_open(&mut app, &[]);
        // No banner names; the Soundboard tab, open instead when the user may open it, asks
        // for its sounds (#1573).
        let told = state.sync(&app);
        assert!(
            told.iter()
                .all(|action| matches!(action, UserAction::LoadGuildSounds(_))),
            "{told:?}"
        );
    }
}

/// UI review finding 17: one wording per case across the cosmetics pages: the rate limit,
/// the banner (or banner or font) that is gone; the ellipsis character, not three dots.
#[test]
fn the_cosmetics_strings_say_one_thing_one_way() {
    use flaxative_ui::screens::entity_settings::guild::banners;
    use flaxative_ui::screens::main::cosmetics_picker;
    assert_eq!(RATE_LIMITED_ERROR, cosmetics_picker::RATE_LIMITED_SAVE);
    assert_eq!(
        banners::RATE_LIMITED_ERROR,
        cosmetics_picker::RATE_LIMITED_SAVE
    );
    assert_eq!(moderation::UNKNOWN_ERROR, cosmetics_picker::UNKNOWN_SAVE);
    assert_eq!(
        banners::UNKNOWN_ERROR,
        "That banner is no longer available."
    );
    assert_eq!(
        cosmetics_picker::UNKNOWN_SAVE,
        "That banner or font is no longer available."
    );
    for text in [banners::UPLOADING, banners::READING] {
        assert!(text.ends_with('…') && !text.contains("..."), "{text:?}");
    }
    // Nobody is told they applied it in 0 communities.
    assert_eq!(
        cosmetics_picker::everywhere_text(0, 0),
        cosmetics_picker::NO_COMMUNITIES
    );
    assert_eq!(
        cosmetics_picker::everywhere_text(0, 2),
        "Not applied: 2 communities block this banner."
    );
    assert_eq!(
        cosmetics_picker::everywhere_text(0, 1),
        "Not applied: 1 community blocks this banner."
    );
}

/// Cosmetics re-check, nit 9: the confirms name what they act on: the banner (by the name a
/// list of the store gives it, else "this banner") and the member (as the member list names
/// them).
#[test]
fn the_confirms_name_the_banner_and_the_member() {
    use flaxative_core::selectors::members::display_name;
    use flaxative_ui::screens::main::menus::{self, cosmetics as menu_cosmetics};

    let mut store = app(true, None);
    let mut state = menus::State::default();
    // The banner's name is not known yet: the generic words.
    assert!(pick_in_menu(&mut state, &store, BOB, BLOCK_NAMEPLATE_HERE).is_empty());
    let shown = menu_cosmetics::confirm_model(&state, &store).expect("the confirm");
    assert_eq!(shown.body, menu_cosmetics::BLOCK_CONFIRM_BODY);
    // Once the community's list names it, the confirm does.
    let mut plates: Vec<fluxer_proto::models::Nameplate> = serde_json::from_str(include_str!(
        "../../../fixtures/cosmetics/guild_nameplates.json"
    ))
    .expect("guild nameplates fixture");
    for plate in &mut plates {
        plate.guild_id = Some(GUILD);
    }
    let name = plates
        .iter()
        .find(|plate| plate.id == HARBOUR)
        .expect("harbour")
        .name
        .clone();
    store.apply(CoreEvent::User(UserAction::OpenCosmeticsPicker(GUILD)));
    store.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: GUILD,
        nameplates: plates,
    }));
    let shown = menu_cosmetics::confirm_model(&state, &store).expect("the confirm");
    assert_eq!(shown.body, menu_cosmetics::block_confirm_body(Some(&name)));
    assert!(
        shown.body.contains(&format!("\u{201c}{name}\u{201d}")),
        "{}",
        shown.body
    );

    let mut state = menus::State::default();
    assert!(pick_in_menu(&mut state, &store, BOB, RESET_MEMBER_COSMETICS).is_empty());
    let shown = menu_cosmetics::confirm_model(&state, &store).expect("the confirm");
    let bob = display_name(&store, BOB, Some(GUILD));
    assert_eq!(shown.body, menu_cosmetics::reset_confirm_body(Some(&bob)));
    assert!(
        shown.body.starts_with(&format!("Take {bob}'s banner")),
        "{}",
        shown.body
    );
    // A name made of nothing printable is not shown.
    assert_eq!(
        menu_cosmetics::reset_confirm_body(Some("\u{202e}\u{200b}")),
        menu_cosmetics::RESET_CONFIRM_BODY
    );
}

/// The store's (and the UI's) clock at `ms` past 2026-11-27T12:00:00Z.
fn clock_at(app: &mut App, ms: i64) {
    let at = fluxer_proto::Timestamp::from_unix_millis(1_795_780_800_000 + ms).expect("time");
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(at));
}

/// A reset refused with a 429: the toast says how long to wait (said once, at the refusal).
#[test]
fn a_rate_limited_reset_toast_says_how_long() {
    use flaxative_ui::screens::main::menus::{self, cosmetics as menu_cosmetics};
    use flaxative_ui::screens::main::message_actions::confirm;
    let mut store = app(true, Some(Permissions::MANAGE_NICKNAMES));
    clock_at(&mut store, 0);
    let mut state = menus::State::default();
    assert!(pick_in_menu(&mut state, &store, BOB, RESET_MEMBER_COSMETICS).is_empty());
    let sent = menus::update(
        &mut state,
        menus::Message::CosmeticsConfirm(confirm::Message::Confirm),
        &store,
        false,
    );
    let mut effects = Vec::new();
    for action in sent {
        effects.extend(store.apply(CoreEvent::User(action)));
    }
    store.apply(CoreEvent::EffectFailed {
        id: effect_ids(&effects)[0],
        error: CoreError::RateLimited {
            retry_after: std::time::Duration::from_secs(91),
        },
    });
    state.follow_cosmetics(&store);
    state.sync(3_000);
    assert_eq!(
        state.toast(3_000),
        Some(
            menu_cosmetics::reset_refused("You're doing that too often. Try again in 2 minutes.")
                .as_str()
        )
    );
}
