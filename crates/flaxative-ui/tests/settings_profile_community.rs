//! Community profiles 11 (#1092; spec §3.2, §3.3, §5.3–§5.5, §5.8, §5.11): Settings →
//! Profile's community form. The rows in the original's order (`MP/MyProfileTab.tsx:840-974`),
//! the community nickname and its footer, the three choices of each picture with "Use custom
//! image" opening the source picker, the pictures picked through the global page's pipeline
//! going to the community form, the instance's notice without per-community profiles, the
//! bio's counter and placeholder, the refusals under their fields, the locked form and the
//! preview's pictures. "About me" is the rich field of the global page (Bio editor plan Task
//! 12; #1098 spec §5.11): its emoji button, its counter against 320, its dimmed look without
//! per-community profiles and the global bio as its placeholder.
//!
//! The store is a real one: the scope comes from `SelectScope`, the form from the profile
//! answer the store asked for, and what a message does is checked as the `UserAction` it
//! becomes and, applied, as the draft it leaves.

use std::sync::Arc;

use flaxative_core::admin::form::ImageValue;
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::media_urls::Avatar;
use flaxative_core::profile_edit::bio::{BioAction, BioOwner};
use flaxative_core::profile_edit::community::{
    AssetChoice, AssetMode, CommunityField, CommunityFieldErrors, ProfileScope,
};
use flaxative_core::profile_edit::images::COULDNT_UPLOAD_AVATAR;
use flaxative_core::profile_edit::{ImageNotice, ImageSlot, ProfileAction, ProfileField};
use flaxative_core::selectors::profile_edit::{
    self as selectors, CONFIRM_EMAIL_TO_EDIT_COMMUNITY, CommunityForm, CommunityPage,
};
use flaxative_core::{ApiRequest, ApiResult, App, CoreEvent, Effect, SettingsTab, UserAction};
use flaxative_ui::screens::main::dms::group_settings::Message as CropMessage;
use flaxative_ui::screens::main::media;
use flaxative_ui::screens::settings::{self, Message, Outcome, State, profile};
use flaxative_ui::theme::Theme;
use flaxative_ui::widgets::rich_field;
use fluxer_proto::Snowflake;
use fluxer_proto::limits::LimitConfig;
use fluxer_proto::models::UserProfileResponse;
use iced::keyboard::{self, key};
use iced::widget::text_editor::{Action, Edit};
use iced::{Event, Point, Rectangle, Size, mouse};
use serde_json::{Value, json};

mod common;
mod headless;
use common::{app_with_history, dispatch, user};
use headless::Harness;

const GUILD_CREATE: &str = include_str!("../../../fixtures/gateway/guild_create.json");
/// "Forked", the `READY` guild the user owns (every permission).
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// "Second Guild" (`guild_create.json`), where `@everyone` may not change its nickname.
const SECOND: Snowflake = Snowflake(1_554_245_914_976_059_393);
/// The fixture user (`fixtures/gateway/ready.json`).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// A window tall enough for the whole page.
const TALL: Size = Size::new(1280.0, 1800.0);
const LEFT: mouse::Button = mouse::Button::Left;
/// The community's nickname, pronouns and bio of the usual answer.
const NICK: &str = "Charlie in Forked";
const MEMBER_AVATAR: &str = "1f2e3d4c5b6a7980";

/// The instance's limits: per-community profiles and banners granted or not.
fn limits(app: &mut App, per_guild: bool, banner: bool) {
    let config: LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": {
            "avatar_max_size": 10 * 1024 * 1024,
            "feature_animated_avatar": 1,
            "feature_animated_banner": u8::from(banner),
            "feature_per_guild_profiles": u8::from(per_guild),
            "max_bio_length": 320
        } }
    ] }))
    .expect("limit document");
    app.session.limits = Some(Box::new(config));
}

/// The profile answer for the own user in `guild` with this member and member profile.
fn answer(guild: Snowflake, member: &Value, member_profile: &Value) -> CoreEvent {
    let user = json!({ "id": ME.0.to_string(), "username": "charlie", "discriminator": "0001",
                       "flags": 0 });
    let mut guild_member = json!({
        "user": user,
        "roles": [],
        "joined_at": "2026-10-02T18:04:11.000Z",
    });
    for (key, value) in member.as_object().expect("an object") {
        guild_member[key] = value.clone();
    }
    let profile: UserProfileResponse = serde_json::from_value(json!({
        "user": user,
        "user_profile": { "bio": "Global bio", "pronouns": "he/him", "banner": null,
                          "banner_color": null, "accent_color": null },
        "profile_badges": [],
        "operator_pass_since": null,
        "timezone_offset": null,
        "guild_member": guild_member,
        "guild_member_profile": member_profile,
    }))
    .expect("profile answer");
    CoreEvent::Api(ApiResult::Profile {
        user_id: ME,
        guild_id: Some(guild),
        profile: Box::new(profile),
    })
}

/// Logged in with "Forked" and "Second Guild", Settings → Profile open, the instance's
/// limits as said, the community `guild` chosen and its profile answered with `member` and
/// `member_profile`.
fn scoped_with(
    guild: Snowflake,
    per_guild: bool,
    banner: bool,
    member: &Value,
    member_profile: &Value,
) -> App {
    let mut app = app_with_history(Vec::new());
    app.apply(CoreEvent::Gateway(dispatch(GUILD_CREATE)));
    limits(&mut app, per_guild, banner);
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    let effects = app.apply(CoreEvent::User(UserAction::Profile(
        ProfileAction::SelectScope(ProfileScope::Community(guild)),
    )));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::FetchProfile {
                    guild_id: Some(_),
                    ..
                },
                ..
            }
        )),
        "the community's profile is asked for"
    );
    app.apply(answer(guild, member, member_profile));
    assert!(
        matches!(selectors::community(&app), Some(CommunityPage::Ready(_))),
        "the form is filled"
    );
    app
}

