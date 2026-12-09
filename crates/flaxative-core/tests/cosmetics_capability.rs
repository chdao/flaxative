//! The member cosmetics capability (Member cosmetics plan, Task 19; the capability rule of
//! the plan's Global Constraints): `Session::member_cosmetics` is set from discovery
//! (`features.member_cosmetics`), replaced by every `READY` (`gateway_features`; a `READY`
//! without the list says no), `false` after a logout and before discovery, kept per account,
//! and while it is `false` the store sends no cosmetics request at all: there is no probe.
//!
//! Every instance here is a local one (the devserver's two worlds, `127.0.0.1:4567` and
//! `localhost:4568`); `flaxative-core` sends nothing itself, and no effect of these tests is
//! carried out.

use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::menus::{self, MenuItem, MenuItemKind, UserMenuContext};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    AccountKey, AccountsStored, AdminAction, ApiRequest, ApiResult, App, Client, ClientAction,
    ClientEvent, ClientLoad, CoreConfig, CoreError, CoreEvent, Effect, LocalSettings,
    MachineSettings, SettingsTab, UserAction,
};
use fluxer_proto::models::{EverywhereAccepted, Nameplate, Patch, ResetCosmetics, SetCosmetics};
use fluxer_proto::{GatewayEvent, LoginResponse, Snowflake, Timestamp, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MEMBER_LIST: &str = include_str!("../../../fixtures/gateway/guild_member_list_update.json");
const MEMBER_WITH_COSMETICS: &str =
    include_str!("../../../fixtures/cosmetics/member_with_cosmetics.json");
const SECOND_WELL_KNOWN: &str = include_str!("../../../fixtures/worlds/second/well_known.json");
const LOGIN_OTTO: &str = include_str!("../../../fixtures/worlds/second/login_ok.json");
const SECOND_READY: &str = include_str!("../../../fixtures/worlds/second/ready.json");
const CATALOGUE: &str = include_str!("../../../fixtures/cosmetics/catalogue.json");
const GUILD_NAMEPLATES: &str = include_str!("../../../fixtures/cosmetics/guild_nameplates.json");
const NAMEPLATES_UPDATE: &str =
    include_str!("../../../fixtures/cosmetics/guild_nameplates_update.json");
/// The store's source, for the list of its `ApiRequest` variants.
const EFFECT_RS: &str = include_str!("../src/effect.rs");

/// The `READY` guild, owned by the user, and its `#general`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Ada, a member of the guild.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);

/// The client's clock: 2026-11-21T19:00:00Z.
const T0: i64 = 1_795_287_600_000;

/// The devserver's first world.
fn first() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

/// The devserver's second world.
fn second() -> Url {
    Url::parse("http://localhost:4568/").expect("instance URL")
}

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

/// The discovery document of `instance`: the fixture's endpoints moved there, with
/// `features.member_cosmetics` as `cosmetics` says (`None`: the key is absent).
fn well_known(instance: &Url, cosmetics: Option<Value>) -> WellKnown {
    let base = instance.as_str().trim_end_matches('/');
    let ws = base.replacen("http", "ws", 1);
    let text = if instance.host_str() == Some("localhost") {
        SECOND_WELL_KNOWN
            .replace("wss://elsewhere.example", &ws)
            .replace("https://elsewhere.example", base)
    } else {
        WELL_KNOWN
            .replace("wss://fluxer.forked.io", &ws)
            .replace("https://fluxer.forked.io", base)
    };
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    match cosmetics {
        Some(value) => document["features"]["member_cosmetics"] = value,
        None => {
            document["features"]
                .as_object_mut()
                .expect("features")
                .remove("member_cosmetics");
        }
    }
    serde_json::from_value(document).expect("well_known document")
}

fn login(fixture: &str) -> LoginResponse {
    serde_json::from_str(fixture).expect("login fixture")
}

/// What `gateway_features` of a `READY` holds.
enum Features {
    /// The key is absent: a gateway from before the list.
    Absent,
    /// The list, as given.
    List(&'static [&'static str]),
}

/// The `READY` of a fixture frame with `features` as its `gateway_features`.
fn ready(fixture: &str, features: &Features) -> CoreEvent {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    let mut d = frame["d"].clone();
    let payload = d.as_object_mut().expect("READY payload");
    match features {
        Features::Absent => {
            payload.remove("gateway_features");
        }
        Features::List(list) => {
            payload.insert("gateway_features".to_owned(), json!(list));
        }
    }
    dispatch("READY", d)
}

fn dispatch(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("well-formed dispatch"))
}

fn submit_login() -> CoreEvent {
    CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    })
}

/// A logged-out store on the devserver's first world.
fn new_app() -> App {
    App::new(CoreConfig::new(first()))
}

/// A store whose discovery said `cosmetics`, logged in, before any `READY`.
fn logged_in(cosmetics: Option<Value>) -> App {
    let mut app = new_app();
    app.apply(submit_login());
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(
        &first(),
        cosmetics,
    ))));
    app.apply(CoreEvent::Api(ApiResult::Login(login(LOGIN_OK))));
    assert!(app.session.user().is_some(), "logged in");
    app
}

