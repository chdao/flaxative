//! The "Built-in banners" choice of the cosmetics picker (preset banners plan Task 10, spec
//! §7.2): shown only with the capability, after "Flag" and before "Name banner" in both hosts;
//! twenty tiles in three groups, each painted at the tile's texture size; a pick is a draft
//! the samples preview, one of a flag, a preset, the user's own banner or none; "Save" and
//! "Use in all communities" send `preset` (with `flag: null` when a flag was worn and flags
//! are live), "Remove built-in banner" then "Save" sends `null`; nothing leaves while the
//! connection is not live; "not displayed" and a refusal are said in real text; and without
//! the capability the picker is today's.
//!
//! Every store here is on a local instance (`127.0.0.1:4567`), and no effect is carried out.

use flaxative_core::{App, CoreEvent, Effect, GatewayState, UserAction};
use flaxative_ui::Local;
use flaxative_ui::cosmetic_fonts::LoadedFonts;
use flaxative_ui::screens::main::cosmetics_picker::{self, Message as Pick};
use flaxative_ui::screens::main::modals::community_profile::{self, Message, State};
use flaxative_ui::screens::main::personal_banner::Message as Card;
use flaxative_ui::screens::main::{self, flag_picker, media, preset_picker};
use flaxative_ui::widgets::preset_banner::PresetCode;
use fluxer_proto::models::{FlagCode, Patch, SetCosmetics};
use iced::{Rectangle, Size};

mod common;
mod headless;
use common::personal::{MY_BANNER, list, mine};
use common::presets::presets_app;
use common::{CHARLIE, GUILD};

fn code(text: &str) -> PresetCode {
    PresetCode::new(text).expect("code")
}

fn flag(text: &str) -> FlagCode {
    FlagCode::new(text).expect("code")
}

/// A store on a server with personal, flag and preset banners (when `capable`), charlie
/// wearing `preset` and `flag` in Forked when given.
fn app_wearing(capable: bool, preset: Option<&str>, worn_flag: Option<&str>) -> App {
    let presets: Vec<(u64, &str)> = preset.map(|code| (CHARLIE, code)).into_iter().collect();
    let flags: Vec<(u64, &str)> = worn_flag.map(|code| (CHARLIE, code)).into_iter().collect();
    presets_app(capable, &presets, &flags, &[])
}

fn open_sheet(app: &mut App) -> State {
    let mut state = State::default();
    community_profile::open_on(&mut state, &[UserAction::OpenCosmeticsPicker(GUILD)]);
    for action in community_profile::sync(&mut state, app) {
        app.apply(CoreEvent::User(action));
    }
    state
}

fn pick(state: &mut State, message: Pick, app: &App) -> Vec<UserAction> {
    community_profile::update(state, Message::Picker(message), app)
}

/// The one write `actions` hold.
fn sent(actions: &[UserAction]) -> SetCosmetics {
    match actions {
        [UserAction::SaveCosmetics { choice, .. }] | [UserAction::CosmeticsEverywhere(choice)] => {
            *choice
        }
        other => panic!("not one save: {other:?}"),
    }
}

