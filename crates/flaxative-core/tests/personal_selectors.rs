//! The "Your banner" card's model and the picker's preview (personal name banners client
//! plan, Task 4; spec §5.3, §8.1; Review Focus 4): what the card says in each state, with the
//! exact count (lesson i), what the sample rows show by the server's rule, and which banner
//! tile is the user's choice once a personal banner is what the community displays.
//!
//! Every instance here is a local one (the devserver's address, `127.0.0.1:4567`).

use std::sync::Arc;

use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::cosmetics::CosmeticsError;
use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::cosmetics::{
    HiddenHere, NAME_BANNER_FALLBACK, PersonalCard, PersonalListState, PickerDraft, WearToggle,
    personal_card, personal_preview, picker_banners, tiles_are_fallback,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, GatewayState, UserAction};
use fluxer_proto::models::{
    AssetHash, CosmeticsCatalogue, MyGuildCosmetics, NameplateRef, PersonalNameplates,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Snowflake, Timestamp, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const CATALOGUE: &str = include_str!("../../../fixtures/cosmetics/catalogue.json");

/// The `READY` guild, "Forked".
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The user's own banner, and the catalogue's "Aurora" and "Dunes".
const PERSONAL: Snowflake = Snowflake(1_445_000_000_000_000_001);
const AURORA: Snowflake = Snowflake(1_560_000_000_000_000_101);
const DUNES: Snowflake = Snowflake(1_560_000_000_000_000_102);

const CAPABLE: &[&str] = &[
    "presence_activities",
    "member_cosmetics",
    "personal_nameplates",
];
const T0: i64 = 1_795_867_200_000;

fn instance() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

fn well_known() -> WellKnown {
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", "ws://127.0.0.1:4567")
        .replace("https://fluxer.forked.io", "http://127.0.0.1:4567");
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    document["features"]["member_cosmetics"] = json!(true);
    document["features"]["personal_nameplates"] = json!(true);
    serde_json::from_value(document).expect("well_known document")
}

fn dispatch(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("well-formed dispatch"))
}

/// A store after a live `READY` (listing `features`), the guild's flags as given, with the
/// catalogue.
fn app_with(features: &[&str], flags: u32) -> App {
    let mut app = App::new(CoreConfig::new(instance()));
    Arc::make_mut(&mut app.machine).clock =
        Clock::Fixed(Timestamp::from_unix_millis(T0).expect("timestamp"));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known())));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login fixture");
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    let mut d = serde_json::from_str::<Value>(READY).expect("ready fixture")["d"].clone();
    d["session_id"] = json!("s1");
    d["gateway_features"] = json!(features);
    d["guilds"][0]["properties"]["nameplate_flags"] = json!(flags);
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "s1".to_owned(),
    }));
    app.apply(dispatch("READY", d));
    let catalogue: CosmeticsCatalogue = serde_json::from_str(CATALOGUE).expect("catalogue");
    app.apply(CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue)));
    assert_eq!(app.session.user().map(|user| user.id), Some(ME));
    app
}

fn store(flags: u32) -> App {
    app_with(CAPABLE, flags)
}

/// The user's banners as the server lists them: `slots` (0 = one banner in slot 0) and the
/// limit.
fn list(app: &mut App, banners: usize, max: u8) {
    let nameplates: Vec<Value> = (0..banners)
        .map(|slot| {
            json!({"id": (PERSONAL.0 + slot as u64).to_string(), "asset": "a_5d41402a",
                   "animated": true, "slot": slot, "worn_in_count": 1})
        })
        .collect();
    let answer: PersonalNameplates = serde_json::from_value(json!({
        "nameplates": nameplates,
        "limits": {"max_personal_nameplates": max, "upload_max_bytes": 4_194_304}
    }))
    .expect("list");
    app.apply(CoreEvent::User(UserAction::LoadPersonalNameplates));
    app.apply(CoreEvent::Api(ApiResult::PersonalNameplates(answer)));
}