#[test]
fn discovery_sets_the_flag() {
    let mut app = new_app();
    assert!(!app.session.member_cosmetics, "before discovery");
    assert!(!app.cosmetics_supported());
    app.apply(submit_login());
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(
        &first(),
        Some(json!(true)),
    ))));
    assert!(app.session.member_cosmetics, "discovery says yes");
    assert!(app.cosmetics_supported());

    // Absent, `false` or not a boolean: not supported.
    for cosmetics in [
        None,
        Some(json!(false)),
        Some(json!("true")),
        Some(json!(1)),
    ] {
        let app = logged_in(cosmetics.clone());
        assert!(!app.session.member_cosmetics, "{cosmetics:?}");
        assert!(!app.cosmetics_supported(), "{cosmetics:?}");
    }
}

#[test]
fn ready_replaces_it() {
    // Discovery says no, the gateway says yes.
    let mut app = logged_in(None);
    assert!(!app.cosmetics_supported());
    app.apply(ready(READY, &Features::List(&["member_cosmetics"])));
    assert!(app.session.member_cosmetics, "READY lists it");
    assert!(app.cosmetics_supported());

    // The next connection's READY lists other features only: no.
    app.apply(ready(READY, &Features::List(&["presence_activities"])));
    assert!(!app.session.member_cosmetics, "READY without the entry");
    assert!(app.session.presence_activities, "the other feature is read");

    // Discovery says yes, the gateway lists it among others.
    let mut app = logged_in(Some(json!(true)));
    app.apply(ready(
        READY,
        &Features::List(&["presence_activities", "member_cosmetics"]),
    ));
    assert!(app.cosmetics_supported());
    // An empty list says no.
    app.apply(ready(READY, &Features::List(&[])));
    assert!(!app.cosmetics_supported(), "an empty list");
}

#[test]
fn ready_without_gateway_features_says_no() {
    // Discovery says yes; the READY of a gateway without the list overrides it.
    let mut app = logged_in(Some(json!(true)));
    assert!(app.cosmetics_supported(), "discovery says yes");
    app.apply(ready(READY, &Features::Absent));
    assert!(!app.session.member_cosmetics, "READY without the list");
    assert!(!app.cosmetics_supported());
}

#[test]
fn logout_clears_it() {
    let mut app = logged_in(Some(json!(true)));
    app.apply(ready(READY, &Features::List(&["member_cosmetics"])));
    assert!(app.cosmetics_supported());
    app.apply(CoreEvent::User(UserAction::Logout));
    assert!(app.session.user().is_none(), "logged out");
    assert!(!app.session.member_cosmetics, "after logout");
    assert!(!app.cosmetics_supported());
}

#[test]
fn failed_login_clears_it() {
    // A login that fails after discovery is a logout: no capability until the next
    // discovery, which decides anew (here another instance's, which does not say so). A
    // logged-out session never holds the flag, so changing the instance (allowed only then)
    // has nothing left to clear.
    let mut app = new_app();
    app.apply(submit_login());
    let effects = app.apply(CoreEvent::Api(ApiResult::Discover(well_known(
        &first(),
        Some(json!(true)),
    ))));
    assert!(app.cosmetics_supported());
    let login_id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::Login { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the login is sent");
    app.apply(CoreEvent::EffectFailed {
        id: login_id,
        error: CoreError::Http {
            status: 400,
            code: Some("INVALID_FORM_BODY".to_owned()),
            message: "Invalid form body".to_owned(),
        },
    });
    assert!(app.session.user().is_none(), "the login failed");
    assert!(!app.cosmetics_supported(), "logged out by the failed login");
    app.apply(CoreEvent::User(UserAction::SetInstance(second())));
    app.apply(submit_login());
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(
        &second(),
        None,
    ))));
    assert!(!app.cosmetics_supported(), "its discovery does not say so");
}

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_unix_millis(ms).expect("timestamp")
}

fn machine_settings() -> MachineSettings {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = first();
    settings.split().0
}

