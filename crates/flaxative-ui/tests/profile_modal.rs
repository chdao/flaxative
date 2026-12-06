//! The full profile modal (Daily use 38, spec §3.10): its tabs, what they and its rows ask of
//! the store, the note's editor saving on blur, and the images it wants.

use flaxative_core::selectors::profile::{self, ProfileModalModel};
use flaxative_core::{ApiResult, App, CoreEvent, ProfileTab, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::{self, media, profile_modal};
use fluxer_proto::{Snowflake, UserProfileResponse};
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
    use flaxative_core::Effect;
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
                req: flaxative_core::ApiRequest::FetchUserNote { .. },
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

/// Sets the relationship with `user_id` (`None` removes it).
fn relate(app: &mut App, user_id: u64, kind: Option<fluxer_proto::models::RelationshipType>) {
    let id = Snowflake(user_id);
    match kind {
        Some(kind) => {
            let relationship: fluxer_proto::models::Relationship =
                serde_json::from_value(serde_json::json!({
                    "id": id.to_string(),
                    "type": serde_json::to_value(kind).expect("type"),
                }))
                .expect("relationship");
            app.social.relationships.insert(id, relationship);
        }
        None => {
            app.social.relationships.remove(&id);
        }
    }
}

/// The relationship button (#629, `renderPrimaryActionButton`): by the relationship, with
/// its tooltip, sending the relationship action (Remove, Unblock and Accept ask first).
#[test]
fn the_relationship_button_follows_the_relationship() {
    use flaxative_core::menus::{RelationshipButtonKind as Kind, relationship_button};
    use fluxer_proto::models::RelationshipType as Type;
    let (mut app, mut local) = grace_modal(ProfileTab::Overview);
    for (kind, expected, label) in [
        (Some(Type::Friend), Kind::RemoveFriend, "Remove friend"),
        (Some(Type::Blocked), Kind::Unblock, "Unblock user"),
        (
            Some(Type::IncomingRequest),
            Kind::Accept,
            "Accept friend request",
        ),
        (
            Some(Type::OutgoingRequest),
            Kind::Cancel,
            "Cancel friend request",
        ),
        (None, Kind::SendRequest, "Send friend request"),
    ] {
        relate(&mut app, GRACE, kind);
        let button = relationship_button(&app, Snowflake(GRACE)).expect("a button");
        assert_eq!((button.kind, button.label), (expected, label));
        let actions = main::update(
            &mut local,
            main::Message::ProfileModal(profile_modal::Message::Relationship(Snowflake(GRACE))),
            &app,
        );
        assert_actions!(actions, [button.action]);
    }
    // None on one's own profile.
    let me = app.session.user().expect("signed in").id;
    assert!(relationship_button(&app, me).is_none());
}

/// "More" (#629, `openMoreOptionsMenu`): under the button, right edges aligned, over the
/// modal; a friend's has the calls, the copies, "Remove friend" and "Block"; "Copy username"
/// puts the tag on the clipboard with the toast.
#[test]
fn the_more_menu_of_a_friend() {
    use flaxative_core::{Effect, chat::port::ClipboardWrite};
    use main::menus;
    let (mut app, mut local) = grace_modal(ProfileTab::Overview);
    relate(
        &mut app,
        GRACE,
        Some(fluxer_proto::models::RelationshipType::Friend),
    );
    let opened = main::update(
        &mut local,
        main::Message::ProfileModal(profile_modal::Message::More {
            user_id: Snowflake(GRACE),
            bounds: iced::Rectangle::new(
                iced::Point::new(500.0, 100.0),
                iced::Size::new(34.0, 34.0),
            ),
        }),
        &app,
    );
    assert!(opened.is_empty());
    let open = local.account.menus.open.clone().expect("the menu");
    assert_eq!(open.target, menus::Target::ProfileMore(Snowflake(GRACE)));
    assert!(open.top_right);
    assert_eq!(open.position, iced::Point::new(534.0, 134.0));
    let model = menus::model(&app, open.target);
    let ids: Vec<&str> = model
        .groups
        .iter()
        .flatten()
        .map(|item| item.id.as_str())
        .collect();
    // The calls need the DM with her, which the fixtures may not have.
    let copies_at = ids
        .iter()
        .position(|id| *id == "copy-username")
        .expect("copy");
    assert_eq!(
        &ids[copies_at..],
        ["copy-username", "copy-user-id", "remove-friend", "block"]
    );
    // Her profile in Forked has a per-community part: the switch leads.
    assert_eq!(ids[0], "view-global-profile");
    if copies_at > 1 {
        assert_eq!(&ids[1..copies_at], ["start-voice-call", "start-video-call"]);
    }
    // "Copy username": the store copies her tag; the menu closes with the toast.
    let row = model
        .flatten()
        .iter()
        .position(|row| {
            matches!(row, flaxative_core::menus::MenuRow::Item(item) if item.id.as_str() == "copy-username")
        })
        .expect("row");
    let picked = menus::update(
        &mut local.account.menus,
        menus::Message::Pick(row),
        &app,
        false,
    );
    assert!(local.account.menus.open.is_none());
    let effects: Vec<Effect> = picked
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect();
    let grace = app.users.get(Snowflake(GRACE)).expect("grace");
    let tag = profile::user_tag(grace, app.session.unique_usernames);
    assert!(
        effects.iter().any(
            |effect| matches!(effect, Effect::Clipboard(ClipboardWrite::Text(text)) if *text == tag)
        ),
        "{effects:?}"
    );
    assert_eq!(
        local.account.menus.toast(i64::MAX),
        Some("Copied to clipboard")
    );

    // Not a friend: no calls, no "Remove friend".
    relate(&mut app, GRACE, None);
    let ids: Vec<String> = menus::model(&app, open.target)
        .groups
        .iter()
        .flatten()
        .map(|item| item.id.as_str().to_owned())
        .collect();
    assert_eq!(
        ids,
        [
            "view-global-profile",
            "copy-username",
            "copy-user-id",
            "block"
        ]
    );
    // One's own: the copies only.
    let me = app.session.user().expect("signed in").id;
    let ids: Vec<String> = flaxative_core::menus::profile_more(&app, me)
        .groups
        .iter()
        .flatten()
        .map(|item| item.id.as_str().to_owned())
        .collect();
    assert_eq!(ids, ["copy-username", "copy-user-id"]);
}

/// "View global profile" / "View community profile" (#629, `showGlobalProfile`): the profile
/// without its community (no roles, the account's dates), kept across the tabs, and back.
#[test]
fn the_global_profile_switch() {
    let (mut app, mut local) = grace_modal(ProfileTab::Overview);
    assert!(profile::has_guild_profile(&app));
    assert_eq!(model(&app).header.guild_id, Some(GUILD));
    user(&mut app, UserAction::ShowGlobalProfile(true));
    let global = model(&app);
    assert_eq!(global.header.guild_id, None);
    assert!(global.overview.roles.is_empty());
    assert!(matches!(
        global.overview.member_since,
        profile::MemberSince::Account { .. }
    ));
    let ids: Vec<String> = flaxative_core::menus::profile_more(&app, Snowflake(GRACE))
        .groups
        .iter()
        .flatten()
        .map(|item| item.id.as_str().to_owned())
        .collect();
    assert_eq!(ids[0], "view-community-profile");
    // A tab keeps it.
    for action in main::update(
        &mut local,
        main::Message::ProfileModal(profile_modal::Message::Tab(ProfileTab::MutualFriends)),
        &app,
    ) {
        user(&mut app, action);
    }
    assert_eq!(model(&app).header.guild_id, None);
    user(&mut app, UserAction::ShowGlobalProfile(false));
    assert_eq!(model(&app).header.guild_id, Some(GUILD));
}

/// A bio's spoilers (#218): a click reveals one, a second hides it again; the reveal is the
/// bio's user's, so another user's bio starts hidden.
#[test]
fn bio_spoilers_are_revealed_by_a_click() {
    let (app, mut local) = grace_modal(ProfileTab::Overview);
    let grace = Snowflake(GRACE);
    assert!(local.account.profile_modal.bio_revealed(grace).is_empty());
    main::update(
        &mut local,
        main::Message::ProfileModal(profile_modal::Message::Spoiler(0)),
        &app,
    );
    assert!(local.account.profile_modal.bio_revealed(grace).contains(&0));
    assert!(
        local
            .account
            .profile_modal
            .bio_revealed(Snowflake(1))
            .is_empty()
    );
    main::update(
        &mut local,
        main::Message::ProfileModal(profile_modal::Message::Spoiler(0)),
        &app,
    );
    assert!(local.account.profile_modal.bio_revealed(grace).is_empty());
}