fn mine(app: &mut App, nameplate: Option<Snowflake>, personal: Option<Snowflake>, shown: bool) {
    let cosmetics: MyGuildCosmetics = serde_json::from_value(json!({
        "nameplate_id": nameplate.map(|id| id.0.to_string()),
        "personal_nameplate_id": personal.map(|id| id.0.to_string()),
        "name_font_id": null,
        "personal_displayed": shown
    }))
    .expect("mine");
    let asked = app.apply(CoreEvent::User(UserAction::LoadMyGuildCosmetics {
        guild: GUILD,
    }));
    let id = asked.iter().find_map(|effect| match effect {
        flaxative_core::Effect::Api {
            id,
            req: flaxative_core::ApiRequest::MyGuildCosmetics { .. },
        } => Some(*id),
        _ => None,
    });
    match id {
        Some(id) => {
            app.apply(CoreEvent::Api(ApiResult::MyGuildCosmetics {
                id,
                guild_id: GUILD,
                cosmetics,
            }));
        }
        // Known already: the test changes them as a later answer would.
        None => {
            app.cosmetics.my_guild.insert(GUILD, cosmetics);
        }
    }
}

/// The user's member object in the guild, showing `nameplate`.
fn shows(app: &mut App, nameplate: Value) {
    app.apply(dispatch(
        "GUILD_MEMBER_UPDATE",
        json!({
            "guild_id": GUILD.0.to_string(),
            "user": {"id": ME.0.to_string(), "username": "charlie", "discriminator": "0001"},
            "roles": [],
            "joined_at": "2026-11-01T12:00:00.000Z",
            "cosmetics": {"nameplate": nameplate, "name_font": null}
        }),
    ));
}

fn personal_ref() -> NameplateRef {
    NameplateRef {
        id: PERSONAL,
        asset: AssetHash::new("a_5d41402a").expect("hash"),
        personal: true,
    }
}

fn aurora_ref() -> NameplateRef {
    NameplateRef {
        id: AURORA,
        asset: AssetHash::new("a_1f2e3d4c").expect("hash"),
        personal: false,
    }
}

/// The card's fields but its pictures and banner, for comparing states.
#[derive(Debug, PartialEq)]
struct Shape {
    list: PersonalListState,
    has_banner: bool,
    count: (u8, u8),
    can_upload: bool,
    can_replace: bool,
    can_delete: bool,
    busy: bool,
    wear: WearToggle,
    hidden_here: Option<HiddenHere>,
    limit_zero_with_banner: bool,
    error: Option<CosmeticsError>,
    live: bool,
}

fn shape(card: &PersonalCard) -> Shape {
    Shape {
        list: card.list,
        has_banner: card.banner.is_some(),
        count: card.count,
        can_upload: card.can_upload,
        can_replace: card.can_replace,
        can_delete: card.can_delete,
        busy: card.busy,
        wear: card.wear,
        hidden_here: card.hidden_here.clone(),
        limit_zero_with_banner: card.limit_zero_with_banner,
        error: card.error.clone(),
        live: card.live,
    }
}

fn filled() -> Shape {
    Shape {
        list: PersonalListState::Loaded,
        has_banner: true,
        count: (1, 1),
        can_upload: false,
        can_replace: true,
        can_delete: true,
        busy: false,
        wear: WearToggle::Here { on: true },
        hidden_here: None,
        limit_zero_with_banner: false,
        error: None,
        live: true,
    }
}

