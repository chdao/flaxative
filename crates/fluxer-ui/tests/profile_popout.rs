//! The profile popout on the main screen: where it goes, what a click asks of the store,
//! what it closes on, and which images it wants (the banner, animated per the GIF setting;
//! the avatar, always animated).

use fluxer_core::selectors::profile;
use fluxer_core::{ApiResult, App, CoreEvent, SettingsTab, UserAction};
use fluxer_proto::{Snowflake, UserProfileResponse};
use fluxer_ui::Local;
use fluxer_ui::screens::main::{self, media, profile_popout};
use fluxer_ui::widgets::popout::{OFFSET, padding, place};
use iced::{Point, Rectangle, Size};
use url::Url;

/// `UserAction` has no `PartialEq`: actions are compared as they print.
macro_rules! assert_actions {
    ($actual:expr, $expected:expr $(,)?) => {
        assert_eq!(format!("{:?}", $actual), format!("{:?}", $expected))
    };
}

mod common;
use common::{ADA, GUILD, app_with_history, dispatch};

const MEMBER_LIST: &str = include_str!("../../../fixtures/gateway/guild_member_list_update.json");
const PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");
const CHARLIE_PROFILE: &str = include_str!("../../../fixtures/rest/user_profile_charlie.json");
const WINDOW: Size = Size::new(1280.0, 720.0);

fn app() -> App {
    let mut app = app_with_history(Vec::new());
    app.apply(CoreEvent::Gateway(dispatch(MEMBER_LIST)));
    app
}

fn open(app: &mut App, local: &mut Local, user: u64, bounds: Rectangle) {
    let actions = main::update(
        local,
        main::Message::OpenProfile {
            user_id: Snowflake(user),
            guild_id: Some(GUILD),
            bounds,
        },
        app,
    );
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
}

fn answer(app: &mut App, user: u64, fixture: &str) {
    let profile: UserProfileResponse = serde_json::from_str(fixture).expect("profile fixture");
    app.apply(CoreEvent::Api(ApiResult::Profile {
        user_id: Snowflake(user),
        guild_id: Some(GUILD),
        profile: Box::new(profile),
    }));
}

#[test]
fn it_opens_right_of_the_target_and_flips_left_at_the_edge() {
    let pad = padding(WINDOW);
    assert_eq!(pad, 8.0);
    let size = Size::new(profile_popout::WIDTH, 400.0);
    // A message author on the left: right-start, 8 px away, top-aligned.
    let author = Rectangle::new(Point::new(400.0, 200.0), Size::new(40.0, 40.0));
    assert_eq!(
        place(author, size, WINDOW),
        Point::new(440.0 + OFFSET, 200.0)
    );
    // A member list row at the right edge: left-start.
    let member = Rectangle::new(Point::new(1024.0, 300.0), Size::new(248.0, 40.0));
    assert_eq!(
        place(member, size, WINDOW),
        Point::new(1024.0 - OFFSET - profile_popout::WIDTH, 300.0)
    );
    // Near the bottom it is shifted up to stay inside the padding.
    let low = Rectangle::new(Point::new(400.0, 700.0), Size::new(40.0, 20.0));
    assert_eq!(place(low, size, WINDOW).y, 720.0 - pad - 400.0);
    // Taller than the window: pinned to the top padding.
    let tall = Size::new(profile_popout::WIDTH, 900.0);
    assert_eq!(place(author, tall, WINDOW).y, pad);
}

#[test]
fn a_click_opens_it_where_the_target_is_and_its_buttons_reach_the_store() {
    let mut app = app();
    let mut local = Local::default();
    let bounds = Rectangle::new(Point::new(1024.0, 300.0), Size::new(248.0, 40.0));
    open(&mut app, &mut local, ADA, bounds);
    let popout = profile::popout(&app).expect("open");
    assert_eq!(popout.user_id, Snowflake(ADA));
    assert_eq!(popout.anchor.x, 1024.0);
    assert_eq!(popout.anchor.width, 248.0);

    let message = main::update(
        &mut local,
        main::Message::Profile(profile_popout::Message::Message(Snowflake(ADA))),
        &app,
    );
    assert!(
        matches!(message.as_slice(), [UserAction::MessageUser { user_id, confirmed: false }] if *user_id == Snowflake(ADA))
    );
    let edit = main::update(
        &mut local,
        main::Message::Profile(profile_popout::Message::EditProfile),
        &app,
    );
    assert!(matches!(
        edit.as_slice(),
        [UserAction::OpenSettings(Some(SettingsTab::MyProfile))]
    ));
    let close = main::update(
        &mut local,
        main::Message::Profile(profile_popout::Message::Close),
        &app,
    );
    assert!(matches!(close.as_slice(), [UserAction::CloseProfile]));
    // Spoilers and the banner hover change nothing in the store.
    assert!(
        main::update(
            &mut local,
            main::Message::Profile(profile_popout::Message::BannerHovered(true)),
            &app
        )
        .is_empty()
    );
    assert!(local.media.is_hovered(media::Hovered::ProfileBanner));
}

