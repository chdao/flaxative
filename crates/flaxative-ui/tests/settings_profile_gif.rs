//! Settings → Profile: the avatar's and banner's source picker, "Upload a file" or "Choose a
//! GIF" (#1097; `AvatarUploader.tsx:283-315`, `BannerUploader.tsx:258-272`,
//! `AssetSourceModal.tsx`, `GifPickerSelectModal.tsx`), over the devserver `serveradmin`
//! scenario's READY with the GIF fixtures.
//!
//! Every URL here is a fixture's (`media.example.invalid`); nothing is fetched.

use std::sync::Arc;

use flaxative_core::chat::GifView;
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::profile_edit::images::COULDNT_UPLOAD_BANNER;
use flaxative_core::profile_edit::{ImageSlot, ProfileAction, ProfileField};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, SettingsTab, UserAction};
use flaxative_ui::screens::entity_settings::guild::overview;
use flaxative_ui::screens::main::expressions::gifs;
use flaxative_ui::screens::main::media;
use flaxative_ui::screens::settings::{self, Message, Outcome, State, profile};
use flaxative_ui::widgets::asset_source::{SEARCH_GIFS, UPLOAD_A_FILE};
use fluxer_proto::limits::LimitConfig;
use fluxer_proto::models::GifFeatured;
use iced::mouse;
use secrecy::SecretString;
use serde_json::json;
use url::Url;

mod common;
mod headless;
use common::{LOGIN_OK, WELL_KNOWN, dispatch};
use headless::Harness;

const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
const GIFS_FEATURED: &str = include_str!("../../../fixtures/rest/gifs_featured.json");

/// Logged in, Settings → Profile open, animated avatars and banners granted, with the
/// featured GIFs; the first one also has a `gif` file on the media host.
fn on_profile() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    let config: LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": {
            "avatar_max_size": 10 * 1024 * 1024,
            "feature_animated_avatar": 1,
            "feature_animated_banner": 1,
            "max_bio_length": 320
        } }
    ] }))
    .expect("limit document");
    app.session.limits = Some(Box::new(config));
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(
        SettingsTab::MyProfile,
    ))));
    let mut featured: serde_json::Value =
        serde_json::from_str(GIFS_FEATURED).expect("featured fixture");
    featured["gifs"][0]["media"]["gif"] = json!({
        "src": "https://static.klipy.com/cat-wave.gif",
        "proxy_src": "https://media.example.invalid/external/8812/cat-wave.gif",
        "width": 498,
        "height": 280,
    });
    let featured: GifFeatured = serde_json::from_value(featured).expect("featured");
    app.apply(CoreEvent::Api(ApiResult::GifsFeatured(Box::new(featured))));
    app
}

fn send(app: &mut App, state: &mut State, message: profile::Message) -> Outcome {
    let message = Message::Profile(message);
    settings::apply_local(state, &message);
    let outcome = settings::update_with(state, message, app);
    if let Outcome::Action(action) = &outcome {
        app.apply(CoreEvent::User(action.clone()));
    }
    outcome
}

fn texts(app: &App, state: &State) -> Vec<String> {
    let media = media::State::default();
    let mut harness = Harness::sized(iced::Size::new(1280.0, 1400.0));
    let mut frame = harness.frame(settings::view_local(app, state, &media));
    harness.texts(&mut frame)
}

fn click(app: &App, state: &State, label: &str) -> Vec<Message> {
    let media = media::State::default();
    let mut harness = Harness::sized(iced::Size::new(1280.0, 1400.0));
    let mut frame = harness.frame(settings::view_local(app, state, &media));
    let at = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| bounds.center())
        .unwrap_or_else(|| panic!("no {label:?}"));
    harness.click(&mut frame, at, mouse::Button::Left)
}

fn debug<T: std::fmt::Debug>(value: &T) -> String {
    format!("{value:?}")
}

