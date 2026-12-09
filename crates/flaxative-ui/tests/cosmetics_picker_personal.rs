//! The "Your banner" card of the cosmetics picker (personal name banners client plan, Task 8;
//! spec §8.1, §8.6; Review Focus 4): it shows only with the capability, says the exact count,
//! keeps its buttons off while the connection is not live, asks before it deletes or
//! replaces, keeps "Wear it here" a draft sent with "Save", explains a community that hides
//! members' own banners in real text right after the switch, and plays its picture on hover
//! only (lesson i: each small element has a behaviour test besides its golden).
//!
//! Every store here is on a local instance (`127.0.0.1:4567`, its media on `127.0.0.2:4568`),
//! and no effect of these tests is carried out.

use std::path::PathBuf;

use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::cosmetics::CosmeticsError;
use flaxative_core::selectors::cosmetics::NAME_BANNER_FALLBACK;
use flaxative_core::selectors::cosmetics::personal_card;
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreEvent, Effect, GatewayState, SettingsTab, UserAction,
};
use flaxative_ui::cosmetic_fonts::LoadedFonts;
use flaxative_ui::screens::main::banner_upload::{Host, PERSONAL_PREVIEW};
use flaxative_ui::screens::main::cosmetics_picker::{self, Message as Pick};
use flaxative_ui::screens::main::media::{self, Hovered};
use flaxative_ui::screens::main::modals::community_profile::{self, Message, State};
use flaxative_ui::screens::main::personal_banner::{
    self, Confirm, Message as Card, YOUR_BANNER, YOUR_BANNER_ANIMATED,
};
use flaxative_ui::screens::main::personal_banner::{
    BLOCKED, DELETE, DELETE_CONFIRM, DELETE_FINE_PRINT, LIMIT_ZERO, REPLACE, REPLACE_CONFIRM,
    UPLOAD_BANNER, USE_IN_ALL_MY_COMMUNITIES, WEAR_IT_HERE,
};
use flaxative_ui::screens::settings::profile;
use fluxer_proto::Snowflake;
use fluxer_proto::models::{Patch, SetCosmetics};

mod common;
mod headless;
use common::GUILD;
use common::personal::{MY_BANNER, QUIET_ROOM, list, mine, personal_app};

const ME: Snowflake = Snowflake(common::CHARLIE);

fn debug<T: std::fmt::Debug>(value: &T) -> String {
    format!("{value:?}")
}

fn requests(effects: &[Effect]) -> Vec<ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } => Some(req.clone()),
            _ => None,
        })
        .collect()
}

/// The sheet open for `guild`, its first sync done (its loads told to the store).
fn open_sheet(app: &mut App, guild: Snowflake) -> State {
    let mut state = State::default();
    community_profile::open_on(&mut state, &[UserAction::OpenCosmeticsPicker(guild)]);
    for action in community_profile::sync(&mut state, app) {
        app.apply(CoreEvent::User(action));
    }
    state
}

/// The store with the user's banner (animated) listed, limit 1.
fn with_banner() -> App {
    let mut app = personal_app(&[]);
    list(&mut app, Some(MY_BANNER), 1);
    app
}

fn picked(name: &str) -> FileRef {
    FileRef {
        id: 41,
        source: FileSource::Path(PathBuf::from("/nowhere/moonrise.png")),
        name: name.to_owned(),
        size: 20_000,
        content_type: "image/png".to_owned(),
    }
}

fn card_update(state: &mut State, message: Card, app: &App) -> Vec<UserAction> {
    community_profile::update(state, Message::Card(message), app)
}

/// The texts of the sheet of `state` over an empty screen, in layout order.
fn sheet_texts(app: &App, state: &State) -> Vec<String> {
    sheet_texts_with(app, state, &media::State::default())
}

fn sheet_texts_with(app: &App, state: &State, media: &media::State) -> Vec<String> {
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 2400.0));
    let mut frame = harness.frame(community_profile::over(
        iced::widget::space().into(),
        app,
        state,
        media,
        &LoadedFonts::default(),
        true,
        |message| message,
    ));
    harness.texts(&mut frame)
}

/// A click on the text `label` of the sheet's card: what it published.
fn click_text(app: &App, state: &State, label: &str) -> Vec<Message> {
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 2400.0));
    let media = media::State::default();
    let fonts = LoadedFonts::default();
    let mut frame =
        harness.frame(community_profile::card(app, state, &media, &fonts).expect("the sheet"));
    let at = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| bounds.center())
        .unwrap_or_else(|| panic!("no {label:?}"));
    harness.click(&mut frame, at, iced::mouse::Button::Left)
}

#[test]
fn card_shown_only_with_capability() {
    // Without it (the `cosmetics` READY): no card, no load asked for, the sheet as today.
    let mut app = common::cosmetics::cosmetics_app(&[]);
    assert!(personal_card(&app, Some(GUILD)).is_none());
    let state = open_sheet(&mut app, GUILD);
    let mut bare = State::default();
    community_profile::open_on(&mut bare, &[UserAction::OpenCosmeticsPicker(GUILD)]);
    assert_eq!(state, bare, "nothing noted, nothing asked");
    assert!(community_profile::sync(&mut bare.clone(), &app).is_empty());
    {
        let texts = sheet_texts(&app, &state);
        assert!(!texts.iter().any(|text| text == YOUR_BANNER), "{texts:?}");
        assert!(
            texts
                .iter()
                .any(|text| text == cosmetics_picker::NAME_BANNER)
        );
    }

    // With it: the sheet asks for the list and the user's choices there, once.
    let mut app = personal_app(&[]);
    let mut state = State::default();
    community_profile::open_on(&mut state, &[UserAction::OpenCosmeticsPicker(GUILD)]);
    let loads = community_profile::sync(&mut state, &app);
    assert_eq!(
        debug(&loads),
        debug(&vec![
            UserAction::LoadPersonalNameplates,
            UserAction::LoadMyGuildCosmetics { guild: GUILD },
        ])
    );
    assert!(community_profile::sync(&mut state, &app).is_empty());
    let sent: Vec<ApiRequest> = loads
        .into_iter()
        .flat_map(|action| requests(&app.apply(CoreEvent::User(action))))
        .collect();
    assert_eq!(sent.len(), 2, "{sent:?}");
    {
        list(&mut app, None, 1);
        let texts = sheet_texts(&app, &state);
        assert!(texts.iter().any(|text| text == YOUR_BANNER), "{texts:?}");
        assert!(texts.iter().any(|text| text == UPLOAD_BANNER), "{texts:?}");
    }
}

#[test]
fn count_text_is_exact() {
    assert_eq!(personal_banner::count_text((1, 1)), "1 / 1");
    assert_eq!(personal_banner::count_text((0, 1)), "0 / 1");
    assert_eq!(personal_banner::count_text((1, 3)), "1 / 3");
    for (banner, max, expected) in [
        (None, 1, "0 / 1"),
        (Some(MY_BANNER), 1, "1 / 1"),
        (Some(MY_BANNER), 3, "1 / 3"),
    ] {
        let mut app = personal_app(&[]);
        list(&mut app, banner, max);
        let card = personal_card(&app, Some(GUILD)).expect("the card");
        assert_eq!(personal_banner::count_text(card.count), expected);
        {
            let state = open_sheet(&mut app, GUILD);
            let texts = sheet_texts(&app, &state);
            assert!(texts.iter().any(|text| text == expected), "{texts:?}");
        }
    }
}

