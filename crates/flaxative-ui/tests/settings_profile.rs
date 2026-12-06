//! Settings → Profile (Profile plan, Task 9; spec §7, §8 "The page" and "The preview"): the
//! rows in the original's order (`MP/MyProfileTab.tsx:832-976`), the picks of an avatar or a
//! banner through the shell's dialog, read and crop step, the refused-image alert, the bio's
//! counter, the accent colour's reset, the two layouts and the preview card.
//!
//! The store is a real one (the form's rules are Task 5's): what a message does is checked
//! as the `UserAction` it becomes, and, applied, as the draft and the effects it leaves.

use std::sync::Arc;

use flaxative_core::admin::form::ImageValue;
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::profile_edit::images::{
    BANNERS_NOT_ENABLED, COULDNT_UPLOAD_AVATAR, COULDNT_UPLOAD_BANNER,
};
use flaxative_core::profile_edit::username::CHANGE_YOUR_USERNAME;
use flaxative_core::profile_edit::{
    ImageNotice, ImageSlot, ProfileAction, ProfileField, UsernameAction,
};
use flaxative_core::{App, Effect, SettingsTab, UserAction};
use flaxative_ui::screens::main::dms::group_settings::Message as CropMessage;
use flaxative_ui::screens::main::media;
use flaxative_ui::screens::settings::{self, Message, Outcome, State, profile};
use fluxer_proto::Snowflake;
use fluxer_proto::limits::LimitConfig;
use iced::{Rectangle, Size, mouse};
use serde_json::json;

mod common;
mod headless;
use common::{app_with_history, user};
use headless::Harness;

/// The fixture user (`fixtures/gateway/ready.json`).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const USERNAME: &str = "charlie";
/// A window tall enough for the whole page.
const TALL: Size = Size::new(1280.0, 1400.0);

/// Logged in, Settings → Profile open (the store builds the form).
fn on_profile() -> App {
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    assert!(app.profile_edit.form.is_some(), "the tab builds the form");
    app
}

/// The instance grants (or not) animated avatars and banners.
fn grant(app: &mut App, animated_avatar: bool, banner: bool) {
    let config: LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": {
            "avatar_max_size": 10 * 1024 * 1024,
            "feature_animated_avatar": u8::from(animated_avatar),
            "feature_animated_banner": u8::from(banner),
            "max_bio_length": 320
        } }
    ] }))
    .expect("limit document");
    app.session.limits = Some(Box::new(config));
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

/// A two-frame GIF: an animated picture.
fn gif() -> Vec<u8> {
    use ::image::codecs::gif::{GifEncoder, Repeat};
    use ::image::{Delay, Frame, Rgba, RgbaImage};
    let mut bytes = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut bytes);
        encoder.set_repeat(Repeat::Infinite).expect("repeat");
        for color in [[255, 0, 0, 255], [0, 0, 255, 255]] {
            let frame = Frame::from_parts(
                RgbaImage::from_pixel(32, 32, Rgba(color)),
                0,
                0,
                Delay::from_numer_denom_ms(100, 1),
            );
            encoder.encode_frame(frame).expect("frame");
        }
    }
    bytes
}

fn picked(id: u64, name: &str, content_type: &str, size: usize) -> FileRef {
    FileRef {
        id,
        source: FileSource::Path(format!("/tmp/{name}").into()),
        name: name.to_owned(),
        size: size as u64,
        content_type: content_type.to_owned(),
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

fn is_edit(outcome: &Outcome, expected: &ProfileField) -> bool {
    matches!(
        action(outcome),
        Some(UserAction::Profile(ProfileAction::Edit(field))) if field == expected
    )
}

/// Applies the outcome's action to the store; the effects it leaves.
fn apply(app: &mut App, outcome: Outcome) -> Vec<Effect> {
    match outcome {
        Outcome::Action(action) => app.apply(flaxative_core::CoreEvent::User(action)),
        other => panic!("an action: {other:?}"),
    }
}

fn any_request(effects: &[Effect]) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::Api { .. }))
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

/// The messages a click on `label` sends.
fn click(app: &App, state: &State, label: &str) -> Vec<Message> {
    let media = media::State::default();
    let mut harness = Harness::sized(TALL);
    let mut frame = harness.frame(settings::view_local(app, state, &media));
    let at = bounds_of(&harness.placed(&mut frame), label).center();
    harness.click(&mut frame, at, mouse::Button::Left)
}

/// Picks `file` as the avatar and reads `bytes` for it: the outcome of the read.
fn pick_and_read(app: &App, state: &mut State, file: &FileRef, bytes: Vec<u8>) -> Outcome {
    let outcome = send(
        state,
        profile::Message::Picked(ImageSlot::Avatar, Some(file.clone())),
        app,
    );
    let Outcome::ReadProfileImage(request) = outcome else {
        panic!("a read: {outcome:?}");
    };
    assert_eq!(request.file, *file);
    assert_eq!(request.slot, ImageSlot::Avatar);
    send(
        state,
        profile::Message::Read {
            slot: ImageSlot::Avatar,
            file: file.clone(),
            bytes: Some(Arc::new(bytes)),
        },
        app,
    )
}

#[test]
fn rows_in_the_originals_order() {
    let mut app = on_profile();
    grant(&mut app, false, true);
    // This instance's unique usernames: the name without a tag, and the button.
    app.session.unique_usernames = true;
    let placed = placed(&app, &State::default(), TALL);
    let order = [
        profile::PROFILE_CUSTOMIZATION,
        profile::DESCRIPTION,
        profile::USERNAME,
        profile::DISPLAY_NAME,
        profile::PRONOUNS,
        profile::PROFILE_LOCAL_TIME,
        profile::EDIT_LOCAL_TIME,
        profile::AVATAR,
        profile::CHANGE_AVATAR,
        profile::BANNER,
        profile::CHANGE_BANNER,
        profile::ACCENT_COLOR,
        profile::ACCENT_COLOR_DESCRIPTION,
        profile::ABOUT_ME,
        profile::BIO_DESCRIPTION,
    ];
    let ys: Vec<f32> = order
        .iter()
        .map(|label| bounds_of(&placed, label).y)
        .collect();
    for (pair, labels) in ys.windows(2).zip(order.windows(2)) {
        assert!(pair[0] < pair[1], "{labels:?} at {pair:?}");
    }
    // The username row: the name and "Change username" on an instance with unique names.
    assert!(
        placed.iter().any(|(text, _)| text == USERNAME),
        "{placed:?}"
    );
    assert!(
        placed
            .iter()
            .any(|(text, _)| text == profile::CHANGE_USERNAME),
        "{placed:?}"
    );
    // The badges section stays a placeholder.
    assert!(
        placed.iter().any(|(text, _)| text == "Badges"),
        "{placed:?}"
    );
}