fn wanted(app: &App, local: &Local) -> (Vec<String>, Vec<String>) {
    let (still, animated) = media::wanted(&main::model(app), app, local);
    let strings = |urls: Vec<Url>| urls.into_iter().map(String::from).collect();
    (strings(still), strings(animated))
}

#[test]
fn it_wants_the_member_banner_and_the_avatar() {
    let mut app = app();
    let mut local = Local::default();
    open(&mut app, &mut local, ADA, Rectangle::default());
    answer(&mut app, ADA, PROFILE);
    let (still, _) = wanted(&app, &local);
    assert!(still.contains(
        &"https://fluxer.forked.io/media/guilds/1554245914976059392/users/1554240000000000002/banners/4f1e8a2d6c3b7095.webp?size=600"
            .to_owned()
    ));
}

#[test]
fn an_animated_banner_plays_with_gif_autoplay_and_the_avatar_always() {
    let mut app = app();
    let mut local = Local::default();
    open(&mut app, &mut local, common::CHARLIE, Rectangle::default());
    answer(&mut app, common::CHARLIE, CHARLIE_PROFILE);
    let (_, animated) = wanted(&app, &local);
    let charlie = common::CHARLIE;
    assert!(
        animated.contains(&format!(
            "https://fluxer.forked.io/media/banners/{charlie}/a_3c8e1f7d2b9a4650.webp?size=600&animated=true"
        )),
        "{animated:?}"
    );
    assert!(
        animated
            .iter()
            .any(|url| url.contains(&format!("avatars/{charlie}/a_"))),
        "{animated:?}"
    );
}

// Daily use 38 (spec §3.10, #217, #218): the popout's details, "View full profile" and the
// other users that open it.

const GRACE_PROFILE: &str = include_str!("../../../fixtures/dailyuse/profile_grace.json");

/// The `dailyuse` app with Grace's popout open in Forked and her profile answered: badges,
/// voice activity ("Small room"), a time zone and two connections.
fn grace_popout() -> (App, Local) {
    let mut app = common::dailyuse_app();
    let mut local = Local::default();
    let bounds = Rectangle::new(Point::new(1024.0, 300.0), Size::new(248.0, 40.0));
    let actions = main::update(
        &mut local,
        main::Message::OpenProfile {
            user_id: Snowflake(common::GRACE),
            guild_id: Some(GUILD),
            bounds,
        },
        &app,
    );
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    answer(&mut app, common::GRACE, GRACE_PROFILE);
    (app, local)
}

#[test]
fn popout_section_order() {
    use profile_popout::Section;
    let mut app = common::dailyuse_app();
    let mut local = Local::default();
    // Every section shows: a custom status, the Moderators role, and a limited profile
    // (its notice).
    let presence = serde_json::json!({
        "op": 0, "t": "PRESENCE_UPDATE", "s": 9,
        "d": {
            "user": {"id": common::GRACE.to_string(), "username": "grace", "discriminator": "0000"},
            "status": "online", "afk": false, "mobile": false,
            "custom_status": {"text": "Friday voice night"},
            "guild_id": GUILD.to_string(),
        },
    });
    app.apply(CoreEvent::Gateway(common::dispatch(&presence.to_string())));
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .and_then(|guild| guild.members.get_mut(&Snowflake(common::GRACE)))
        .expect("grace is a member of Forked")
        .roles
        .push(Snowflake(1_554_245_932_155_928_576));
    let actions = main::update(
        &mut local,
        main::Message::OpenProfile {
            user_id: Snowflake(common::GRACE),
            guild_id: Some(GUILD),
            bounds: Rectangle::default(),
        },
        &app,
    );
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    let mut profile: serde_json::Value = serde_json::from_str(GRACE_PROFILE).expect("profile");
    profile["profile_limited"] = serde_json::json!(true);
    answer(&mut app, common::GRACE, &profile.to_string());
    let popout = profile::popout(&app).expect("open");
    // `UserProfilePopout.tsx:289-375`: the notices, the name, custom status, voice activity,
    // bio, local time, membership, roles, then the connections.
    assert_eq!(
        profile_popout::sections(&popout),
        vec![
            Section::Notices,
            Section::Names,
            Section::CustomStatus,
            Section::VoiceActivity,
            Section::Bio,
            Section::LocalTime,
            Section::MemberSince,
            Section::Roles,
            Section::Connections,
        ]
    );
    assert_eq!(popout.badges.len(), 2);
}

