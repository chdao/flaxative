//! The "Flag" choice of the cosmetics picker (flag banners, #1528): shown only with the
//! capability; its country list searched by name and code; a pick is a draft, one of a flag,
//! the user's own banner or neither; "Save" and "Use in all communities" send `flag`, "Remove
//! flag" then Save sends `null`; nothing leaves while the connection is not live; a community
//! that hides flags says so in real text; the samples preview the flag.
//!
//! Every store here is on a local instance (`127.0.0.1:4567`), and no effect is carried out.

use flaxative_core::{App, CoreEvent, Effect, GatewayState, UserAction};
use flaxative_ui::screens::main::cosmetics_picker::{self, Message as Pick};
use flaxative_ui::screens::main::flag_picker;
use flaxative_ui::screens::main::modals::community_profile::{self, Message, State};
use flaxative_ui::screens::main::personal_banner::Message as Card;
use flaxative_ui::widgets::flag_banner::art;
use fluxer_proto::Snowflake;
use fluxer_proto::models::{FlagCode, Patch};

mod common;
mod headless;
use common::GUILD;
use common::flags::flags_app;
use common::personal::{MY_BANNER, list, mine};

fn code(text: &str) -> FlagCode {
    FlagCode::new(text).expect("code")
}

fn open_sheet(app: &mut App, guild: Snowflake) -> State {
    let mut state = State::default();
    community_profile::open_on(&mut state, &[UserAction::OpenCosmeticsPicker(guild)]);
    for action in community_profile::sync(&mut state, app) {
        app.apply(CoreEvent::User(action));
    }
    state
}

fn pick(state: &mut State, message: Pick, app: &App) -> Vec<UserAction> {
    community_profile::update(state, Message::Picker(message), app)
}

/// The `flag` of the one save `actions` hold.
fn sent_flag(actions: &[UserAction]) -> Patch<FlagCode> {
    match actions {
        [UserAction::SaveCosmetics { choice, .. }] | [UserAction::CosmeticsEverywhere(choice)] => {
            choice.flag
        }
        other => panic!("not one save: {other:?}"),
    }
}

#[test]
fn the_list_finds_by_name_and_code() {
    let (app, mut state) = {
        let mut app = flags_app(true, 0, &[], &[]);
        let state = open_sheet(&mut app, GUILD);
        (app, state)
    };
    pick(&mut state, Pick::FlagOpen, &app);
    assert!(state.picker.flag_list.is_some());
    for (query, first) in [
        ("quebec", "CA-QC"),
        ("Québec", "CA-QC"),
        ("maryland", "US-MD"),
        ("ca-qc", "CA-QC"),
        ("us-md", "US-MD"),
        ("japan", "JP"),
        ("JP", "JP"),
    ] {
        pick(&mut state, Pick::FlagQuery(query.to_owned()), &app);
        let list = state.picker.flag_list.as_ref().expect("open");
        assert_eq!(
            art::search(&list.query).first().map(|c| c.code.as_str()),
            Some(first),
            "{query}"
        );
    }
    // Only the rows near the list's view are drawn.
    pick(&mut state, Pick::FlagQuery(String::new()), &app);
    pick(&mut state, Pick::FlagScrolled(3_200.0), &app);
    let range = flag_picker::visible_rows(art::COUNTRIES.len(), 3_200.0);
    assert!(range.len() < 20 && range.start > 90, "{range:?}");
    pick(&mut state, Pick::FlagClose, &app);
    assert!(state.picker.flag_list.is_none());
}