/// Profile local time (#1094): "Edit profile local time" opens the modal over the page; a
/// zone picked and a switch go into the form (saved with the bar); Escape closes it.
#[test]
fn local_time_modal_edits_the_form() {
    use fluxer_proto::{PROFILE_FIELD_EVERYONE, PROFILE_FIELD_MUTUAL_GUILDS};
    let mut app = on_profile();
    let mut state = State::default();
    let clicked = click(&app, &state, profile::EDIT_LOCAL_TIME);
    assert_eq!(clicked, [Message::Profile(profile::Message::OpenLocalTime)]);
    assert!(matches!(
        send(&mut state, profile::Message::OpenLocalTime, &app),
        Outcome::None
    ));
    let shown = texts(&app, &state);
    for line in [
        profile::TIME_ZONE_PRIVACY_NOTE,
        profile::TIME_ZONE,
        profile::TIME_ZONE_HELP,
        profile::EVERYONE,
        profile::FRIENDS,
        profile::COMMUNITY_MEMBERS,
    ] {
        assert!(shown.iter().any(|text| text == line), "{line}: {shown:?}");
    }
    let outcome = send(
        &mut state,
        profile::Message::TimeZone(Some("Asia/Tokyo".to_owned())),
        &app,
    );
    assert!(is_edit(
        &outcome,
        &ProfileField::Timezone(Some("Asia/Tokyo".to_owned()))
    ));
    assert!(
        !any_request(&apply(&mut app, outcome)),
        "saved with the bar"
    );
    let outcome = send(
        &mut state,
        profile::Message::LocalTimePrivacy(PROFILE_FIELD_EVERYONE, false),
        &app,
    );
    let _ = apply(&mut app, outcome);
    let outcome = send(
        &mut state,
        profile::Message::LocalTimePrivacy(PROFILE_FIELD_MUTUAL_GUILDS, true),
        &app,
    );
    let _ = apply(&mut app, outcome);
    let page = flaxative_core::selectors::profile_edit::page(&app);
    assert_eq!(page.timezone.as_deref(), Some("Asia/Tokyo"));
    assert_eq!(page.timezone_privacy, PROFILE_FIELD_MUTUAL_GUILDS);
    assert!(flaxative_core::selectors::profile_edit::bar(&app).is_some());
    // The field names it as the list does.
    let tokyo = flaxative_core::profile_edit::time_zone("Asia/Tokyo").expect("listed");
    assert!(tokyo.label.starts_with("UTC+09:00 ") && tokyo.label.contains("Tokyo"));
    assert!(profile::takes_escape(&state.profile, &app));
    assert!(profile::escape(&mut state.profile, &app).is_some());
    assert!(!state.profile.local_time);
}

#[test]
fn change_username_opens_the_modal() {
    let mut app = on_profile();
    app.session.unique_usernames = true;
    let mut state = State::default();
    let clicked = click(&app, &state, profile::CHANGE_USERNAME);
    assert_eq!(
        clicked,
        [Message::Profile(profile::Message::ChangeUsername)]
    );
    let outcome = send(&mut state, profile::Message::ChangeUsername, &app);
    assert!(matches!(
        action(&outcome),
        Some(UserAction::Profile(ProfileAction::Username(
            UsernameAction::Open
        )))
    ));
    // Applied, the store opens the modal and the screen draws it over the page (Task 10).
    let page = texts(&app, &state);
    assert!(
        !page.iter().any(|text| text == CHANGE_YOUR_USERNAME),
        "{page:?}"
    );
    let _ = apply(&mut app, outcome);
    assert!(app.profile_edit.username.is_some(), "the modal opened");
    let shown = texts(&app, &state);
    assert!(
        shown.iter().any(|text| text == CHANGE_YOUR_USERNAME),
        "{shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == USERNAME),
        "the page under it: {shown:?}"
    );
}

/// With tags (#1093) "Change username" shows too, and the modal has the tag beside the name,
/// read-only with its tooltip without custom tags; a taken tag's confirm draws over it.
#[test]
fn change_username_with_tags_shows_the_tag() {
    use flaxative_core::profile_edit::username::{ALREADY_TAKEN, REROLL_CANCEL_LINE};
    let mut app = on_profile();
    app.session.unique_usernames = false;
    assert!(
        flaxative_core::selectors::profile_edit::page(&app)
            .username
            .can_change
    );
    let state = State::default();
    let shown = texts(&app, &state);
    assert!(
        shown.iter().any(|text| text == profile::CHANGE_USERNAME),
        "{shown:?}"
    );
    app.apply(flaxative_core::CoreEvent::User(UserAction::Profile(
        ProfileAction::Username(UsernameAction::Open),
    )));
    let shown = texts(&app, &state);
    assert!(
        shown.iter().any(|text| text == CHANGE_YOUR_USERNAME),
        "{shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == "#"),
        "the tag beside the name: {shown:?}"
    );
    app.apply(flaxative_core::CoreEvent::User(UserAction::Profile(
        ProfileAction::Username(UsernameAction::Edit("marty".to_owned())),
    )));
    app.apply(flaxative_core::CoreEvent::User(UserAction::Profile(
        ProfileAction::Username(UsernameAction::Submit),
    )));
    app.apply(flaxative_core::CoreEvent::Api(
        flaxative_core::ApiResult::UsernameTagChecked {
            username: "marty".to_owned(),
            discriminator: "0000".to_owned(),
            taken: true,
        },
    ));
    let shown = texts(&app, &state);
    for line in [ALREADY_TAKEN, REROLL_CANCEL_LINE] {
        assert!(shown.iter().any(|text| text == line), "{line}: {shown:?}");
    }
}

