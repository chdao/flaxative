//! The member cosmetics store (Member cosmetics plan, Task 20): the instance catalogue,
//! fetched at `READY`, when a picker opens and when a member wears a font the catalogue does
//! not know (at most once a minute, on `Machine.clock`); the community banner lists, fetched
//! once per community when the picker opens (rail order, at most four in flight) and kept
//! fresh from `GUILD_NAMEPLATES_UPDATE`; and the banner and font URLs, built from the
//! account's media endpoint only.
//!
//! Every instance here is a local one (the devserver's address, `127.0.0.1:4567`, and a
//! second local origin for the media host); `flaxative-core` sends nothing itself, and no effect
//! of these tests is carried out.

use std::sync::Arc;

use flaxative_core::cosmetics::{
    CATALOGUE_NAMEPLATES_MAX, CatalogueState, Cosmetics, GUILD_LIST_MAX, GuildNameplates,
    NAME_FONTS_PER_INSTANCE_CEILING,
};
use flaxative_core::media_urls::{cosmetic_font, nameplate_animated, nameplate_still};
use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::sidebar::guild_order;
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect, UserAction,
};
use fluxer_proto::models::{CosmeticsCatalogue, NameFontRef, Nameplate, NameplateRef};
use fluxer_proto::{Endpoints, GatewayEvent, LoginResponse, Snowflake, Timestamp, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const CATALOGUE: &str = include_str!("../../../fixtures/cosmetics/catalogue.json");
const GUILD_NAMEPLATES: &str = include_str!("../../../fixtures/cosmetics/guild_nameplates.json");
const NAMEPLATES_UPDATE: &str =
    include_str!("../../../fixtures/cosmetics/guild_nameplates_update.json");
const MEMBER_WITH_COSMETICS: &str =
    include_str!("../../../fixtures/cosmetics/member_with_cosmetics.json");
const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");

/// The `READY` guild, owned by the user.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The font of the catalogue fixture (`Cosmetics Sans`).
const KNOWN_FONT: &str = "1560000000000000201";

/// The client's clock: 2026-11-21T19:00:00Z.
const T0: i64 = 1_795_287_600_000;

/// The devserver's first world.
fn instance() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

/// The discovery document of the devserver's first world, with `features.member_cosmetics`
/// as `cosmetics` says.
fn well_known(cosmetics: bool) -> WellKnown {
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", "ws://127.0.0.1:4567")
        .replace("https://fluxer.forked.io", "http://127.0.0.1:4567");
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    document["features"]["member_cosmetics"] = json!(cosmetics);
    serde_json::from_value(document).expect("well_known document")
}

fn dispatch(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("well-formed dispatch"))
}

/// The `READY` fixture with `extra` more guilds (copies of its first, with new ids and
/// later join dates), `gateway_features` listing `member_cosmetics` when `cosmetics`.
fn ready(cosmetics: bool, extra: u64) -> CoreEvent {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let mut d = frame["d"].clone();
    let features: &[&str] = if cosmetics {
        &["presence_activities", "member_cosmetics"]
    } else {
        &["presence_activities"]
    };
    d["gateway_features"] = json!(features);
    let template = d["guilds"][0].clone();
    let guilds = d["guilds"].as_array_mut().expect("guilds");
    for n in 0..extra {
        let id = (GUILD.0 + 100 + n).to_string();
        let mut guild = template.clone();
        guild["id"] = json!(id);
        if guild["properties"].is_object() {
            guild["properties"]["id"] = json!(id);
        }
        guild["channels"] = json!([]);
        guild["joined_at"] = json!(format!("2026-10-{:02}T12:00:00.000Z", n + 1));
        guilds.push(guild);
    }
    dispatch("READY", d)
}

/// A store logged in on an instance whose discovery said `cosmetics`, its clock at `T0`,
/// before any `READY`.
fn logged_in(cosmetics: bool) -> App {
    let mut app = App::new(CoreConfig::new(instance()));
    Arc::make_mut(&mut app.machine).clock = Clock::Fixed(ts(T0));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known(cosmetics))));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login fixture");
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(app.session.user().is_some(), "logged in");
    app
}

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_unix_millis(ms).expect("timestamp")
}