#[test]
fn a_pick_is_a_draft_sent_with_save_and_cleared_with_null() {
    let mut app = flags_app(true, 0, &[], &[]);
    let mut state = open_sheet(&mut app, GUILD);
    assert!(!cosmetics_picker::can_save(
        &state.picker,
        &app,
        Some(GUILD)
    ));
    pick(&mut state, Pick::FlagPick(code("CA-QC")), &app);
    assert_eq!(
        cosmetics_picker::shown_flag(&app, &state.picker, Some(GUILD)),
        Some(code("CA-QC"))
    );
    assert_eq!(
        cosmetics_picker::preview_flag(&app, &state.picker, Some(GUILD)),
        Some(code("CA-QC")),
        "the samples preview it"
    );
    assert!(cosmetics_picker::can_save(&state.picker, &app, Some(GUILD)));
    let save = pick(&mut state, Pick::Save, &app);
    assert_eq!(sent_flag(&save), Patch::Set(code("CA-QC")));
    // What the store sends: `{"flag": "CA-QC"}`.
    let effects: Vec<Effect> = save
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect();
    assert!(
        format!("{effects:?}").contains("SetMemberCosmetics"),
        "{effects:?}"
    );
    // "Remove flag", then Save: `null`.
    let mut state = open_sheet(&mut app, GUILD);
    pick(&mut state, Pick::FlagClear, &app);
    assert_eq!(sent_flag(&pick(&mut state, Pick::Save, &app)), Patch::Clear);
    // "Use in all communities" carries the flag shown.
    let mut state = open_sheet(&mut app, GUILD);
    pick(&mut state, Pick::FlagPick(code("US-MD")), &app);
    assert_eq!(
        sent_flag(&pick(&mut state, Pick::Everywhere, &app)),
        Patch::Set(code("US-MD"))
    );
}

/// One of a flag, the user's own banner, or neither: a flag turns "Wear it here" off, and
/// turning it on drops the flag.
#[test]
fn a_flag_and_the_own_banner_exclude_each_other() {
    let mut app = flags_app(true, 0, &[], &[]);
    list(&mut app, Some(MY_BANNER), 1);
    mine(&mut app, GUILD, None, Some(MY_BANNER.0), true);
    let mut state = open_sheet(&mut app, GUILD);
    community_profile::update(&mut state, Message::Card(Card::Wear(true)), &app);
    assert_eq!(state.picker.personal, Some(true));
    pick(&mut state, Pick::FlagPick(code("JP")), &app);
    assert_eq!(
        state.picker.personal,
        Some(false),
        "the own banner comes off"
    );
    let save = pick(&mut state, Pick::Save, &app);
    let [UserAction::SaveCosmetics { choice, .. }] = save.as_slice() else {
        panic!("{save:?}");
    };
    assert_eq!(choice.flag, Patch::Set(code("JP")));
    assert_eq!(choice.personal_nameplate_id, Patch::Clear);
    // Wearing the own banner again drops the flag.
    community_profile::update(&mut state, Message::Card(Card::Wear(true)), &app);
    assert_eq!(state.picker.flag, Some(None));
}

/// Offline: the draft is kept, "Save" and "Remove" are off and nothing leaves; the next
/// READY with the feature lets it go.
#[test]
fn nothing_leaves_while_not_live() {
    let mut app = flags_app(true, 0, &[], &[]);
    let mut state = open_sheet(&mut app, GUILD);
    pick(&mut state, Pick::FlagPick(code("FR")), &app);
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    assert!(!app.flag_banners_live());
    assert!(!cosmetics_picker::can_save(
        &state.picker,
        &app,
        Some(GUILD)
    ));
    assert!(!cosmetics_picker::can_use_everywhere(
        &state.picker,
        &app,
        Some(GUILD)
    ));
    assert!(!cosmetics_picker::can_remove(&state.picker, &app, GUILD));
    assert!(pick(&mut state, Pick::Save, &app).is_empty());
    assert_eq!(
        state.picker.flag,
        Some(Some(code("FR"))),
        "the draft is kept"
    );
}

/// Without the capability: no section, a pick changes nothing, nothing is sent.
#[test]
fn no_flag_ui_without_the_capability() {
    let mut app = flags_app(false, 0, &[], &[]);
    let mut state = open_sheet(&mut app, GUILD);
    pick(&mut state, Pick::FlagPick(code("CA")), &app);
    assert_eq!(state.picker.flag, None);
    assert_eq!(
        cosmetics_picker::shown_flag(&app, &state.picker, Some(GUILD)),
        None
    );
    assert!(pick(&mut state, Pick::Save, &app).is_empty());
}