/// Forked with everything granted, its member with a nickname and a custom avatar, the
/// member profile with pronouns and a bio.
fn scoped() -> App {
    scoped_with(
        FORKED,
        true,
        true,
        &json!({ "nick": NICK, "avatar": MEMBER_AVATAR }),
        &json!({ "bio": "Community bio", "pronouns": "she/her", "banner": null,
                 "accent_color": null }),
    )
}

fn ready(app: &App) -> CommunityForm {
    match selectors::community(app) {
        Some(CommunityPage::Ready(form)) => *form,
        other => panic!("not a ready page: {other:?}"),
    }
}

fn send(state: &mut State, message: profile::Message, app: &App) -> Outcome {
    let message = Message::Profile(message);
    settings::apply_local(state, &message);
    settings::update_with(state, message, app)
}

fn action(outcome: &Outcome) -> Option<&UserAction> {
    match outcome {
        Outcome::Action(action) => Some(action),
        _ => None,
    }
}

fn is_community(outcome: &Outcome, expected: &CommunityField) -> bool {
    matches!(
        action(outcome),
        Some(UserAction::Profile(ProfileAction::Community(field))) if field == expected
    )
}

/// Applies the outcome's action to the store; the effects it leaves.
fn apply(app: &mut App, outcome: Outcome) -> Vec<Effect> {
    match outcome {
        Outcome::Action(action) => app.apply(CoreEvent::User(action)),
        other => panic!("an action: {other:?}"),
    }
}

fn draft(app: &App) -> &flaxative_core::profile_edit::community::CommunityDraft {
    &app.profile_edit
        .community
        .as_ref()
        .and_then(|edit| edit.form.as_ref())
        .expect("a community form")
        .draft
}

fn placed(app: &App, state: &State, size: Size) -> Vec<(String, Rectangle)> {
    let media = media::State::default();
    let mut harness = Harness::sized(size);
    let mut frame = harness.frame(settings::view_local(app, state, &media));
    harness.placed(&mut frame)
}

fn texts(app: &App, state: &State) -> Vec<String> {
    placed(app, state, TALL)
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

fn click(app: &App, state: &State, label: &str) -> Vec<Message> {
    let media = media::State::default();
    let mut harness = Harness::sized(TALL);
    let mut frame = harness.frame(settings::view_local(app, state, &media));
    let at = bounds_of(&harness.placed(&mut frame), label).center();
    harness.click(&mut frame, at, LEFT)
}

/// The messages a click on the radio of `slot`'s choice `mode` sends: on its label, the
/// line above its description (the radio draws its label itself).
fn click_radio(app: &App, state: &State, slot: ImageSlot, mode: AssetMode) -> Vec<Message> {
    let descriptions = match slot {
        ImageSlot::Avatar => profile::AVATAR_MODE_DESCRIPTIONS,
        ImageSlot::Banner => profile::BANNER_MODE_DESCRIPTIONS,
    };
    let description = match mode {
        AssetMode::Inherit => descriptions[0],
        AssetMode::Custom => descriptions[1],
        AssetMode::Unset => descriptions[2],
    };
    let media = media::State::default();
    let mut harness = Harness::sized(TALL);
    let mut frame = harness.frame(settings::view_local(app, state, &media));
    let line = bounds_of(&harness.placed(&mut frame), description);
    harness.click(&mut frame, Point::new(line.x + 10.0, line.y - 12.0), LEFT)
}

/// What typing "x" into the input under the label `label` sends.
fn type_into(app: &App, label: &str) -> Vec<Message> {
    let media = media::State::default();
    let state = State::default();
    let mut harness = Harness::sized(TALL);
    let mut frame = harness.frame(settings::view_local(app, &state, &media));
    let title = bounds_of(&harness.placed(&mut frame), label);
    // The 40 px input, 6 px under its 20 px label.
    let at = Point::new(title.x + 120.0, title.y + title.height + 6.0 + 20.0);
    let mut published = harness.click(&mut frame, at, LEFT);
    published.extend(harness.event(&mut frame, at, &typed_x()));
    published
}

/// What typing "x" into "About me" sends.
fn type_into_bio(app: &App) -> Vec<Message> {
    let media = media::State::default();
    let state = State::default();
    let mut harness = Harness::sized(TALL);
    let mut frame = harness.frame(settings::view_local(app, &state, &media));
    let about = bounds_of(&harness.placed(&mut frame), profile::ABOUT_ME);
    // Inside the editor, under the label (20 px line, 8 px gap).
    let in_bio = Point::new(about.x + 40.0, about.y + about.height + 8.0 + 30.0);
    let mut published = harness.click(&mut frame, in_bio, LEFT);
    published.extend(harness.event(&mut frame, in_bio, &typed_x()));
    published
}

/// A key press typing "x".
fn typed_x() -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Character("x".into()),
        modified_key: keyboard::Key::Character("x".into()),
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: Some("x".into()),
        repeat: false,
    })
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let picture = ::image::RgbaImage::from_pixel(width, height, ::image::Rgba([40, 90, 200, 255]));
    let mut bytes = Vec::new();
    ::image::DynamicImage::ImageRgba8(picture)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            ::image::ImageFormat::Png,
        )
        .expect("encode");
    bytes
}