fn set_clock(app: &mut App, ms: i64) {
    Arc::make_mut(&mut app.machine).clock = Clock::Fixed(ts(ms));
}

fn catalogue() -> CosmeticsCatalogue {
    serde_json::from_str(CATALOGUE).expect("catalogue fixture")
}

fn nameplates() -> Vec<Nameplate> {
    serde_json::from_str(GUILD_NAMEPLATES).expect("guild nameplates fixture")
}

/// The cosmetics requests among `effects`, with their effect ids.
fn cosmetics_requests(effects: &[Effect]) -> Vec<(flaxative_core::EffectId, ApiRequest)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } if req.is_cosmetics() => Some((*id, req.clone())),
            _ => None,
        })
        .collect()
}

fn catalogue_requests(effects: &[Effect]) -> usize {
    cosmetics_requests(effects)
        .iter()
        .filter(|(_, req)| matches!(req, ApiRequest::CosmeticsCatalogue))
        .count()
}

/// The guilds whose banner list `effects` ask for, in order.
fn guild_requests(effects: &[Effect]) -> Vec<Snowflake> {
    cosmetics_requests(effects)
        .into_iter()
        .filter_map(|(_, req)| match req {
            ApiRequest::GuildNameplates(guild) => Some(guild),
            _ => None,
        })
        .collect()
}

fn effect_id_of(effects: &[Effect], guild: Snowflake) -> flaxative_core::EffectId {
    cosmetics_requests(effects)
        .into_iter()
        .find_map(|(id, req)| {
            matches!(req, ApiRequest::GuildNameplates(g) if g == guild).then_some(id)
        })
        .expect("the guild's list was asked for")
}

fn loaded_list(app: &App, guild: Snowflake) -> Option<&[Nameplate]> {
    app.cosmetics
        .guild_lists
        .get(&guild)
        .and_then(GuildNameplates::nameplates)
}

fn open_picker(app: &mut App, guild: Snowflake) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::OpenCosmeticsPicker(guild)))
}

/// `GUILD_MEMBER_UPDATE` in `GUILD` of the fixture member, wearing font `font`.
fn member_update(font: &str) -> CoreEvent {
    let mut member: Value = serde_json::from_str(MEMBER_WITH_COSMETICS).expect("member fixture");
    member["cosmetics"]["name_font"]["id"] = json!(font);
    member["guild_id"] = json!(GUILD.0.to_string());
    dispatch("GUILD_MEMBER_UPDATE", member)
}

#[test]
fn catalogue_fetched_at_ready_when_supported() {
    let mut app = logged_in(true);
    assert_eq!(app.cosmetics.catalogue, CatalogueState::NotLoaded);
    let effects = app.apply(ready(true, 0));
    assert_eq!(
        cosmetics_requests(&effects)
            .into_iter()
            .map(|(_, req)| format!("{req:?}"))
            .collect::<Vec<_>>(),
        vec!["CosmeticsCatalogue".to_owned()],
        "READY asks for the catalogue, and for nothing else"
    );
    assert_eq!(app.cosmetics.catalogue, CatalogueState::Loading);

    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));
    assert_eq!(app.cosmetics.catalogue, CatalogueState::Loaded(catalogue()));
    assert_eq!(app.cosmetics.catalogue.loaded(), Some(&catalogue()));

    // The next connection's READY asks again; the catalogue stays shown meanwhile.
    let effects = app.apply(ready(true, 0));
    assert_eq!(catalogue_requests(&effects), 1, "READY refetches");
    assert_eq!(app.cosmetics.catalogue, CatalogueState::Loaded(catalogue()));

    // A failed first fetch leaves it to the next occasion.
    let mut app = logged_in(true);
    let effects = app.apply(ready(true, 0));
    let (id, _) = cosmetics_requests(&effects)[0].clone();
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert_eq!(app.cosmetics.catalogue, CatalogueState::NotLoaded);
    let effects = open_picker(&mut app, GUILD);
    assert_eq!(catalogue_requests(&effects), 1, "the picker asks again");

    // A logout forgets everything.
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));
    app.apply(CoreEvent::User(UserAction::Logout));
    assert_eq!(app.cosmetics, Cosmetics::default());
}