/// A client from storage with nothing in it: the login screen on the first world.
fn empty_client() -> Client {
    let load = ClientLoad {
        machine: machine_settings(),
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    let mut client = Client::from_load(CoreConfig::new(first()), load).0;
    client.set_clock(Clock::Fixed(ts(T0)));
    client
}

/// Signs account `account` in on `instance` with the login fixture `fixture`, discovery
/// saying `cosmetics`.
fn sign_in(
    client: &mut Client,
    account: AccountKey,
    instance: &Url,
    fixture: &str,
    cosmetics: bool,
) {
    for event in [
        CoreEvent::User(UserAction::SetInstance(instance.clone())),
        submit_login(),
        CoreEvent::Api(ApiResult::Discover(well_known(
            instance,
            Some(json!(cosmetics)),
        ))),
        CoreEvent::Api(ApiResult::Login(login(fixture))),
    ] {
        client.apply(ClientEvent::Account(account, event));
    }
}

fn supported(client: &Client, account: AccountKey) -> bool {
    let app = &client.account(account).expect("an account").app;
    assert_eq!(app.cosmetics_supported(), app.session.member_cosmetics);
    app.cosmetics_supported()
}

#[test]
fn two_accounts_keep_their_own_flag() {
    // `charles` on the first world (`a1`), which has member cosmetics, and `otto` on the
    // second (`a2`, in front), which does not.
    let mut client = empty_client();
    let a = client.shown().key;
    sign_in(&mut client, a, &first(), LOGIN_OK, true);
    client.apply(ClientEvent::Account(
        a,
        ready(READY, &Features::List(&["member_cosmetics"])),
    ));
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(second()),
    }));
    let b = client.adding().expect("an account is being added").key;
    sign_in(&mut client, b, &second(), LOGIN_OTTO, false);
    client.apply(ClientEvent::Account(
        b,
        ready(SECOND_READY, &Features::List(&["presence_activities"])),
    ));
    assert_eq!((a, b), (key(1), key(2)));
    assert_eq!(client.front(), Some(b));
    assert!(supported(&client, a), "the first world has it");
    assert!(!supported(&client, b), "the second world has not");

    // Another READY of one account changes only that account's flag.
    client.apply(ClientEvent::Account(
        b,
        ready(SECOND_READY, &Features::List(&["member_cosmetics"])),
    ));
    assert!(supported(&client, a));
    assert!(
        supported(&client, b),
        "the second world's gateway now says yes"
    );
    client.apply(ClientEvent::Account(a, ready(READY, &Features::Absent)));
    assert!(!supported(&client, a), "the first world's gateway says no");
    assert!(supported(&client, b));

    // One account's logout leaves the other's flag.
    client.apply(ClientEvent::Client(ClientAction::LogOut(b)));
    assert!(!supported(&client, b), "logged out");
    client.apply(ClientEvent::Account(
        a,
        ready(READY, &Features::List(&["member_cosmetics"])),
    ));
    assert!(supported(&client, a));
    assert!(!supported(&client, b));
}

/// The `ApiRequest`s among `effects` that are cosmetics requests, as their `Debug`.
fn cosmetics_requests(effects: &[Effect]) -> Vec<String> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } if req.is_cosmetics() => Some(format!("{req:?}")),
            _ => None,
        })
        .collect()
}

/// Every action a menu's rows send, submenus included.
fn menu_actions(items: &[MenuItem], into: &mut Vec<UserAction>) {
    for item in items {
        match &item.kind {
            MenuItemKind::Action(action) | MenuItemKind::Toggle { action, .. } => {
                into.push(action.clone());
            }
            MenuItemKind::Submenu { items, on_press } => {
                into.extend(on_press.iter().cloned());
                menu_actions(items, into);
            }
            MenuItemKind::DisabledToggle { .. } | MenuItemKind::Disabled => {}
        }
    }
}