/// `choice` as the request body the store sends.
fn body(choice: &SetCosmetics) -> serde_json::Value {
    serde_json::to_value(choice).expect("body")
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

/// The user's own choices in Forked as the server answers the sheet's ask (`effects`):
/// `preset`, displayed or not.
fn answer_preset(app: &mut App, effects: &[Effect], preset: Option<&str>, displayed: bool) {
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
            "personal_displayed": false, "flag": null, "flag_displayed": true,
            "preset": preset, "preset_displayed": displayed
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

/// The sheet drawn on a tall window: every text it shows, where.
fn sheet_texts(app: &App, state: &State, media: &media::State) -> Vec<(String, Rectangle)> {
    let mut harness = headless::Harness::sized(Size::new(1280.0, 4000.0));
    let mut frame = harness.frame(community_profile::over(
        iced::widget::space().into(),
        app,
        state,
        media,
        &LoadedFonts::default(),
        true,
        |message| message,
    ));
    harness.placed(&mut frame)
}

/// Settings → Profile's "Name style" card drawn on a tall window.
fn profile_texts(app: &App, local: &Local) -> Vec<(String, Rectangle)> {
    let mut harness = headless::Harness::sized(Size::new(900.0, 4000.0));
    let card = flaxative_ui::screens::settings::profile::name_style(
        app,
        &local.settings.profile,
        &local.media,
        None,
    )
    .expect("the card");
    let mut frame = harness.frame(card);
    harness.placed(&mut frame)
}

fn y_of(texts: &[(String, Rectangle)], wanted: impl Fn(&str) -> bool) -> Option<f32> {
    texts
        .iter()
        .find(|(text, _)| wanted(text))
        .map(|(_, rect)| rect.y)
}

/// The section's title shows only with the capability, under "Flag" and over "Name banner",
/// in both hosts.
#[test]
fn the_section_shows_only_with_the_capability() {
    for capable in [true, false] {
        let mut app = app_wearing(capable, None, None);
        let state = open_sheet(&mut app);
        let texts = sheet_texts(&app, &state, &media::State::default());
        let flag_y = y_of(&texts, |text| text == flag_picker::FLAG).expect("Flag");
        let banner_y = y_of(&texts, |text| {
            text.starts_with(cosmetics_picker::NAME_BANNER)
        })
        .expect("banner");
        let presets_y = y_of(&texts, |text| text == preset_picker::BUILT_IN_BANNERS);
        if capable {
            let presets_y = presets_y.expect("the section");
            assert!(flag_y < presets_y && presets_y < banner_y, "{texts:?}");
            assert!(
                texts
                    .iter()
                    .any(|(text, _)| text == preset_picker::EXPLANATION)
            );
        } else {
            assert_eq!(presets_y, None, "no section without the capability");
        }

        // Settings → Profile's "Name style" card.
        let mut local = Local::default();
        flaxative_ui::screens::settings::profile::sync(&mut local.settings.profile, &app);
        let texts = profile_texts(&app, &local);
        let flag_y = y_of(&texts, |text| text == flag_picker::FLAG).expect("Flag");
        let banner_y = y_of(&texts, |text| {
            text.starts_with(cosmetics_picker::NAME_BANNER)
        })
        .expect("banner");
        let presets_y = y_of(&texts, |text| text == preset_picker::BUILT_IN_BANNERS);
        if capable {
            let presets_y = presets_y.expect("the section");
            assert!(flag_y < presets_y && presets_y < banner_y, "{texts:?}");
        } else {
            assert_eq!(presets_y, None);
        }
    }
}

/// The open sheet as the shell holds it: the picker in `Local`, its rasters painted.
fn open_local(app: &mut App, messages: Vec<Pick>) -> Local {
    let mut local = Local::default();
    community_profile::open_on(
        &mut local.account.community_profile,
        &[UserAction::OpenCosmeticsPicker(GUILD)],
    );
    for action in community_profile::sync(&mut local.account.community_profile, app) {
        app.apply(CoreEvent::User(action));
    }
    for message in messages {
        community_profile::update(
            &mut local.account.community_profile,
            Message::Picker(message),
            app,
        );
    }
    let model = main::model_with(app, &local.member_list);
    main::media::prepare_presets_now(&model, app, &mut local);
    local
}

/// Twenty tiles, a new line at each group (gradients, patterns, tones); each asks for its
/// raster at the tile's texture size, and the open picker's are asked for first.
#[test]
fn twenty_tiles_in_three_groups() {
    let mut app = app_wearing(true, None, None);
    let local = open_local(&mut app, Vec::new());
    let model = main::model_with(&app, &local.member_list);
    let wanted = media::presets_wanted(&model, &app, &local);
    let tile = preset_picker::tile_texture();
    let tiles: Vec<&str> = wanted
        .iter()
        .filter(|key| (key.1, key.2) == tile)
        .map(|key| key.0.as_str())
        .collect();
    let codes: Vec<&str> = flaxative_ui::widgets::preset_banner::catalogue::all()
        .iter()
        .map(|recipe| recipe.code)
        .collect();
    assert_eq!(tiles, codes, "every tile, at the tile's size, in order");
    assert_eq!(
        &wanted[..20]
            .iter()
            .map(|k| k.0.as_str())
            .collect::<Vec<_>>(),
        &codes
    );

    // Drawn in a narrow column: three tiles a line.
    let cx = cosmetics_picker::Context {
        app: &app,
        guild: Some(GUILD),
        state: &local.account.community_profile.picker,
        media: &local.media,
        fonts: None,
    };
    let section = preset_picker::section(cx).expect("the section");
    let mut harness = headless::Harness::sized(Size::new(540.0, 2000.0));
    let mut frame = harness.frame(section);
    let texts = harness.placed(&mut frame);
    let at = |name: &str| {
        texts
            .iter()
            .find(|(text, _)| text == name)
            .map(|(_, rect)| *rect)
            .unwrap_or_else(|| panic!("no {name}: {texts:?}"))
    };
    let names = preset_picker::names();
    assert_eq!(names.len(), 20);
    for name in &names {
        at(name);
    }
    let first = at("Borealis");
    // Patterns and tones each start a new line at the left edge.
    for (start, last_before) in [("Carbon", "Grape"), ("Graphite", "Synthwave")] {
        let start = at(start);
        assert!((start.x - first.x).abs() < 0.5, "{start:?} {first:?}");
        assert!(start.y > at(last_before).y, "a new line at each group");
    }
}

/// A pick previews on both samples and sends nothing; "Save" sends it; "Remove built-in
/// banner" then "Save" sends `null`; the tile already picked keeps it.
#[test]
fn picking_a_tile_previews_it_and_sends_nothing() {
    let mut app = app_wearing(true, None, None);
    let mut state = open_sheet(&mut app);
    assert!(!cosmetics_picker::can_save(
        &state.picker,
        &app,
        Some(GUILD)
    ));
    assert!(pick(&mut state, Pick::PickPreset(Some(code("ocean"))), &app).is_empty());
    assert_eq!(
        cosmetics_picker::preview_preset(&app, &state.picker, Some(GUILD)),
        Some(code("ocean"))
    );
    assert!(cosmetics_picker::can_save(&state.picker, &app, Some(GUILD)));

    // The samples draw its raster once painted, and it is the first the screen asks for.
    let mut app = app_wearing(true, None, None);
    let local = open_local(&mut app, vec![Pick::PickPreset(Some(code("ocean")))]);
    let model = main::model_with(&app, &local.member_list);
    let wanted = media::presets_wanted(&model, &app, &local);
    let sample = cosmetics_picker::sample_preset_texture();
    assert_eq!(wanted[0], (code("ocean"), sample.0, sample.1));
    let cx = cosmetics_picker::Context {
        app: &app,
        guild: Some(GUILD),
        state: &local.account.community_profile.picker,
        media: &local.media,
        fonts: None,
    };
    let (banner, _) = cosmetics_picker::sample_preset(cx).expect("the samples' preset");
    assert_eq!(banner.recipe.code, "ocean");
}

#[test]
fn save_sends_the_preset() {
    let mut app = app_wearing(true, None, None);
    let mut state = open_sheet(&mut app);
    pick(&mut state, Pick::PickPreset(Some(code("ember"))), &app);
    let save = pick(&mut state, Pick::Save, &app);
    let choice = sent(&save);
    assert_eq!(choice.preset, Patch::Set(code("ember")));
    assert_eq!(body(&choice), serde_json::json!({"preset": "ember"}));
    let effects: Vec<Effect> = save
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect();
    assert!(
        format!("{effects:?}").contains("SetMemberCosmetics"),
        "{effects:?}"
    );
    // "Use in all communities" carries it too.
    let mut state = open_sheet(&mut app);
    pick(&mut state, Pick::PickPreset(Some(code("dusk"))), &app);
    assert_eq!(
        sent(&pick(&mut state, Pick::Everywhere, &app)).preset,
        Patch::Set(code("dusk"))
    );
    // And the Profile card's "Use in all my communities".
    let mut profile = cosmetics_picker::State::default();
    cosmetics_picker::update(
        &mut profile,
        Pick::PickPreset(Some(code("gold"))),
        &app,
        None,
    );
    let everywhere = cosmetics_picker::update(&mut profile, Pick::Everywhere, &app, None);
    assert_eq!(sent(&everywhere).preset, Patch::Set(code("gold")));
}

#[test]
fn remove_built_in_banner_then_save_sends_null() {
    let mut app = app_wearing(true, Some("ocean"), None);
    let mut state = open_sheet(&mut app);
    assert_eq!(
        cosmetics_picker::shown_preset(&app, &state.picker, Some(GUILD)),
        Some(code("ocean"))
    );
    pick(&mut state, Pick::PickPreset(None), &app);
    assert_eq!(
        cosmetics_picker::shown_preset(&app, &state.picker, Some(GUILD)),
        None
    );
    let choice = sent(&pick(&mut state, Pick::Save, &app));
    assert_eq!(choice.preset, Patch::Clear);
    assert_eq!(body(&choice), serde_json::json!({"preset": null}));
    // The footer's "Remove" takes it off with the rest.
    let mut state = open_sheet(&mut app);
    let remove = sent(&pick(&mut state, Pick::Remove, &app));
    assert_eq!(remove.preset, Patch::Clear);
    // Someone who never wore one: a drafted preset taken off sends nothing for it.
    let mut app = app_wearing(true, None, None);
    let mut state = open_sheet(&mut app);
    pick(&mut state, Pick::PickPreset(Some(code("ocean"))), &app);
    pick(&mut state, Pick::PickPreset(None), &app);
    assert!(!cosmetics_picker::can_save(
        &state.picker,
        &app,
        Some(GUILD)
    ));
    assert_eq!(
        sent(&pick(&mut state, Pick::Remove, &app)).preset,
        Patch::Keep
    );
}

#[test]
fn picking_the_picked_tile_again_keeps_it() {
    let mut app = app_wearing(true, Some("ocean"), None);
    let mut state = open_sheet(&mut app);
    for _ in 0..2 {
        pick(&mut state, Pick::PickPreset(Some(code("ocean"))), &app);
        assert_eq!(
            cosmetics_picker::shown_preset(&app, &state.picker, Some(GUILD)),
            Some(code("ocean"))
        );
    }
    // A click on its tile picks it, never takes it off.
    let local = open_local(&mut app, vec![Pick::PickPreset(Some(code("ocean")))]);
    let cx = cosmetics_picker::Context {
        app: &app,
        guild: Some(GUILD),
        state: &local.account.community_profile.picker,
        media: &local.media,
        fonts: None,
    };
    let mut harness = headless::Harness::sized(Size::new(900.0, 1200.0));
    let mut frame = harness.frame(preset_picker::section(cx).expect("the section"));
    let ocean = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == "Ocean")
        .map(|(_, rect)| rect)
        .expect("Ocean");
    let published = harness.click(&mut frame, ocean.center(), iced::mouse::Button::Left);
    assert_eq!(published, vec![Pick::PickPreset(Some(code("ocean")))]);
}

/// Picking a preset takes a worn flag off (the "Flag" row shows "Choose a flag…" again) and
/// turns "Wear it here" off; "Save" sends `flag: null` beside it while flags are live.
#[test]
fn picking_a_preset_turns_wear_it_here_off_and_clears_the_flag_row() {
    let mut app = app_wearing(true, None, Some("CA"));
    let mut state = open_sheet(&mut app);
    assert_eq!(
        cosmetics_picker::shown_flag(&app, &state.picker, Some(GUILD)),
        Some(flag("CA"))
    );
    pick(&mut state, Pick::PickPreset(Some(code("forest"))), &app);
    assert_eq!(
        cosmetics_picker::shown_flag(&app, &state.picker, Some(GUILD)),
        None
    );
    let texts = sheet_texts(&app, &state, &media::State::default());
    assert!(
        texts
            .iter()
            .any(|(text, _)| text == flag_picker::CHOOSE_FLAG),
        "the flag row is cleared: {texts:?}"
    );
    let choice = sent(&pick(&mut state, Pick::Save, &app));
    assert_eq!(
        body(&choice),
        serde_json::json!({"flag": null, "preset": "forest"})
    );

    // "Wear it here" on, then a preset: it goes off.
    let mut app = app_wearing(true, None, None);
    list(&mut app, Some(MY_BANNER), 1);
    mine(&mut app, GUILD, None, Some(MY_BANNER.0), true);
    let mut state = open_sheet(&mut app);
    community_profile::update(&mut state, Message::Card(Card::Wear(true)), &app);
    pick(&mut state, Pick::PickPreset(Some(code("grape"))), &app);
    assert_eq!(state.picker.personal, Some(false));
    let choice = sent(&pick(&mut state, Pick::Save, &app));
    assert_eq!(choice.preset, Patch::Set(code("grape")));
    assert_eq!(choice.personal_nameplate_id, Patch::Clear);
}

/// Picking a flag takes the worn preset off; "Save" sends `preset: null` beside it.
#[test]
fn picking_a_flag_clears_the_preset() {
    let mut app = app_wearing(true, Some("ocean"), None);
    let mut state = open_sheet(&mut app);
    pick(&mut state, Pick::FlagPick(flag("JP")), &app);
    assert_eq!(
        cosmetics_picker::shown_preset(&app, &state.picker, Some(GUILD)),
        None
    );
    let choice = sent(&pick(&mut state, Pick::Save, &app));
    assert_eq!(
        body(&choice),
        serde_json::json!({"flag": "JP", "preset": null})
    );
}

/// Turning "Wear it here" on takes the preset off; off again before a save gives it back.
#[test]
fn wearing_the_own_banner_clears_the_preset() {
    let mut app = app_wearing(true, None, None);
    list(&mut app, Some(MY_BANNER), 1);
    mine(&mut app, GUILD, None, None, true);
    let mut state = open_sheet(&mut app);
    pick(&mut state, Pick::PickPreset(Some(code("cobalt"))), &app);
    community_profile::update(&mut state, Message::Card(Card::Wear(true)), &app);
    assert_eq!(state.picker.preset, Some(None));
    assert_eq!(
        cosmetics_picker::preview_preset(&app, &state.picker, Some(GUILD)),
        None
    );
    community_profile::update(&mut state, Message::Card(Card::Wear(false)), &app);
    assert_eq!(state.picker.preset, Some(Some(code("cobalt"))));
}

/// Offline: the draft is kept, "Save", "Use in all communities" and "Remove" wait and nothing
/// leaves; the next live READY lets it go.
#[test]
fn buttons_wait_while_not_live() {
    let mut app = app_wearing(true, Some("ocean"), None);
    let mut state = open_sheet(&mut app);
    pick(&mut state, Pick::PickPreset(Some(code("crimson"))), &app);
    app.apply(CoreEvent::GatewayState(GatewayState::Reconnecting));
    assert!(app.preset_banners_shown() && !app.preset_banners_live());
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
    let before = state.picker.clone();
    assert!(pick(&mut state, Pick::Remove, &app).is_empty());
    assert_eq!(state.picker, before, "the draft is kept");
    assert_eq!(state.picker.preset, Some(Some(code("crimson"))));
}

/// `preset_displayed: false`: the section says so in real text, and the samples preview the
/// picture banner.
#[test]
fn the_not_displayed_line() {
    let mut app = app_wearing(true, None, None);
    let (mut state, effects) = open_sheet_effects(&mut app);
    answer_preset(&mut app, &effects, Some("ocean"), false);
    assert_eq!(
        cosmetics_picker::shown_preset(&app, &state.picker, Some(GUILD)),
        Some(code("ocean")),
        "a preset not displayed is known"
    );
    pick(&mut state, Pick::PickPreset(Some(code("sunset"))), &app);
    assert_eq!(
        cosmetics_picker::preview_preset(&app, &state.picker, Some(GUILD)),
        None
    );
    let texts = sheet_texts(&app, &state, &media::State::default());
    assert!(
        texts
            .iter()
            .any(|(text, _)| text == preset_picker::NOT_DISPLAYED),
        "{texts:?}"
    );
    // Shown: no such line.
    let mut app = app_wearing(true, None, None);
    let (state, effects) = open_sheet_effects(&mut app);
    answer_preset(&mut app, &effects, Some("ocean"), true);
    let texts = sheet_texts(&app, &state, &media::State::default());
    assert!(
        !texts
            .iter()
            .any(|(text, _)| text == preset_picker::NOT_DISPLAYED)
    );
}

/// A save refused for its preset (`MISSING_PERMISSIONS`) says so with "Save without it",
/// which sends the rest.
#[test]
fn the_refusal_and_save_without_it() {
    let mut app = app_wearing(true, None, None);
    let mut state = open_sheet(&mut app);
    pick(&mut state, Pick::Font(None), &app);
    pick(&mut state, Pick::PickPreset(Some(code("halftone"))), &app);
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
    assert!(app.cosmetics.picker.preset_refused);
    let texts = sheet_texts(&app, &state, &media::State::default());
    for wanted in [
        preset_picker::PRESET_REFUSED,
        preset_picker::SAVE_WITHOUT_IT,
    ] {
        assert!(texts.iter().any(|(text, _)| text == wanted), "{texts:?}");
    }
    let again = pick(&mut state, Pick::SaveWithoutPreset, &app);
    let choice = sent(&again);
    assert_eq!(choice.preset, Patch::Keep, "the rest goes, without it");
    assert_eq!(choice.name_font_id, Patch::Clear);
}

/// The strings of spec §7.2, and the twenty names of spec §5.1.
#[test]
fn the_strings_are_the_specs() {
    assert_eq!(preset_picker::BUILT_IN_BANNERS, "Built-in banners");
    assert_eq!(
        preset_picker::REMOVE_BUILT_IN_BANNER,
        "Remove built-in banner"
    );
    assert_eq!(
        preset_picker::EXPLANATION,
        "Drawn by Flaxative. People on other apps see the banner below instead."
    );
    assert_eq!(
        preset_picker::NOT_DISPLAYED,
        "Built-in banners aren't shown right now. Members see the banner below instead."
    );
    assert_eq!(
        preset_picker::PRESET_REFUSED,
        "Built-in banners aren't available to you here."
    );
    assert_eq!(preset_picker::SAVE_WITHOUT_IT, "Save without it");
    assert_eq!(
        preset_picker::names(),
        [
            "Borealis",
            "Sunset",
            "Ocean",
            "Ember",
            "Forest",
            "Dusk",
            "Grape",
            "Carbon",
            "Blueprint",
            "Halftone",
            "Awning",
            "Starfield",
            "Contours",
            "Synthwave",
            "Graphite",
            "Crimson",
            "Cobalt",
            "Emerald",
            "Gold",
            "Pearl",
        ]
    );
}

/// Without the capability the picker is today's (Review Focus 1): the stores of the existing
/// picker scenes (flags, personal banners, banners alone) draw no section, ask for no preset
/// raster with the sheet open, ignore a preset pick and send no `preset`.
#[test]
fn the_picker_without_the_capability_is_unchanged() {
    let stores = [
        common::flags::flags_app(true, 0, &[(CHARLIE, "US-MD")], &[]),
        common::personal::personal_app(&[]),
        common::cosmetics::cosmetics_app(&[]),
        app_wearing(false, Some("ocean"), None),
    ];
    for mut app in stores {
        assert!(!app.preset_banners_shown());
        let local = open_local(&mut app, vec![Pick::PickPreset(Some(code("ocean")))]);
        let state = &local.account.community_profile;
        assert_eq!(state.picker.preset, None, "the pick is ignored");
        let texts = sheet_texts(&app, state, &local.media);
        assert!(
            !texts
                .iter()
                .any(|(text, _)| text == preset_picker::BUILT_IN_BANNERS),
            "{texts:?}"
        );
        let cx = cosmetics_picker::Context {
            app: &app,
            guild: Some(GUILD),
            state: &state.picker,
            media: &local.media,
            fonts: None,
        };
        assert!(preset_picker::section(cx).is_none());
        assert!(cosmetics_picker::sample_preset(cx).is_none());
        let model = main::model_with(&app, &local.member_list);
        assert!(media::presets_wanted(&model, &app, &local).is_empty());
        let mut state = state.clone();
        pick(&mut state, Pick::Font(None), &app);
        let choice = sent(&pick(&mut state, Pick::Save, &app));
        assert_eq!(choice.preset, Patch::Keep);
        assert!(body(&choice).get("preset").is_none());
    }
}

/// `actions` sent to the store, and its write refused with `MISSING_PERMISSIONS`.
fn refuse(app: &mut App, actions: Vec<UserAction>) {
    let effects: Vec<Effect> = actions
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
}

/// A worn flag, a preset picked (which takes the flag off), the save refused for the preset:
/// "Save without it" keeps the flag the user never asked to remove.
#[test]
fn save_without_it_keeps_the_worn_flag() {
    let mut app = app_wearing(true, None, Some("CA"));
    let mut state = open_sheet(&mut app);
    pick(&mut state, Pick::Font(None), &app);
    pick(&mut state, Pick::PickPreset(Some(code("forest"))), &app);
    let save = pick(&mut state, Pick::Save, &app);
    assert_eq!(sent(&save).flag, Patch::Clear);
    refuse(&mut app, save);
    assert!(app.cosmetics.picker.preset_refused);
    let choice = sent(&pick(&mut state, Pick::SaveWithoutPreset, &app));
    assert_eq!(choice.flag, Patch::Keep, "the worn flag stays");
    assert_eq!(choice.preset, Patch::Keep, "the preset is not sent");
    assert_eq!(choice.name_font_id, Patch::Clear, "the rest goes");
    assert_eq!(
        cosmetics_picker::shown_flag(&app, &state.picker, Some(GUILD)),
        Some(flag("CA"))
    );
}

/// The user's own banner worn here, a preset picked (which turns "Wear it here" off), the
/// save refused for the preset: "Save without it" keeps the own banner on.
#[test]
fn save_without_it_keeps_wear_it_here() {
    let mut app = app_wearing(true, None, None);
    list(&mut app, Some(MY_BANNER), 1);
    mine(&mut app, GUILD, None, Some(MY_BANNER.0), true);
    let mut state = open_sheet(&mut app);
    pick(&mut state, Pick::Font(None), &app);
    pick(&mut state, Pick::PickPreset(Some(code("grape"))), &app);
    let save = pick(&mut state, Pick::Save, &app);
    assert_eq!(sent(&save).personal_nameplate_id, Patch::Clear);
    refuse(&mut app, save);
    assert!(app.cosmetics.picker.preset_refused);
    let choice = sent(&pick(&mut state, Pick::SaveWithoutPreset, &app));
    assert_eq!(choice.personal_nameplate_id, Patch::Keep, "still worn here");
    assert_eq!(choice.preset, Patch::Keep);
    assert_eq!(choice.name_font_id, Patch::Clear);
}

/// A worn preset, a flag picked (which takes the preset off), the save refused for the
/// flag: "Save without the flag" keeps the preset.
#[test]
fn save_without_the_flag_keeps_the_worn_preset() {
    let mut app = app_wearing(true, Some("ocean"), None);
    let mut state = open_sheet(&mut app);
    pick(&mut state, Pick::Font(None), &app);
    pick(&mut state, Pick::FlagPick(flag("JP")), &app);
    let save = pick(&mut state, Pick::Save, &app);
    assert_eq!(sent(&save).preset, Patch::Clear);
    refuse(&mut app, save);
    assert!(app.cosmetics.picker.flag_refused);
    let choice = sent(&pick(&mut state, Pick::SaveWithoutFlag, &app));
    assert_eq!(choice.preset, Patch::Keep, "the worn preset stays");
    assert_eq!(choice.flag, Patch::Keep, "the flag is not sent");
    assert_eq!(choice.name_font_id, Patch::Clear, "the rest goes");
    assert_eq!(
        cosmetics_picker::shown_preset(&app, &state.picker, Some(GUILD)),
        Some(code("ocean"))
    );
}

/// The own banner worn here, a flag picked (which turns "Wear it here" off), the save refused
/// for the flag: "Save without the flag" keeps the own banner on.
#[test]
fn save_without_the_flag_keeps_wear_it_here() {
    let mut app = app_wearing(true, None, None);
    list(&mut app, Some(MY_BANNER), 1);
    mine(&mut app, GUILD, None, Some(MY_BANNER.0), true);
    let mut state = open_sheet(&mut app);
    pick(&mut state, Pick::Font(None), &app);
    pick(&mut state, Pick::FlagPick(flag("JP")), &app);
    let save = pick(&mut state, Pick::Save, &app);
    assert_eq!(sent(&save).personal_nameplate_id, Patch::Clear);
    refuse(&mut app, save);
    assert!(app.cosmetics.picker.flag_refused);
    let choice = sent(&pick(&mut state, Pick::SaveWithoutFlag, &app));
    assert_eq!(choice.personal_nameplate_id, Patch::Keep, "still worn here");
    assert_eq!(choice.flag, Patch::Keep);
}

/// The samples move the picked built-in banner while banners may animate, from the still
/// (plan Task 11: the picker's preview plays with no hover, as a flag's does), and the clock
/// runs for it; a recipe that does not move stays still and runs no clock; the tiles stay
/// still.
#[test]
fn the_samples_move_the_picked_preset() {
    use flaxative_ui::widgets::preset_banner::Motion;
    use std::time::Duration;
    flaxative_ui::widgets::flag_banner::wave::note_renderer(true);
    let mut app = app_wearing(true, None, None);
    let mut local = open_local(&mut app, vec![Pick::PickPreset(Some(code("ocean")))]);
    let preset = media::picker_preset(&app, &local);
    assert_eq!(preset, Some(code("ocean")));
    local
        .media
        .follow_preset_preview(preset, || Duration::from_secs(5));
    let motion = |local: &Local| {
        let cx = cosmetics_picker::Context {
            app: &app,
            guild: Some(GUILD),
            state: &local.account.community_profile.picker,
            media: &local.media,
            fonts: None,
        };
        cosmetics_picker::sample_preset(cx)
            .expect("the samples' preset")
            .1
    };
    assert_eq!(motion(&local), Motion::Moving { since: 0.0 });
    local.media.elapsed += Duration::from_millis(1500);
    let Motion::Moving { since } = motion(&local) else {
        panic!("not moving");
    };
    assert!((since - 1.5).abs() < 1e-3, "{since}");
    let model = main::model_with(&app, &local.member_list);
    assert!(media::preset_moving(&model, &app, &local));
    // The same pick again keeps its start.
    local
        .media
        .follow_preset_preview(preset, || Duration::from_secs(60));
    assert_eq!(local.media.preview_preset_motion(), Some(1.5));

    // A recipe that does not move: still, and no clock for it.
    let mut app = app_wearing(true, None, None);
    let mut local = open_local(&mut app, vec![Pick::PickPreset(Some(code("crimson")))]);
    local
        .media
        .follow_preset_preview(media::picker_preset(&app, &local), || {
            Duration::from_secs(5)
        });
    local.media.elapsed += Duration::from_secs(1);
    let cx = cosmetics_picker::Context {
        app: &app,
        guild: Some(GUILD),
        state: &local.account.community_profile.picker,
        media: &local.media,
        fonts: None,
    };
    assert_eq!(
        cosmetics_picker::sample_preset(cx)
            .expect("the samples' preset")
            .1,
        Motion::Still
    );
    let model = main::model_with(&app, &local.member_list);
    assert!(!media::preset_moving(&model, &app, &local));
}

/// The sheet open on `app` with the user's own choices in Forked answered, `personal_presets`
/// as given; its rasters painted.
fn open_with_personal(app: &mut App, personal: serde_json::Value) -> Local {
    let mut local = Local::default();
    community_profile::open_on(
        &mut local.account.community_profile,
        &[UserAction::OpenCosmeticsPicker(GUILD)],
    );
    let mut effects = Vec::new();
    for action in community_profile::sync(&mut local.account.community_profile, app) {
        effects.extend(app.apply(CoreEvent::User(action)));
    }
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
            "personal_displayed": false, "flag": null, "flag_displayed": true,
            "preset": null, "preset_displayed": true, "personal_presets": personal,
        }))
        .expect("mine");
    app.apply(CoreEvent::Api(
        flaxative_core::ApiResult::MyGuildCosmetics {
            id,
            guild_id: GUILD,
            cosmetics,
        },
    ));
    let model = main::model_with(app, &local.member_list);
    main::media::prepare_presets_now(&model, app, &mut local);
    local
}