#[test]
fn not_fetched_when_unsupported() {
    let mut app = logged_in(false);
    let mut effects = app.apply(ready(false, 3));
    effects.extend(open_picker(&mut app, GUILD));
    effects.extend(app.apply(dispatch(
        "GUILD_NAMEPLATES_UPDATE",
        serde_json::from_str::<Value>(NAMEPLATES_UPDATE).expect("event fixture")["d"].clone(),
    )));
    effects.extend(app.apply(member_update("1560000000000009999")));
    assert!(cosmetics_requests(&effects).is_empty(), "{effects:?}");
    assert_eq!(app.cosmetics, Cosmetics::default(), "nothing is kept");

    // Supported, then a READY without the capability: the store is emptied and stays so.
    let mut app = logged_in(true);
    app.apply(ready(true, 0));
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));
    let effects = app.apply(ready(false, 0));
    assert!(cosmetics_requests(&effects).is_empty());
    assert_eq!(app.cosmetics, Cosmetics::default());
    let effects = open_picker(&mut app, GUILD);
    assert!(cosmetics_requests(&effects).is_empty());
    // A late answer of the earlier session is not taken either.
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));
    assert_eq!(app.cosmetics, Cosmetics::default());
}

#[test]
fn picker_open_fetches_each_guild_once_four_in_flight() {
    let mut app = logged_in(true);
    app.apply(ready(true, 5));
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));
    let rail = guild_order(&app);
    assert_eq!(rail.len(), 7, "the fixture's two guilds and five more");

    let effects = open_picker(&mut app, GUILD);
    assert_eq!(
        catalogue_requests(&effects),
        1,
        "the picker refetches the catalogue"
    );
    assert_eq!(
        guild_requests(&effects),
        rail[..4],
        "rail order, four at a time"
    );
    for guild in &rail[4..] {
        assert_eq!(
            app.cosmetics.guild_lists.get(guild),
            Some(&GuildNameplates::Queued)
        );
    }

    // Opening again while they load asks for nothing more.
    let again = open_picker(&mut app, GUILD);
    assert!(guild_requests(&again).is_empty(), "{again:?}");

    // An answer frees a slot for the next community.
    let next = app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: rail[0],
        nameplates: nameplates(),
    }));
    assert_eq!(guild_requests(&next), vec![rail[4]]);
    assert_eq!(loaded_list(&app, rail[0]), Some(&nameplates()[..]));

    // So does a failure; that community is asked again at the next opening.
    let next = app.apply(CoreEvent::EffectFailed {
        id: effect_id_of(&effects, rail[1]),
        error: CoreError::Network("offline".to_owned()),
    });
    assert_eq!(guild_requests(&next), vec![rail[5]]);
    assert_eq!(app.cosmetics.guild_lists.get(&rail[1]), None);

    let mut later = Vec::new();
    for guild in [rail[2], rail[3], rail[4], rail[5]] {
        later.extend(app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
            guild_id: guild,
            nameplates: Vec::new(),
        })));
    }
    assert_eq!(guild_requests(&later), vec![rail[6]], "the last one");
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: rail[6],
        nameplates: Vec::new(),
    }));
    assert_eq!(loaded_list(&app, rail[6]), Some(&[][..]));

    // The lists are kept for the session: the next opening asks only for the one that failed
    // (and for the catalogue once more, the last one having arrived).
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));
    let effects = open_picker(&mut app, GUILD);
    assert_eq!(guild_requests(&effects), vec![rail[1]]);
    assert_eq!(catalogue_requests(&effects), 1);

    // A new session starts over (once the last list asked for is in: one still on its way
    // keeps its slot, see `lists_in_flight_across_a_reconnect_keep_their_slots`).
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: rail[1],
        nameplates: Vec::new(),
    }));
    app.apply(ready(true, 5));
    assert!(app.cosmetics.guild_lists.is_empty());
    let effects = open_picker(&mut app, GUILD);
    assert_eq!(guild_requests(&effects), rail[..4]);
}