#[test]
fn typing_edits_the_draft_and_sends_nothing() {
    let mut app = on_profile();
    let mut state = State::default();
    for (message, field) in [
        (
            profile::Message::GlobalName("Ada".to_owned()),
            ProfileField::GlobalName("Ada".to_owned()),
        ),
        (
            profile::Message::Pronouns("she/her".to_owned()),
            ProfileField::Pronouns("she/her".to_owned()),
        ),
        (
            profile::Message::Bio("Line one\nLine two".to_owned()),
            ProfileField::Bio("Line one\nLine two".to_owned()),
        ),
    ] {
        let outcome = send(&mut state, message, &app);
        assert!(is_edit(&outcome, &field), "{outcome:?}");
        assert!(!any_request(&apply(&mut app, outcome)));
    }
    let page = flaxative_core::selectors::profile_edit::page(&app);
    assert_eq!(page.global_name, "Ada");
    assert_eq!(page.pronouns, "she/her");
    assert_eq!(page.bio, "Line one\nLine two");
}

#[test]
fn display_name_placeholder_is_the_username() {
    let mut app = on_profile();
    let mut state = State::default();
    let outcome = send(
        &mut state,
        profile::Message::GlobalName(String::new()),
        &app,
    );
    apply(&mut app, outcome);
    let page = flaxative_core::selectors::profile_edit::page(&app);
    assert_eq!(page.global_name, "");
    assert_eq!(profile::display_name_placeholder(&page), USERNAME);
}

#[test]
fn counter_counts_utf16() {
    let mut app = on_profile();
    let mut state = State::default();
    // One letter and one astral character: 3 UTF-16 units of the 320.
    let outcome = send(
        &mut state,
        profile::Message::Bio("a\u{1F600}".to_owned()),
        &app,
    );
    apply(&mut app, outcome);
    let texts = texts(&app, &state);
    assert!(texts.iter().any(|text| text == "317"), "{texts:?}");
}

#[test]
fn change_avatar_asks_for_the_dialog() {
    let app = on_profile();
    let mut state = State::default();
    let clicked = click(&app, &state, profile::CHANGE_AVATAR);
    assert_eq!(
        clicked,
        [Message::Profile(profile::Message::Change(
            ImageSlot::Avatar
        ))]
    );
    // The source picker first (#1097), then its "Upload a file".
    let outcome = send(
        &mut state,
        profile::Message::Change(ImageSlot::Avatar),
        &app,
    );
    assert!(matches!(outcome, Outcome::None), "{outcome:?}");
    let outcome = send(&mut state, profile::Message::UploadFile, &app);
    assert!(
        matches!(outcome, Outcome::PickProfileImage(ImageSlot::Avatar)),
        "{outcome:?}"
    );
}

#[test]
fn still_image_opens_the_crop() {
    let app = on_profile();
    let mut state = State::default();
    let bytes = png(300, 200);
    let file = picked(7, "me.png", "image/png", bytes.len());
    let outcome = pick_and_read(&app, &mut state, &file, bytes);
    assert!(matches!(outcome, Outcome::None), "{outcome:?}");
    assert!(state.profile.crop.is_some(), "the crop step opens");
    let texts = texts(&app, &state);
    for shown in [
        profile::CROP_TITLE,
        profile::CROP_DESCRIPTION,
        profile::SAVE_AVATAR,
    ] {
        assert!(texts.iter().any(|text| text == shown), "{shown}: {texts:?}");
    }
    // Escape closes the crop step first, telling the store nothing.
    assert!(profile::takes_escape(&state.profile, &app));
    let escaped = profile::escape(&mut state.profile, &app).expect("Escape is taken");
    assert!(escaped.is_empty(), "{escaped:?}");
    assert!(state.profile.crop.is_none());
    assert!(!profile::takes_escape(&state.profile, &app));
}

/// An animated avatar the account may send opens the crop step too (#1096); "Skip cropping"
/// sends it byte for byte.
#[test]
fn gif_opens_the_crop_and_skip_sends_it_as_picked() {
    let mut app = on_profile();
    grant(&mut app, true, false);
    let mut state = State::default();
    let bytes = gif();
    let file = picked(8, "dance.gif", "image/gif", bytes.len());
    let outcome = pick_and_read(&app, &mut state, &file, bytes);
    assert!(matches!(outcome, Outcome::None), "{outcome:?}");
    let open = state.profile.crop.as_ref().expect("the crop step");
    assert!(open.is_animated());
    assert!(open.crop.skip, "a small square: skippable");
    let outcome = send(
        &mut state,
        profile::Message::Crop(CropMessage::CropSkip),
        &app,
    );
    assert!(
        is_edit(&outcome, &ProfileField::Avatar(Some(file.clone()))),
        "{outcome:?}"
    );
    assert!(state.profile.crop.is_none());
    assert!(state.profile.preview(file.id).is_some(), "its picture");
    apply(&mut app, outcome);
    let form = app.profile_edit.form.as_ref().expect("the form");
    assert_eq!(form.draft.avatar, ImageValue::Picked(file));
}

/// Without `feature_animated_avatar`, an animated avatar is not cropped: it goes to the
/// store as picked, which refuses it with its alert (the original refuses it before the crop).
#[test]
fn gif_without_the_grant_goes_as_picked() {
    let mut app = on_profile();
    grant(&mut app, false, false);
    let mut state = State::default();
    let bytes = gif();
    let file = picked(16, "dance.gif", "image/gif", bytes.len());
    let outcome = pick_and_read(&app, &mut state, &file, bytes);
    assert!(state.profile.crop.is_none(), "no crop step");
    assert!(
        is_edit(&outcome, &ProfileField::Avatar(Some(file))),
        "{outcome:?}"
    );
}