/// A community that hides flags (bit 2) says so next to the choice, and the samples show the
/// banner there.
#[test]
fn a_community_hiding_flags_says_so() {
    use flaxative_ui::cosmetic_fonts::LoadedFonts;
    use flaxative_ui::screens::main::media;
    let mut app = common::personal::app_from(&common::flags::flags_ready(true, 4, &[], &[]));
    let mut state = open_sheet(&mut app, GUILD);
    pick(&mut state, Pick::FlagPick(code("CA")), &app);
    assert!(cosmetics_picker::flags_hidden(&app, GUILD));
    assert_eq!(
        cosmetics_picker::preview_flag(&app, &state.picker, Some(GUILD)),
        None
    );
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 2400.0));
    let mut frame = harness.frame(community_profile::over(
        iced::widget::space().into(),
        &app,
        &state,
        &media::State::default(),
        &LoadedFonts::default(),
        true,
        |message| message,
    ));
    let texts = harness.texts(&mut frame);
    let name = app.guilds.by_id[&GUILD].guild.name.clone();
    assert!(
        texts.contains(&flag_picker::hidden_line(&name)),
        "{texts:?}"
    );
    assert!(texts.iter().any(|text| text == flag_picker::FLAG));
}

/// A store on a server with flag banners and WITHOUT personal ones.
fn flags_only_app(forked: u32) -> App {
    let mut frame = common::flags::flags_ready(true, forked, &[], &[]);
    frame["d"]["gateway_features"] =
        serde_json::json!(["presence_activities", "member_cosmetics", "flag_banners"]);
    let app = common::personal::app_from(&frame);
    assert!(app.flag_banners_live() && !app.session.personal_nameplates);
    app
}

/// The user's own choices as the server answers them: `flag`, shown or not.
fn answer_mine(app: &mut App, effects: &[Effect], flag: Option<&str>, displayed: bool) {
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: flaxative_core::ApiRequest::MyGuildCosmetics { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("GET …/members/@me/cosmetics asked for");
    let cosmetics: fluxer_proto::models::MyGuildCosmetics =
        serde_json::from_value(serde_json::json!({
            "nameplate_id": null, "personal_nameplate_id": null, "name_font_id": null,
            "personal_displayed": false, "flag": flag, "flag_displayed": displayed
        }))
        .expect("mine");
    app.apply(CoreEvent::Api(
        flaxative_core::ApiResult::MyGuildCosmetics {
            id,
            guild_id: GUILD,
            cosmetics,
        },
    ));
}

/// The sheet open on `app`, its loads sent; the effects they made.
fn open_sheet_effects(app: &mut App) -> (State, Vec<Effect>) {
    let mut state = State::default();
    community_profile::open_on(&mut state, &[UserAction::OpenCosmeticsPicker(GUILD)]);
    let mut effects = Vec::new();
    for action in community_profile::sync(&mut state, app) {
        effects.extend(app.apply(CoreEvent::User(action)));
    }
    (state, effects)
}

/// Without personal banners the sheet still asks for the user's own choices; a flag the
/// community hides is then known, shown as chosen, and "Remove" sends `flag: null` (review
/// finding 6).
#[test]
fn a_hidden_stored_flag_is_known_and_removed() {
    let mut app = flags_only_app(0b100);
    let (mut state, effects) = open_sheet_effects(&mut app);
    answer_mine(&mut app, &effects, Some("CA"), false);
    assert_eq!(
        cosmetics_picker::shown_flag(&app, &state.picker, Some(GUILD)),
        Some(code("CA"))
    );
    assert!(cosmetics_picker::flags_hidden(&app, GUILD));
    let remove = pick(&mut state, Pick::Remove, &app);
    assert_eq!(sent_flag(&remove), Patch::Clear);
}

/// "Use in all communities" never carries an untouched stored flag that is not displayed
/// (the server would refuse the whole write if the user may not wear it); a save refused for
/// its flag says so and offers to save without it (review finding 7).
#[test]
fn an_untouched_hidden_flag_does_not_go_everywhere_and_a_refusal_offers_the_rest() {
    let mut app = flags_only_app(0);
    let (mut state, effects) = open_sheet_effects(&mut app);
    answer_mine(&mut app, &effects, Some("CA"), false);
    pick(&mut state, Pick::Font(None), &app);
    assert_eq!(
        sent_flag(&pick(&mut state, Pick::Everywhere, &app)),
        Patch::Keep
    );

    // A save with a flag, refused with MISSING_PERMISSIONS.
    let mut state = open_sheet(&mut app, GUILD);
    pick(&mut state, Pick::Font(None), &app);
    pick(&mut state, Pick::FlagPick(code("JP")), &app);
    let save = pick(&mut state, Pick::Save, &app);
    let effects: Vec<Effect> = save
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect();
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the save");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: flaxative_core::CoreError::Http {
            status: 403,
            code: Some("MISSING_PERMISSIONS".to_owned()),
            message: "Missing permissions".to_owned(),
        },
    });
    assert!(app.cosmetics.picker.flag_refused);
    let again = pick(&mut state, Pick::SaveWithoutFlag, &app);
    assert_eq!(
        sent_flag(&again),
        Patch::Keep,
        "the rest goes, without the flag"
    );
    assert!(matches!(
        again.as_slice(),
        [UserAction::SaveCosmetics { .. }]
    ));
}