#[test]
fn buttons_disabled_while_not_live() {
    let mut app = with_banner();
    let mut state = open_sheet(&mut app, GUILD);
    // The connection drops: the capability stays (no flicker), nothing may be sent.
    app.apply(CoreEvent::GatewayState(GatewayState::Disconnected));
    let card = personal_card(&app, Some(GUILD)).expect("still shown");
    assert!(!card.live);
    assert!(!card.can_upload && !card.can_replace && !card.can_delete);
    for label in [REPLACE, DELETE] {
        assert!(click_text(&app, &state, label).is_empty(), "{label}");
    }
    for message in [Card::Replace, Card::Delete, Card::Wear(true)] {
        assert!(card_update(&mut state, message, &app).is_empty());
    }
    assert!(!state.card.deleting && state.picker.personal.is_none());
    assert!(!state.card.take_pick_request());

    // Live again (a RESUMED of that connection): the buttons are back.
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: common::personal::SESSION.to_owned(),
    }));
    let card = personal_card(&app, Some(GUILD)).expect("shown");
    assert!(card.live && card.can_delete, "{card:?}");
    assert_eq!(
        debug(&click_text(&app, &state, DELETE)),
        debug(&vec![Message::Card(Card::Delete)])
    );
}

#[test]
fn delete_asks_first_with_the_fine_print() {
    let mut app = with_banner();
    let mut state = open_sheet(&mut app, GUILD);
    assert!(card_update(&mut state, Card::Delete, &app).is_empty());
    assert_eq!(state.card.confirm(), Some(Confirm::Delete));
    {
        let texts = sheet_texts(&app, &state);
        let at = |label: &str| texts.iter().position(|text| text == label);
        assert!(at(DELETE_CONFIRM).is_some(), "{texts:?}");
        assert_eq!(at(DELETE_FINE_PRINT), at(DELETE_CONFIRM).map(|i| i + 1));
    }
    assert_eq!(
        debug(&card_update(&mut state, Card::ConfirmDelete, &app)),
        debug(&vec![UserAction::DeletePersonalNameplate { slot: 0 }])
    );
    assert_eq!(state.card.confirm(), None);
    // "Cancel" sends nothing.
    card_update(&mut state, Card::Delete, &app);
    assert!(card_update(&mut state, Card::CancelDelete, &app).is_empty());
    assert_eq!(state.card.confirm(), None);
}

#[test]
fn replace_confirm_text() {
    let mut app = with_banner();
    let mut state = open_sheet(&mut app, GUILD);
    card_update(&mut state, Card::Replace, &app);
    assert!(state.card.take_pick_request(), "the open dialog");
    card_update(&mut state, Card::Picked(Some(picked("moonrise.png"))), &app);
    let read = state
        .card
        .take_read_request()
        .expect("read for its preview");
    assert_eq!(read.file.id, 41);
    assert_eq!(state.card.confirm(), Some(Confirm::Replace));
    {
        let texts = sheet_texts(&app, &state);
        assert!(
            texts.iter().any(|text| text == REPLACE_CONFIRM),
            "{texts:?}"
        );
        assert!(
            texts
                .iter()
                .any(|text| text == personal_banner::REPLACE_BUTTON)
        );
    }
    let actions = card_update(&mut state, Card::Submit, &app);
    assert_eq!(
        debug(&actions),
        debug(&vec![UserAction::ReplacePersonalNameplate {
            slot: 0,
            file: picked("moonrise.png"),
        }])
    );
    // Taken by the store, answered: the form closes once a snapshot counted the press.
    let id = sent_write(&mut app, actions);
    assert!(community_profile::sync(&mut state, &app).is_empty());
    assert!(state.card.upload.is_some(), "on its way");
    app.apply(CoreEvent::Api(ApiResult::PersonalNameplateReplaced {
        id,
        nameplate: serde_json::from_value(serde_json::json!({
            "id": MY_BANNER.0.to_string(), "asset": "a_99887766", "animated": true,
            "slot": 0, "worn_in_count": 1,
        }))
        .expect("banner"),
    }));
    community_profile::sync(&mut state, &app);
    assert!(state.card.upload.is_none(), "closed by the answer");
    assert_eq!(state.card.replacing, None);
}

/// #1522 item 2: the replace form's confirm text sits above the preview, across the card, so
/// it takes at most two lines in the sheet at 125 % zoom (a 1280 x 720 and an 800 x 600
/// window: 1024 x 576 and 640 x 480 logical) and in the Profile card of a narrow settings
/// panel; beside the 320 px preview it wrapped to about five.
#[test]
fn replace_confirm_stacks_above_the_preview() {
    use flaxative_ui::screens::main::banner_upload::READING;
    const ZOOM: f32 = 1.25;
    /// Two lines of the card's 13 px text at 1.4 (and a rounding pixel).
    const TWO_LINES: f32 = 2.0 * 13.0 * 1.4 + 1.0;

    let mut app = with_banner();
    let mut state = open_sheet(&mut app, GUILD);
    card_update(&mut state, Card::Replace, &app);
    assert!(state.card.take_pick_request());
    card_update(&mut state, Card::Picked(Some(picked("moonrise.png"))), &app);
    assert_eq!(state.card.confirm(), Some(Confirm::Replace));

    let check = |placed: Vec<(String, iced::Rectangle)>, host: &str| {
        let find = |label: &str| {
            placed
                .iter()
                .find(|(text, _)| text == label)
                .map(|(_, bounds)| *bounds)
                .unwrap_or_else(|| panic!("{host}: no {label:?} in {placed:?}"))
        };
        let confirm = find(REPLACE_CONFIRM);
        let note = find(READING);
        assert!(
            confirm.height <= TWO_LINES,
            "{host}: the confirm takes {} px ({confirm:?})",
            confirm.height
        );
        assert!(
            confirm.y + confirm.height <= note.y,
            "{host}: the confirm {confirm:?} is not above the preview's line {note:?}"
        );
    };
    for (width, height) in [(1280.0, 720.0), (800.0, 600.0)] {
        let media = media::State::default();
        let fonts = LoadedFonts::default();
        let mut harness = headless::Harness::sized(iced::Size::new(width / ZOOM, height / ZOOM));
        let mut frame = harness
            .frame(community_profile::card(&app, &state, &media, &fonts).expect("the sheet"));
        check(
            harness.placed(&mut frame),
            &format!("sheet {width}x{height}"),
        );
    }

    // The Profile card, in a settings panel 520 px wide (a 1024 px window at 125 %).
    let mut profile = profile::State::default();
    profile.your_banner = state.card.clone();
    let media = media::State::default();
    let card = profile::name_style(&app, &profile, &media, None).expect("the card");
    let mut harness = headless::Harness::sized(iced::Size::new(520.0, 2400.0));
    let mut frame = harness.frame(card);
    check(harness.placed(&mut frame), "profile");
}