/// `LocalFiles::describe` takes the media type from the extension first
/// (`flaxative_platform::upload_files::open`, `content_type_from_extension`), so a GIF named
/// `.png` is described as `image/png` (spec §15). The page looks at the bytes it read: an
/// animated picture is never cropped into a still; its crop crops every frame (#1096).
#[test]
fn gif_named_png_is_not_cropped_into_a_still() {
    let mut app = on_profile();
    grant(&mut app, true, false);
    let mut state = State::default();
    let bytes = gif();
    let file = picked(9, "dance.png", "image/png", bytes.len());
    let outcome = pick_and_read(&app, &mut state, &file, bytes.clone());
    assert!(matches!(outcome, Outcome::None), "{outcome:?}");
    assert!(
        state
            .profile
            .crop
            .as_ref()
            .is_some_and(profile::AvatarCrop::is_animated),
        "the crop step, animated"
    );
    send(
        &mut state,
        profile::Message::Crop(CropMessage::CropRotate),
        &app,
    );
    let outcome = send(
        &mut state,
        profile::Message::Crop(CropMessage::CropSave),
        &app,
    );
    let Outcome::CropAnimatedProfileImage { file_id, job } = outcome else {
        panic!("every frame cropped, not a still PNG: {outcome:?}");
    };
    assert_eq!(file_id, file.id);
    assert_eq!(job.bytes.as_slice(), bytes.as_slice());
    assert_eq!(job.rotation, 1);
    assert_eq!(job.max_bytes, 10 * 1024 * 1024);
}

/// The animated crop's progress shows on the save button, every button but "Cancel" off;
/// its GIF is named by the shell and goes into the draft (#1096).
#[test]
fn animated_crop_runs_then_edits_the_draft_with_the_gif() {
    use flaxative_ui::screens::main::dms::animated_crop::{self, Progress};
    let mut app = on_profile();
    grant(&mut app, true, false);
    let mut state = State::default();
    let bytes = gif();
    let file = picked(17, "dance.gif", "image/gif", bytes.len());
    pick_and_read(&app, &mut state, &file, bytes);
    send(
        &mut state,
        profile::Message::Crop(CropMessage::CropZoom(2.0)),
        &app,
    );
    let outcome = send(
        &mut state,
        profile::Message::Crop(CropMessage::CropSave),
        &app,
    );
    let Outcome::CropAnimatedProfileImage { job, .. } = outcome else {
        panic!("the animated crop: {outcome:?}");
    };
    let progress = |progress| profile::Message::CropProgress {
        file_id: file.id,
        progress,
    };
    send(&mut state, progress(Progress::Cropping(50)), &app);
    let shown = texts(&app, &state);
    assert!(shown.iter().any(|text| text == "Cropping 50%"), "{shown:?}");
    assert!(!shown.iter().any(|text| text == profile::SAVE_AVATAR));
    // While it runs, the step does not move.
    let zoom = state.profile.crop.as_ref().map(|open| open.crop.zoom);
    send(
        &mut state,
        profile::Message::Crop(CropMessage::CropZoom(3.0)),
        &app,
    );
    assert_eq!(state.profile.crop.as_ref().map(|open| open.crop.zoom), zoom);
    // Another pick's answer is let go.
    let stray = send(
        &mut state,
        profile::Message::CropProgress {
            file_id: 99,
            progress: Progress::Done(Ok(Arc::new(vec![1]))),
        },
        &app,
    );
    assert!(matches!(stray, Outcome::None), "{stray:?}");
    let gif = animated_crop::crop(&job, |_| {}).expect("the crop");
    let outcome = send(
        &mut state,
        progress(Progress::Done(Ok(Arc::new(gif.clone())))),
        &app,
    );
    let Outcome::KeepCroppedGif { gif: kept, name } = outcome else {
        panic!("the GIF for the shell: {outcome:?}");
    };
    assert_eq!(kept.as_slice(), gif.as_slice());
    assert_eq!(name, "dance.gif");
    assert!(state.profile.crop.is_none(), "the step closes");
    let named = FileRef {
        id: 18,
        source: FileSource::Clipboard(18),
        name,
        size: gif.len() as u64,
        content_type: "image/gif".to_owned(),
    };
    let outcome = send(&mut state, profile::Message::Cropped(named.clone()), &app);
    assert!(
        is_edit(&outcome, &ProfileField::Avatar(Some(named.clone()))),
        "{outcome:?}"
    );
    assert!(state.profile.preview(named.id).is_some(), "its picture");
}

/// A failed animated crop says why in "Couldn't crop image"; "Close" (or Escape) closes it.
#[test]
fn animated_crop_failure_shows_the_error() {
    use flaxative_ui::screens::main::dms::animated_crop::{self, CropError, Progress};
    let mut app = on_profile();
    grant(&mut app, true, false);
    let mut state = State::default();
    let bytes = gif();
    let file = picked(19, "dance.gif", "image/gif", bytes.len());
    pick_and_read(&app, &mut state, &file, bytes);
    send(
        &mut state,
        profile::Message::Crop(CropMessage::CropRotate),
        &app,
    );
    send(
        &mut state,
        profile::Message::Crop(CropMessage::CropSave),
        &app,
    );
    let outcome = send(
        &mut state,
        profile::Message::CropProgress {
            file_id: file.id,
            progress: Progress::Done(Err(CropError::Budget)),
        },
        &app,
    );
    assert!(matches!(outcome, Outcome::None), "{outcome:?}");
    assert!(state.profile.crop.is_none());
    let shown = texts(&app, &state);
    for text in [
        animated_crop::CROP_FAILED_TITLE,
        animated_crop::BUDGET_EXCEEDED,
    ] {
        assert!(shown.iter().any(|shown| shown == text), "{text}: {shown:?}");
    }
    assert!(profile::takes_escape(&state.profile, &app));
    profile::escape(&mut state.profile, &app).expect("Escape is taken");
    assert!(state.profile.crop_error.is_none());
}