#[test]
fn nameplates_update_replaces_the_guild_list() {
    let mut app = logged_in(true);
    app.apply(ready(true, 0));
    let rail = guild_order(&app);
    let effects = open_picker(&mut app, GUILD);
    assert_eq!(guild_requests(&effects), rail);
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: GUILD,
        nameplates: nameplates(),
    }));
    assert_eq!(loaded_list(&app, GUILD).map(<[_]>::len), Some(2));

    let update = |guild: Snowflake, keep: usize| {
        let mut d =
            serde_json::from_str::<Value>(NAMEPLATES_UPDATE).expect("event fixture")["d"].clone();
        d["guild_id"] = json!(guild.0.to_string());
        let list: Vec<Value> = serde_json::from_str::<Value>(GUILD_NAMEPLATES)
            .expect("list fixture")
            .as_array()
            .expect("a list")
            .iter()
            .take(keep)
            .cloned()
            .collect();
        d["nameplates"] = json!(list);
        dispatch("GUILD_NAMEPLATES_UPDATE", d)
    };

    // The event's list replaces the fetched one.
    let effects = app.apply(update(GUILD, 1));
    assert!(
        cosmetics_requests(&effects).is_empty(),
        "the event fetches nothing"
    );
    assert_eq!(loaded_list(&app, GUILD), Some(&nameplates()[..1]));
    // An empty list is a community without banners.
    app.apply(update(GUILD, 0));
    assert_eq!(loaded_list(&app, GUILD), Some(&[][..]));

    // An event for the community still loading wins over the answer on its way.
    let other = rail[1];
    app.apply(update(other, 2));
    assert_eq!(loaded_list(&app, other).map(<[_]>::len), Some(2));
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: other,
        nameplates: Vec::new(),
    }));
    assert_eq!(
        loaded_list(&app, other).map(<[_]>::len),
        Some(2),
        "the older answer does not undo the event"
    );
    // The next opening does not ask for a list the events keep.
    let effects = open_picker(&mut app, GUILD);
    assert!(guild_requests(&effects).is_empty(), "{effects:?}");

    // Leaving a community forgets its list.
    app.apply(dispatch(
        "GUILD_DELETE",
        json!({"id": other.0.to_string(), "unavailable": false}),
    ));
    assert_eq!(app.cosmetics.guild_lists.get(&other), None);
}

#[test]
fn unknown_font_refetches_at_most_once_a_minute() {
    let mut app = logged_in(true);
    app.apply(ready(true, 0));
    // While the catalogue is on its way, nothing more is asked.
    let effects = app.apply(member_update("1560000000000009999"));
    assert_eq!(catalogue_requests(&effects), 0, "already on its way");
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));
    assert_eq!(app.cosmetics.last_unknown_font_fetch, None);

    // A font the catalogue knows asks for nothing.
    let effects = app.apply(member_update(KNOWN_FONT));
    assert_eq!(catalogue_requests(&effects), 0);

    // An unknown one refetches, on the machine's clock.
    let effects = app.apply(member_update("1560000000000009999"));
    assert_eq!(catalogue_requests(&effects), 1);
    assert_eq!(app.cosmetics.last_unknown_font_fetch, Some(ts(T0)));
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));

    // Within the minute: not again, whatever the font.
    set_clock(&mut app, T0 + 59_999);
    let effects = app.apply(member_update("1560000000000009998"));
    assert_eq!(catalogue_requests(&effects), 0);
    assert_eq!(app.cosmetics.last_unknown_font_fetch, Some(ts(T0)));

    // A minute later: once more.
    set_clock(&mut app, T0 + 60_000);
    let effects = app.apply(member_update("1560000000000009998"));
    assert_eq!(catalogue_requests(&effects), 1);
    assert_eq!(app.cosmetics.last_unknown_font_fetch, Some(ts(T0 + 60_000)));

    // The member list's rows count as well.
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));
    set_clock(&mut app, T0 + 120_000);
    let mut member: Value = serde_json::from_str(MEMBER_WITH_COSMETICS).expect("member fixture");
    member["cosmetics"]["name_font"]["id"] = json!("1560000000000009997");
    let list = json!({
        "guild_id": GUILD.0.to_string(),
        "id": "everyone",
        "member_count": 1,
        "online_count": 1,
        "groups": [{"id": "online", "count": 1}],
        "ops": [{"op": "SYNC", "range": [0, 99], "items": [
            {"group": {"id": "online", "count": 1}},
            {"member": member},
        ]}],
    });
    let effects = app.apply(dispatch("GUILD_MEMBER_LIST_UPDATE", list));
    assert_eq!(catalogue_requests(&effects), 1);
    assert_eq!(
        app.cosmetics.last_unknown_font_fetch,
        Some(ts(T0 + 120_000))
    );
}