/// The store's one request among what `actions` made it do (the card's write), by id.
fn sent_write(app: &mut App, actions: Vec<UserAction>) -> flaxative_core::EffectId {
    let ids: Vec<flaxative_core::EffectId> = actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .filter_map(|effect| match effect {
            Effect::Api { id, req } if req.needs_personal_nameplates() => Some(id),
            _ => None,
        })
        .collect();
    assert_eq!(ids.len(), 1, "one write");
    ids[0]
}

/// A refused replace reopens its form with the refusal said in the card, to be sent again:
/// at the limit, while the old banner is still being removed, and rate limited.
#[test]
fn refused_replace_reopens_the_form_with_its_text() {
    for (error, said) in [
        (
            flaxative_core::CoreError::Http {
                status: 400,
                code: Some("MAX_PERSONAL_NAMEPLATES".to_owned()),
                message: String::new(),
            },
            flaxative_core::cosmetics::personal::PERSONAL_MAX.to_owned(),
        ),
        (
            flaxative_core::CoreError::Unavailable {
                retry_after: std::time::Duration::from_secs(5),
                code: Some("SERVICE_UNAVAILABLE".to_owned()),
                message: "busy".to_owned(),
            },
            flaxative_core::cosmetics::personal::PERSONAL_BUSY.to_owned(),
        ),
        (
            flaxative_core::CoreError::RateLimited {
                retry_after: std::time::Duration::from_secs(300),
            },
            "You're doing that too often. Try again in 5 minutes.".to_owned(),
        ),
    ] {
        let mut app = with_banner();
        let mut state = open_sheet(&mut app, GUILD);
        card_update(&mut state, Card::Replace, &app);
        card_update(&mut state, Card::Picked(Some(picked("moonrise.png"))), &app);
        let actions = card_update(&mut state, Card::Submit, &app);
        let id = sent_write(&mut app, actions);
        community_profile::sync(&mut state, &app);
        app.apply(CoreEvent::EffectFailed { id, error });
        community_profile::sync(&mut state, &app);
        let form = state.card.upload.as_ref().expect("the form stays");
        assert!(form.can_submit(), "{said}: can be sent again");
        assert_eq!(state.card.replacing, Some(0));
        {
            let texts = sheet_texts(&app, &state);
            assert!(texts.contains(&said), "{texts:?}");
            assert!(
                texts
                    .iter()
                    .any(|text| text == personal_banner::REPLACE_BUTTON),
                "{texts:?}"
            );
        }
    }
}

/// A file the server would refuse is said in place of the preview, and cannot be sent.
#[test]
fn client_refusals_show_in_place_of_the_preview() {
    let mut huge = picked("huge.png");
    huge.size = 20 * 1024 * 1024;
    let mut plain = picked("notes.txt");
    plain.content_type = "text/plain".to_owned();
    for (file, said) in [
        (
            huge,
            "Banner file is too large. Choose a file smaller than 4MB.",
        ),
        (plain, flaxative_core::chat::dms::INVALID_IMAGE_MESSAGE),
    ] {
        let mut app = personal_app(&[]);
        list(&mut app, None, 1);
        let mut state = open_sheet(&mut app, GUILD);
        card_update(&mut state, Card::Upload, &app);
        card_update(&mut state, Card::Picked(Some(file)), &app);
        assert!(state.card.take_read_request().is_none(), "not read");
        assert!(card_update(&mut state, Card::Submit, &app).is_empty());
        {
            let texts = sheet_texts(&app, &state);
            assert!(texts.iter().any(|text| text == said), "{texts:?}");
            assert!(
                !texts.iter().any(|text| text == PERSONAL_PREVIEW),
                "{texts:?}"
            );
            assert!(
                click_text(&app, &state, personal_banner::UPLOAD).is_empty(),
                "Upload is off"
            );
        }
    }
}

/// "Remove" takes off what the community shows: the user's own banner too when it is worn
/// here, by the stored choice or by the draft; nothing personal when it is worn nowhere.
#[test]
fn remove_clears_the_worn_personal_banner() {
    let personal_patch = |actions: &[UserAction]| match actions {
        [UserAction::SaveCosmetics { choice, .. }] => choice.personal_nameplate_id,
        _ => panic!("{actions:?}"),
    };
    // Worn here.
    let mut app = with_banner();
    mine(&mut app, GUILD, None, Some(MY_BANNER.0), true);
    let mut state = open_sheet(&mut app, GUILD);
    let actions = community_profile::update(&mut state, Message::Picker(Pick::Remove), &app);
    assert_eq!(personal_patch(&actions), Patch::Clear);
    assert_eq!(state.picker.personal, Some(false));
    // Worn here, "Wear it here" turned off and not saved: still worn, so still cleared.
    let mut app = with_banner();
    mine(&mut app, GUILD, None, Some(MY_BANNER.0), true);
    let mut state = open_sheet(&mut app, GUILD);
    card_update(&mut state, Card::Wear(false), &app);
    let actions = community_profile::update(&mut state, Message::Picker(Pick::Remove), &app);
    assert_eq!(personal_patch(&actions), Patch::Clear);
    // Not worn here, turned on and not saved: cleared (the draft goes with "Remove").
    let mut app = with_banner();
    mine(&mut app, GUILD, None, None, true);
    let mut state = open_sheet(&mut app, GUILD);
    card_update(&mut state, Card::Wear(true), &app);
    let actions = community_profile::update(&mut state, Message::Picker(Pick::Remove), &app);
    assert_eq!(personal_patch(&actions), Patch::Clear);
    // Not worn here, nothing drafted: kept (the field stays out of the request).
    let mut app = with_banner();
    mine(&mut app, GUILD, None, None, true);
    let mut state = open_sheet(&mut app, GUILD);
    let actions = community_profile::update(&mut state, Message::Picker(Pick::Remove), &app);
    assert_eq!(personal_patch(&actions), Patch::Keep);
}

/// The list could not be loaded: the card says so with "Try again", which asks again.
#[test]
fn failed_load_offers_try_again() {
    let mut app = personal_app(&[]);
    let mut state = State::default();
    community_profile::open_on(&mut state, &[UserAction::OpenCosmeticsPicker(GUILD)]);
    let id = community_profile::sync(&mut state, &app)
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::PersonalNameplates,
            } => Some(id),
            _ => None,
        })
        .expect("the list asked for");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: flaxative_core::CoreError::Http {
            status: 500,
            code: None,
            message: String::new(),
        },
    });
    {
        let texts = sheet_texts(&app, &state);
        assert!(
            texts
                .iter()
                .any(|text| text == personal_banner::LOAD_FAILED),
            "{texts:?}"
        );
        assert_eq!(
            debug(&click_text(&app, &state, personal_banner::TRY_AGAIN)),
            debug(&vec![Message::Card(Card::Retry)])
        );
    }
    assert_eq!(
        debug(&card_update(&mut state, Card::Retry, &app)),
        debug(&vec![UserAction::LoadPersonalNameplates])
    );
}