#[test]
fn crop_save_edits_the_draft_with_the_png() {
    let mut app = on_profile();
    let mut state = State::default();
    let bytes = png(300, 200);
    let file = picked(10, "me.png", "image/png", bytes.len());
    pick_and_read(&app, &mut state, &file, bytes);
    let outcome = send(
        &mut state,
        profile::Message::Crop(CropMessage::CropSave),
        &app,
    );
    let Outcome::KeepCroppedAvatar(png) = outcome else {
        panic!("the cropped PNG for the shell: {outcome:?}");
    };
    let cropped = ::image::load_from_memory(&png).expect("a PNG");
    assert_eq!(cropped.width(), cropped.height(), "square");
    assert!(state.profile.crop.is_none(), "the step closes");
    let named = FileRef {
        id: 11,
        source: FileSource::Clipboard(11),
        name: "image.png".to_owned(),
        size: png.len() as u64,
        content_type: "image/png".to_owned(),
    };
    let outcome = send(&mut state, profile::Message::Cropped(named.clone()), &app);
    assert!(
        is_edit(&outcome, &ProfileField::Avatar(Some(named.clone()))),
        "{outcome:?}"
    );
    assert!(!any_request(&apply(&mut app, outcome)), "nothing sent");
    let form = app.profile_edit.form.as_ref().expect("the form");
    assert_eq!(form.draft.avatar, ImageValue::Picked(named.clone()));
    assert!(state.profile.preview(named.id).is_some(), "its picture");
}

#[test]
fn crop_skip_edits_the_draft_with_the_file() {
    let app = on_profile();
    let mut state = State::default();
    // Square and small: "Skip cropping" is offered.
    let bytes = png(128, 128);
    let file = picked(12, "me.png", "image/png", bytes.len());
    pick_and_read(&app, &mut state, &file, bytes);
    assert!(
        state
            .profile
            .crop
            .as_ref()
            .is_some_and(|open| open.crop.skip)
    );
    let outcome = send(
        &mut state,
        profile::Message::Crop(CropMessage::CropSkip),
        &app,
    );
    assert!(
        is_edit(&outcome, &ProfileField::Avatar(Some(file.clone()))),
        "{outcome:?}"
    );
    assert!(state.profile.crop.is_none());
    assert!(state.profile.preview(file.id).is_some());
}

#[test]
fn cancelled_dialog_changes_nothing() {
    let app = on_profile();
    let mut state = State::default();
    let outcome = send(
        &mut state,
        profile::Message::Picked(ImageSlot::Avatar, None),
        &app,
    );
    assert!(matches!(outcome, Outcome::None), "{outcome:?}");
    // A crop step cancelled drops the pick.
    let bytes = png(300, 200);
    let file = picked(13, "me.png", "image/png", bytes.len());
    pick_and_read(&app, &mut state, &file, bytes);
    let outcome = send(
        &mut state,
        profile::Message::Crop(CropMessage::CropCancel),
        &app,
    );
    assert!(matches!(outcome, Outcome::None), "{outcome:?}");
    assert!(state.profile.crop.is_none());
    let form = app.profile_edit.form.as_ref().expect("the form");
    assert_eq!(form.draft, form.server);
}

#[test]
fn remove_buttons_only_with_an_image() {
    let mut app = on_profile();
    grant(&mut app, false, true);
    let state = State::default();
    // The fixture user has an avatar and no banner.
    let shown = texts(&app, &state);
    assert!(
        shown.iter().any(|text| text == profile::REMOVE_AVATAR),
        "{shown:?}"
    );
    assert!(
        !shown.iter().any(|text| text == profile::REMOVE_BANNER),
        "{shown:?}"
    );
    let clicked = click(&app, &state, profile::REMOVE_AVATAR);
    assert_eq!(
        clicked,
        [Message::Profile(profile::Message::Remove(
            ImageSlot::Avatar
        ))]
    );
    let mut state = state;
    let outcome = send(
        &mut state,
        profile::Message::Remove(ImageSlot::Avatar),
        &app,
    );
    assert!(
        is_edit(&outcome, &ProfileField::Avatar(None)),
        "{outcome:?}"
    );
    apply(&mut app, outcome);
    let shown = texts(&app, &state);
    assert!(
        !shown.iter().any(|text| text == profile::REMOVE_AVATAR),
        "{shown:?}"
    );
    // A banner in the draft: "Remove banner" shows.
    app.profile_edit
        .form
        .as_mut()
        .expect("the form")
        .draft
        .banner = ImageValue::Server(Some("b4nn3r".to_owned()));
    let shown = texts(&app, &state);
    assert!(
        shown.iter().any(|text| text == profile::REMOVE_BANNER),
        "{shown:?}"
    );
}

#[test]
fn banner_row_without_the_grant() {
    let mut app = on_profile();
    grant(&mut app, false, false);
    let mut state = State::default();
    let shown = texts(&app, &state);
    assert!(
        shown.iter().any(|text| text == BANNERS_NOT_ENABLED),
        "{shown:?}"
    );
    assert!(
        !shown.iter().any(|text| text == profile::CHANGE_BANNER),
        "{shown:?}"
    );
    let outcome = send(
        &mut state,
        profile::Message::Change(ImageSlot::Banner),
        &app,
    );
    assert!(matches!(outcome, Outcome::None), "{outcome:?}");
    // With the grant: the button, no sentence; a pick is read for its picture and goes
    // into the draft as picked.
    grant(&mut app, false, true);
    let shown = texts(&app, &state);
    assert!(
        !shown.iter().any(|text| text == BANNERS_NOT_ENABLED),
        "{shown:?}"
    );
    assert!(
        shown.iter().any(|text| text == profile::CHANGE_BANNER),
        "{shown:?}"
    );
    send(
        &mut state,
        profile::Message::Change(ImageSlot::Banner),
        &app,
    );
    let outcome = send(&mut state, profile::Message::UploadFile, &app);
    assert!(matches!(
        outcome,
        Outcome::PickProfileImage(ImageSlot::Banner)
    ));
    let bytes = png(680, 240);
    let file = picked(14, "banner.png", "image/png", bytes.len());
    let outcome = send(
        &mut state,
        profile::Message::Picked(ImageSlot::Banner, Some(file.clone())),
        &app,
    );
    assert!(
        matches!(outcome, Outcome::ReadProfileImage(_)),
        "{outcome:?}"
    );
    let outcome = send(
        &mut state,
        profile::Message::Read {
            slot: ImageSlot::Banner,
            file: file.clone(),
            bytes: Some(Arc::new(bytes)),
        },
        &app,
    );
    // The banner's crop step (#1096): 17:6, at most 2048 × 723.
    assert!(matches!(outcome, Outcome::None), "{outcome:?}");
    let open = state.profile.crop.as_ref().expect("the banner's crop step");
    assert_eq!(open.slot, ImageSlot::Banner);
    assert!(open.crop.skip, "17:6 and within the limits: skippable");
    let texts = texts(&app, &state);
    for shown in [
        profile::CROP_BANNER_TITLE,
        profile::CROP_BANNER_DESCRIPTION,
        profile::SAVE_BANNER,
    ] {
        assert!(texts.iter().any(|text| text == shown), "{shown}: {texts:?}");
    }
    // Untouched, "Save banner" takes the file as picked (`handleSave`).
    let outcome = send(
        &mut state,
        profile::Message::Crop(CropMessage::CropSave),
        &app,
    );
    assert!(
        is_edit(&outcome, &ProfileField::Banner(Some(file.clone()))),
        "{outcome:?}"
    );
    assert!(state.profile.crop.is_none());
    assert!(state.profile.preview(file.id).is_some());
}