fn picked(id: u64, name: &str, size: usize) -> FileRef {
    FileRef {
        id,
        source: FileSource::Path(format!("/tmp/{name}").into()),
        name: name.to_owned(),
        size: size as u64,
        content_type: "image/png".to_owned(),
    }
}

/// Picks `bytes` as `slot`'s picture, reads them and saves the crop; the shell names the
/// cropped picture `named`: the outcome of that.
fn pick_crop_and_save(
    app: &App,
    state: &mut State,
    slot: ImageSlot,
    bytes: Vec<u8>,
    named: &FileRef,
) -> Outcome {
    let file = picked(named.id - 1, "picked.png", bytes.len());
    let outcome = send(
        state,
        profile::Message::Picked(slot, Some(file.clone())),
        app,
    );
    assert!(
        matches!(outcome, Outcome::ReadProfileImage(_)),
        "{outcome:?}"
    );
    let outcome = send(
        state,
        profile::Message::Read {
            slot,
            file,
            bytes: Some(Arc::new(bytes)),
        },
        app,
    );
    assert!(matches!(outcome, Outcome::None), "the crop: {outcome:?}");
    assert!(state.profile.crop.is_some(), "the crop step is open");
    let outcome = send(state, profile::Message::Crop(CropMessage::CropSave), app);
    assert!(
        matches!(outcome, Outcome::KeepCroppedAvatar(_)),
        "{outcome:?}"
    );
    send(state, profile::Message::Cropped(named.clone()), app)
}

#[test]
fn rows_in_order() {
    let app = scoped();
    let placed = placed(&app, &State::default(), TALL);
    let y = |label: &str| bounds_of(&placed, label).y;
    let order = [
        profile::COMMUNITY_NICKNAME,
        profile::PRONOUNS,
        profile::AVATAR,
        profile::BANNER,
        profile::ACCENT_COLOR,
        profile::ABOUT_ME,
    ];
    for pair in order.windows(2) {
        assert!(y(pair[0]) < y(pair[1]), "{} above {}", pair[0], pair[1]);
    }
    let texts: Vec<&str> = placed.iter().map(|(text, _)| text.as_str()).collect();
    // The global page's rows are not drawn, nor the notice (the feature is granted).
    for absent in [
        profile::DISPLAY_NAME,
        profile::USERNAME,
        profile::NOT_ENABLED_NOTICE,
    ] {
        assert!(!texts.contains(&absent), "{absent}: {texts:?}");
    }
}

#[test]
fn nickname_field() {
    let app = scoped();
    let form = ready(&app);
    // The placeholder is the display name, the value the member's nickname.
    let me = app.session.user().expect("logged in");
    let display = me
        .global_name
        .clone()
        .unwrap_or_else(|| me.username.clone());
    assert_eq!(form.nick_placeholder, display);
    assert_eq!(form.nick, NICK);
    let shown = texts(&app, &State::default());
    assert!(shown.iter().any(|text| text == profile::NICKNAME_FOOTER));
    assert!(
        !shown
            .iter()
            .any(|text| text == profile::NICKNAME_NOT_ALLOWED)
    );
    // Typing edits it.
    let typed = type_into(&app, profile::COMMUNITY_NICKNAME);
    assert!(
        typed
            .iter()
            .any(|message| matches!(message, Message::Profile(profile::Message::Nick(_)))),
        "{typed:?}"
    );
    let mut state = State::default();
    let outcome = send(&mut state, profile::Message::Nick("Chaz".to_owned()), &app);
    assert!(is_community(
        &outcome,
        &CommunityField::Nick("Chaz".to_owned())
    ));
    // Without CHANGE_NICKNAME: greyed, the other footer, and typing sends nothing.
    let app = scoped_with(
        SECOND,
        true,
        true,
        &json!({ "nick": null }),
        &json!({ "bio": null, "pronouns": null, "banner": null, "accent_color": null }),
    );
    assert!(!ready(&app).can_change_nick);
    let shown = texts(&app, &State::default());
    assert!(
        shown
            .iter()
            .any(|text| text == profile::NICKNAME_NOT_ALLOWED)
    );
    assert!(!shown.iter().any(|text| text == profile::NICKNAME_FOOTER));
    let typed = type_into(&app, profile::COMMUNITY_NICKNAME);
    assert!(
        !typed
            .iter()
            .any(|message| matches!(message, Message::Profile(profile::Message::Nick(_)))),
        "{typed:?}"
    );
    // Pronouns still take typing there.
    let typed = type_into(&app, profile::PRONOUNS);
    assert!(
        typed.iter().any(|message| matches!(
            message,
            Message::Profile(profile::Message::CommunityPronouns(_))
        )),
        "{typed:?}"
    );
}

