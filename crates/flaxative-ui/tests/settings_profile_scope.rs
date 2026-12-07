//! Community profiles 10 (#1092; spec §3.1, §5.2, §5.10, §9.2): Settings → Profile's
//! "Profile type" selector and what the page draws per scope. The selector lists "Global
//! profile" then the user's communities in the rail's order, each with its icon or acronym;
//! a pick is `ProfileAction::SelectScope`; it is greyed and shut while a form is dirty. In a
//! community scope the line under it, the title naming the community, the spinner or the
//! failure with "Try again", and none of the global profile's own rows.
//!
//! The store is a real one: the scope comes from `SelectScope`, the load from the effects it
//! leaves.

use flaxative_core::profile_edit::community::ProfileScope;
use flaxative_core::profile_edit::{ProfileAction, ProfileField};
use flaxative_core::selectors::profile_edit::{
    COMMUNITY_LOAD_FAILED, EDITING_COMMUNITY_PROFILE, GLOBAL_PROFILE, TRY_AGAIN,
};
use flaxative_core::{
    ApiRequest, App, CoreError, CoreEvent, Effect, EffectId, SettingsTab, UserAction,
};
use flaxative_ui::images::LoadedImage;
use flaxative_ui::screens::main::media;
use flaxative_ui::screens::settings::{self, Message, Outcome, State, profile};
use flaxative_ui::widgets::form;
use fluxer_proto::Snowflake;
use iced::keyboard::{self, key};
use iced::{Event, Point, Rectangle, Size, mouse};

mod common;
mod headless;
use common::{app_with_history, dispatch, user};
use headless::{Frame, Harness};

const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");
/// "Forked", the `READY` guild.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// "Second Guild" (`guild_create.json`).
const SECOND: Snowflake = Snowflake(1_554_245_914_976_059_393);
/// A window tall enough for the whole page.
const TALL: Size = Size::new(1280.0, 1600.0);
const LEFT: mouse::Button = mouse::Button::Left;

/// Logged in with "Forked" and "Second Guild", Settings → Profile open.
fn on_profile() -> App {
    let mut app = app_with_history(Vec::new());
    app.apply(CoreEvent::Gateway(dispatch(GUILD_CREATE)));
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    assert!(app.profile_edit.form.is_some(), "the tab builds the form");
    app
}

/// Picks `scope` as the selector does; the effects the store leaves.
fn select(app: &mut App, scope: ProfileScope) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Profile(
        ProfileAction::SelectScope(scope),
    )))
}

/// The id of the community profile's fetch among `effects`.
fn fetch_id(effects: &[Effect]) -> EffectId {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req:
                    ApiRequest::FetchProfile {
                        guild_id: Some(_), ..
                    },
            } => Some(*id),
            _ => None,
        })
        .expect("the community's profile is asked for")
}

/// The media with Forked's icon loaded (a generated picture); "Second Guild"'s is not.
fn media_with_forked_icon(app: &App) -> media::State {
    let mut media = media::State::default();
    let row = flaxative_core::selectors::profile_edit::scope_row(app);
    let forked = row
        .communities
        .iter()
        .find(|community| community.guild_id == FORKED)
        .and_then(|community| community.icon.clone())
        .expect("Forked has an icon");
    media.images.insert(
        forked.still,
        LoadedImage::Still(::image::RgbaImage::from_pixel(
            8,
            8,
            ::image::Rgba([200, 60, 60, 255]),
        )),
    );
    media
}

fn view<'a>(
    app: &'a App,
    state: &'a State,
    media: &'a media::State,
) -> flaxative_ui::Element<'a, Message> {
    settings::view_local(app, state, media)
}

fn placed_in(app: &App, size: Size) -> Vec<(String, Rectangle)> {
    let media = media::State::default();
    let state = State::default();
    let mut harness = Harness::sized(size);
    let mut frame = harness.frame(view(app, &state, &media));
    harness.placed(&mut frame)
}

fn texts(app: &App) -> Vec<String> {
    placed_in(app, TALL)
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

fn bounds_of(placed: &[(String, Rectangle)], label: &str) -> Rectangle {
    placed
        .iter()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("{label:?} is drawn: {placed:?}"))
}

/// The select's 40 px field: under the "Profile type" label (20 px line, 8 px gap).
fn field(placed: &[(String, Rectangle)]) -> Rectangle {
    let label = bounds_of(placed, profile::PROFILE_TYPE);
    Rectangle::new(
        Point::new(label.x, label.y + label.height + 8.0),
        Size::new(300.0, form::SELECT_HEIGHT),
    )
}