/// A banner of another shape is cut to 17:6 and "Save banner" gives its PNG, which goes
/// into the draft as the banner (#1096).
#[test]
fn banner_is_cropped_to_17_6() {
    let mut app = on_profile();
    grant(&mut app, false, true);
    let mut state = State::default();
    let bytes = png(1200, 1200);
    let file = picked(20, "square.png", "image/png", bytes.len());
    send(
        &mut state,
        profile::Message::Picked(ImageSlot::Banner, Some(file.clone())),
        &app,
    );
    send(
        &mut state,
        profile::Message::Read {
            slot: ImageSlot::Banner,
            file,
            bytes: Some(Arc::new(bytes)),
        },
        &app,
    );
    assert!(
        state
            .profile
            .crop
            .as_ref()
            .is_some_and(|open| !open.crop.skip),
        "a square banner cannot skip the crop"
    );
    let outcome = send(
        &mut state,
        profile::Message::Crop(CropMessage::CropSave),
        &app,
    );
    let Outcome::KeepCroppedAvatar(png) = outcome else {
        panic!("the cropped PNG: {outcome:?}");
    };
    let cropped = ::image::load_from_memory(&png).expect("a PNG");
    assert_eq!((cropped.width(), cropped.height()), (1200, 424), "17:6");
    let named = FileRef {
        id: 21,
        source: FileSource::Clipboard(21),
        name: "image.png".to_owned(),
        size: png.len() as u64,
        content_type: "image/png".to_owned(),
    };
    let outcome = send(&mut state, profile::Message::Cropped(named.clone()), &app);
    assert!(
        is_edit(&outcome, &ProfileField::Banner(Some(named))),
        "{outcome:?}"
    );
}

#[test]
fn refused_image_shows_the_alert() {
    let mut app = on_profile();
    let mut state = State::default();
    // Over the limit: the store refuses it as picked (the page does not read it).
    grant(&mut app, false, true);
    let huge = picked(15, "huge.png", "image/png", 11 * 1024 * 1024);
    let outcome = send(
        &mut state,
        profile::Message::Picked(ImageSlot::Avatar, Some(huge.clone())),
        &app,
    );
    assert!(
        is_edit(&outcome, &ProfileField::Avatar(Some(huge))),
        "{outcome:?}"
    );
    apply(&mut app, outcome);
    assert!(matches!(
        app.profile_edit.notice,
        Some(ImageNotice::TooLarge {
            slot: ImageSlot::Avatar,
            ..
        })
    ));
    let shown = texts(&app, &state);
    assert!(
        shown.iter().any(|text| text == COULDNT_UPLOAD_AVATAR),
        "{shown:?}"
    );
    let message = app.profile_edit.notice.expect("refused").message();
    assert!(
        message.starts_with("Avatar file is too large."),
        "{message}"
    );
    assert!(shown.contains(&message), "{shown:?}");
    let clicked = click(&app, &state, profile::CLOSE);
    assert_eq!(clicked, [Message::Profile(profile::Message::DismissNotice)]);
    let outcome = send(&mut state, profile::Message::DismissNotice, &app);
    assert!(matches!(
        action(&outcome),
        Some(UserAction::Profile(ProfileAction::DismissNotice))
    ));
    apply(&mut app, outcome);
    assert!(
        !texts(&app, &state)
            .iter()
            .any(|text| text == COULDNT_UPLOAD_AVATAR)
    );
    // A banner refusal has its own title.
    app.profile_edit.notice = Some(ImageNotice::InvalidImage {
        slot: ImageSlot::Banner,
    });
    assert!(
        texts(&app, &state)
            .iter()
            .any(|text| text == COULDNT_UPLOAD_BANNER)
    );
    // Escape closes the alert.
    let escaped = profile::escape(&mut state.profile, &app).expect("Escape is taken");
    assert!(
        matches!(
            escaped.as_slice(),
            [UserAction::Profile(ProfileAction::DismissNotice)]
        ),
        "{escaped:?}"
    );
}

#[test]
fn accent_reset_is_the_default() {
    let app = on_profile();
    let mut state = State::default();
    let outcome = send(&mut state, profile::Message::AccentColor(0x0011_2233), &app);
    assert!(
        is_edit(&outcome, &ProfileField::AccentColor(Some(0x0011_2233))),
        "{outcome:?}"
    );
    // Black is a colour, not the default.
    let outcome = send(&mut state, profile::Message::AccentColor(0), &app);
    assert!(
        is_edit(&outcome, &ProfileField::AccentColor(Some(0))),
        "{outcome:?}"
    );
    let outcome = send(&mut state, profile::Message::AccentReset, &app);
    assert!(
        is_edit(&outcome, &ProfileField::AccentColor(None)),
        "{outcome:?}"
    );
    assert_eq!(profile::DEFAULT_ACCENT_COLOR, 0x0046_41D9);
}

/// The draft's display name: drawn by the preview card only (the field is a text input).
const PREVIEW_NAME: &str = "Preview Name";