#[test]
fn confirms_take_focus() {
    let mut app = with_banner();
    let mut state = open_sheet(&mut app, GUILD);
    card_update(&mut state, Card::Delete, &app);
    {
        // The confirm takes the buttons' place: "Replace…" is gone, the only "Delete" left
        // is the confirm's, after its text.
        let texts = sheet_texts(&app, &state);
        assert!(!texts.iter().any(|text| text == REPLACE), "{texts:?}");
        let deletes: Vec<usize> = texts
            .iter()
            .enumerate()
            .filter(|(_, text)| *text == DELETE)
            .map(|(i, _)| i)
            .collect();
        let confirm = texts
            .iter()
            .position(|text| text == DELETE_CONFIRM)
            .expect("the confirm");
        assert_eq!(deletes.len(), 1, "{texts:?}");
        assert!(deletes[0] > confirm);
    }
    // Escape cancels it (the sheet's Escape goes to the confirm first).
    assert!(community_profile::escape(&mut state));
    assert_eq!(state.card.confirm(), None);
    assert!(
        community_profile::model(&app, &state).is_some(),
        "the sheet stays"
    );
}

#[test]
fn wear_switch_is_a_draft_sent_with_save() {
    let mut app = with_banner();
    mine(&mut app, GUILD, None, None, true);
    let mut state = open_sheet(&mut app, GUILD);
    assert!(!cosmetics_picker::can_save(
        &state.picker,
        &app,
        Some(GUILD)
    ));
    assert!(card_update(&mut state, Card::Wear(true), &app).is_empty());
    assert_eq!(state.picker.personal, Some(true));
    assert!(cosmetics_picker::can_save(&state.picker, &app, Some(GUILD)));
    let actions = community_profile::update(&mut state, Message::Picker(Pick::Save), &app);
    let choice = SetCosmetics {
        nameplate_id: Patch::Keep,
        name_font_id: Patch::Keep,
        personal_nameplate_id: Patch::Set(Snowflake(MY_BANNER.0)),
        flag: fluxer_proto::models::Patch::Keep,
        preset: fluxer_proto::models::Patch::Keep,
    };
    assert_eq!(
        debug(&actions),
        debug(&vec![UserAction::SaveCosmetics {
            guild: GUILD,
            choice
        }])
    );
    let sent: Vec<ApiRequest> = actions
        .into_iter()
        .flat_map(|action| requests(&app.apply(CoreEvent::User(action))))
        .collect();
    assert_eq!(
        debug(&sent),
        debug(&vec![ApiRequest::SetMemberCosmetics {
            guild_id: GUILD,
            choice
        }])
    );
    // Off again: a clear.
    card_update(&mut state, Card::Wear(false), &app);
    let mut choice = cosmetics_picker::draft_choice(&state.picker);
    assert_eq!(
        choice.personal_nameplate_id,
        Patch::Keep,
        "the tiles' draft only"
    );
    choice.personal_nameplate_id = Patch::Clear;
    assert_eq!(
        debug(&community_profile::update(
            &mut state,
            Message::Picker(Pick::Save),
            &app
        )),
        debug(&vec![UserAction::SaveCosmetics {
            guild: GUILD,
            choice
        }])
    );
}

/// Review Focus 4: in "Quiet Room", which hides members' own banners, the card says so in a
/// line of text right after the switch, and the switch stays usable.
#[test]
fn hidden_explanation_is_real_text_in_focus_order() {
    let mut app = with_banner();
    let mut state = open_sheet(&mut app, QUIET_ROOM);
    assert_eq!(
        personal_banner::hidden_text("Quiet Room"),
        "Quiet Room doesn't show members' own banners. Members here see the banner below instead."
    );
    {
        let texts = sheet_texts(&app, &state);
        let switch = texts
            .iter()
            .position(|text| text == WEAR_IT_HERE)
            .unwrap_or_else(|| panic!("no switch in {texts:?}"));
        assert_eq!(
            texts.get(switch + 1).map(String::as_str),
            Some(personal_banner::hidden_text("Quiet Room").as_str()),
            "{texts:?}"
        );
    }
    card_update(&mut state, Card::Wear(true), &app);
    assert_eq!(state.picker.personal, Some(true), "usable");
    // The bordered tile is the banner the sample rows show (what members here see): the
    // store's choices there, even while the member object has not caught up (it shows no
    // banner of the user's own here).
    let mut app = with_banner();
    let catalogue: fluxer_proto::models::CosmeticsCatalogue =
        serde_json::from_str(include_str!("../../../fixtures/cosmetics/catalogue.json"))
            .expect("catalogue");
    app.apply(CoreEvent::Api(
        flaxative_core::ApiResult::CosmeticsCatalogue(catalogue),
    ));
    mine(
        &mut app,
        QUIET_ROOM,
        Some(common::cosmetics::DUNES.0),
        Some(MY_BANNER.0),
        false,
    );
    let state = open_sheet(&mut app, QUIET_ROOM);
    let preview = flaxative_core::selectors::cosmetics::personal_preview(
        &app,
        QUIET_ROOM,
        &state.picker.draft(),
    );
    let tile = cosmetics_picker::shown(&state.picker, &app, Some(QUIET_ROOM)).banner;
    assert_eq!(tile, Some(Snowflake(common::cosmetics::DUNES.0)));
    assert_eq!(
        tile,
        preview.map(|plate| plate.id),
        "the tile is the preview"
    );
    // A community that does not display it for another reason says the real one.
    mine(&mut app, GUILD, None, Some(MY_BANNER.0), false);
    let state = open_sheet(&mut app, GUILD);
    {
        let texts = sheet_texts(&app, &state);
        let switch = texts.iter().position(|text| text == WEAR_IT_HERE).unwrap();
        assert_eq!(texts.get(switch + 1).map(String::as_str), Some(BLOCKED));
    }
}

#[test]
fn tiles_title_changes_while_wearing_here() {
    let mut app = with_banner();
    mine(&mut app, GUILD, None, None, true);
    let mut state = open_sheet(&mut app, GUILD);
    {
        let texts = sheet_texts(&app, &state);
        assert!(
            texts
                .iter()
                .any(|text| text == cosmetics_picker::NAME_BANNER)
        );
        assert!(!texts.iter().any(|text| text == NAME_BANNER_FALLBACK));
    }
    card_update(&mut state, Card::Wear(true), &app);
    {
        let texts = sheet_texts(&app, &state);
        assert!(
            texts.iter().any(|text| text == NAME_BANNER_FALLBACK),
            "{texts:?}"
        );
        assert!(
            !texts
                .iter()
                .any(|text| text == cosmetics_picker::NAME_BANNER)
        );
    }
}