/// "Change avatar" opens the source picker with the hint; "Upload a file" is the open
/// dialog and closes the picker.
#[test]
fn change_avatar_offers_upload_or_a_gif() {
    let mut app = on_profile();
    let mut state = State::default();
    let outcome = send(
        &mut app,
        &mut state,
        profile::Message::Change(ImageSlot::Avatar),
    );
    assert!(matches!(outcome, Outcome::None), "{outcome:?}");
    assert_eq!(state.profile.source, Some(ImageSlot::Avatar));
    let shown = texts(&app, &state);
    let hint = "PNG, JPEG, WebP, GIF, APNG, AVIF, HEIC, HEIF, JXL, SVG. Max 10MB. \
                Recommended: 512×512px";
    for text in [profile::CHANGE_AVATAR, UPLOAD_A_FILE, hint, SEARCH_GIFS] {
        assert!(shown.iter().any(|shown| shown == text), "{text}: {shown:?}");
    }
    let clicked = click(&app, &state, UPLOAD_A_FILE);
    assert_eq!(
        debug(&clicked),
        debug(&vec![Message::Profile(profile::Message::UploadFile)])
    );
    let outcome = send(&mut app, &mut state, profile::Message::UploadFile);
    assert!(
        matches!(outcome, Outcome::PickProfileImage(ImageSlot::Avatar)),
        "{outcome:?}"
    );
    assert_eq!(state.profile.source, None);
    // Escape closes the picker too.
    send(
        &mut app,
        &mut state,
        profile::Message::Change(ImageSlot::Avatar),
    );
    assert!(profile::takes_escape(&state.profile, &app));
    profile::escape(&mut state.profile, &app).expect("Escape is taken");
    assert_eq!(state.profile.source, None);
}

/// The banner's hint is the minimum size and the shape.
#[test]
fn banner_hint_is_the_minimum_and_the_shape() {
    let limits = flaxative_core::profile_edit::limits(&on_profile().session);
    assert_eq!(
        profile::upload_hint(ImageSlot::Banner, &limits),
        "PNG, JPEG, WebP, GIF, APNG, AVIF, HEIC, HEIF, JXL, SVG. Max 10MB. \
         Minimum: 680×240px (17:6)"
    );
    let still = flaxative_core::profile_edit::ProfileLimits {
        animated_avatar: false,
        ..limits
    };
    assert!(
        profile::upload_hint(ImageSlot::Avatar, &still)
            .starts_with("PNG, JPEG, WebP, AVIF, HEIC, HEIF, JXL, SVG. Max")
    );
}