#[test]
fn no_cosmetics_request_without_capability() {
    // An instance without the capability: discovery has no key, READY lists other features.
    let mut app = logged_in(None);
    let mut effects = Vec::new();
    // READY whose own member carries a cosmetics key all the same: the payload decides
    // nothing, the capability does.
    let mut d: Value = serde_json::from_str::<Value>(READY).expect("ready fixture")["d"].clone();
    d["gateway_features"] = json!(["presence_activities"]);
    let cosmetics: Value = serde_json::from_str::<Value>(MEMBER_WITH_COSMETICS)
        .expect("member fixture")["cosmetics"]
        .clone();
    for guild in d["guilds"].as_array_mut().expect("guilds") {
        for member in guild["members"].as_array_mut().into_iter().flatten() {
            member["cosmetics"] = cosmetics.clone();
        }
    }
    effects.extend(app.apply(dispatch("READY", d)));
    assert!(
        !app.cosmetics_supported(),
        "the instance has no member cosmetics"
    );

    // Guild selection, then the member list's sync, every member wearing a banner and a font.
    effects.extend(app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD)))));
    effects.extend(app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL))));
    let mut list: Value =
        serde_json::from_str::<Value>(MEMBER_LIST).expect("member list fixture")["d"].clone();
    for op in list["ops"].as_array_mut().expect("ops") {
        for item in op["items"].as_array_mut().into_iter().flatten() {
            if let Some(member) = item.get_mut("member") {
                member["cosmetics"] = cosmetics.clone();
            }
        }
    }
    effects.extend(app.apply(dispatch("GUILD_MEMBER_LIST_UPDATE", list)));
    assert!(
        !app.member_lists.by_guild.is_empty(),
        "the member list synced"
    );

    // Settings → Profile, opened and closed.
    effects.extend(app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::MyProfile,
    )))));
    effects.extend(app.apply(CoreEvent::User(UserAction::CloseSettings)));

    // The guild menu and a member menu: every row they offer, each sent to a copy of the
    // store (a row such as "Leave community" must not change what the next one sees).
    let mut actions = Vec::new();
    for group in &menus::guild(&app, GUILD).groups {
        menu_actions(group, &mut actions);
    }
    let member_menu = menus::user(
        &app,
        UserMenuContext {
            user_id: ADA,
            guild_id: Some(GUILD),
            channel_id: Some(GENERAL),
            message: None,
        },
    );
    for group in &member_menu.groups {
        menu_actions(group, &mut actions);
    }
    assert!(!actions.is_empty(), "the menus have rows");
    for action in actions {
        let mut copy = app.clone();
        effects.extend(copy.apply(CoreEvent::User(action)));
    }

    // Community settings.
    effects.extend(app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: None,
        },
    ))));

    // The cosmetics store's own triggers (Task 20): the picker opened, a community's banner
    // list changed, a member wearing a font no catalogue lists, and answers nobody asked for.
    effects.extend(app.apply(CoreEvent::User(UserAction::OpenCosmeticsPicker(GUILD))));
    let update: Value =
        serde_json::from_str::<Value>(NAMEPLATES_UPDATE).expect("event fixture")["d"].clone();
    effects.extend(app.apply(dispatch("GUILD_NAMEPLATES_UPDATE", update)));
    let mut member: Value = serde_json::from_str(MEMBER_WITH_COSMETICS).expect("member fixture");
    member["guild_id"] = json!(GUILD.0.to_string());
    member["cosmetics"]["name_font"]["id"] = json!("1560000000000009999");
    effects.extend(app.apply(dispatch("GUILD_MEMBER_ADD", member.clone())));
    effects.extend(app.apply(dispatch("GUILD_MEMBER_UPDATE", member)));
    effects.extend(app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(
        serde_json::from_str(CATALOGUE).expect("catalogue fixture"),
    ))));
    effects.extend(app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: GUILD,
        nameplates: serde_json::from_str(GUILD_NAMEPLATES).expect("list fixture"),
    })));
    // Member cosmetics 21: every action (the user owns the community, so no permission
    // stands in the way), their answers unasked, and their failures.
    let mut owner = app.clone();
    for action in cosmetics_actions() {
        effects.extend(app.apply(CoreEvent::User(action)));
    }
    for answer in cosmetics_answers() {
        effects.extend(app.apply(CoreEvent::Api(answer)));
    }
    for id in 0..64 {
        effects.extend(app.apply(CoreEvent::EffectFailed {
            id: flaxative_core::EffectId(id),
            error: CoreError::Http {
                status: 403,
                code: Some("NAMEPLATE_BLOCKED_IN_GUILD".to_owned()),
                message: "blocked".to_owned(),
            },
        }));
    }
    // A reconnect's READY, still without the capability.
    effects.extend(app.apply(ready(READY, &Features::List(&["presence_activities"]))));
    assert_eq!(
        app.cosmetics,
        flaxative_core::cosmetics::Cosmetics::default(),
        "nothing is kept"
    );

    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Api { .. })),
        "the store did talk to the instance"
    );
    assert_eq!(cosmetics_requests(&effects), Vec::<String>::new());

    // The same actions do send once the capability comes: the test above can fail.
    owner.apply(ready(
        READY,
        &Features::List(&["presence_activities", "member_cosmetics"]),
    ));
    assert!(owner.cosmetics_supported());
    for action in cosmetics_actions() {
        let mut copy = owner.clone();
        let sent = cosmetics_requests(&copy.apply(CoreEvent::User(action.clone())));
        assert_eq!(
            sent.len(),
            1,
            "{action:?} sends with the capability: {sent:?}"
        );
    }
}

/// Every cosmetics request the store can send, one value of each variant. A cosmetics
/// variant added to `ApiRequest` (Tasks 20–21) goes here too, or
/// [`every_cosmetics_request_is_marked`] fails.
fn cosmetics_variants() -> Vec<ApiRequest> {
    let choice = SetCosmetics {
        nameplate_id: Patch::Set(PLATE),
        name_font_id: Patch::Clear,
        personal_nameplate_id: Patch::Keep,
        flag: fluxer_proto::models::Patch::Keep,
        preset: fluxer_proto::models::Patch::Keep,
    };
    vec![
        ApiRequest::CosmeticsCatalogue,
        ApiRequest::GuildNameplates(GUILD),
        ApiRequest::SetMemberCosmetics {
            guild_id: GUILD,
            choice,
        },
        ApiRequest::SetCosmeticsEverywhere(choice),
        ApiRequest::CreateNameplate {
            guild_id: GUILD,
            name: "Harbour".to_owned(),
            image: banner_file(),
        },
        ApiRequest::RenameNameplate {
            guild_id: GUILD,
            nameplate_id: PLATE,
            name: "Harbour".to_owned(),
        },
        ApiRequest::DeleteNameplate {
            guild_id: GUILD,
            nameplate_id: PLATE,
        },
        ApiRequest::ResetMemberCosmetics {
            guild_id: GUILD,
            user_id: ADA,
            reset: ResetCosmetics {
                nameplate: true,
                name_font: true,
                personal_nameplate: false,
                flag: false,
            },
        },
        ApiRequest::NameplateBlocklist(GUILD),
        ApiRequest::SetNameplateBlocklist {
            guild_id: GUILD,
            nameplate_ids: vec![PLATE],
        },
        // Personal name banners: cosmetics requests too, with their own capability
        // (`tests/personal_capability.rs`).
        ApiRequest::PersonalNameplates,
        ApiRequest::UploadPersonalNameplate {
            file: banner_file(),
        },
        ApiRequest::ReplacePersonalNameplate {
            slot: 0,
            file: banner_file(),
        },
        ApiRequest::DeletePersonalNameplate { slot: 0 },
        ApiRequest::MyGuildCosmetics { guild_id: GUILD },
    ]
}