/// Endpoints whose API is on the instance and whose media proxy is on another local host.
fn endpoints(media: &str) -> Endpoints {
    let mut endpoints = well_known(true).endpoints;
    endpoints.api = "http://127.0.0.1:4567/api".to_owned();
    endpoints.media = media.to_owned();
    endpoints
}

fn plate(asset: &str) -> NameplateRef {
    serde_json::from_value(json!({"id": "1560000000000000101", "asset": asset})).expect("plate")
}

fn font(format: &str) -> NameFontRef {
    serde_json::from_value(json!({
        "id": KNOWN_FONT,
        "asset": "9a8b7c6d",
        "format": format,
        "family": "Cosmetics Sans",
    }))
    .expect("font")
}

#[test]
fn urls_use_the_media_endpoint_only() {
    let media = endpoints("http://localhost:4570/media/");
    let still = nameplate_still(&media, &plate("a_1f2e3d4c"), 640).expect("still URL");
    assert_eq!(
        still.as_str(),
        "http://localhost:4570/media/nameplates/1560000000000000101/1f2e3d4c.webp?size=640"
    );
    let animated = nameplate_animated(&media, &plate("a_1f2e3d4c"), 640).expect("animated URL");
    assert_eq!(
        animated.as_str(),
        "http://localhost:4570/media/nameplates/1560000000000000101/a_1f2e3d4c.webp?size=640&animated=true"
    );
    // A still banner has no animated variant; its still URL is the same shape.
    assert_eq!(nameplate_animated(&media, &plate("1f2e3d4c"), 640), None);
    assert_eq!(
        nameplate_still(&media, &plate("1f2e3d4c"), 640),
        Some(still.clone())
    );
    // Sizes snap to the media proxy's ladder within its banner range, 320 to 640 px (the
    // fork's `fluxer_media_proxy/src/constants.rs`, `dims_for(AssetKind::Nameplate)`).
    let size_of = |size: u32| {
        let url = nameplate_still(&media, &plate("1f2e3d4c"), size).expect("still URL");
        url.as_str()
            .rsplit_once("size=")
            .expect("size")
            .1
            .to_owned()
    };
    assert_eq!(size_of(250), "320");
    assert_eq!(size_of(128), "320");
    assert_eq!(size_of(16), "320");
    assert_eq!(size_of(320), "320");
    assert_eq!(size_of(500), "512");
    assert_eq!(size_of(640), "640");
    assert_eq!(size_of(1280), "640");
    assert_eq!(size_of(0), "320");

    let ttf = cosmetic_font(&media, &font("ttf")).expect("font URL");
    assert_eq!(
        ttf.as_str(),
        "http://localhost:4570/media/cosmetic-fonts/1560000000000000201/9a8b7c6d.ttf"
    );
    let otf = cosmetic_font(&media, &font("otf")).expect("font URL");
    assert!(otf.as_str().ends_with("/9a8b7c6d.otf"), "{otf}");
    // A font has no animation: the media host's raw route takes plain hashes only, so an
    // `a_` hash gets no URL rather than a 404.
    let mut animated_font = font("ttf");
    animated_font.asset = serde_json::from_value(json!("a_9a8b7c6d")).expect("hash");
    assert_eq!(cosmetic_font(&media, &animated_font), None);

    // A banner of a list becomes the reference the URL builders take (the picker, Task 22).
    let listed = &nameplates()[1];
    let reference = NameplateRef::from(listed);
    assert_eq!((reference.id, &reference.asset), (listed.id, &listed.asset));
    assert_eq!(
        nameplate_animated(&media, &listed.into(), 640).map(|url| url.to_string()),
        Some(format!(
            "http://localhost:4570/media/nameplates/{}/a_deadbeef.webp?size=640&animated=true",
            listed.id.0
        ))
    );

    // The instance's API is on another origin than the media: every URL is the media's.
    let instance = Url::parse(&media.api).expect("API URL");
    for url in [&still, &animated, &ttf] {
        assert_eq!(
            url.origin(),
            Url::parse("http://localhost:4570/")
                .expect("media")
                .origin()
        );
        assert_ne!(url.origin(), instance.origin(), "{url}");
    }

    // Without a usable media endpoint there is no URL at all.
    for broken in ["", "not a url", "file:///etc"] {
        let endpoints = endpoints(broken);
        assert_eq!(
            nameplate_still(&endpoints, &plate("1f2e3d4c"), 640),
            None,
            "{broken}"
        );
        assert_eq!(
            nameplate_animated(&endpoints, &plate("a_1f2e3d4c"), 640),
            None
        );
        assert_eq!(cosmetic_font(&endpoints, &font("ttf")), None, "{broken}");
    }
}