#[test]
fn mode_radios() {
    let mut app = scoped();
    let state = State::default();
    let shown = texts(&app, &state);
    for description in profile::AVATAR_MODE_DESCRIPTIONS
        .iter()
        .chain(profile::BANNER_MODE_DESCRIPTIONS.iter())
    {
        assert!(
            shown.iter().any(|text| text == description),
            "{description}"
        );
    }
    // The server's choices: a custom avatar, the global banner.
    let form = ready(&app);
    assert_eq!(form.avatar, AssetMode::Custom);
    assert_eq!(form.banner, AssetMode::Inherit);
    // "Don't show" and "Use global profile" are modes; avatar first, banner second.
    assert_eq!(
        click_radio(&app, &state, ImageSlot::Avatar, AssetMode::Unset),
        [Message::Profile(profile::Message::Mode(
            ImageSlot::Avatar,
            AssetMode::Unset
        ))]
    );
    assert_eq!(
        click_radio(&app, &state, ImageSlot::Banner, AssetMode::Unset),
        [Message::Profile(profile::Message::Mode(
            ImageSlot::Banner,
            AssetMode::Unset
        ))]
    );
    assert_eq!(
        click_radio(&app, &state, ImageSlot::Avatar, AssetMode::Inherit),
        [Message::Profile(profile::Message::Mode(
            ImageSlot::Avatar,
            AssetMode::Inherit
        ))]
    );
    let mut state = State::default();
    let outcome = send(
        &mut state,
        profile::Message::Mode(ImageSlot::Avatar, AssetMode::Unset),
        &app,
    );
    assert!(is_community(
        &outcome,
        &CommunityField::AvatarMode(AssetMode::Unset)
    ));
    apply(&mut app, outcome);
    assert_eq!(draft(&app).avatar, AssetChoice::Unset);
    // "Use custom image" opens the source picker and sends no action.
    let clicked = click_radio(&app, &state, ImageSlot::Banner, AssetMode::Custom);
    assert_eq!(
        clicked,
        [Message::Profile(profile::Message::Change(
            ImageSlot::Banner
        ))]
    );
    let outcome = send(
        &mut state,
        profile::Message::Change(ImageSlot::Banner),
        &app,
    );
    assert!(matches!(outcome, Outcome::None), "{outcome:?}");
    assert_eq!(state.profile.source, Some(ImageSlot::Banner));
    assert_eq!(ready(&app).banner, AssetMode::Inherit, "nothing changed");
    let outcome = send(
        &mut state,
        profile::Message::Mode(ImageSlot::Avatar, AssetMode::Custom),
        &app,
    );
    assert!(matches!(outcome, Outcome::None), "{outcome:?}");
    assert_eq!(state.profile.source, Some(ImageSlot::Avatar));
    // Without banners: the banner's "Use custom image" is greyed and sends nothing; the
    // avatar's still works.
    let app = scoped_with(
        FORKED,
        true,
        false,
        &json!({ "nick": null }),
        &json!({ "bio": null, "pronouns": null, "banner": null, "accent_color": null }),
    );
    let state = State::default();
    assert!(click_radio(&app, &state, ImageSlot::Banner, AssetMode::Custom).is_empty());
    assert_eq!(
        click_radio(&app, &state, ImageSlot::Avatar, AssetMode::Custom),
        [Message::Profile(profile::Message::Change(
            ImageSlot::Avatar
        ))]
    );
    let mut state = State::default();
    let outcome = send(
        &mut state,
        profile::Message::Change(ImageSlot::Banner),
        &app,
    );
    assert!(matches!(outcome, Outcome::None));
    assert_eq!(state.profile.source, None, "no picker for a greyed choice");
}

#[test]
fn a_greyed_custom_choice_stays_checked() {
    // The server has a custom avatar, the instance no longer grants per-community profiles:
    // the choice is drawn checked, greyed, and the buttons under it are off.
    let app = scoped_with(
        FORKED,
        false,
        true,
        &json!({ "nick": null, "avatar": MEMBER_AVATAR }),
        &json!({ "bio": null, "pronouns": null, "banner": null, "accent_color": null }),
    );
    let form = ready(&app);
    assert_eq!(form.avatar, AssetMode::Custom);
    assert!(!form.rights.custom_avatar());
    let state = State::default();
    assert!(click_radio(&app, &state, ImageSlot::Avatar, AssetMode::Custom).is_empty());
    assert!(click(&app, &state, profile::CHANGE_AVATAR).is_empty());
    assert!(click(&app, &state, profile::REMOVE_AVATAR).is_empty());
    // "Use global profile" still works.
    assert_eq!(
        click_radio(&app, &state, ImageSlot::Avatar, AssetMode::Inherit),
        [Message::Profile(profile::Message::Mode(
            ImageSlot::Avatar,
            AssetMode::Inherit
        ))]
    );
}

#[test]
fn custom_mode_buttons() {
    let mut app = scoped();
    let state = State::default();
    // A custom avatar with a picture: both buttons; the banner (global): neither.
    let shown = texts(&app, &state);
    for label in [profile::CHANGE_AVATAR, profile::REMOVE_AVATAR] {
        assert!(shown.iter().any(|text| text == label), "{label}");
    }
    for label in [profile::CHANGE_BANNER, profile::REMOVE_BANNER] {
        assert!(!shown.iter().any(|text| text == label), "{label}");
    }
    // They sit under the avatar's radios, above the banner.
    let placed = placed(&app, &state, TALL);
    let change = bounds_of(&placed, profile::CHANGE_AVATAR);
    assert!(change.y > bounds_of(&placed, profile::AVATAR_MODE_DESCRIPTIONS[2]).y);
    assert!(change.y < bounds_of(&placed, profile::BANNER).y);
    assert_eq!(
        click(&app, &state, profile::CHANGE_AVATAR),
        [Message::Profile(profile::Message::Change(
            ImageSlot::Avatar
        ))]
    );
    assert_eq!(
        click(&app, &state, profile::REMOVE_AVATAR),
        [Message::Profile(profile::Message::Remove(
            ImageSlot::Avatar
        ))]
    );
    // "Remove" is "Use global profile".
    let mut state = State::default();
    let outcome = send(
        &mut state,
        profile::Message::Remove(ImageSlot::Avatar),
        &app,
    );
    assert!(
        is_community(&outcome, &CommunityField::AvatarMode(AssetMode::Inherit)),
        "{outcome:?}"
    );
    apply(&mut app, outcome);
    assert_eq!(draft(&app).avatar, AssetChoice::Inherit);
    let shown = texts(&app, &state);
    assert!(!shown.iter().any(|text| text == profile::CHANGE_AVATAR));
    // The banner the same, once a banner is picked: "Change banner" and "Remove banner".
    let named = FileRef {
        id: 41,
        source: FileSource::Clipboard(41),
        name: "image.png".to_owned(),
        size: 2048,
        content_type: "image/png".to_owned(),
    };
    let outcome = pick_crop_and_save(&app, &mut state, ImageSlot::Banner, png(900, 400), &named);
    apply(&mut app, outcome);
    let shown = texts(&app, &state);
    for label in [profile::CHANGE_BANNER, profile::REMOVE_BANNER] {
        assert!(shown.iter().any(|text| text == label), "{label}");
    }
    let outcome = send(
        &mut state,
        profile::Message::Remove(ImageSlot::Banner),
        &app,
    );
    assert!(is_community(
        &outcome,
        &CommunityField::BannerMode(AssetMode::Inherit)
    ));
}