#[test]
fn limit_zero_with_banner_shows_the_notice_and_delete_only() {
    let mut app = personal_app(&[]);
    list(&mut app, Some(MY_BANNER), 0);
    let mut state = open_sheet(&mut app, GUILD);
    let card = personal_card(&app, Some(GUILD)).expect("shown, the banner kept");
    assert!(card.limit_zero_with_banner && card.can_delete && !card.can_replace);
    {
        let texts = sheet_texts(&app, &state);
        assert!(texts.iter().any(|text| text == LIMIT_ZERO), "{texts:?}");
        assert!(texts.iter().any(|text| text == DELETE));
        assert!(!texts.iter().any(|text| text == REPLACE));
        assert!(!texts.iter().any(|text| text == WEAR_IT_HERE));
    }
    assert!(card_update(&mut state, Card::Wear(true), &app).is_empty());
    assert_eq!(state.picker.personal, None);
    card_update(&mut state, Card::Delete, &app);
    assert_eq!(
        debug(&card_update(&mut state, Card::ConfirmDelete, &app)),
        debug(&vec![UserAction::DeletePersonalNameplate { slot: 0 }])
    );
    // At limit 0 without a banner, no card.
    let mut app = personal_app(&[]);
    list(&mut app, None, 0);
    assert!(personal_card(&app, Some(GUILD)).is_none());
}

#[test]
fn animated_preview_only_on_hover_without_reduced_motion() {
    let mut app = with_banner();
    let state = open_sheet(&mut app, GUILD);
    let mut media = media::State::default();
    let (still, animated) = personal_banner::wanted(&app, &media, Some(GUILD));
    assert!(still.is_some(), "the still, at once");
    assert_eq!(animated, None, "no animation before a hover");
    media.hover(Hovered::PersonalBanner);
    let (_, animated) = personal_banner::wanted(&app, &media, Some(GUILD));
    let animated = animated.expect("the animation, on hover");
    assert!(
        animated
            .query_pairs()
            .any(|(key, value)| key == "animated" && value == "true")
    );
    // The whole screen asks for it too, and for none before the hover.
    let mut local = flaxative_ui::Local::default();
    local.account.community_profile = state.clone();
    let model = flaxative_ui::screens::main::model(&app);
    assert_eq!(
        media::banners_to_request(&model, &app, &local).1,
        None,
        "nothing plays before the hover (the sample rows show no own banner here)"
    );
    local.media.hover(Hovered::PersonalBanner);
    assert_eq!(
        media::banners_to_request(&model, &app, &local).1,
        Some(animated)
    );
    // Under reduced motion: none at all.
    media::set_system_reduced_motion(Some(true));
    let reduced = personal_banner::wanted(&app, &media, Some(GUILD)).1;
    let screen = media::banners_to_request(&model, &app, &local).1;
    media::set_system_reduced_motion(None);
    assert_eq!(reduced, None);
    assert_eq!(screen, None);
}

#[test]
fn errors_show_their_texts() {
    let now = fluxer_proto::Timestamp::from_unix_millis(1_795_867_200_000).expect("now");
    assert_eq!(
        personal_banner::error_text(&CosmeticsError::Blocked, now),
        "This community blocks your banner."
    );
    assert_eq!(
        personal_banner::error_text(&CosmeticsError::MaxPersonal, now),
        "You've reached the maximum number of personal name banners."
    );
    assert_eq!(
        personal_banner::error_text(
            &CosmeticsError::Busy {
                retry_after: std::time::Duration::from_secs(5),
                refused_at: now,
            },
            now
        ),
        "Your old banner is still being removed. Try again in a moment."
    );
    assert_eq!(
        personal_banner::error_text(
            &CosmeticsError::RateLimited {
                retry_after: Some(std::time::Duration::from_secs(40)),
                refused_at: now,
            },
            now
        ),
        "You're doing that too often. Try again in 40 seconds."
    );
}

#[test]
fn accessible_names() {
    let app = with_banner();
    let card = personal_card(&app, Some(GUILD)).expect("the card");
    assert_eq!(
        personal_banner::accessible_name(&card),
        YOUR_BANNER_ANIMATED
    );
    let mut app = personal_app(&[]);
    list(&mut app, Some((MY_BANNER.0, "c0ffee01")), 1);
    let card = personal_card(&app, Some(GUILD)).expect("the card");
    assert_eq!(personal_banner::accessible_name(&card), YOUR_BANNER);
    assert_eq!(YOUR_BANNER, "Your banner");
    assert_eq!(YOUR_BANNER_ANIMATED, "Your banner, animated");
    assert_eq!(Host::Personal.preview_text(), PERSONAL_PREVIEW);
    assert_eq!(
        PERSONAL_PREVIEW,
        "Preview of your banner, cut to 5:1 from the middle"
    );
}

/// The Profile card: "Use in all my communities" sends the user's banner through
/// "everywhere" at once, and the result line says how many communities hide it.
#[test]
fn profile_card_wears_it_everywhere() {
    let mut app = with_banner();
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::MyProfile,
    ))));
    let mut state = profile::State::default();
    let actions = profile::sync(&mut state, &app);
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, UserAction::LoadPersonalNameplates)),
        "{actions:?}"
    );
    let outcome = profile::update(
        &mut state,
        profile::Message::YourBanner(Card::Everywhere),
        &app,
    );
    let profile::Outcome::Action(action) = outcome else {
        panic!("not an action: {outcome:?}");
    };
    assert_eq!(
        debug(&action),
        debug(&UserAction::CosmeticsEverywhere(SetCosmetics {
            nameplate_id: Patch::Keep,
            name_font_id: Patch::Keep,
            personal_nameplate_id: Patch::Set(Snowflake(MY_BANNER.0)),
            flag: fluxer_proto::models::Patch::Keep,
            preset: fluxer_proto::models::Patch::Keep,
        }))
    );
    // Taken by the store, on its way: a second press (a double click) sends nothing.
    let effects = app.apply(CoreEvent::User(action));
    assert!(app.cosmetics.picker_saving());
    let again = profile::update(
        &mut state,
        profile::Message::YourBanner(Card::Everywhere),
        &app,
    );
    assert!(matches!(again, profile::Outcome::None), "{again:?}");
    {
        let media = media::State::default();
        let card = profile::name_style(&app, &state, &media, None).expect("the card");
        let mut harness = headless::Harness::sized(iced::Size::new(900.0, 2400.0));
        let mut frame = harness.frame(card);
        let at = harness
            .placed(&mut frame)
            .into_iter()
            .find(|(text, _)| text == USE_IN_ALL_MY_COMMUNITIES)
            .map(|(_, bounds)| bounds.center())
            .expect("the card's button");
        let clicked: Vec<profile::Message> =
            harness.click(&mut frame, at, iced::mouse::Button::Left);
        assert!(clicked.is_empty(), "{clicked:?}");
    }
    // The answer is said under the card's button, not in the footer beside the picker's.
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, req } if req.is_cosmetics() => Some(*id),
            _ => None,
        })
        .expect("the request");
    app.apply(CoreEvent::Api(
        flaxative_core::ApiResult::CosmeticsEverywhere {
            id,
            accepted: serde_json::from_value(serde_json::json!({
                "guild_count": 12, "skipped_count": 0, "hidden_count": 2,
            }))
            .expect("accepted"),
        },
    ));
    let applied = "Applied in 12 communities. 2 don't show members' own banners; your banner below shows there.";
    assert_eq!(
        cosmetics_picker::status(&app, &state.name_style).as_deref(),
        Some(applied)
    );
    {
        let media = media::State::default();
        let card = profile::name_style(&app, &state, &media, None).expect("the card");
        let mut harness = headless::Harness::sized(iced::Size::new(900.0, 2400.0));
        let mut frame = harness.frame(card);
        let texts = harness.texts(&mut frame);
        let button = texts
            .iter()
            .position(|text| text == USE_IN_ALL_MY_COMMUNITIES)
            .expect("the card's button");
        assert_eq!(
            texts.get(button + 1).map(String::as_str),
            Some(applied),
            "{texts:?}"
        );
        assert_eq!(
            texts.iter().filter(|text| *text == applied).count(),
            1,
            "{texts:?}"
        );
    }
    assert_eq!(
        cosmetics_picker::everywhere_text_with_hidden(12, 0, 2),
        "Applied in 12 communities. 2 don't show members' own banners; your banner below shows there."
    );
    assert_eq!(
        cosmetics_picker::everywhere_text_with_hidden(3, 0, 0),
        cosmetics_picker::everywhere_text(3, 0)
    );
    {
        let local = flaxative_ui::Local::default();
        let media = media::State::default();
        let card = profile::name_style(&app, &state, &media, None).expect("the card");
        let mut harness = headless::Harness::sized(iced::Size::new(900.0, 2400.0));
        let mut frame = harness.frame(card);
        let texts = harness.texts(&mut frame);
        assert!(texts.iter().any(|text| text == YOUR_BANNER), "{texts:?}");
        assert!(
            texts.iter().any(|text| text == USE_IN_ALL_MY_COMMUNITIES),
            "{texts:?}"
        );
        assert!(!texts.iter().any(|text| text == WEAR_IT_HERE));
        let _ = local;
    }
    let _ = ME;
}