/// `n` banners, copies of the list fixture's first with ids counting up.
fn many_nameplates(n: usize) -> Vec<Nameplate> {
    let template = nameplates()[0].clone();
    (1_560_000_000_000_010_000..)
        .take(n)
        .map(|id| {
            let mut plate = template.clone();
            plate.id = Snowflake(id);
            plate
        })
        .collect()
}

/// `GUILD_NAMEPLATES_UPDATE` of `guild` with `list`.
fn nameplates_update(guild: Snowflake, list: &[Nameplate]) -> CoreEvent {
    dispatch(
        "GUILD_NAMEPLATES_UPDATE",
        json!({"guild_id": guild.0.to_string(), "nameplates": list}),
    )
}

/// A guild of no community of the account's (another account's, or one never joined).
const FOREIGN: Snowflake = Snowflake(1_533_494_601_170_563_073);

#[test]
fn picker_fetches_only_the_accounts_guilds() {
    let mut app = logged_in(true);
    app.apply(ready(true, 0));
    let rail = guild_order(&app);
    assert!(!rail.contains(&FOREIGN));

    // Opened for a community the account does not hold: the account's own lists, nothing
    // for that one.
    let effects = open_picker(&mut app, FOREIGN);
    assert_eq!(guild_requests(&effects), rail, "{effects:?}");
    assert_eq!(app.cosmetics.guild_lists.get(&FOREIGN), None);

    // Once the account's lists are in, opening it there again asks for no list at all.
    for guild in &rail {
        app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
            guild_id: *guild,
            nameplates: Vec::new(),
        }));
    }
    let effects = open_picker(&mut app, FOREIGN);
    assert!(guild_requests(&effects).is_empty(), "{effects:?}");
}

#[test]
fn lists_only_for_the_accounts_guilds_and_bounded() {
    let mut app = logged_in(true);
    app.apply(ready(true, 0));

    // An event or an answer for a community the account is not in is not kept.
    let effects = app.apply(nameplates_update(FOREIGN, &nameplates()));
    assert!(cosmetics_requests(&effects).is_empty());
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: FOREIGN,
        nameplates: nameplates(),
    }));
    assert_eq!(app.cosmetics.guild_lists.get(&FOREIGN), None);
    assert!(app.cosmetics.guild_lists.is_empty(), "nothing kept");

    // A list longer than any community holds keeps its first GUILD_LIST_MAX banners.
    let long = many_nameplates(GUILD_LIST_MAX + 50);
    app.apply(nameplates_update(GUILD, &long));
    assert_eq!(loaded_list(&app, GUILD), Some(&long[..GUILD_LIST_MAX]));

    // So does an answer.
    let other = guild_order(&app)[1];
    open_picker(&mut app, GUILD);
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: other,
        nameplates: long.clone(),
    }));
    assert_eq!(loaded_list(&app, other), Some(&long[..GUILD_LIST_MAX]));
}