#[test]
fn a_picked_picture_goes_to_the_community_form() {
    let mut app = scoped();
    let mut state = State::default();
    let named = FileRef {
        id: 21,
        source: FileSource::Clipboard(21),
        name: "image.png".to_owned(),
        size: 4096,
        content_type: "image/png".to_owned(),
    };
    let outcome = pick_crop_and_save(&app, &mut state, ImageSlot::Avatar, png(300, 200), &named);
    assert!(
        is_community(&outcome, &CommunityField::Avatar(named.clone())),
        "{outcome:?}"
    );
    let global_before = app.profile_edit.form.clone();
    apply(&mut app, outcome);
    assert_eq!(
        draft(&app).avatar,
        AssetChoice::Custom(ImageValue::Picked(named.clone()))
    );
    assert_eq!(
        app.profile_edit.form, global_before,
        "the global form is untouched"
    );
    assert!(state.profile.preview(named.id).is_some(), "its picture");
    // "Skip cropping" too.
    let bytes = png(128, 128);
    let file = picked(30, "square.png", bytes.len());
    send(
        &mut state,
        profile::Message::Picked(ImageSlot::Avatar, Some(file.clone())),
        &app,
    );
    send(
        &mut state,
        profile::Message::Read {
            slot: ImageSlot::Avatar,
            file: file.clone(),
            bytes: Some(Arc::new(bytes)),
        },
        &app,
    );
    let outcome = send(
        &mut state,
        profile::Message::Crop(CropMessage::CropSkip),
        &app,
    );
    assert!(is_community(&outcome, &CommunityField::Avatar(file)));
    // In the global scope the same pipeline edits the global form.
    let mut global = app_with_history(Vec::new());
    limits(&mut global, true, true);
    user(
        &mut global,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    let mut state = State::default();
    let named = FileRef { id: 51, ..named };
    let outcome = pick_crop_and_save(
        &global,
        &mut state,
        ImageSlot::Avatar,
        png(300, 200),
        &named,
    );
    assert!(
        matches!(
            action(&outcome),
            Some(UserAction::Profile(ProfileAction::Edit(ProfileField::Avatar(Some(file)))))
                if *file == named
        ),
        "{outcome:?}"
    );
}

#[test]
fn not_enabled() {
    let app = scoped_with(
        FORKED,
        false,
        true,
        &json!({ "nick": NICK }),
        &json!({ "bio": null, "pronouns": null, "banner": null, "accent_color": null }),
    );
    let state = State::default();
    let placed = placed(&app, &state, TALL);
    let notice = bounds_of(&placed, profile::NOT_ENABLED_NOTICE);
    assert!(notice.y > bounds_of(&placed, profile::PRONOUNS).y);
    assert!(notice.y < bounds_of(&placed, profile::AVATAR).y);
    // "Use custom image" greyed twice; the modes still work.
    assert!(click_radio(&app, &state, ImageSlot::Avatar, AssetMode::Custom).is_empty());
    assert!(click_radio(&app, &state, ImageSlot::Banner, AssetMode::Custom).is_empty());
    assert_eq!(
        click_radio(&app, &state, ImageSlot::Banner, AssetMode::Unset),
        [Message::Profile(profile::Message::Mode(
            ImageSlot::Banner,
            AssetMode::Unset
        ))]
    );
    // The nickname and the pronouns are live; the bio is not.
    assert!(
        type_into(&app, profile::COMMUNITY_NICKNAME)
            .iter()
            .any(|message| matches!(message, Message::Profile(profile::Message::Nick(_))))
    );
    let published = type_into_bio(&app);
    assert!(published.is_empty(), "the bio takes nothing: {published:?}");
    // At half opacity, disabled (the rich field's look, `not_enabled_greys_the_field`).
    let model = profile::bio_model(&app);
    assert!(model.dimmed && model.disabled, "{model:?}");
    // The colour field is disabled with the bio.
    assert!(!ready(&app).rights.per_guild);
    // Typed colours and bios do not reach the draft either (the store's rule).
    let mut app = app.clone();
    let mut state = State::default();
    let outcome = send(
        &mut state,
        profile::Message::CommunityBio("Hi".to_owned()),
        &app,
    );
    apply(&mut app, outcome);
    let outcome = send(
        &mut state,
        profile::Message::CommunityAccent(0x11_2233),
        &app,
    );
    apply(&mut app, outcome);
    assert_eq!(draft(&app).bio, "");
    assert!(selectors::bar(&app).is_none(), "nothing to save");
}

#[test]
fn bio() {
    let mut app = scoped();
    // Typing goes through the rich field (`community_bio_is_the_rich_field`).
    let typed = type_into_bio(&app);
    assert!(
        typed
            .iter()
            .any(|message| matches!(message, Message::Profile(profile::Message::BioField(_)))),
        "{typed:?}"
    );
    let mut state = State::default();
    let outcome = send(
        &mut state,
        profile::Message::CommunityBio("a\u{1F600}".to_owned()),
        &app,
    );
    assert!(is_community(
        &outcome,
        &CommunityField::Bio("a\u{1F600}".to_owned())
    ));
    apply(&mut app, outcome);
    // One letter and one astral character: 3 UTF-16 units of the 320.
    let form = ready(&app);
    assert_eq!(form.bio_max, 320);
    let shown = texts(&app, &state);
    assert!(shown.iter().any(|text| text == "317"), "{shown:?}");
    // The placeholder is the global bio when there is one (none in the fixture: the global
    // form's).
    assert_eq!(
        form.bio_placeholder.as_deref(),
        app.session
            .user()
            .and_then(|me| me.bio.as_deref())
            .map(str::trim)
            .filter(|bio| !bio.is_empty())
    );
    let mut me = app.session.user().expect("logged in").clone();
    me.bio = Some("Global bio".to_owned());
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me))));
    assert_eq!(ready(&app).bio_placeholder.as_deref(), Some("Global bio"));
    // The accent colour and its reset.
    let outcome = send(
        &mut state,
        profile::Message::CommunityAccent(0x11_2233),
        &app,
    );
    assert!(is_community(
        &outcome,
        &CommunityField::AccentColor(Some(0x11_2233))
    ));
    let outcome = send(&mut state, profile::Message::CommunityAccentReset, &app);
    assert!(is_community(&outcome, &CommunityField::AccentColor(None)));
}