/// While an upload or a replace is on its way nothing can drop its form: the request already
/// sent is not cancelled, so "Cancel" is off, and Escape, the X and a click beside the sheet
/// leave the form (and the sheet) in place until the answer.
#[test]
fn form_stays_while_sending() {
    let mut app = with_banner();
    let mut state = open_sheet(&mut app, GUILD);
    card_update(&mut state, Card::Replace, &app);
    card_update(&mut state, Card::Picked(Some(picked("moonrise.png"))), &app);
    for action in card_update(&mut state, Card::Submit, &app) {
        app.apply(CoreEvent::User(action));
    }
    assert!(
        state
            .card
            .upload
            .as_ref()
            .is_some_and(|form| form.sending())
    );
    assert!(
        click_text(&app, &state, personal_banner::CANCEL).is_empty(),
        "Cancel is off while sending"
    );
    assert!(card_update(&mut state, Card::CancelUpload, &app).is_empty());
    assert!(state.card.upload.is_some(), "Cancel keeps it");
    assert!(
        community_profile::escape(&mut state),
        "Escape is the sheet's"
    );
    assert!(state.card.upload.is_some(), "Escape keeps it");
    assert_eq!(state.card.replacing, Some(0));
    community_profile::update(&mut state, Message::Close, &app);
    assert!(state.card.upload.is_some(), "the X keeps it");
    assert!(
        community_profile::model(&app, &state).is_some(),
        "the sheet stays"
    );
}

#[test]
/// The row "Edit in Profile settings" (Community profiles 12, #1092) leaves the sheet's own
/// rule alone: with a confirm of the card open, Escape still cancels the confirm first and
/// the sheet stays. The button itself leaves the sheet, confirm and all, except while the
/// card's upload is on its way: then it is off and does nothing, as Escape and the X keep
/// the form for its answer.
fn with_a_confirm_open_escape_still_cancels_the_confirm_first() {
    let mut app = with_banner();
    let mut state = open_sheet(&mut app, GUILD);
    card_update(&mut state, Card::Delete, &app);
    assert_eq!(state.card.confirm(), Some(Confirm::Delete));
    assert!(community_profile::escape(&mut state));
    assert_eq!(state.card.confirm(), None);
    assert!(
        community_profile::model(&app, &state).is_some(),
        "the sheet stays"
    );

    // The confirm open: the button closes the sheet and opens the page.
    card_update(&mut state, Card::Delete, &app);
    assert_eq!(
        click_text(&app, &state, community_profile::EDIT_IN_PROFILE_SETTINGS),
        vec![Message::EditInSettings]
    );
    assert_eq!(
        debug(&community_profile::update(
            &mut state,
            Message::EditInSettings,
            &app
        )),
        debug(&vec![UserAction::OpenCommunityProfile(GUILD)])
    );
    assert_eq!(state, State::default());

    // A replace on its way: the button is off, and its message keeps the sheet.
    let mut state = open_sheet(&mut app, GUILD);
    card_update(&mut state, Card::Replace, &app);
    card_update(&mut state, Card::Picked(Some(picked("moonrise.png"))), &app);
    for action in card_update(&mut state, Card::Submit, &app) {
        app.apply(CoreEvent::User(action));
    }
    assert!(state.card.sending());
    assert!(click_text(&app, &state, community_profile::EDIT_IN_PROFILE_SETTINGS).is_empty());
    assert!(community_profile::update(&mut state, Message::EditInSettings, &app).is_empty());
    assert!(state.card.upload.is_some(), "the form waits for its answer");
    assert!(community_profile::model(&app, &state).is_some());
}

/// #1546: while a replace goes, the form says how much of the picked file was sent.
#[cfg(not(windows))]
#[test]
fn sending_form_shows_its_progress_in_bytes() {
    let mut app = with_banner();
    let mut state = open_sheet(&mut app, GUILD);
    card_update(&mut state, Card::Replace, &app);
    card_update(&mut state, Card::Picked(Some(picked("moonrise.png"))), &app);
    let actions = card_update(&mut state, Card::Submit, &app);
    let id = sent_write(&mut app, actions);
    let start = personal_banner::progress_text(0, 20_000);
    assert_eq!(start, "0B of 19.5kB");
    let texts = sheet_texts(&app, &state);
    assert!(texts.contains(&start), "{texts:?}");
    app.apply(CoreEvent::RequestProgress {
        id,
        sent: 13_334,
        total: 26_668,
    });
    let half = personal_banner::progress_text(10_000, 20_000);
    assert_eq!(half, "9.8kB of 19.5kB");
    let texts = sheet_texts(&app, &state);
    assert!(texts.contains(&half), "{texts:?}");
}