/// A banner of the catalogue fixture.
const PLATE: Snowflake = Snowflake(1_560_000_000_000_000_101);

/// A picked banner image.
fn banner_file() -> FileRef {
    FileRef {
        id: 3,
        source: FileSource::Path("/home/someone/banner.png".into()),
        name: "banner.png".to_owned(),
        size: 2_000,
        content_type: "image/png".to_owned(),
    }
}

/// Every action of Member cosmetics 21, each with a value an account with the capability and
/// every permission would send.
fn cosmetics_actions() -> Vec<UserAction> {
    let choice = SetCosmetics {
        nameplate_id: Patch::Set(PLATE),
        name_font_id: Patch::Keep,
        personal_nameplate_id: Patch::Keep,
        flag: fluxer_proto::models::Patch::Keep,
        preset: fluxer_proto::models::Patch::Keep,
    };
    vec![
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice,
        },
        UserAction::CosmeticsEverywhere(choice),
        UserAction::UploadNameplate {
            guild: GUILD,
            name: "Harbour".to_owned(),
            file: banner_file(),
        },
        UserAction::RenameNameplate {
            guild: GUILD,
            id: PLATE,
            name: "Harbour".to_owned(),
        },
        UserAction::DeleteNameplate {
            guild: GUILD,
            id: PLATE,
        },
        UserAction::ResetMemberCosmetics {
            guild: GUILD,
            user: ADA,
        },
        UserAction::BlockNameplateHere {
            guild: GUILD,
            nameplate: PLATE,
        },
        UserAction::SetNameplateBlocklist {
            guild: GUILD,
            ids: vec![PLATE],
        },
    ]
}

/// The answers of Member cosmetics 21's requests, none of them asked for.
fn cosmetics_answers() -> Vec<ApiResult> {
    let plate: Nameplate = serde_json::from_value(json!({
        "id": PLATE.0.to_string(),
        "guild_id": GUILD.0.to_string(),
        "name": "Harbour",
        "asset": "1f2e3d4c",
        "animated": false
    }))
    .expect("a banner");
    vec![
        ApiResult::MemberCosmeticsSaved {
            id: flaxative_core::EffectId(901),
            guild_id: GUILD,
            member: Box::new(serde_json::from_str(MEMBER_WITH_COSMETICS).expect("member fixture")),
        },
        ApiResult::CosmeticsEverywhere {
            id: flaxative_core::EffectId(950),
            accepted: EverywhereAccepted {
                guild_count: 3,
                skipped_count: 1,
                hidden_count: 0,
            },
        },
        ApiResult::NameplateCreated {
            id: flaxative_core::EffectId(902),
            guild_id: GUILD,
            nameplate: Box::new(plate.clone()),
        },
        ApiResult::NameplateRenamed {
            id: flaxative_core::EffectId(903),
            guild_id: GUILD,
            nameplate: Box::new(plate),
        },
        ApiResult::NameplateDeleted {
            id: flaxative_core::EffectId(904),
            guild_id: GUILD,
            nameplate_id: PLATE,
        },
        ApiResult::MemberCosmeticsReset {
            id: flaxative_core::EffectId(905),
            guild_id: GUILD,
            user_id: ADA,
        },
        ApiResult::NameplateBlocklist {
            id: flaxative_core::EffectId(907),
            guild_id: GUILD,
            nameplate_ids: vec![PLATE],
        },
        ApiResult::NameplateBlocklistSaved {
            id: flaxative_core::EffectId(906),
            guild_id: GUILD,
            nameplate_ids: vec![PLATE],
        },
    ]
}

/// The names of `ApiRequest`'s variants, read from the store's source.
fn api_request_variants() -> Vec<&'static str> {
    let start = EFFECT_RS
        .find("pub enum ApiRequest {")
        .expect("ApiRequest in effect.rs");
    let body = &EFFECT_RS[start..];
    let body = &body[..body.find("\n}\n").expect("the end of ApiRequest")];
    body.lines()
        .filter_map(|line| line.strip_prefix("    "))
        .filter(|line| line.starts_with(|c: char| c.is_ascii_uppercase()))
        .map(|line| {
            let end = line
                .find(|c: char| !c.is_ascii_alphanumeric())
                .unwrap_or(line.len());
            &line[..end]
        })
        .collect()
}

/// The variant name of a request, from its `Debug`.
fn variant_name(req: &ApiRequest) -> String {
    let debug = format!("{req:?}");
    let end = debug
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(debug.len());
    debug[..end].to_owned()
}