#[test]
fn errors_under_their_fields() {
    let mut app = scoped();
    app.profile_edit
        .community
        .as_mut()
        .expect("community")
        .errors = CommunityFieldErrors {
        nick: Some("Nickname refused.".to_owned()),
        pronouns: Some("Pronouns refused.".to_owned()),
        bio: Some("Bio refused.".to_owned()),
        accent_color: Some("Colour refused.".to_owned()),
        avatar: Some("Avatar refused.".to_owned()),
        banner: Some("Banner refused.".to_owned()),
    };
    let placed = placed(&app, &State::default(), TALL);
    let y = |label: &str| bounds_of(&placed, label).y;
    let order = [
        profile::COMMUNITY_NICKNAME,
        "Nickname refused.",
        profile::PRONOUNS,
        "Pronouns refused.",
        profile::AVATAR,
        "Avatar refused.",
        profile::BANNER,
        "Banner refused.",
        profile::ACCENT_COLOR,
        "Colour refused.",
        profile::ABOUT_ME,
        "Bio refused.",
        profile::BIO_DESCRIPTION,
    ];
    for pair in order.windows(2) {
        assert!(y(pair[0]) < y(pair[1]), "{} above {}", pair[0], pair[1]);
    }
}

#[test]
fn a_refused_picture_shows_the_alert() {
    let mut app = scoped();
    let mut state = State::default();
    // Over the limit: the store refuses it as picked (the page does not read it).
    let huge = picked(60, "huge.png", 11 * 1024 * 1024);
    let outcome = send(
        &mut state,
        profile::Message::Picked(ImageSlot::Avatar, Some(huge.clone())),
        &app,
    );
    assert!(is_community(&outcome, &CommunityField::Avatar(huge)));
    apply(&mut app, outcome);
    let notice = app
        .profile_edit
        .community
        .as_ref()
        .and_then(|edit| edit.notice)
        .expect("refused");
    assert!(matches!(
        notice,
        ImageNotice::TooLarge {
            slot: ImageSlot::Avatar,
            ..
        }
    ));
    assert!(
        app.profile_edit.notice.is_none(),
        "the global form's is not"
    );
    let shown = texts(&app, &state);
    assert!(
        shown.iter().any(|text| text == COULDNT_UPLOAD_AVATAR),
        "{shown:?}"
    );
    assert!(shown.contains(&notice.message()));
    // The draft stays.
    assert_eq!(
        draft(&app).avatar,
        AssetChoice::Custom(ImageValue::Server(Some(MEMBER_AVATAR.to_owned())))
    );
    // "Close" and Escape dismiss it, through the scope's form.
    assert_eq!(
        click(&app, &state, profile::CLOSE),
        [Message::Profile(profile::Message::DismissNotice)]
    );
    assert!(profile::takes_escape(&state.profile, &app));
    let escaped = profile::escape(&mut state.profile, &app).expect("Escape is taken");
    let [action] = escaped.as_slice() else {
        panic!("one action: {escaped:?}");
    };
    assert!(matches!(
        action,
        UserAction::Profile(ProfileAction::DismissNotice)
    ));
    app.apply(CoreEvent::User(action.clone()));
    assert!(
        !texts(&app, &state)
            .iter()
            .any(|text| text == COULDNT_UPLOAD_AVATAR)
    );
}

#[test]
fn locked_form() {
    let mut app = scoped();
    let mut me = app.session.user().expect("logged in").clone();
    me.account_tier = Some("unverified".to_owned());
    me.verification_need = Some("confirm_email".to_owned());
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me))));
    let state = State::default();
    let shown = texts(&app, &state);
    assert!(
        shown
            .iter()
            .any(|text| text == CONFIRM_EMAIL_TO_EDIT_COMMUNITY),
        "{shown:?}"
    );
    for slot in [ImageSlot::Avatar, ImageSlot::Banner] {
        for mode in [AssetMode::Inherit, AssetMode::Custom, AssetMode::Unset] {
            assert!(
                click_radio(&app, &state, slot, mode).is_empty(),
                "{slot:?} {mode:?} is disabled"
            );
        }
    }
    for label in [profile::CHANGE_AVATAR, profile::REMOVE_AVATAR] {
        assert!(click(&app, &state, label).is_empty(), "{label} is disabled");
    }
    for label in [profile::COMMUNITY_NICKNAME, profile::PRONOUNS] {
        assert!(type_into(&app, label).is_empty(), "{label} takes nothing");
    }
}