/// The section drawn in a narrow column: every text it shows, where.
fn section_texts(app: &App, local: &Local) -> Vec<(String, Rectangle)> {
    let cx = cosmetics_picker::Context {
        app,
        guild: Some(GUILD),
        state: &local.account.community_profile.picker,
        media: &local.media,
        fonts: None,
    };
    let mut harness = headless::Harness::sized(Size::new(540.0, 2000.0));
    let mut frame = harness.frame(preset_picker::section(cx).expect("the section"));
    harness.placed(&mut frame)
}

/// The tiles the open picker asks rasters for, in order.
fn tile_codes(app: &App, local: &Local) -> Vec<String> {
    let model = main::model_with(app, &local.member_list);
    let tile = preset_picker::tile_texture();
    media::presets_wanted(&model, app, local)
        .iter()
        .filter(|key| (key.1, key.2) == tile)
        .map(|key| key.0.as_str().to_owned())
        .collect()
}

/// A personal banner (personal presets spec 2026-12-09) is not there for a user the server
/// does not list as its owner: no tile, no "Yours", no raster asked for; the twenty as before.
#[test]
fn a_personal_banner_is_hidden_from_everyone_else() {
    for personal in [
        serde_json::Value::Null,
        serde_json::json!([]),
        serde_json::json!(["zz_future"]),
    ] {
        let mut app = app_wearing(true, None, None);
        let local = open_with_personal(&mut app, personal.clone());
        let texts = section_texts(&app, &local);
        assert!(
            texts
                .iter()
                .all(|(text, _)| text != "Space City" && text != preset_picker::YOURS),
            "{personal}: {texts:?}"
        );
        let shared: Vec<String> = flaxative_ui::widgets::preset_banner::catalogue::all()
            .iter()
            .map(|recipe| recipe.code.to_owned())
            .collect();
        assert_eq!(tile_codes(&app, &local), shared, "{personal}");
    }
}

