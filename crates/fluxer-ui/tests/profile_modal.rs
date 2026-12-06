//! The full profile modal (Daily use 38, spec §3.10): its tabs, what they and its rows ask of
//! the store, the note's editor saving on blur, and the images it wants.

use fluxer_core::selectors::profile::{self, ProfileModalModel};
use fluxer_core::{ApiResult, App, CoreEvent, ProfileTab, UserAction};
use fluxer_proto::{Snowflake, UserProfileResponse};
use fluxer_ui::Local;
use fluxer_ui::screens::main::{self, media, profile_modal};
use iced::widget::text_editor::{Action, Edit};

/// `UserAction` has no `PartialEq`: actions are compared as they print.
macro_rules! assert_actions {
    ($actual:expr, $expected:expr $(,)?) => {
        assert_eq!(format!("{:?}", $actual), format!("{:?}", $expected))
    };
}

mod common;
use common::{GRACE, GUILD, dailyuse_app, user};

const GRACE_PROFILE: &str = include_str!("../../../fixtures/dailyuse/profile_grace.json");

/// The `dailyuse` app with Grace's full profile open in Forked, her profile answered.
fn grace_modal(tab: ProfileTab) -> (App, Local) {
    let mut app = dailyuse_app();
    user(
        &mut app,
        UserAction::OpenProfileModal {
            user_id: Snowflake(GRACE),
            guild_id: Some(GUILD),
            tab,
        },
    );
    let profile: UserProfileResponse = serde_json::from_str(GRACE_PROFILE).expect("profile");
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: Snowflake(GRACE),
        guild_id: Some(GUILD),
        profile: Box::new(profile),
    }));
    (app, Local::default())
}

fn model(app: &App) -> ProfileModalModel {
    profile::profile_modal(app).expect("the modal is open")
}

#[test]
fn modal_tabs() {
    let (mut app, mut local) = grace_modal(ProfileTab::Overview);
    let model = model(&app);
    let tabs = profile_modal::tabs(&model);
    assert_actions!(
        tabs,
        vec![
            ("Overview".to_owned(), true),
            ("Mutual friends (2)".to_owned(), false),
            ("Mutual places (2)".to_owned(), false),
        ]
    );
    // A tab asks the store to show it, for the same user and guild.
    let actions = main::update(
        &mut local,
        main::Message::ProfileModal(profile_modal::Message::Tab(ProfileTab::MutualFriends)),
        &app,
    );
    assert_actions!(
        actions,
        vec![UserAction::OpenProfileModal {
            user_id: Snowflake(GRACE),
            guild_id: Some(GUILD),
            tab: ProfileTab::MutualFriends,
        }]
    );
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    let tabs = profile_modal::tabs(&model_of(&app));
    assert!(tabs[1].1, "{tabs:?}");

    // A mutual friend opens their profile in its place; a community goes to it.
    let ada = Snowflake(common::ADA);
    assert_actions!(
        main::update(
            &mut local,
            main::Message::ProfileModal(profile_modal::Message::MutualFriend(ada)),
            &app,
        ),
        vec![UserAction::OpenProfileModal {
            user_id: ada,
            guild_id: Some(GUILD),
            tab: ProfileTab::Overview,
        }]
    );
    assert_actions!(
        main::update(
            &mut local,
            main::Message::ProfileModal(profile_modal::Message::Guild(GUILD)),
            &app,
        ),
        vec![
            UserAction::CloseProfileModal,
            UserAction::SelectGuild(Some(GUILD)),
        ]
    );
    assert_actions!(
        main::update(
            &mut local,
            main::Message::ProfileModal(profile_modal::Message::Close),
            &app,
        ),
        vec![UserAction::CloseProfileModal]
    );
}

fn model_of(app: &App) -> ProfileModalModel {
    model(app)
}

#[test]
fn ones_own_profile_has_no_tabs() {
    let mut app = dailyuse_app();
    let me = app.session.user().expect("logged in").id;
    user(
        &mut app,
        UserAction::OpenProfileModal {
            user_id: me,
            guild_id: None,
            tab: ProfileTab::Overview,
        },
    );
    assert!(profile_modal::tabs(&model(&app)).is_empty());
}