/// "Wear it here" on, then off again before a save, gives the flag back (review nit 8).
#[test]
fn wear_on_then_off_restores_the_flag() {
    let mut app = flags_app(true, 0, &[], &[]);
    list(&mut app, Some(MY_BANNER), 1);
    mine(&mut app, GUILD, None, None, true);
    let mut state = open_sheet(&mut app, GUILD);
    pick(&mut state, Pick::FlagPick(code("NO")), &app);
    community_profile::update(&mut state, Message::Card(Card::Wear(true)), &app);
    assert_eq!(state.picker.flag, Some(None));
    community_profile::update(&mut state, Message::Card(Card::Wear(false)), &app);
    assert_eq!(state.picker.flag, Some(Some(code("NO"))));
}

/// "Remove" offline changes nothing in the draft (review nit 9).
#[test]
fn remove_offline_keeps_the_draft() {
    let mut app = flags_app(true, 0, &[], &[]);
    let mut state = open_sheet(&mut app, GUILD);
    pick(&mut state, Pick::FlagPick(code("FR")), &app);
    pick(&mut state, Pick::Font(None), &app);
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    let before = state.picker.clone();
    assert!(pick(&mut state, Pick::Remove, &app).is_empty());
    assert_eq!(state.picker, before);
}

/// After a search, the list shows its first rows even if it had been scrolled far down: the
/// scrollable is a new one, at its top (review nit 17).
#[test]
fn a_new_search_shows_the_top_of_the_list() {
    use flaxative_ui::cosmetic_fonts::LoadedFonts;
    use flaxative_ui::screens::main::media;
    use iced::{Event, Point, mouse};
    let mut app = flags_app(true, 0, &[], &[]);
    let mut state = open_sheet(&mut app, GUILD);
    pick(&mut state, Pick::FlagOpen, &app);
    let media_state = media::State::default();
    let fonts = LoadedFonts::default();
    let size = (600, 900);
    let mut offscreen = flaxative_ui::testing::Offscreen::tiny_skia();
    let view = |state: &State| -> flaxative_ui::Element<'static, Pick> {
        let cx = cosmetics_picker::Context {
            app: &app,
            guild: Some(GUILD),
            state: &state.picker,
            media: &media_state,
            fonts: Some(&fonts),
        };
        flag_picker::section(cx).expect("the section")
    };
    // Scroll far down the whole list.
    offscreen.render(
        view(&state).map(|_| flaxative_ui::UiMessage::BannerDwell),
        size,
    );
    let wheel = Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels {
            x: 0.0,
            y: -4_000.0,
        },
    });
    for message in offscreen.event(view(&state), size, Point::new(300.0, 250.0), &wheel) {
        pick(&mut state, message, &app);
    }
    assert!(
        state
            .picker
            .flag_list
            .as_ref()
            .is_some_and(|list| list.offset > 1_000),
        "scrolled: {:?}",
        state.picker.flag_list
    );
    // A search: the offset is the top again, and the drawn list is not empty.
    pick(&mut state, Pick::FlagQuery("a".to_owned()), &app);
    let image = offscreen.render(
        view(&state).map(|_| flaxative_ui::UiMessage::BannerDwell),
        size,
    );
    let list_area: Vec<[u8; 4]> = (120..200)
        .flat_map(|y| (20..300).map(move |x| (x, y)))
        .map(|(x, y)| image.get_pixel(x, y).0)
        .collect();
    let first = list_area[0];
    assert!(
        list_area.iter().any(|pixel| pixel != &first),
        "the list's window is empty after a search"
    );
}