/// Its owner sees it first, on its own line under "Yours", over the twenty; its raster is the
/// first tile asked for; picking it previews it, and "Save" sends it as any preset.
#[test]
fn its_owner_sees_it_first_and_can_wear_it() {
    let mut app = app_wearing(true, None, None);
    let mut local = open_with_personal(&mut app, serde_json::json!(["spacecity"]));
    let codes = tile_codes(&app, &local);
    assert_eq!(codes.len(), 21);
    assert_eq!(codes[0], "spacecity");
    let texts = section_texts(&app, &local);
    let at = |name: &str| {
        texts
            .iter()
            .find(|(text, _)| text == name)
            .map(|(_, rect)| *rect)
            .unwrap_or_else(|| panic!("no {name}: {texts:?}"))
    };
    let (yours, space, borealis) = (at(preset_picker::YOURS), at("Space City"), at("Borealis"));
    assert!(yours.y < space.y && space.y < borealis.y, "{texts:?}");
    assert!((space.x - borealis.x).abs() < 0.5, "its own line");

    let picker = &mut local.account.community_profile;
    assert!(
        community_profile::update(
            picker,
            Message::Picker(Pick::PickPreset(Some(code("spacecity")))),
            &app
        )
        .is_empty()
    );
    assert_eq!(
        cosmetics_picker::preview_preset(&app, &picker.picker, Some(GUILD)),
        Some(code("spacecity"))
    );
    let save = community_profile::update(picker, Message::Picker(Pick::Save), &app);
    let choice = sent(&save);
    assert_eq!(choice.preset, Patch::Set(code("spacecity")));
    assert_eq!(body(&choice), serde_json::json!({"preset": "spacecity"}));
}