#[test]
fn preview_covers_the_picked_picture() {
    let mut app = scoped();
    let mut state = State::default();
    let pictures = profile::pictures(&state.profile, &app);
    assert!(
        pictures.avatar.is_none() && pictures.banner.is_none(),
        "nothing picked"
    );
    let avatar = FileRef {
        id: 71,
        source: FileSource::Clipboard(71),
        name: "image.png".to_owned(),
        size: 4096,
        content_type: "image/png".to_owned(),
    };
    let outcome = pick_crop_and_save(&app, &mut state, ImageSlot::Avatar, png(300, 200), &avatar);
    apply(&mut app, outcome);
    let banner = FileRef { id: 73, ..avatar };
    let outcome = pick_crop_and_save(&app, &mut state, ImageSlot::Banner, png(900, 400), &banner);
    apply(&mut app, outcome);
    let pictures = profile::pictures(&state.profile, &app);
    assert!(pictures.avatar.is_some(), "the picked avatar");
    assert!(pictures.banner.is_some(), "the picked banner");
    // "Don't show": the default avatar and no banner, no picture over them.
    for slot in [ImageSlot::Avatar, ImageSlot::Banner] {
        let outcome = send(
            &mut state,
            profile::Message::Mode(slot, AssetMode::Unset),
            &app,
        );
        apply(&mut app, outcome);
    }
    let pictures = profile::pictures(&state.profile, &app);
    assert!(pictures.avatar.is_none() && pictures.banner.is_none());
    let card = selectors::preview(&app);
    assert!(
        matches!(card.avatar, Avatar::Default(_)),
        "{:?}",
        card.avatar
    );
    assert!(card.banner.is_none());
    // The card names the community's nickname.
    let shown = texts(&app, &state);
    assert!(
        shown.iter().filter(|text| *text == NICK).count() >= 1,
        "{shown:?}"
    );
}

#[test]
fn debug_hides_the_texts() {
    for message in [
        profile::Message::Nick(NICK.to_owned()),
        profile::Message::CommunityPronouns("she/her".to_owned()),
        profile::Message::CommunityBio("Community bio".to_owned()),
    ] {
        let printed = format!("{message:?}");
        for secret in [NICK, "she/her", "Community bio"] {
            assert!(!printed.contains(secret), "{printed}");
        }
    }
}

/// The screen's state following the store, as the shell keeps it after every snapshot.
fn synced(app: &App) -> State {
    let mut state = State::default();
    let _ = settings::sync(&mut state, app);
    state
}

/// The bounds of the one container `id` of the page.
fn container(app: &App, state: &State, id: &'static str) -> Rectangle {
    let media = media::State::default();
    let mut harness = Harness::sized(TALL);
    let mut frame = harness.frame(settings::view_local(app, state, &media));
    let found = harness.containers(&mut frame, id);
    assert_eq!(found.len(), 1, "one {id}: {found:?}");
    found[0]
}

/// What a click at `at` on the page sends.
fn click_at(app: &App, state: &State, at: Point) -> Vec<Message> {
    let media = media::State::default();
    let mut harness = Harness::sized(TALL);
    let mut frame = harness.frame(settings::view_local(app, state, &media));
    harness.click(&mut frame, at, LEFT)
}

fn paste(text: &str) -> profile::Message {
    profile::Message::BioField(rich_field::Message::Edit(Action::Edit(Edit::Paste(
        Arc::new(text.to_owned()),
    ))))
}

/// The sum of the red, green and blue of the pixels inside `bounds`.
fn brightness(pixels: &[u8], bounds: Rectangle) -> u64 {
    let mut sum = 0;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "small positive coordinates"
    )]
    for y in bounds.y as usize..(bounds.y + bounds.height) as usize {
        for x in bounds.x as usize..(bounds.x + bounds.width) as usize {
            let [r, g, b, _] = headless::pixel(pixels, x, y);
            sum += u64::from(r) + u64::from(g) + u64::from(b);
        }
    }
    sum
}