/// "Choose a GIF" opens the GIF picker, whose previews in view are wanted; a pick closes
/// it and asks the shell for the GIF's file; the kept file is read as a picked one and
/// opens the crop step, whose "Skip cropping" makes it the avatar.
#[test]
fn a_chosen_gif_becomes_the_avatar() {
    let mut app = on_profile();
    let mut state = State::default();
    send(
        &mut app,
        &mut state,
        profile::Message::Change(ImageSlot::Avatar),
    );
    let clicked = click(&app, &state, SEARCH_GIFS);
    assert_eq!(
        debug(&clicked),
        debug(&vec![Message::Profile(profile::Message::ChooseGif)])
    );
    let outcome = send(&mut app, &mut state, profile::Message::ChooseGif);
    assert_eq!(
        debug(&outcome),
        debug(&Outcome::Action(UserAction::OpenGifView(GifView::Default)))
    );
    assert_eq!(state.profile.source, None, "the source picker gives way");
    let shown = texts(&app, &state);
    assert!(
        shown.iter().any(|text| text == overview::CHOOSE_A_GIF),
        "{shown:?}"
    );
    let (wanted, _) = profile::gif_wanted(&app, &state.profile);
    assert!(!wanted.is_empty(), "the previews in view load");

    let outcome = send(
        &mut app,
        &mut state,
        profile::Message::Gif(gifs::Message::Pick("8812".to_owned())),
    );
    let Outcome::DownloadProfileGif(request) = outcome else {
        panic!("a download: {outcome:?}");
    };
    assert!(state.profile.gif.is_none(), "the picker closes");
    assert_eq!(request.slot, ImageSlot::Avatar);
    assert_eq!(request.name, "8812.gif");
    assert_eq!(request.max, 10 * 1024 * 1024);
    assert_eq!(
        request.urls.first().map(Url::as_str),
        Some("https://media.example.invalid/external/8812/cat-wave.gif")
    );

    // The shell downloaded and kept it: read as a picked GIF.
    let kept = FileRef {
        id: 40,
        source: FileSource::Clipboard(40),
        name: request.name.clone(),
        size: 14,
        content_type: "image/gif".to_owned(),
    };
    let bytes = {
        use ::image::codecs::gif::GifEncoder;
        use ::image::{Delay, Frame, Rgba, RgbaImage};
        let mut bytes = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut bytes);
            for color in [[255, 0, 0, 255], [0, 0, 255, 255]] {
                encoder
                    .encode_frame(Frame::from_parts(
                        RgbaImage::from_pixel(16, 16, Rgba(color)),
                        0,
                        0,
                        Delay::from_numer_denom_ms(100, 1),
                    ))
                    .expect("frame");
            }
        }
        bytes
    };
    send(
        &mut app,
        &mut state,
        profile::Message::Read {
            slot: ImageSlot::Avatar,
            file: kept.clone(),
            bytes: Some(Arc::new(bytes)),
        },
    );
    assert!(state.profile.crop.is_some(), "the crop step");
    let outcome = send(
        &mut app,
        &mut state,
        profile::Message::Crop(flaxative_ui::screens::main::dms::group_settings::Message::CropSkip),
    );
    assert_eq!(
        debug(&outcome),
        debug(&Outcome::Action(UserAction::Profile(ProfileAction::Edit(
            ProfileField::Avatar(Some(kept))
        ))))
    );
}

/// A GIF with no GIF file, or one the shell could not have, says "Couldn't upload banner"
/// with "That image is invalid. Try another one."; Escape closes it, and "Choose a GIF".
#[test]
fn a_gif_that_cannot_be_had_is_refused() {
    let mut app = on_profile();
    let mut state = State::default();
    send(
        &mut app,
        &mut state,
        profile::Message::Change(ImageSlot::Banner),
    );
    send(&mut app, &mut state, profile::Message::ChooseGif);
    assert!(profile::escape(&mut state.profile, &app).is_some());
    assert!(state.profile.gif.is_none(), "Escape closes the picker");

    send(
        &mut app,
        &mut state,
        profile::Message::Change(ImageSlot::Banner),
    );
    send(&mut app, &mut state, profile::Message::ChooseGif);
    let second = app
        .chat
        .expressions
        .gifs
        .featured
        .as_ref()
        .expect("featured")
        .gifs[1]
        .id
        .clone();
    let outcome = send(
        &mut app,
        &mut state,
        profile::Message::Gif(gifs::Message::Pick(second)),
    );
    assert!(matches!(outcome, Outcome::None), "{outcome:?}");
    assert_eq!(state.profile.gif_failed, Some(ImageSlot::Banner));
    let shown = texts(&app, &state);
    for text in [COULDNT_UPLOAD_BANNER, overview::INVALID_IMAGE] {
        assert!(shown.iter().any(|shown| shown == text), "{text}: {shown:?}");
    }
    assert!(profile::escape(&mut state.profile, &app).is_some());
    assert_eq!(state.profile.gif_failed, None);

    // The shell's answer when no file came.
    send(
        &mut app,
        &mut state,
        profile::Message::GifFailed(ImageSlot::Avatar),
    );
    assert_eq!(state.profile.gif_failed, Some(ImageSlot::Avatar));
    send(&mut app, &mut state, profile::Message::DismissGifFailed);
    assert_eq!(state.profile.gif_failed, None);
}