/// `n` catalogue fonts, told apart by id.
fn many_fonts(n: usize) -> Vec<fluxer_proto::models::CosmeticFont> {
    let template = catalogue().fonts[0].clone();
    (1_560_000_000_000_020_000..)
        .take(n)
        .map(|id| {
            let mut font = template.clone();
            font.id = Snowflake(id);
            font
        })
        .collect()
}

/// Member cosmetics 35, full review (a hostile server): the catalogue's banners are kept to
/// the fork's `MAX_INSTANCE_NAMEPLATES` (200), so a server sending thousands of them cannot
/// make the picker lay out every one. Its fonts are not kept to the server's font limit
/// (Charles, 2026-11-27: the client loads every font the server offers, also after he raises
/// it): every font of a real catalogue is kept, 60 here where the server allows 24 today.
#[test]
fn catalogue_keeps_every_font_and_its_banners_to_the_instance_limit() {
    let mut app = logged_in(true);
    app.apply(ready(true, 0));

    let mut long = catalogue();
    long.nameplates = many_nameplates(CATALOGUE_NAMEPLATES_MAX + 50);
    long.fonts = many_fonts(60);
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(long.clone())));

    let kept = app.cosmetics.catalogue.loaded().expect("catalogue kept");
    assert_eq!(kept.nameplates, long.nameplates[..CATALOGUE_NAMEPLATES_MAX]);
    assert_eq!(kept.fonts.len(), 60, "every font of the catalogue");
    assert!(kept.fonts == long.fonts, "in order");
    assert_eq!(kept.limits, long.limits);

    // A catalogue within the limits is kept as it came.
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));
    assert_eq!(app.cosmetics.catalogue, CatalogueState::Loaded(catalogue()));
}

/// A hostile catalogue of 2,000 fonts is cut at the safety ceiling (512 per instance), far
/// above any real one: the first 512 are kept, in order.
#[test]
fn a_hostile_catalogue_is_cut_at_the_ceiling() {
    let mut app = logged_in(true);
    app.apply(ready(true, 0));
    let mut hostile = catalogue();
    hostile.fonts = many_fonts(2_000);
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(
        hostile.clone(),
    )));
    assert_eq!(NAME_FONTS_PER_INSTANCE_CEILING, 512);
    let kept = app.cosmetics.catalogue.loaded().expect("catalogue kept");
    assert_eq!(kept.fonts.len(), NAME_FONTS_PER_INSTANCE_CEILING);
    assert!(
        kept.fonts == hostile.fonts[..NAME_FONTS_PER_INSTANCE_CEILING],
        "the first ones, in order"
    );
    // Exactly at the ceiling: kept whole.
    hostile.fonts = many_fonts(NAME_FONTS_PER_INSTANCE_CEILING);
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(
        hostile.clone(),
    )));
    let kept = app.cosmetics.catalogue.loaded().expect("catalogue kept");
    assert!(kept.fonts == hostile.fonts, "kept whole");
}