/// The community's "About me" is the global page's rich field: the community's bio in the
/// box, the emoji button opening the picker for the bio, the counter against 320, and an
/// edit that writes the community draft alone (Bio editor plan Task 12; spec §5.11).
#[test]
fn community_bio_is_the_rich_field() {
    let mut app = scoped();
    let global_before = selectors::page(&app).bio;
    let mut state = synced(&app);
    let model = profile::bio_model(&app);
    assert_eq!(app.profile_edit.bio.owner, BioOwner::Community(FORKED));
    assert_eq!(model.max, 320);
    assert_eq!(model.text, "Community bio");
    assert!(!model.disabled && !model.dimmed, "{model:?}");
    assert_eq!(state.profile.bio.text(), "Community bio");
    // The counter inside the field: 320 less the 13 units of "Community bio".
    let shown = texts(&app, &state);
    assert!(shown.iter().any(|text| text == "307"), "{shown:?}");
    let wrapper = container(&app, &state, rich_field::WRAPPER_ID);
    let placed = placed(&app, &state, TALL);
    assert!(wrapper.y > bounds_of(&placed, profile::ABOUT_ME).y);
    assert!(wrapper.y < bounds_of(&placed, profile::BIO_DESCRIPTION).y);
    // The emoji button asks the shell for the picker.
    let button = container(&app, &state, rich_field::EMOJI_BUTTON_ID);
    let clicked = click_at(&app, &state, button.center());
    assert_eq!(
        clicked,
        [Message::Profile(profile::Message::BioField(
            rich_field::Message::EmojiButton(button)
        ))]
    );
    let outcome = send(
        &mut state,
        profile::Message::BioField(rich_field::Message::EmojiButton(button)),
        &app,
    );
    assert!(
        matches!(outcome, Outcome::BioPicker(at) if at == button),
        "{outcome:?}"
    );
    // Typing is the bio editor's edit, which writes the community draft only.
    let outcome = send(&mut state, paste("!"), &app);
    assert!(
        matches!(
            action(&outcome),
            Some(UserAction::Profile(ProfileAction::Bio(
                BioAction::Edited { .. }
            )))
        ),
        "{outcome:?}"
    );
    apply(&mut app, outcome);
    let _ = settings::sync(&mut state, &app);
    assert_eq!(draft(&app).bio.encode_utf16().count(), 14);
    assert!(draft(&app).bio.contains('!'));
    assert_eq!(selectors::page(&app).bio, global_before);
    let shown = texts(&app, &state);
    assert!(shown.iter().any(|text| text == "306"), "{shown:?}");
}

/// Without per-community profiles the field is at half opacity, takes no input and its
/// emoji button is inert (spec §5.10; community profiles spec §5.5).
#[test]
fn not_enabled_greys_the_field() {
    let app = scoped_with(
        FORKED,
        false,
        true,
        &json!({ "nick": NICK }),
        &json!({ "bio": "Community bio", "pronouns": null, "banner": null,
                 "accent_color": null }),
    );
    let mut state = synced(&app);
    let model = profile::bio_model(&app);
    assert!(model.dimmed && model.disabled, "{model:?}");
    assert!((rich_field::alpha(&model) - rich_field::DIMMED_ALPHA).abs() < f32::EPSILON);
    // No input.
    assert!(matches!(send(&mut state, paste("x"), &app), Outcome::None));
    assert!(type_into_bio(&app).is_empty());
    // The button is inert.
    let button = container(&app, &state, rich_field::EMOJI_BUTTON_ID);
    assert!(click_at(&app, &state, button.center()).is_empty());
    assert!(matches!(
        send(
            &mut state,
            profile::Message::BioField(rich_field::Message::EmojiButton(button)),
            &app,
        ),
        Outcome::None
    ));
    // Drawn dimmer than the same field with per-community profiles: its label, its text.
    let texts = rich_field::Texts {
        label: profile::ABOUT_ME,
        description: profile::BIO_DESCRIPTION,
    };
    let live = flaxative_core::selectors::profile_edit::BioEditorModel {
        dimmed: false,
        disabled: false,
        ..model.clone()
    };
    let mut harness = Harness::sized(Size::new(600.0, 400.0));
    let away = Point::new(5.0, 395.0);
    let mut frame = harness.frame(rich_field::view(
        &app,
        &state.profile.bio,
        &live,
        texts,
        false,
        None,
    ));
    let label = bounds_of(&harness.placed(&mut frame), profile::ABOUT_ME);
    let input = harness.containers(&mut frame, rich_field::INPUT_ID)[0];
    let full_pixels = harness.draw(&frame, away, "community_bio_live");
    let frame = harness.frame(rich_field::view(
        &app,
        &state.profile.bio,
        &model,
        texts,
        false,
        None,
    ));
    let dim_pixels = harness.draw(&frame, away, "community_bio_dimmed");
    for (what, bounds) in [("label", label), ("text", input)] {
        let full = brightness(&full_pixels, bounds);
        let dim = brightness(&dim_pixels, bounds);
        assert!(dim < full, "{what}: dimmed {dim} against {full}");
    }
    // No focus border.
    let theme = Theme::DARK;
    assert_eq!(
        rich_field::border_color(&theme, &model, true),
        theme.colors().background_modifier_accent
    );
}

/// An empty community bio shows the global bio, by name, as its placeholder; without a
/// global bio, the original's long one (spec §5.11).
#[test]
fn the_placeholder_is_the_global_bio() {
    let mut app = scoped_with(
        FORKED,
        true,
        true,
        &json!({ "nick": NICK }),
        &json!({ "bio": null, "pronouns": null, "banner": null, "accent_color": null }),
    );
    let mut me = app.session.user().expect("logged in").clone();
    me.bio = None;
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me.clone()))));
    let state = synced(&app);
    assert_eq!(
        profile::bio_model(&app).placeholder,
        selectors::BIO_PLACEHOLDER
    );
    let shown = texts(&app, &state);
    assert!(
        shown.iter().any(|text| text == selectors::BIO_PLACEHOLDER),
        "{shown:?}"
    );
    // A global bio with a mention of the user itself: shown by name.
    me.bio = Some(format!("Global **bio** for <@{}>", ME.0));
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me))));
    let state = synced(&app);
    let placeholder = profile::bio_model(&app).placeholder;
    assert!(
        placeholder.starts_with("Global **bio** for @"),
        "{placeholder}"
    );
    assert!(!placeholder.contains("<@"), "{placeholder}");
    let shown = texts(&app, &state);
    assert!(shown.contains(&placeholder), "{shown:?}");
    assert!(
        !shown.iter().any(|text| text == selectors::BIO_PLACEHOLDER),
        "{shown:?}"
    );
}