/// On the Profile page, as in the sheet, Escape first cancels the card's confirm (Settings
/// stays open), and keeps a form whose upload is on its way.
#[test]
fn profile_escape_cancels_the_cards_confirm_first() {
    let mut app = with_banner();
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::MyProfile,
    ))));
    let mut state = profile::State::default();
    for action in profile::sync(&mut state, &app) {
        app.apply(CoreEvent::User(action));
    }
    list(&mut app, Some(MY_BANNER), 1);
    assert!(!profile::takes_escape(&state, &app));
    profile::update(&mut state, profile::Message::YourBanner(Card::Delete), &app);
    assert_eq!(state.your_banner.confirm(), Some(Confirm::Delete));
    assert!(profile::takes_escape(&state, &app), "the page's Escape");
    assert!(profile::escape(&mut state, &app).is_some());
    assert_eq!(state.your_banner.confirm(), None);
    // A replace on its way: Escape is the page's and keeps the form.
    profile::update(
        &mut state,
        profile::Message::YourBanner(Card::Replace),
        &app,
    );
    profile::update(
        &mut state,
        profile::Message::YourBanner(Card::Picked(Some(picked("moonrise.png")))),
        &app,
    );
    let profile::Outcome::Action(action) =
        profile::update(&mut state, profile::Message::YourBanner(Card::Submit), &app)
    else {
        panic!("not sent");
    };
    app.apply(CoreEvent::User(action));
    assert!(state.your_banner.sending());
    assert!(profile::takes_escape(&state, &app));
    assert!(profile::escape(&mut state, &app).is_some());
    assert!(state.your_banner.upload.is_some(), "kept while sending");
}

/// While the list loads the card's blank frame says so; once loaded it does not.
#[test]
fn loading_frame_says_loading() {
    assert_eq!(personal_banner::LOADING, "Loading…");
    let mut app = personal_app(&[]);
    let state = open_sheet(&mut app, GUILD);
    let texts = sheet_texts(&app, &state);
    let title = texts
        .iter()
        .position(|text| text == YOUR_BANNER)
        .expect("the card");
    assert_eq!(
        texts.get(title + 1).map(String::as_str),
        Some(personal_banner::LOADING),
        "{texts:?}"
    );
    list(&mut app, None, 1);
    let texts = sheet_texts(&app, &state);
    assert!(
        !texts.iter().any(|text| text == personal_banner::LOADING),
        "{texts:?}"
    );
}

/// The store with charlie's member object in Forked showing their own banner (the server
/// displays it there), their banner listed, limit 1.
fn wearing_own_banner_in_forked() -> App {
    let mut frame = common::personal::personal_ready(
        true,
        common::personal::FORKED_FLAGS,
        &[(common::CHARLIE, common::cosmetics::TIDE)],
    );
    for guild in frame["d"]["guilds"].as_array_mut().expect("guilds") {
        if guild["id"] != serde_json::json!(GUILD.0.to_string()) {
            continue;
        }
        for member in guild["members"].as_array_mut().expect("members") {
            if member["user"]["id"] == serde_json::json!(common::CHARLIE.to_string()) {
                member["cosmetics"]["nameplate"] = serde_json::json!({
                    "id": MY_BANNER.0.to_string(), "asset": MY_BANNER.1, "personal": true,
                });
            }
        }
    }
    let mut app = common::personal::app_from(&frame);
    list(&mut app, Some(MY_BANNER), 1);
    app
}

/// Review finding (should_fix 1): the sheet of a community where the user wears their own
/// banner, and their choices there could not be loaded, does not know the fallback banner.
/// "Use in all communities" then keeps every community's fallback (`nameplate_id` kept),
/// never a clear; a tile the user picked still goes, and once the choices are in, the
/// fallback they hold goes.
#[test]
fn everywhere_keeps_the_fallback_while_it_is_unknown() {
    let mut app = wearing_own_banner_in_forked();
    let mut state = State::default();
    community_profile::open_on(&mut state, &[UserAction::OpenCosmeticsPicker(GUILD)]);
    let id = community_profile::sync(&mut state, &app)
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::MyGuildCosmetics { .. },
            } => Some(id),
            _ => None,
        })
        .expect("the choices asked for");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: flaxative_core::CoreError::Http {
            status: 500,
            code: None,
            message: String::new(),
        },
    });
    assert!(!app.cosmetics.my_guild.contains_key(&GUILD));
    let everywhere = |state: &mut State, app: &App| {
        let actions = community_profile::update(state, Message::Picker(Pick::Everywhere), app);
        match actions.as_slice() {
            [UserAction::CosmeticsEverywhere(choice)] => *choice,
            _ => panic!("{actions:?}"),
        }
    };
    let choice = everywhere(&mut state.clone(), &app);
    assert_eq!(
        choice.nameplate_id,
        Patch::Keep,
        "the unknown fallback is kept, not cleared"
    );
    // A tile picked: it goes.
    let mut picked = state.clone();
    community_profile::update(
        &mut picked,
        Message::Picker(Pick::Banner(Some(Snowflake(common::cosmetics::DUNES.0)))),
        &app,
    );
    assert_eq!(
        everywhere(&mut picked, &app).nameplate_id,
        Patch::Set(Snowflake(common::cosmetics::DUNES.0))
    );
    // The choices answered (the fallback TIDE): it goes.
    mine(
        &mut app,
        GUILD,
        Some(common::cosmetics::TIDE.0),
        Some(MY_BANNER.0),
        true,
    );
    assert_eq!(
        everywhere(&mut state, &app).nameplate_id,
        Patch::Set(Snowflake(common::cosmetics::TIDE.0))
    );
}

/// Review finding (should_fix 2): a "Wear it here" draft made while live is not sent, nor
/// stripped and reported "Saved", while the connection is not live: "Save" and "Use in all
/// communities" are off and send nothing, the draft stays, and the status says nothing. A
/// tile alone still saves offline. Live again, "Save" sends both.
#[test]
fn offline_save_keeps_the_wear_draft_unsent() {
    let mut app = with_banner();
    mine(&mut app, GUILD, None, None, true);
    let mut state = open_sheet(&mut app, GUILD);
    let tide = Snowflake(common::cosmetics::TIDE.0);
    assert!(card_update(&mut state, Card::Wear(true), &app).is_empty());
    community_profile::update(&mut state, Message::Picker(Pick::Banner(Some(tide))), &app);
    app.apply(CoreEvent::GatewayState(GatewayState::Disconnected));
    assert!(!app.personal_nameplates_live());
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
    for message in [Pick::Save, Pick::Everywhere] {
        assert!(
            community_profile::update(&mut state, Message::Picker(message.clone()), &app)
                .is_empty(),
            "{message:?}"
        );
    }
    assert_eq!(state.picker.personal, Some(true), "the draft stays");
    assert_eq!(state.picker.banner, Some(Some(tide)));
    assert_eq!(cosmetics_picker::status(&app, &state.picker), None);

    // A tile alone (no personal draft): saved offline, as today.
    let mut tile_only = open_sheet(&mut app, GUILD);
    community_profile::update(
        &mut tile_only,
        Message::Picker(Pick::Banner(Some(tide))),
        &app,
    );
    assert!(cosmetics_picker::can_save(
        &tile_only.picker,
        &app,
        Some(GUILD)
    ));

    // Live again (a RESUMED of that connection): "Save" sends the draft, both parts.
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: common::personal::SESSION.to_owned(),
    }));
    assert!(cosmetics_picker::can_save(&state.picker, &app, Some(GUILD)));
    assert_eq!(
        debug(&community_profile::update(
            &mut state,
            Message::Picker(Pick::Save),
            &app
        )),
        debug(&vec![UserAction::SaveCosmetics {
            guild: GUILD,
            choice: SetCosmetics {
                nameplate_id: Patch::Set(tide),
                name_font_id: Patch::Keep,
                personal_nameplate_id: Patch::Set(Snowflake(MY_BANNER.0)),
                flag: fluxer_proto::models::Patch::Keep,
                preset: fluxer_proto::models::Patch::Keep,
            },
        }])
    );
}