/// Review Focus 4: the card says what the community shows, in every state.
#[test]
fn card_model_for_each_state() {
    // No capability: no card, in either host.
    let bare = app_with(&["presence_activities", "member_cosmetics"], 0);
    assert_eq!(personal_card(&bare, Some(GUILD)), None);
    assert_eq!(personal_card(&bare, None), None);

    // Not fetched yet: a card that waits.
    let mut app = store(0);
    let waiting = personal_card(&app, Some(GUILD)).expect("card");
    assert_eq!(waiting.list, PersonalListState::Loading);
    assert!(!waiting.can_upload && !waiting.can_replace && !waiting.can_delete);

    // Empty: "0 / 1", upload only.
    list(&mut app, 0, 1);
    assert_eq!(
        shape(&personal_card(&app, Some(GUILD)).expect("card")),
        Shape {
            has_banner: false,
            count: (0, 1),
            can_upload: true,
            can_replace: false,
            can_delete: false,
            wear: WearToggle::Here { on: false },
            ..filled()
        }
    );

    // Filled and worn here (the community displays it).
    list(&mut app, 1, 1);
    let card = personal_card(&app, Some(GUILD)).expect("card");
    assert_eq!(
        shape(&card),
        Shape {
            wear: WearToggle::Here { on: false },
            ..filled()
        }
    );
    mine(&mut app, Some(AURORA), Some(PERSONAL), true);
    let card = personal_card(&app, Some(GUILD)).expect("card");
    assert_eq!(shape(&card), filled());
    assert_eq!(card.banner.as_ref().map(|plate| plate.slot), Some(0));
    assert!(card.pictures.is_some(), "the card's still and animation");
    // Its Debug names no banner (lesson b).
    let debug = format!("{card:?}");
    assert!(
        !debug.contains("5d41402a") && !debug.contains("1445000000000000001"),
        "{debug}"
    );
    // "1 / 3" with more slots: one more may be uploaded.
    list(&mut app, 1, 3);
    let card = personal_card(&app, Some(GUILD)).expect("card");
    assert_eq!(
        shape(&card),
        Shape {
            count: (1, 3),
            can_upload: true,
            ..filled()
        }
    );
    // The Profile card: "Use in all my communities", no community to explain.
    list(&mut app, 1, 1);
    assert_eq!(
        shape(&personal_card(&app, None).expect("card")),
        Shape {
            wear: WearToggle::Everywhere,
            ..filled()
        }
    );

    // Hidden here: by the community's flag (bit 0)...
    let mut hiding = store(0b1);
    list(&mut hiding, 1, 1);
    mine(&mut hiding, Some(AURORA), Some(PERSONAL), false);
    assert_eq!(
        shape(&personal_card(&hiding, Some(GUILD)).expect("card")),
        Shape {
            hidden_here: Some(HiddenHere::Hidden {
                community: "Forked".to_owned()
            }),
            ..filled()
        }
    );
    // ...and by `personal_displayed: false` with the flag clear (a block).
    mine(&mut app, Some(AURORA), Some(PERSONAL), false);
    assert_eq!(
        shape(&personal_card(&app, Some(GUILD)).expect("card")),
        Shape {
            // Not "doesn't show members' own banners": that is not why.
            hidden_here: Some(HiddenHere::NotShown {
                community: "Forked".to_owned()
            }),
            ..filled()
        }
    );
    mine(&mut app, Some(AURORA), Some(PERSONAL), true);

    // Limit 0 with a banner from before: the notice, delete only.
    list(&mut app, 1, 0);
    assert_eq!(
        shape(&personal_card(&app, Some(GUILD)).expect("card")),
        Shape {
            count: (1, 0),
            can_replace: false,
            limit_zero_with_banner: true,
            ..filled()
        }
    );
    // Limit 0 without one: no card.
    list(&mut app, 0, 0);
    assert_eq!(personal_card(&app, Some(GUILD)), None);

    // Busy while a write is on its way: every button waits.
    list(&mut app, 1, 1);
    app.apply(CoreEvent::User(UserAction::DeletePersonalNameplate {
        slot: 0,
    }));
    assert_eq!(
        shape(&personal_card(&app, Some(GUILD)).expect("card")),
        Shape {
            busy: true,
            can_replace: false,
            can_delete: false,
            ..filled()
        }
    );

    // Not live (the connection dropped): the card stays, every button is off.
    let mut offline = store(0);
    list(&mut offline, 1, 1);
    mine(&mut offline, Some(AURORA), Some(PERSONAL), true);
    offline.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    assert_eq!(
        shape(&personal_card(&offline, Some(GUILD)).expect("card")),
        Shape {
            can_replace: false,
            can_delete: false,
            live: false,
            ..filled()
        }
    );

    // A refusal shows on the card until the next write or showing.
    let mut refused = store(0);
    list(&mut refused, 0, 1);
    let mut svg = FileRef {
        id: 1,
        source: FileSource::Path("/home/someone/a.svg".into()),
        name: "a.svg".to_owned(),
        size: 10,
        content_type: "image/svg+xml".to_owned(),
    };
    refused.apply(CoreEvent::User(UserAction::UploadPersonalNameplate {
        file: svg.clone(),
    }));
    assert!(matches!(
        personal_card(&refused, None).expect("card").error,
        Some(CosmeticsError::Other(_))
    ));
    svg.content_type = "image/png".to_owned();
    refused.apply(CoreEvent::User(UserAction::LoadPersonalNameplates));
    assert_eq!(personal_card(&refused, None).expect("card").error, None);
}