/// A sheet on a fresh app whose server-side choice is `flag` (shown).
fn sheet_wearing(flag: Option<&str>) -> (App, State) {
    let mut app = flags_only_app(0);
    let (state, effects) = open_sheet_effects(&mut app);
    answer_mine(&mut app, &effects, flag, true);
    (app, state)
}

/// Charles, 2026-11-30: "once we set a flag as the banner, we cannot revert back to another
/// banner". Picking a banner tile takes a worn or drafted flag off in the same save, here and
/// everywhere; a flag picked after a banner keeps that banner as its fallback.
#[test]
fn picking_a_banner_takes_the_flag_off() {
    let banner = Snowflake(4242);
    // A flag stored on the server, then a banner tile: Save sends `flag: null` with the banner.
    let (app, mut state) = sheet_wearing(Some("CA-QC"));
    assert_eq!(
        cosmetics_picker::shown_flag(&app, &state.picker, Some(GUILD)),
        Some(code("CA-QC"))
    );
    pick(&mut state, Pick::Banner(Some(banner)), &app);
    assert_eq!(
        cosmetics_picker::shown_flag(&app, &state.picker, Some(GUILD)),
        None,
        "the samples show the banner, not the flag"
    );
    let save = pick(&mut state, Pick::Save, &app);
    let [UserAction::SaveCosmetics { choice, .. }] = save.as_slice() else {
        panic!("{save:?}");
    };
    assert_eq!(choice.flag, Patch::Clear);
    assert_eq!(choice.nameplate_id, Patch::Set(banner));
    // "Use in all communities" takes it off everywhere too.
    let (app, mut state) = sheet_wearing(Some("CA-QC"));
    pick(&mut state, Pick::Banner(Some(banner)), &app);
    assert_eq!(
        sent_flag(&pick(&mut state, Pick::Everywhere, &app)),
        Patch::Clear
    );
    // "None" takes it off as well.
    let (app, mut state) = sheet_wearing(Some("CA-QC"));
    pick(&mut state, Pick::Banner(None), &app);
    assert_eq!(sent_flag(&pick(&mut state, Pick::Save, &app)), Patch::Clear);
    // A drafted flag comes off; a flag picked AFTER the banner stays, with the banner.
    let (app, mut state) = sheet_wearing(None);
    pick(&mut state, Pick::FlagPick(code("FR")), &app);
    pick(&mut state, Pick::Banner(Some(banner)), &app);
    assert_eq!(state.picker.flag, Some(None));
    pick(&mut state, Pick::FlagPick(code("NO")), &app);
    let save = pick(&mut state, Pick::Save, &app);
    let [UserAction::SaveCosmetics { choice, .. }] = save.as_slice() else {
        panic!("{save:?}");
    };
    assert_eq!(choice.flag, Patch::Set(code("NO")));
    assert_eq!(choice.nameplate_id, Patch::Set(banner));
    // Without a flag in play a banner pick leaves the flag part alone.
    let (app, mut state) = sheet_wearing(None);
    pick(&mut state, Pick::Banner(Some(banner)), &app);
    assert_eq!(state.picker.flag, None);
}