/// A point of the field away from its text and its caret.
fn in_field(placed: &[(String, Rectangle)]) -> Point {
    let field = field(placed);
    Point::new(field.x + 200.0, field.center_y())
}

/// Clicks the field of a frame of `app`'s page; the frame after it, with what floats.
fn opened<'a>(
    harness: &mut Harness,
    app: &'a App,
    state: &'a State,
    media: &'a media::State,
) -> Frame<'a, Message> {
    let mut frame = harness.frame(view(app, state, media));
    let at = in_field(&harness.placed(&mut frame));
    let published = harness.click(&mut frame, at, LEFT);
    assert!(published.is_empty(), "opening sends nothing: {published:?}");
    harness.frame_after(view(app, state, media), frame.into_tree())
}

fn names(app: &App) -> Vec<String> {
    flaxative_core::selectors::sidebar::guild_order(app)
        .into_iter()
        .map(|guild| app.guilds.by_id[&guild].guild.name.clone())
        .collect()
}

#[test]
fn the_selector_lists_global_first_then_the_rail() {
    let app = on_profile();
    let media = media_with_forked_icon(&app);
    let state = State::default();
    let mut harness = Harness::sized(Size::new(1280.0, 900.0));
    // Closed, it shows "Global profile" without a picture.
    let mut frame = harness.frame(view(&app, &state, &media));
    assert!(harness.overlay(&mut frame).is_none());
    assert!(
        harness
            .containers(&mut frame, form::CHOICE_PICTURE_ID)
            .is_empty()
    );
    let mut frame = opened(&mut harness, &app, &state, &media);
    let listed: Vec<String> = harness
        .overlay(&mut frame)
        .expect("the list is open")
        .into_iter()
        .map(|(text, _)| text)
        .filter(|text| *text != "SG")
        .collect();
    let mut expected = vec![GLOBAL_PROFILE.to_owned()];
    expected.extend(names(&app));
    assert_eq!(listed, expected);
    assert_eq!(expected.len(), 3);
    // A picture per community: Forked's icon, "Second Guild"'s acronym (its icon is not
    // loaded).
    let pictures = harness
        .overlay_containers(&mut frame, form::CHOICE_PICTURE_ID)
        .expect("the list is open");
    assert_eq!(pictures.len(), 2, "{pictures:?}");
    let placed = harness.overlay(&mut frame).expect("open");
    let acronym = bounds_of(
        &placed,
        &flaxative_ui::screens::main::acronym("Second Guild"),
    );
    assert_eq!(
        pictures
            .iter()
            .filter(|picture| picture.contains(acronym.center()))
            .count(),
        1,
        "the acronym is in one picture"
    );
    let second = bounds_of(&placed, "Second Guild");
    let forked = bounds_of(&placed, "Forked");
    for (name, label) in [("Second Guild", second), ("Forked", forked)] {
        let picture = pictures
            .iter()
            .find(|picture| (picture.center_y() - label.center_y()).abs() < 1.0)
            .unwrap_or_else(|| panic!("{name} has its picture"));
        assert_eq!((picture.width, picture.height), (28.0, 28.0));
    }
}

#[test]
fn picking_sends_select_scope() {
    let mut app = on_profile();
    let media = media::State::default();
    let mut state = State::default();
    let mut harness = Harness::sized(Size::new(1280.0, 900.0));
    let published = {
        let mut frame = opened(&mut harness, &app, &state, &media);
        let placed = harness.overlay(&mut frame).expect("the list is open");
        let at = bounds_of(&placed, "Forked").center();
        let mut published = harness.overlay_event(
            &mut frame,
            at,
            &Event::Mouse(mouse::Event::ButtonPressed(LEFT)),
        );
        published.extend(harness.overlay_event(
            &mut frame,
            at,
            &Event::Mouse(mouse::Event::ButtonReleased(LEFT)),
        ));
        published
    };
    assert_eq!(
        published,
        vec![Message::Profile(profile::Message::Scope(
            ProfileScope::Community(FORKED)
        ))]
    );
    let message = published.into_iter().next().expect("one message");
    settings::apply_local(&mut state, &message);
    let outcome = settings::update_with(&mut state, message, &app);
    let Outcome::Action(action) = outcome else {
        panic!("an action: {outcome:?}");
    };
    assert!(matches!(
        action,
        UserAction::Profile(ProfileAction::SelectScope(ProfileScope::Community(FORKED)))
    ));
    app.apply(CoreEvent::User(action));
    assert_eq!(app.profile_edit.scope, ProfileScope::Community(FORKED));
}