#[test]
fn every_cosmetics_request_is_marked() {
    // Each cosmetics variant is one `is_cosmetics` says so of.
    let marked: Vec<String> = cosmetics_variants().iter().map(variant_name).collect();
    for req in cosmetics_variants() {
        assert!(req.is_cosmetics(), "{req:?} is a cosmetics request");
    }
    // Every variant of `ApiRequest` whose name says cosmetics is listed above, so a new one
    // cannot slip past the capability test unmarked.
    let variants = api_request_variants();
    assert!(variants.len() > 100, "the enum was read: {variants:?}");
    for name in ["Discover", "FetchGuildSounds", "PreloadMessages"] {
        assert!(variants.contains(&name), "{name} is listed");
    }
    let cosmetic: Vec<&str> = variants
        .iter()
        .copied()
        .filter(|name| {
            [
                "Cosmetic",
                "Nameplate",
                "NameFont",
                "Font",
                "Banner",
                "Blocklist",
                "Everywhere",
                "Wear",
            ]
            .iter()
            .any(|word| name.contains(word))
                // Community tags (#1530) have their own capability (`needs_guild_tags`).
                && !name.contains("GuildTag")
        })
        .collect();
    assert!(!cosmetic.is_empty());
    for name in &cosmetic {
        assert!(
            marked.iter().any(|marked| marked == name),
            "ApiRequest::{name} is not in cosmetics_variants()"
        );
    }
    for name in &marked {
        assert!(variants.contains(&name.as_str()), "{name} is a variant");
    }
    // And the others are not cosmetics requests.
    for req in [
        ApiRequest::Discover,
        ApiRequest::Me,
        ApiRequest::FetchDefaultSounds,
        ApiRequest::FetchGuildSounds { guild_id: GUILD },
    ] {
        assert!(!req.is_cosmetics(), "{req:?}");
    }
}

/// The `fluxer-api` methods whose route is a member cosmetics one (`/cosmetics...`,
/// `.../cosmetics`, `/guilds/{g}/nameplates...`, `/guilds/{g}/nameplate-blocklist`), read
/// from that crate's source.
fn cosmetics_api_methods() -> Vec<String> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fluxer-api/src");
    let mut methods = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("fluxer-api's source") {
        let path = entry.expect("a source file").path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("a source file");
        for chunk in text.split("pub async fn ").skip(1) {
            let name_end = chunk
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(chunk.len());
            let body = &chunk[..chunk.find("\n    }\n").unwrap_or(chunk.len())];
            if body.contains("api_url")
                && ["/cosmetics", "cosmetics\"", "/nameplate"]
                    .iter()
                    .any(|route| body.contains(route))
            {
                methods.push(chunk[..name_end].to_owned());
            }
        }
    }
    methods
}

/// The `ApiRequest` variants whose runtime arm (in `apps/flaxative/src`) calls one of
/// `methods`: the variant named last on a line starting a match arm before the call.
fn runtime_variants_calling(methods: &[String]) -> Vec<String> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/flaxative/src");
    let mut found = Vec::new();
    let mut files = vec![dir];
    while let Some(path) = files.pop() {
        if path.is_dir() {
            for entry in std::fs::read_dir(&path).expect("the app's source") {
                files.push(entry.expect("a source entry").path());
            }
            continue;
        }
        if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("a source file");
        let mut current: Option<&str> = None;
        for line in text.lines() {
            let trimmed = line.trim_start();
            let trimmed = trimmed.strip_prefix("| ").unwrap_or(trimmed);
            if let Some(rest) = trimmed.strip_prefix("ApiRequest::") {
                let end = rest
                    .find(|c: char| !c.is_ascii_alphanumeric())
                    .unwrap_or(rest.len());
                current = Some(&rest[..end]);
            }
            for method in methods {
                if line.contains(&format!(".{method}(")) {
                    let variant = current.unwrap_or_else(|| {
                        panic!("{} calls {method} outside an arm", path.display())
                    });
                    if !found.iter().any(|known| known == variant) {
                        found.push(variant.to_owned());
                    }
                }
            }
        }
    }
    found
}

#[test]
fn every_request_on_a_cosmetics_route_is_marked() {
    // Independent of names: a variant whose runtime arm calls a cosmetics route of
    // `fluxer-api` must be a cosmetics request, whatever it is called.
    let methods = cosmetics_api_methods();
    for method in [
        "cosmetics_catalogue",
        "guild_nameplates",
        "set_cosmetics_everywhere",
        "nameplate_blocklist",
        "set_nameplate_blocklist",
        "reset_member_cosmetics",
        "personal_nameplates",
        "upload_personal_nameplate",
        "replace_personal_nameplate",
        "delete_personal_nameplate",
        "my_guild_cosmetics",
    ] {
        assert!(
            methods.iter().any(|known| known == method),
            "{method} is read as a cosmetics route: {methods:?}"
        );
    }
    assert!(
        !methods
            .iter()
            .any(|known| known == "guild_soundboard_sounds"),
        "{methods:?}"
    );
    let variants = runtime_variants_calling(&methods);
    for name in [
        "CosmeticsCatalogue",
        "GuildNameplates",
        "SetMemberCosmetics",
        "SetCosmeticsEverywhere",
        "CreateNameplate",
        "RenameNameplate",
        "DeleteNameplate",
        "ResetMemberCosmetics",
        "NameplateBlocklist",
        "SetNameplateBlocklist",
        "PersonalNameplates",
        "UploadPersonalNameplate",
        "ReplacePersonalNameplate",
        "DeletePersonalNameplate",
        "MyGuildCosmetics",
    ] {
        assert!(
            variants.iter().any(|variant| variant == name),
            "the runtime's {name} arm is found: {variants:?}"
        );
    }
    let marked: Vec<String> = cosmetics_variants().iter().map(variant_name).collect();
    for variant in &variants {
        assert!(
            marked.contains(variant),
            "ApiRequest::{variant} calls a cosmetics route and is not in cosmetics_variants()"
        );
    }
}