#[test]
fn note_edit_emits_save() {
    let (app, mut local) = grace_modal(ProfileTab::Overview);
    let send = |local: &mut Local, message| {
        main::update(local, main::Message::ProfileModal(message), &app)
    };
    // A click on "Click to add a note" edits it and asks for the focus.
    assert!(send(&mut local, profile_modal::Message::EditNote).is_empty());
    assert!(local.account.profile_modal.editing(Snowflake(GRACE)));
    assert!(local.account.profile_modal.take_focus().is_some());
    for c in "Hosts".chars() {
        assert!(
            send(
                &mut local,
                profile_modal::Message::Note(Action::Edit(Edit::Insert(c)))
            )
            .is_empty()
        );
    }
    // A click elsewhere is the blur: the note is saved.
    assert_actions!(
        send(&mut local, profile_modal::Message::Blur),
        vec![UserAction::SaveNote {
            user_id: Snowflake(GRACE),
            note: "Hosts".to_owned(),
        }]
    );
    assert!(!local.account.profile_modal.editing(Snowflake(GRACE)));
    // Not editing, a blur saves nothing.
    assert!(send(&mut local, profile_modal::Message::Blur).is_empty());
    // Closing while editing saves first.
    send(&mut local, profile_modal::Message::EditNote);
    send(
        &mut local,
        profile_modal::Message::Note(Action::Edit(Edit::Insert('!'))),
    );
    assert_actions!(
        send(&mut local, profile_modal::Message::Close),
        vec![
            UserAction::SaveNote {
                user_id: Snowflake(GRACE),
                note: "!".to_owned(),
            },
            UserAction::CloseProfileModal,
        ]
    );
}

#[test]
fn it_wants_the_avatars_badges_and_community_icons() {
    let (app, mut local) = grace_modal(ProfileTab::MutualFriends);
    local.account.profile_modal = profile_modal::State::default();
    let (still, _) = media::wanted(&main::model(&app), &app, &local);
    let still: Vec<String> = still.into_iter().map(String::from).collect();
    let has = |part: &str| still.iter().any(|url| url.contains(part));
    // Grace's avatar, her badges, her mutual friends' avatars and Forked's icon.
    assert!(
        has(&format!("avatars/{GRACE}/5e1a7c3b9d2f4a60")),
        "{still:?}"
    );
    assert!(has("badges/4d2b8f1e6a3c5079.webp"), "{still:?}");
    assert!(
        has("avatars/1554240000000000007/7c4e2a9b1d3f5a08"),
        "{still:?}"
    );
    assert!(has(&format!("icons/{GUILD}/")), "{still:?}");
}

#[test]
fn a_note_being_edited_is_saved_when_the_store_closes_the_modal() {
    let (app, mut local) = grace_modal(ProfileTab::Overview);
    let send = |local: &mut Local, message| main::update(local, message, &app);
    send(
        &mut local,
        main::Message::ProfileModal(profile_modal::Message::EditNote),
    );
    send(
        &mut local,
        main::Message::ProfileModal(profile_modal::Message::Note(Action::Edit(Edit::Insert(
            'x',
        )))),
    );
    // Settings opened from elsewhere close the modal: the note is saved first.
    assert_actions!(
        send(&mut local, main::Message::OpenSettings),
        vec![
            UserAction::SaveNote {
                user_id: Snowflake(GRACE),
                note: "x".to_owned(),
            },
            UserAction::OpenSettings(None),
        ]
    );
    assert!(!local.account.profile_modal.editing(Snowflake(GRACE)));
}

/// "Add note" (#629): the modal opens on the Overview with `focus_note`; once the note is
/// known the screen edits it and gives it the keyboard, once per opening; "View profile"
/// does not.
#[test]
fn add_note_focuses_the_note_once_it_is_known() {
    use fluxer_core::Effect;
    let mut app = dailyuse_app();
    let effects = app.apply(CoreEvent::User(UserAction::AddNote {
        user_id: Snowflake(GRACE),
    }));
    let modal = app.profiles.modal.expect("open");
    assert!(modal.focus_note);
    assert_eq!(modal.tab, ProfileTab::Overview);
    let mut state = profile_modal::State::default();
    assert_eq!(state.sync(&app), None, "the note is still on its way");
    let fetch = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: fluxer_core::ApiRequest::FetchUserNote { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the note is fetched");
    let _ = fetch;
    app.apply(CoreEvent::Api(ApiResult::UserNote {
        user_id: Snowflake(GRACE),
        note: fluxer_proto::models::UserNote {
            note: Some("met at the meetup".to_owned()),
        },
    }));
    assert_eq!(state.sync(&app), Some(profile_modal::NOTE_ID));
    assert!(state.editing(Snowflake(GRACE)));
    assert_eq!(state.sync(&app), None, "once per opening");
    // "View profile": no focus.
    user(&mut app, UserAction::CloseProfileModal);
    assert_eq!(state.sync(&app), None);
    user(
        &mut app,
        UserAction::OpenProfileModal {
            user_id: Snowflake(GRACE),
            guild_id: None,
            tab: ProfileTab::Overview,
        },
    );
    assert!(!app.profiles.modal.expect("open").focus_note);
    assert_eq!(state.sync(&app), None);
}