fn press(named: iced::keyboard::key::Named, code: iced::keyboard::key::Code) -> iced::Event {
    use iced::keyboard;
    iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(named),
        modified_key: keyboard::Key::Named(named),
        physical_key: keyboard::key::Physical::Code(code),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    })
}

/// Runs `operation` to its end, as iced's runtime runs a widget task: `focus_next` chains.
fn run_through<M>(
    harness: &mut headless::Harness,
    frame: &mut headless::Frame<'_, M>,
    operation: impl iced::advanced::widget::Operation<()> + 'static,
) {
    use iced::advanced::widget::operation::Outcome;
    let mut operation: Box<dyn iced::advanced::widget::Operation<()>> = Box::new(operation);
    loop {
        harness.operate_with(frame, operation.as_mut());
        match operation.finish() {
            Outcome::Chain(next) => operation = next,
            _ => break,
        }
    }
}

/// The ids Tab walks through, from nothing focused, until it comes round again.
fn tab_walk<M>(
    harness: &mut headless::Harness,
    frame: &mut headless::Frame<'_, M>,
) -> Vec<iced::widget::Id> {
    use iced::advanced::widget::operation::focusable;
    let mut walked: Vec<iced::widget::Id> = Vec::new();
    for _ in 0..40 {
        run_through(harness, frame, focusable::focus_next());
        let Some(id) = harness.run(frame, focusable::find_focused()) else {
            break;
        };
        if walked.contains(&id) {
            break;
        }
        walked.push(id);
    }
    walked
}

/// #1567: the card's buttons and its switch are reached with Tab, in the card's order, and
/// Enter or Space on one does what a click does; a button that is off is passed over; under
/// another layer (`keys` off) none is reached.
#[test]
fn keyboard_reaches_the_cards_buttons() {
    use iced::keyboard::key::{Code, Named};
    use personal_banner::{FOCUS_DELETE, FOCUS_REPLACE, FOCUS_WEAR, focus_id};
    let mut app = with_banner();
    let state = open_sheet(&mut app, GUILD);
    let media = media::State::default();
    let fonts = LoadedFonts::default();
    let nowhere = iced::Point::new(1.0, 1.0);

    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 2400.0));
    let mut frame =
        harness.frame(community_profile::card(&app, &state, &media, &fonts).expect("the sheet"));
    let walked = tab_walk(&mut harness, &mut frame);
    let ours: Vec<_> = [FOCUS_REPLACE, FOCUS_DELETE, FOCUS_WEAR]
        .into_iter()
        .map(focus_id)
        .collect();
    let positions: Vec<usize> = ours
        .iter()
        .map(|id| {
            walked
                .iter()
                .position(|walked| walked == id)
                .unwrap_or_else(|| panic!("{id:?} not reached: {walked:?}"))
        })
        .collect();
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "{walked:?}"
    );

    // Enter on "Delete" asks first, as a click; Space on the switch wears it here.
    for (name, key, expected) in [
        (FOCUS_DELETE, (Named::Enter, Code::Enter), Card::Delete),
        (FOCUS_WEAR, (Named::Space, Code::Space), Card::Wear(true)),
    ] {
        run_through(
            &mut harness,
            &mut frame,
            iced::advanced::widget::operation::focusable::focus(focus_id(name)),
        );
        let published = harness.event(&mut frame, nowhere, &press(key.0, key.1));
        assert_eq!(
            debug(&published),
            debug(&vec![Message::Card(expected)]),
            "{name}"
        );
    }

    // Offline: the buttons are off, so Tab passes them over and Enter does nothing.
    app.apply(CoreEvent::GatewayState(GatewayState::Disconnected));
    let mut frame =
        harness.frame(community_profile::card(&app, &state, &media, &fonts).expect("the sheet"));
    let walked = tab_walk(&mut harness, &mut frame);
    assert!(ours.iter().all(|id| !walked.contains(id)), "{walked:?}");
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: common::personal::SESSION.to_owned(),
    }));

    // Under another layer: none is reached.
    let mut frame = harness.frame(
        community_profile::card_keyed(&app, &state, &media, &fonts, false).expect("the sheet"),
    );
    let walked = tab_walk(&mut harness, &mut frame);
    assert!(ours.iter().all(|id| !walked.contains(id)), "{walked:?}");
}

/// #1567: the delete confirm's "Cancel" and "Delete" and the upload form's "Cancel" are
/// reached too; Enter on the confirm's "Delete" deletes.
#[test]
fn keyboard_reaches_the_confirms_buttons() {
    use iced::keyboard::key::{Code, Named};
    use personal_banner::{FOCUS_CANCEL_DELETE, FOCUS_CONFIRM_DELETE, focus_id};
    let mut app = with_banner();
    let mut state = open_sheet(&mut app, GUILD);
    card_update(&mut state, Card::Delete, &app);
    let media = media::State::default();
    let fonts = LoadedFonts::default();
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 2400.0));
    let mut frame =
        harness.frame(community_profile::card(&app, &state, &media, &fonts).expect("the sheet"));
    let walked = tab_walk(&mut harness, &mut frame);
    for name in [FOCUS_CANCEL_DELETE, FOCUS_CONFIRM_DELETE] {
        assert!(walked.contains(&focus_id(name)), "{name}: {walked:?}");
    }
    run_through(
        &mut harness,
        &mut frame,
        iced::advanced::widget::operation::focusable::focus(focus_id(FOCUS_CONFIRM_DELETE)),
    );
    let published = harness.event(
        &mut frame,
        iced::Point::new(1.0, 1.0),
        &press(Named::Enter, Code::Enter),
    );
    assert_eq!(
        debug(&published),
        debug(&vec![Message::Card(Card::ConfirmDelete)])
    );
}

/// #1567 on Settings → Profile: the card's buttons are reached with Tab, and none is while a
/// layer of the tab ("Local time") is over the page (`profile::covered`).
#[test]
fn keyboard_reaches_the_profile_cards_buttons() {
    use personal_banner::{FOCUS_DELETE, focus_id};
    let mut app = with_banner();
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::MyProfile,
    ))));
    let mut state = profile::State::default();
    for action in profile::sync(&mut state, &app) {
        app.apply(CoreEvent::User(action));
    }
    let media = media::State::default();
    let walk = |state: &profile::State| {
        let card = profile::name_style(&app, state, &media, None).expect("the card");
        let mut harness = headless::Harness::sized(iced::Size::new(900.0, 2400.0));
        let mut frame = harness.frame(card);
        tab_walk(&mut harness, &mut frame)
    };
    assert!(!profile::covered(&app, &state));
    assert!(walk(&state).contains(&focus_id(FOCUS_DELETE)));
    state.local_time = true;
    assert!(profile::covered(&app, &state));
    assert!(!walk(&state).contains(&focus_id(FOCUS_DELETE)));
}