fn with_preview_name() -> App {
    let mut app = on_profile();
    app.profile_edit
        .form
        .as_mut()
        .expect("the form")
        .draft
        .global_name = PREVIEW_NAME.to_owned();
    app
}

#[test]
fn layout_switches_at_1024() {
    let app = with_preview_name();
    let state = State::default();
    // At least 1024 px: the preview at the right of the form.
    let wide = placed(&app, &state, Size::new(1280.0, 1400.0));
    let card = bounds_of(&wide, PREVIEW_NAME);
    let label = bounds_of(&wide, profile::DISPLAY_NAME);
    assert!(card.x > label.x + 300.0, "{card:?} beside {label:?}");
    assert!(card.y < bounds_of(&wide, profile::ABOUT_ME).y, "{card:?}");
    let at = placed(&app, &state, Size::new(1024.0, 1400.0));
    assert!(bounds_of(&at, PREVIEW_NAME).y < bounds_of(&at, profile::ABOUT_ME).y);
    // Below: stacked, the preview under the form.
    let narrow = placed(&app, &state, Size::new(1000.0, 1800.0));
    let card = bounds_of(&narrow, PREVIEW_NAME);
    assert!(
        card.y > bounds_of(&narrow, profile::BIO_DESCRIPTION).y,
        "{card:?} under the form"
    );
}

#[test]
fn preview_shows_picked_pictures() {
    let mut app = on_profile();
    let mut state = State::default();
    assert!(profile::pictures(&state.profile, &app).avatar.is_none());
    let bytes = png(128, 128);
    let file = picked(16, "me.png", "image/png", bytes.len());
    pick_and_read(&app, &mut state, &file, bytes);
    let outcome = send(
        &mut state,
        profile::Message::Crop(CropMessage::CropSkip),
        &app,
    );
    apply(&mut app, outcome);
    let pictures = profile::pictures(&state.profile, &app);
    assert!(pictures.avatar.is_some(), "the picked avatar");
    assert!(pictures.banner.is_none());
    // Removed again: the server's (none) is drawn.
    let outcome = send(
        &mut state,
        profile::Message::Remove(ImageSlot::Avatar),
        &app,
    );
    apply(&mut app, outcome);
    assert!(profile::pictures(&state.profile, &app).avatar.is_none());
}

#[test]
fn preview_buttons_do_nothing() {
    let app = with_preview_name();
    let mut state = State::default();
    let shown = texts(&app, &state);
    assert!(shown.iter().any(|text| text == PREVIEW_NAME), "{shown:?}");
    // No footer button on the preview.
    assert!(
        !shown.iter().any(|text| text == "Edit profile"),
        "{shown:?}"
    );
    assert!(!shown.iter().any(|text| text == "Message"), "{shown:?}");
    let clicked = click(&app, &state, PREVIEW_NAME);
    for message in clicked {
        let outcome = {
            settings::apply_local(&mut state, &message);
            settings::update_with(&mut state, message, &app)
        };
        assert!(matches!(outcome, Outcome::None), "{outcome:?}");
    }
}

#[test]
fn opening_fetches_the_own_profile_once() {
    let mut app = on_profile();
    let mut state = State::default();
    let fetches_me = |actions: Vec<UserAction>| {
        matches!(
            actions.as_slice(),
            [UserAction::FetchProfile {
                user_id: ME,
                guild_id: None
            }]
        )
    };
    assert!(fetches_me(settings::sync(&mut state, &app)));
    assert!(settings::sync(&mut state, &app).is_empty(), "once");
    // Another tab, then back: asked again (the store's cache answers).
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::Appearance)),
    );
    assert!(settings::sync(&mut state, &app).is_empty());
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::MyProfile)),
    );
    assert!(fetches_me(settings::sync(&mut state, &app)));
}

/// Spec §10: no text typed, file name or picture bytes in what the page's messages and
/// outcomes print.
#[test]
fn debug_hides_texts_names_and_bytes() {
    const MARK: &str = "SECRETMARK";
    let file = picked(17, &format!("{MARK}.png"), "image/png", 4);
    let messages = [
        profile::Message::Bio(MARK.to_owned()),
        profile::Message::GlobalName(MARK.to_owned()),
        profile::Message::Pronouns(MARK.to_owned()),
        profile::Message::Picked(ImageSlot::Avatar, Some(file.clone())),
        profile::Message::Read {
            slot: ImageSlot::Avatar,
            file: file.clone(),
            bytes: Some(Arc::new(MARK.as_bytes().to_vec())),
        },
        profile::Message::Cropped(file.clone()),
    ];
    for message in messages {
        let printed = format!("{:?}", Message::Profile(message));
        assert!(!printed.contains(MARK), "{printed}");
    }
    let app = on_profile();
    let mut state = State::default();
    let outcome = send(
        &mut state,
        profile::Message::Picked(ImageSlot::Avatar, Some(file)),
        &app,
    );
    let printed = format!("{outcome:?}");
    assert!(printed.starts_with("ReadProfileImage"), "{printed}");
    assert!(
        !printed.contains(MARK) && !printed.contains("/tmp"),
        "{printed}"
    );
    let printed = format!(
        "{:?}",
        Outcome::KeepCroppedAvatar(Arc::new(MARK.as_bytes().to_vec()))
    );
    assert!(!printed.contains("83, 69"), "{printed}");
}