#[test]
fn disabled_while_dirty() {
    let clean = on_profile();
    let mut dirty = clean.clone();
    user(
        &mut dirty,
        UserAction::Profile(ProfileAction::Edit(ProfileField::Pronouns(
            "they/them".to_owned(),
        ))),
    );
    assert!(flaxative_core::selectors::profile_edit::scope_row(&dirty).disabled);
    let media = media::State::default();
    let state = State::default();
    let mut harness = Harness::new();
    // No list opens, and typing finds nothing.
    let mut frame = harness.frame(view(&dirty, &state, &media));
    let placed = harness.placed(&mut frame);
    let at = in_field(&placed);
    assert!(harness.click(&mut frame, at, LEFT).is_empty());
    let mut frame = harness.frame_after(view(&dirty, &state, &media), frame.into_tree());
    assert!(harness.overlay(&mut frame).is_none(), "no list");
    // Drawn at half opacity: the field's background differs from the clean page's at the
    // same place.
    let dirty_pixels = harness.draw(&frame, Point::ORIGIN, "profile_type_disabled");
    let mut clean_frame = harness.frame(view(&clean, &state, &media));
    let clean_placed = harness.placed(&mut clean_frame);
    let clean_at = in_field(&clean_placed);
    let clean_pixels = harness.draw(&clean_frame, Point::ORIGIN, "profile_type_enabled");
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "positions inside the frame"
    )]
    let pixel = |pixels: &[u8], at: Point| headless::pixel(pixels, at.x as usize, at.y as usize);
    assert_ne!(pixel(&dirty_pixels, at), pixel(&clean_pixels, clean_at));
    // The label greys with it.
    let label = bounds_of(&placed, profile::PROFILE_TYPE);
    let clean_label = bounds_of(&clean_placed, profile::PROFILE_TYPE);
    assert_eq!(label.size(), clean_label.size());
    // The clean page's opens.
    let mut frame = opened(&mut harness, &clean, &state, &media);
    assert!(harness.overlay(&mut frame).is_some());
}

#[test]
fn the_line_shows_only_in_a_community_scope() {
    let mut app = on_profile();
    assert!(!texts(&app).contains(&EDITING_COMMUNITY_PROFILE.to_owned()));
    select(&mut app, ProfileScope::Community(FORKED));
    let placed = placed_in(&app, TALL);
    let line = bounds_of(&placed, EDITING_COMMUNITY_PROFILE);
    let field = field(&placed);
    // 14 px on 19 px lines, 8 px under the 40 px field.
    assert_eq!(
        line.y,
        field.y + form::SELECT_HEIGHT + 8.0,
        "{line:?} {field:?}"
    );
    assert!(
        line.height >= 19.0 && line.height % 19.0 == 0.0,
        "{line:?}: 19 px lines"
    );
    assert_eq!(line.x, field.x);
}

#[test]
fn title_per_scope() {
    assert_eq!(profile::customization_title(None), "Profile customization");
    assert_eq!(
        profile::customization_title(Some("Forked")),
        "Profile customization for Forked"
    );
    let mut app = on_profile();
    assert!(texts(&app).contains(&"Profile customization".to_owned()));
    select(&mut app, ProfileScope::Community(FORKED));
    let texts = texts(&app);
    assert!(
        texts.contains(&"Profile customization for Forked".to_owned()),
        "{texts:?}"
    );
    assert!(!texts.contains(&"Profile customization".to_owned()));
    // The section sits under the selector (and its line).
    let placed = placed_in(&app, TALL);
    let title = bounds_of(&placed, "Profile customization for Forked");
    let line = bounds_of(&placed, EDITING_COMMUNITY_PROFILE);
    assert_eq!(title.y, line.y + line.height + 16.0);
}

/// The global profile's own rows and sections (spec §5.10).
const GLOBAL_ONLY: [&str; 6] = [
    "Username",
    "Display name",
    "Profile local time",
    "Badges",
    "Community tag",
    "Name style",
];