/// Review Focus 4: the sample rows show what the community will display (spec §5.3), not what
/// was merely picked.
#[test]
fn preview_follows_the_server_rule() {
    let mut app = store(0);
    list(&mut app, 1, 1);
    mine(&mut app, Some(AURORA), None, true);
    let draft = |banner: Option<Option<Snowflake>>, personal: Option<bool>| PickerDraft {
        banner,
        personal,
        ..PickerDraft::default()
    };

    // The personal draft, shown here.
    assert_eq!(
        personal_preview(&app, GUILD, &draft(None, Some(true))),
        Some(personal_ref())
    );
    assert!(tiles_are_fallback(&app, GUILD, &draft(None, Some(true))));
    // Off: the community tile, the stored one or the picked one.
    assert_eq!(
        personal_preview(&app, GUILD, &draft(None, None)),
        Some(aurora_ref())
    );
    assert!(!tiles_are_fallback(&app, GUILD, &draft(None, None)));
    assert_eq!(
        personal_preview(&app, GUILD, &draft(Some(Some(DUNES)), Some(false))).map(|plate| plate.id),
        Some(DUNES)
    );
    // Neither: none.
    assert_eq!(
        personal_preview(&app, GUILD, &draft(Some(None), Some(false))),
        None
    );
    // The stored personal choice, untouched draft: the personal banner.
    mine(&mut app, Some(AURORA), Some(PERSONAL), true);
    assert_eq!(
        personal_preview(&app, GUILD, &draft(None, None)),
        Some(personal_ref())
    );

    // Hidden here: the community tile even with the personal draft on.
    let mut hiding = app_with(CAPABLE, 0b1);
    list(&mut hiding, 1, 1);
    mine(&mut hiding, Some(AURORA), Some(PERSONAL), false);
    assert_eq!(
        personal_preview(&hiding, GUILD, &draft(None, Some(true))),
        Some(aurora_ref())
    );
    assert_eq!(
        personal_preview(&hiding, GUILD, &draft(Some(None), Some(true))),
        None
    );
    // At limit 0 nothing personal shows either.
    list(&mut app, 1, 0);
    assert_eq!(
        personal_preview(&app, GUILD, &draft(None, Some(true))),
        Some(aurora_ref())
    );
    assert_eq!(
        NAME_BANNER_FALLBACK,
        "Name banner — shown here when your own banner isn't"
    );
}

/// `picker_banners` marks the community slot as chosen, the fallback, not the personal
/// banner the member object shows.
#[test]
fn picker_marks_the_fallback_tile() {
    let mut app = store(0);
    shows(
        &mut app,
        json!({"id": PERSONAL.0.to_string(), "asset": "a_5d41402a", "personal": true}),
    );
    let selected = |app: &App| -> Vec<Option<Snowflake>> {
        picker_banners(app, GUILD)
            .iter()
            .flat_map(|section| section.items.iter())
            .filter(|item| item.selected)
            .map(|item| item.id)
            .collect()
    };
    // Not known yet: nothing is marked (not "None": the fallback may be a banner).
    assert_eq!(selected(&app), Vec::<Option<Snowflake>>::new());
    mine(&mut app, Some(AURORA), Some(PERSONAL), true);
    assert_eq!(selected(&app), [Some(AURORA)]);
    mine(&mut app, None, Some(PERSONAL), true);
    assert_eq!(selected(&app), [None]);
    // A community banner shown: marked as before.
    let mut plain = app_with(CAPABLE, 0);
    shows(
        &mut plain,
        json!({"id": AURORA.0.to_string(), "asset": "a_1f2e3d4c"}),
    );
    assert_eq!(selected(&plain), [Some(AURORA)]);
}