/// An unconfirmed account (#1099): the section's line says to confirm the email first, and
/// the controls are disabled (a click on "Change avatar" or "Edit profile local time" sends
/// nothing); an unclaimed one also gets the "Unclaimed account" alert above the form.
#[test]
fn account_gates_disable_the_form() {
    use flaxative_core::selectors::profile_edit as selectors;
    let mut app = on_profile();
    let state = State::default();
    let mut me = app.session.user().expect("logged in").clone();
    me.account_tier = Some("unverified".to_owned());
    me.verification_need = Some("confirm_email".to_owned());
    app.apply(flaxative_core::CoreEvent::Api(
        flaxative_core::ApiResult::Me(Box::new(me.clone())),
    ));
    let shown = texts(&app, &state);
    assert!(
        shown
            .iter()
            .any(|text| text == selectors::CONFIRM_EMAIL_TO_EDIT),
        "{shown:?}"
    );
    assert!(!shown.iter().any(|text| text == profile::DESCRIPTION));
    for label in [profile::CHANGE_AVATAR, profile::EDIT_LOCAL_TIME] {
        assert!(click(&app, &state, label).is_empty(), "{label} is disabled");
    }
    me.account_tier = Some("unclaimed".to_owned());
    me.verification_need = Some("password".to_owned());
    app.apply(flaxative_core::CoreEvent::Api(
        flaxative_core::ApiResult::Me(Box::new(me)),
    ));
    let shown = texts(&app, &state);
    for text in [
        selectors::UNCLAIMED_ACCOUNT,
        selectors::UNCLAIMED_SET_PASSWORD,
    ] {
        assert!(shown.iter().any(|shown| shown == text), "{text}: {shown:?}");
    }
    // Verified again: the form is back.
    let mut me = app.session.user().expect("logged in").clone();
    me.account_tier = Some("verified".to_owned());
    me.verification_need = None;
    app.apply(flaxative_core::CoreEvent::Api(
        flaxative_core::ApiResult::Me(Box::new(me)),
    ));
    assert!(!click(&app, &state, profile::CHANGE_AVATAR).is_empty());
}

/// #1560: the messages of a refusal naming fields are drawn under those fields: the
/// pronouns' between Pronouns and Profile local time, the bio's under About me.
#[test]
fn field_refusals_are_drawn_under_their_fields() {
    let mut app = on_profile();
    app.profile_edit.errors = flaxative_core::profile_edit::FieldErrors {
        pronouns: Some("Pronouns are too long.".to_owned()),
        bio: Some("Bio has a banned word.".to_owned()),
        avatar: Some("Bad image.".to_owned()),
        ..Default::default()
    };
    let placed = placed(&app, &State::default(), TALL);
    let y = |label: &str| bounds_of(&placed, label).y;
    assert!(y(profile::PRONOUNS) < y("Pronouns are too long."));
    assert!(y("Pronouns are too long.") < y(profile::PROFILE_LOCAL_TIME));
    assert!(y(profile::AVATAR) < y("Bad image."));
    assert!(y("Bad image.") < y(profile::BANNER));
    assert!(y(profile::ABOUT_ME) < y("Bio has a banned word."));
    assert!(y("Bio has a banned word.") < y(profile::BIO_DESCRIPTION));
}

/// #1095: "Badges" lists the badges held with their switches; a switch edits the form, the
/// Visionary variants show under a shown Visionary badge; a failure offers "Try again".
#[test]
fn badges_section_lists_and_switches() {
    use flaxative_core::profile_edit::badges::BadgeVariant;
    use flaxative_core::selectors::profile_edit::{
        BADGES_DESCRIPTION, BADGES_LOAD_FAILED, TRY_AGAIN,
    };
    use flaxative_core::{ApiRequest, ApiResult, CoreError, CoreEvent};
    let mut app = app_with_history(Vec::new());
    let effects = app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::MyProfile,
    ))));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::PreviewProfileBadges(_),
            } => Some(*id),
            _ => None,
        })
        .expect("the preview is asked for");
    // A failure, then "Try again".
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    let drawn = texts(&app, &State::default());
    assert!(drawn.iter().any(|t| t == BADGES_LOAD_FAILED), "{drawn:?}");
    assert!(drawn.iter().any(|t| t == BADGES_DESCRIPTION), "{drawn:?}");
    let mut state = State::default();
    let outcome = send(&mut state, profile::Message::RetryBadges, &app);
    let retried = apply(&mut app, outcome);
    let id = retried
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::PreviewProfileBadges(_),
            } => Some(*id),
            _ => None,
        })
        .expect("asked again");
    assert!(!drawn.is_empty() && TRY_AGAIN == "Try again");
    let mut preview: fluxer_proto::models::ProfileBadgePreview = serde_json::from_str(
        include_str!("../../../fixtures/rest/profile_badge_preview.json"),
    )
    .expect("fixture");
    preview.own_badges[1].badge.key = "visionary".to_owned();
    preview.own_badges[1].badge.label = "Visionary".to_owned();
    app.apply(CoreEvent::Api(ApiResult::ProfileBadgePreview {
        id,
        preview: Box::new(preview),
    }));
    let drawn = texts(&app, &State::default());
    for expected in [
        "Fluxer Staff",
        "Visionary",
        "Early tester",
        "#42",
        "Mask Visionary as subscription",
        "Hide Visionary purchase date",
    ] {
        assert!(
            drawn.iter().any(|t| t == expected),
            "{expected:?} in {drawn:?}"
        );
    }
    // The switches edit the form.
    let outcome = send(
        &mut state,
        profile::Message::BadgeShown("visionary".to_owned(), false),
        &app,
    );
    assert!(is_edit(
        &outcome,
        &ProfileField::BadgeHidden {
            key: "visionary".to_owned(),
            hidden: true
        }
    ));
    apply(&mut app, outcome);
    let drawn = texts(&app, &State::default());
    assert!(
        !drawn.iter().any(|t| t == "Mask Visionary as subscription"),
        "a hidden badge has no variants: {drawn:?}"
    );
    let outcome = send(
        &mut state,
        profile::Message::BadgeVariant(BadgeVariant::PremiumTimestampHidden, true),
        &app,
    );
    assert!(is_edit(
        &outcome,
        &ProfileField::BadgeVariant {
            variant: BadgeVariant::PremiumTimestampHidden,
            on: true
        }
    ));
    // An account that may not edit its profile (#1099): every badge switch is off.
    let mut me = app.session.user().expect("logged in").clone();
    me.account_tier = Some("unverified".to_owned());
    app.apply(CoreEvent::Api(ApiResult::Me(Box::new(me))));
    let flaxative_core::selectors::profile_edit::BadgesSection::Loaded(rows) =
        flaxative_core::selectors::profile_edit::page(&app).badges
    else {
        panic!("the badges are loaded");
    };
    assert!(
        rows.iter()
            .all(|row| !row.enabled && row.variants.iter().all(|variant| !variant.enabled))
    );
}