#[test]
fn hidden_in_a_community_scope() {
    // A server with member cosmetics and community tags: every global row is drawn.
    let mut app = common::cosmetics::cosmetics_app(&[]);
    app.session.guild_tags = true;
    app.guilds
        .by_id
        .get_mut(&common::GUILD)
        .expect("Forked")
        .guild
        .tag = Some(fluxer_proto::models::GuildTag {
        text: "FRKD".to_owned(),
        badge: None,
        invite_code: None,
    });
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    let global = texts(&app);
    for text in GLOBAL_ONLY {
        assert!(global.contains(&text.to_owned()), "{text}: {global:?}");
    }
    select(&mut app, ProfileScope::Community(common::GUILD));
    assert_eq!(
        app.profile_edit.scope,
        ProfileScope::Community(common::GUILD)
    );
    let community = texts(&app);
    for text in GLOBAL_ONLY {
        assert!(
            !community.contains(&text.to_owned()),
            "{text}: {community:?}"
        );
    }
    // The Badges panel is not in the page's model either.
    let model = settings::model(&app);
    assert!(
        !model
            .panels
            .iter()
            .any(|panel| matches!(panel, settings::Panel::ProfileBadges(_)))
    );
}

#[test]
fn loading_and_failed() {
    let mut app = on_profile();
    let effects = select(&mut app, ProfileScope::Community(SECOND));
    let id = fetch_id(&effects);
    let media = media::State::default();
    let state = State::default();
    let mut harness = Harness::sized(TALL);
    // Loading: the spinner alone, no form and no preview.
    {
        let mut frame = harness.frame(view(&app, &state, &media));
        assert_eq!(
            harness
                .containers(&mut frame, profile::COMMUNITY_LOADING_ID)
                .len(),
            1
        );
        let texts: Vec<String> = harness
            .placed(&mut frame)
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        assert!(texts.contains(&"Profile customization for Second Guild".to_owned()));
        for absent in [
            "Pronouns",
            "Avatar",
            "Banner",
            "Accent color",
            "About me",
            COMMUNITY_LOAD_FAILED,
            TRY_AGAIN,
        ] {
            assert!(!texts.contains(&absent.to_owned()), "{absent}: {texts:?}");
        }
    }
    // Failed: the line and "Try again", which asks again.
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 500,
            code: None,
            message: String::new(),
        },
    });
    let published = {
        let mut frame = harness.frame(view(&app, &state, &media));
        assert!(
            harness
                .containers(&mut frame, profile::COMMUNITY_LOADING_ID)
                .is_empty()
        );
        let placed = harness.placed(&mut frame);
        bounds_of(&placed, COMMUNITY_LOAD_FAILED);
        let at = bounds_of(&placed, TRY_AGAIN).center();
        harness.click(&mut frame, at, LEFT)
    };
    assert_eq!(
        published,
        vec![Message::Profile(profile::Message::RetryCommunity)]
    );
    let mut state = State::default();
    let message = published.into_iter().next().expect("one");
    let outcome = settings::update_with(&mut state, message, &app);
    let Outcome::Action(action) = outcome else {
        panic!("an action: {outcome:?}");
    };
    assert!(matches!(
        action,
        UserAction::Profile(ProfileAction::RetryCommunity)
    ));
    let effects = app.apply(CoreEvent::User(action));
    fetch_id(&effects);
}

#[test]
fn escape_closes_the_open_list_first() {
    let app = on_profile();
    let media = media::State::default();
    let state = State::default();
    let mut harness = Harness::sized(Size::new(1280.0, 900.0));
    let mut frame = opened(&mut harness, &app, &state, &media);
    assert!(harness.overlay(&mut frame).is_some());
    let escape = Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(key::Named::Escape),
        modified_key: keyboard::Key::Named(key::Named::Escape),
        physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::default(),
        text: None,
        repeat: false,
    });
    // The list takes Escape: the window's Escape (which would close the settings) never
    // sees it.
    let (published, captured) = harness.overlay_event_captured(&mut frame, Point::ORIGIN, &escape);
    assert!(captured, "the list keeps Escape for itself");
    assert!(published.is_empty(), "{published:?}");
    let mut frame = harness.frame_after(view(&app, &state, &media), frame.into_tree());
    assert!(harness.overlay(&mut frame).is_none(), "the list closed");
    // Nothing else of the page takes the next one: it is the window's again.
    assert!(!profile::takes_escape(&state.profile, &app));
}