/// A list answer, as the runtime of `account` would hand it back.
fn list_answer(account: AccountKey, guild: Snowflake) -> ClientEvent {
    ClientEvent::Account(
        account,
        CoreEvent::Api(ApiResult::GuildNameplates {
            guild_id: guild,
            nameplates: serde_json::from_str(GUILD_NAMEPLATES).expect("list fixture"),
        }),
    )
}

#[test]
fn two_accounts_keep_their_own_cosmetics() {
    // `charles` on the first world (`a`, member cosmetics) and `otto` on the second (`b`,
    // none, in front). Both worlds have a community with the id `GUILD`.
    let mut client = empty_client();
    let a = client.shown().key;
    sign_in(&mut client, a, &first(), LOGIN_OK, true);
    let mut effects = client.apply(ClientEvent::Account(
        a,
        ready(READY, &Features::List(&["member_cosmetics"])),
    ));
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(second()),
    }));
    let b = client.adding().expect("an account is being added").key;
    sign_in(&mut client, b, &second(), LOGIN_OTTO, false);
    effects.extend(client.apply(ClientEvent::Account(
        b,
        ready(SECOND_READY, &Features::List(&["presence_activities"])),
    )));
    assert_eq!(client.front(), Some(b));
    let cosmetics = |client: &Client, key: AccountKey| {
        client
            .account(key)
            .expect("an account")
            .app
            .cosmetics
            .clone()
    };
    let in_guild = |client: &Client, key: AccountKey| {
        client
            .account(key)
            .expect("an account")
            .app
            .guilds
            .by_id
            .contains_key(&GUILD)
    };
    assert!(
        in_guild(&client, a) && in_guild(&client, b),
        "colliding ids"
    );

    // The picker opened on each, the unsupported one first.
    for key in [b, a] {
        effects.extend(client.apply(ClientEvent::Account(
            key,
            CoreEvent::User(UserAction::OpenCosmeticsPicker(GUILD)),
        )));
    }
    // An answer for the supported account, and a stray one for the other.
    effects.extend(client.apply(list_answer(a, GUILD)));
    effects.extend(client.apply(list_answer(b, GUILD)));
    effects.extend(client.apply(ClientEvent::Account(
        b,
        CoreEvent::Api(ApiResult::CosmeticsCatalogue(
            serde_json::from_str(CATALOGUE).expect("catalogue fixture"),
        )),
    )));

    let sent_by = |key: AccountKey| -> Vec<String> {
        effects
            .iter()
            .filter_map(|(account, effect)| match effect {
                Effect::Api { req, .. } if *account == Some(key) && req.is_cosmetics() => {
                    Some(format!("{req:?}"))
                }
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        sent_by(b),
        Vec::<String>::new(),
        "the unsupported one sends nothing"
    );
    assert!(
        sent_by(a).contains(&format!("GuildNameplates({GUILD:?})")),
        "{:?}",
        sent_by(a)
    );
    assert!(
        effects.iter().all(|(account, effect)| !matches!(
            effect,
            Effect::Api { req, .. } if req.is_cosmetics() && *account != Some(a)
        )),
        "every cosmetics request is the supported account's"
    );

    assert_eq!(
        cosmetics(&client, b),
        flaxative_core::cosmetics::Cosmetics::default(),
        "the unsupported one keeps nothing, and sees none of the other's"
    );
    let ours = cosmetics(&client, a);
    assert!(
        ours.guild_lists
            .get(&GUILD)
            .and_then(flaxative_core::cosmetics::GuildNameplates::nameplates)
            .is_some_and(|list| !list.is_empty()),
        "{ours:?}"
    );
}

#[test]
fn two_supported_accounts_with_colliding_guilds_stay_apart() {
    // `charles` on the first world (`a`) and `otto` on the second (`b`, in front), both with
    // member cosmetics, both owning a community with the id `GUILD`. Effect ids are counted
    // per account, so they collide too.
    let mut client = empty_client();
    let a = client.shown().key;
    sign_in(&mut client, a, &first(), LOGIN_OK, true);
    let features = Features::List(&["presence_activities", "member_cosmetics"]);
    let mut effects = client.apply(ClientEvent::Account(a, ready(READY, &features)));
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(second()),
    }));
    let b = client.adding().expect("an account is being added").key;
    sign_in(&mut client, b, &second(), LOGIN_OTTO, true);
    effects.extend(client.apply(ClientEvent::Account(b, ready(SECOND_READY, &features))));
    assert!(supported(&client, a) && supported(&client, b));
    let cosmetics = |client: &Client, key: AccountKey| {
        client
            .account(key)
            .expect("an account")
            .app
            .cosmetics
            .clone()
    };
    let ids_of = |effects: &[(Option<AccountKey>, Effect)], key: AccountKey| {
        effects
            .iter()
            .filter_map(|(account, effect)| match effect {
                Effect::Api { id, req } if *account == Some(key) && req.is_cosmetics() => Some(*id),
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    // b: its catalogue and list, its blocklist, then writes left on their way (a save, a
    // block, a reset) and a refused upload.
    let mut b_effects = client.apply(ClientEvent::Account(
        b,
        CoreEvent::User(UserAction::OpenCosmeticsPicker(GUILD)),
    ));
    b_effects.extend(client.apply(ClientEvent::Account(
        b,
        CoreEvent::Api(ApiResult::CosmeticsCatalogue(
            serde_json::from_str(CATALOGUE).expect("catalogue fixture"),
        )),
    )));
    b_effects.extend(client.apply(list_answer(b, GUILD)));
    let opened = client.apply(ClientEvent::Account(
        b,
        CoreEvent::User(UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: None,
        })),
    ));
    let fetch = opened
        .iter()
        .find_map(|(_, effect)| match effect {
            Effect::Api {
                id,
                req: ApiRequest::NameplateBlocklist(_),
            } => Some(*id),
            _ => None,
        })
        .expect("the blocklist is fetched");
    b_effects.extend(opened);
    b_effects.extend(client.apply(ClientEvent::Account(
        b,
        CoreEvent::Api(ApiResult::NameplateBlocklist {
            id: fetch,
            guild_id: GUILD,
            nameplate_ids: vec![Snowflake(7)],
        }),
    )));
    for action in [
        UserAction::SaveCosmetics {
            guild: GUILD,
            choice: SetCosmetics {
                nameplate_id: Patch::Set(Snowflake(1_560_000_000_000_000_301)),
                name_font_id: Patch::Keep,
                personal_nameplate_id: Patch::Keep,
                flag: fluxer_proto::models::Patch::Keep,
                preset: fluxer_proto::models::Patch::Keep,
            },
        },
        UserAction::BlockNameplateHere {
            guild: GUILD,
            nameplate: Snowflake(8),
        },
        UserAction::ResetMemberCosmetics {
            guild: GUILD,
            user: ADA,
        },
        UserAction::UploadNameplate {
            guild: GUILD,
            name: "x".to_owned(),
            file: banner_file(),
        },
    ] {
        b_effects.extend(client.apply(ClientEvent::Account(b, CoreEvent::User(action))));
    }
    let b_ids = ids_of(&b_effects, b);
    assert!(b_ids.len() >= 5, "b sent its requests: {b_ids:?}");
    let b_before = cosmetics(&client, b);
    assert!(b_before.picker_saving(), "b's save is on its way");
    assert!(
        b_before.banners_error(GUILD).is_some(),
        "b's refused upload"
    );
    assert!(b_before.catalogue.loaded().is_some());

    // a: every answer, with b's effect ids, and a failure of each of b's ids; a
    // GUILD_NAMEPLATES_UPDATE of a's `GUILD`.
    let mut a_effects = Vec::new();
    for answer in cosmetics_answers() {
        a_effects.extend(client.apply(ClientEvent::Account(a, CoreEvent::Api(answer))));
    }
    a_effects.extend(client.apply(list_answer(a, GUILD)));
    a_effects.extend(client.apply(ClientEvent::Account(
        a,
        CoreEvent::Api(ApiResult::CosmeticsCatalogue(
            fluxer_proto::models::CosmeticsCatalogue {
                nameplates: Vec::new(),
                fonts: Vec::new(),
                limits: Default::default(),
                personal_presets: Vec::new(),
            },
        )),
    )));
    for &id in b_ids.iter().chain(ids_of(&effects, a).iter()) {
        a_effects.extend(client.apply(ClientEvent::Account(
            a,
            CoreEvent::EffectFailed {
                id,
                error: CoreError::RateLimited {
                    retry_after: std::time::Duration::from_secs(1),
                },
            },
        )));
    }
    a_effects.extend(client.apply(ClientEvent::Account(
        a,
        dispatch(
            "GUILD_NAMEPLATES_UPDATE",
            json!({"guild_id": GUILD.0.to_string(), "nameplates": []}),
        ),
    )));
    assert_eq!(
        cosmetics(&client, b),
        b_before,
        "nothing of a's reaches b: catalogue, lists, blocklists, picker, errors, writes"
    );
    assert!(
        a_effects
            .iter()
            .all(|(account, effect)| !matches!(effect, Effect::Api { .. }) || *account == Some(a)),
        "a's events send only under a's key"
    );
    let a_now = cosmetics(&client, a);
    assert_eq!(
        a_now
            .guild_lists
            .get(&GUILD)
            .and_then(flaxative_core::cosmetics::GuildNameplates::nameplates)
            .map(<[Nameplate]>::len),
        Some(0),
        "a took its own event"
    );

    // An action on b goes out under b's key, on b's list.
    let effects = client.apply(ClientEvent::Account(
        b,
        CoreEvent::User(UserAction::SetNameplateBlocklist {
            guild: GUILD,
            ids: vec![Snowflake(9)],
        }),
    ));
    let sent: Vec<_> = effects
        .iter()
        .filter(|(_, effect)| matches!(effect, Effect::Api { req, .. } if req.is_cosmetics()))
        .collect();
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, Some(b));
}