#[test]
fn view_full_profile_and_voice_activity_reach_the_store() {
    let (app, mut local) = grace_popout();
    assert_actions!(
        main::update(
            &mut local,
            main::Message::Profile(profile_popout::Message::ViewFullProfile),
            &app,
        ),
        vec![UserAction::OpenProfileModal {
            user_id: Snowflake(common::GRACE),
            guild_id: Some(GUILD),
            tab: fluxer_core::ProfileTab::Overview,
        }]
    );
    // The voice card's channel opens in its community (#656) and closes the popout.
    let channel = Snowflake(1_554_245_923_565_993_997);
    assert_actions!(
        main::update(
            &mut local,
            main::Message::Profile(profile_popout::Message::Voice {
                guild_id: Some(GUILD),
                channel_id: channel,
            }),
            &app,
        ),
        vec![
            UserAction::CloseProfile,
            UserAction::SelectGuild(Some(GUILD)),
            UserAction::SelectChannel(channel)
        ]
    );
}

#[test]
fn shift_click_mentions() {
    let app = app();
    let mut local = Local::default();
    let shift = iced::keyboard::Modifiers::SHIFT;
    let _ = main::update(
        &mut local,
        main::Message::Expressions(main::expressions::Message::Modifiers(shift)),
        &app,
    );
    let click = main::Message::OpenProfile {
        user_id: Snowflake(ADA),
        guild_id: Some(GUILD),
        bounds: Rectangle::default(),
    };
    assert_actions!(
        main::update(&mut local, click.clone(), &app),
        vec![UserAction::MentionUser {
            user_id: Snowflake(ADA),
            channel_id: None,
        }]
    );
    // Shift with Ctrl is not Shift alone: the popout opens.
    let _ = main::update(
        &mut local,
        main::Message::Expressions(main::expressions::Message::Modifiers(
            shift | iced::keyboard::Modifiers::CTRL,
        )),
        &app,
    );
    assert!(matches!(
        main::update(&mut local, click, &app).as_slice(),
        [UserAction::OpenProfile { .. }]
    ));
}

/// The display name's size follows its length (`.profileDisplayName`, #218):
/// `clamp(1.0625rem, 30rem / length, 1.25rem)`, the length in characters.
#[test]
fn a_long_display_name_is_drawn_smaller() {
    assert_eq!(profile_popout::name_size(""), 20.0);
    assert_eq!(profile_popout::name_size("Ada"), 20.0);
    assert_eq!(profile_popout::name_size(&"a".repeat(24)), 20.0);
    assert!((profile_popout::name_size(&"a".repeat(25)) - 19.2).abs() < 1e-4);
    assert!((profile_popout::name_size(&"a".repeat(28)) - 480.0 / 28.0).abs() < 1e-4);
    assert_eq!(profile_popout::name_size(&"a".repeat(29)), 17.0);
    assert_eq!(profile_popout::name_size(&"a".repeat(200)), 17.0);
    // Characters, not bytes.
    assert_eq!(profile_popout::name_size(&"é".repeat(20)), 20.0);
}

/// Roles for moderators (#217): with `MANAGE_ROLES` the section shows even for a member
/// without roles, saying so; without the permission it stays out.
#[test]
fn a_member_without_roles_shows_the_section_to_role_managers() {
    let mut app = app();
    let mut local = Local::default();
    open(&mut app, &mut local, ADA, Rectangle::default());
    // Ada has no roles in the fixture guild.
    if let Some(member) = app
        .guilds
        .by_id
        .get_mut(&GUILD)
        .and_then(|guild| guild.members.get_mut(&Snowflake(ADA)))
    {
        member.roles.clear();
    }
    let popout = profile::popout(&app).expect("open");
    assert!(popout.roles.is_empty());
    // The signed-in user owns the guild: every permission.
    assert!(popout.can_manage_roles);
    assert!(profile_popout::sections(&popout).contains(&profile_popout::Section::Roles));
    assert_eq!(
        profile::NO_ROLES,
        "This user has no roles in this community."
    );

    // Not the owner, no role that grants it: no section.
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("guild")
        .guild
        .owner_id = Snowflake(ADA);
    let popout = profile::popout(&app).expect("open");
    assert!(!popout.can_manage_roles);
    assert!(!profile_popout::sections(&popout).contains(&profile_popout::Section::Roles));
}