#[test]
fn late_and_duplicate_answers() {
    // After a logout: nothing is kept.
    let mut app = logged_in(true);
    app.apply(ready(true, 0));
    open_picker(&mut app, GUILD);
    app.apply(CoreEvent::User(UserAction::Logout));
    app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: GUILD,
        nameplates: nameplates(),
    }));
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));
    assert_eq!(app.cosmetics, Cosmetics::default(), "logged out");

    // After the community was left: not kept, and its slot is free again.
    let mut app = logged_in(true);
    app.apply(ready(true, 5));
    let rail = guild_order(&app);
    open_picker(&mut app, GUILD);
    app.apply(dispatch(
        "GUILD_DELETE",
        json!({"id": rail[0].0.to_string(), "unavailable": false}),
    ));
    let next = app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: rail[0],
        nameplates: nameplates(),
    }));
    assert_eq!(app.cosmetics.guild_lists.get(&rail[0]), None);
    assert_eq!(guild_requests(&next), vec![rail[4]], "the slot is freed");

    // A duplicate answer changes nothing and frees no second slot.
    let next = app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: rail[1],
        nameplates: nameplates(),
    }));
    assert_eq!(guild_requests(&next), vec![rail[5]]);
    let before = app.cosmetics.clone();
    let again = app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: rail[1],
        nameplates: Vec::new(),
    }));
    assert!(guild_requests(&again).is_empty(), "{again:?}");
    assert_eq!(app.cosmetics, before);
    assert_eq!(loaded_list(&app, rail[1]), Some(&nameplates()[..]));
}

#[test]
fn lists_in_flight_across_a_reconnect_keep_their_slots() {
    let mut app = logged_in(true);
    app.apply(ready(true, 5));
    let rail = guild_order(&app);
    let effects = open_picker(&mut app, GUILD);
    assert_eq!(guild_requests(&effects), rail[..4]);

    // A reconnect's READY while four lists are on their way: opening the picker again asks
    // for nothing more (the four still hold their slots) and does not ask twice.
    app.apply(ready(true, 5));
    let effects = open_picker(&mut app, GUILD);
    assert!(guild_requests(&effects).is_empty(), "{effects:?}");
    for guild in &rail[..4] {
        assert_eq!(
            app.cosmetics.guild_lists.get(guild),
            Some(&GuildNameplates::Loading),
            "the request on its way fills it"
        );
    }

    // The answer of a request sent before the READY fills its list and frees one slot.
    let next = app.apply(CoreEvent::Api(ApiResult::GuildNameplates {
        guild_id: rail[0],
        nameplates: nameplates(),
    }));
    assert_eq!(loaded_list(&app, rail[0]), Some(&nameplates()[..]));
    assert_eq!(guild_requests(&next), vec![rail[4]]);
}

#[test]
fn unknown_font_refetch_survives_a_clock_going_back() {
    let mut app = logged_in(true);
    app.apply(ready(true, 0));
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));
    let effects = app.apply(member_update("1560000000000009999"));
    assert_eq!(catalogue_requests(&effects), 1);
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));

    // The clock is set back an hour: the last fetch is not "less than a minute ago".
    set_clock(&mut app, T0 - 3_600_000);
    let effects = app.apply(member_update("1560000000000009999"));
    assert_eq!(
        catalogue_requests(&effects),
        1,
        "a time in the future is stale"
    );
    assert_eq!(
        app.cosmetics.last_unknown_font_fetch,
        Some(ts(T0 - 3_600_000))
    );
    // And the minute counts again from there.
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));
    set_clock(&mut app, T0 - 3_600_000 + 59_999);
    let effects = app.apply(member_update("1560000000000009999"));
    assert_eq!(catalogue_requests(&effects), 0);
}

#[test]
fn unknown_font_in_guild_create_refetches() {
    let mut app = logged_in(true);
    app.apply(ready(true, 0));
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue())));
    let guild_create = |font: &str| {
        let mut d =
            serde_json::from_str::<Value>(GUILD_CREATE).expect("guild fixture")["d"].clone();
        let cosmetics: Value = serde_json::from_str::<Value>(MEMBER_WITH_COSMETICS)
            .expect("member fixture")["cosmetics"]
            .clone();
        let member = &mut d["members"][0];
        member["cosmetics"] = cosmetics;
        member["cosmetics"]["name_font"]["id"] = json!(font);
        dispatch("GUILD_CREATE", d)
    };
    let effects = app.apply(guild_create(KNOWN_FONT));
    assert_eq!(catalogue_requests(&effects), 0, "a known font");
    let effects = app.apply(guild_create("1560000000000009999"));
    assert_eq!(catalogue_requests(&effects), 1, "an unknown one");
    assert_eq!(app.cosmetics.last_unknown_font_fetch, Some(ts(T0)));
}
