//! Community settings → Overview: "Choose a GIF" as an icon or banner source (#1568;
//! `AssetSourceModal.tsx`, `GifPickerSelectModal.tsx`, `useGuildImageAssetField.tsx`
//! `handleSelectedGif`, `GifFileDownload.ts`), over the devserver `serveradmin` scenario's
//! READY (the user owns "Forked", which has ANIMATED_ICON) with the GIF fixtures.
//!
//! Every URL here is a fixture's (`media.example.invalid`); nothing is fetched.

use std::sync::Arc;

use flaxative_core::admin::guild::GuildTab;
use flaxative_core::admin::{AdminAction, FieldEdit, FormAction};
use flaxative_core::chat::GifView;
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_ui::screens::entity_settings::guild::{self, Message, overview};
use flaxative_ui::screens::main::expressions::gifs;
use flaxative_ui::screens::main::media;
use flaxative_ui::widgets::asset_source::SEARCH_GIFS;
use fluxer_proto::models::GifFeatured;
use iced::mouse;
use secrecy::SecretString;
use url::Url;

mod common;
mod headless;
use common::{GUILD, LOGIN_OK, WELL_KNOWN, dispatch};
use headless::Harness;

const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
const GIFS_FEATURED: &str = include_str!("../../../fixtures/rest/gifs_featured.json");

/// The owner of "Forked" on its Overview, with the featured GIFs; the first one also has a
/// `gif` and a `tinygif` file on the media host.
fn owner() -> App {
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
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Overview),
        },
    )));
    let mut featured: serde_json::Value =
        serde_json::from_str(GIFS_FEATURED).expect("featured fixture");
    let media = &mut featured["gifs"][0]["media"];
    media["gif"] = serde_json::json!({
        "src": "https://static.klipy.com/cat-wave.gif",
        "proxy_src": "https://media.example.invalid/external/8812/cat-wave.gif",
        "width": 498,
        "height": 280,
    });
    media["tinygif"] = serde_json::json!({
        "src": "https://static.klipy.com/cat-wave-tiny.gif",
        "proxy_src": "https://media.example.invalid/external/8812/cat-wave-tiny.gif",
        "width": 220,
        "height": 124,
    });
    let featured: GifFeatured = serde_json::from_value(featured).expect("featured");
    app.apply(CoreEvent::Api(ApiResult::GifsFeatured(Box::new(featured))));
    app
}

fn texts_of(app: &App, state: &guild::State) -> Vec<String> {
    let model = guild::model(app).expect("community settings are open");
    let media = media::State::default();
    let mut harness = Harness::sized(iced::Size::new(1280.0, 2400.0));
    let mut frame = harness.frame(guild::view(app, &model, state, &media));
    harness.texts(&mut frame)
}

fn click(app: &App, state: &guild::State, label: &str) -> Vec<Message> {
    let model = guild::model(app).expect("community settings are open");
    let media = media::State::default();
    let mut harness = Harness::sized(iced::Size::new(1280.0, 2400.0));
    let mut frame = harness.frame(guild::view(app, &model, state, &media));
    let at = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| bounds.center())
        .unwrap_or_else(|| panic!("no {label:?}"));
    harness.click(&mut frame, at, mouse::Button::Left)
}

fn update(app: &mut App, state: &mut guild::State, message: overview::Message) -> Vec<UserAction> {
    let actions = guild::update(state, Message::Overview(message), app);
    for action in actions.clone() {
        app.apply(CoreEvent::User(action));
    }
    actions
}

fn debug<T: std::fmt::Debug>(value: &T) -> String {
    format!("{value:?}")
}

/// The source picker offers the GIF provider where the community may use animated icons;
/// its card opens "Choose a GIF" with the GIF picker, whose previews in view are wanted;
/// a picked GIF closes it and asks the shell for the GIF's file, the media proxy's `gif`
/// first; the file the shell keeps is read as a picked one, so the animated-picture
/// confirmation follows and "Continue" sends it.
#[test]
fn a_chosen_gif_becomes_the_icon() {
    let mut app = owner();
    let mut state = guild::State::default();
    update(
        &mut app,
        &mut state,
        overview::Message::Upload(overview::Slot::Icon),
    );
    assert!(overview::gif_allowed(&app, overview::Slot::Icon));
    let texts = texts_of(&app, &state);
    assert!(texts.iter().any(|text| text == SEARCH_GIFS), "{texts:?}");

    let clicked = click(&app, &state, SEARCH_GIFS);
    assert_eq!(
        debug(&clicked),
        debug(&vec![Message::Overview(overview::Message::ChooseGif)])
    );
    let actions = update(&mut app, &mut state, overview::Message::ChooseGif);
    assert_eq!(
        debug(&actions),
        debug(&vec![UserAction::OpenGifView(GifView::Default)])
    );
    assert_eq!(state.overview.source, None, "the source picker gives way");
    let texts = texts_of(&app, &state);
    assert!(
        texts.iter().any(|text| text == overview::CHOOSE_A_GIF),
        "{texts:?}"
    );
    let (wanted, _) = overview::gif_wanted(&app, &state.overview);
    assert!(!wanted.is_empty(), "the previews in view load");

    let actions = update(
        &mut app,
        &mut state,
        overview::Message::Gif(gifs::Message::Pick("8812".to_owned())),
    );
    assert!(actions.is_empty(), "{actions:?}");
    assert!(state.overview.gif.is_none(), "the picker closes");
    let request = state.overview.take_download_request().expect("a download");
    assert_eq!(request.slot, overview::Slot::Icon);
    assert_eq!(request.name, "8812.gif");
    assert_eq!(
        request.urls.iter().map(Url::as_str).collect::<Vec<_>>(),
        [
            "https://media.example.invalid/external/8812/cat-wave.gif",
            "https://static.klipy.com/cat-wave.gif",
            "https://media.example.invalid/external/8812/cat-wave-tiny.gif",
            "https://static.klipy.com/cat-wave-tiny.gif",
        ]
    );
    let max = flaxative_core::admin::guild::settings_model(&app)
        .and_then(|model| match model.page {
            flaxative_core::admin::guild::GuildPage::Overview(model) => Some(model.icon.max_size),
            _ => None,
        })
        .expect("the icon's limit");
    assert_eq!(request.max, max);
    assert_eq!(state.overview.take_download_request(), None, "once");

    // The shell downloaded and kept it: read as a picked GIF.
    let kept = FileRef {
        id: 40,
        source: FileSource::Path("/nowhere/8812.gif".into()),
        name: request.name.clone(),
        size: 14,
        content_type: "image/gif".to_owned(),
    };
    let bytes = Arc::new(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;".to_vec());
    let actions = update(
        &mut app,
        &mut state,
        overview::Message::Read {
            slot: overview::Slot::Icon,
            file: kept.clone(),
            bytes: Some(bytes),
        },
    );
    assert!(actions.is_empty(), "{actions:?}");
    assert!(state.overview.animated.is_some(), "confirmed first");
    let actions = update(&mut app, &mut state, overview::Message::UseAnimated);
    assert_eq!(
        debug(&actions),
        debug(&vec![UserAction::Admin(AdminAction::Form(
            FormAction::Edit(FieldEdit::Icon(Some(kept)))
        ))])
    );
}

/// A GIF with no GIF file to download (an MP4 and a WebP only), or a download that fails,
/// says "That image is invalid. Try another one."; Escape and "Close" close it. "Choose a
/// GIF"'s X and Escape close the picker.
#[test]
fn a_gif_that_cannot_be_had_is_refused() {
    let mut app = owner();
    let mut state = guild::State::default();
    update(
        &mut app,
        &mut state,
        overview::Message::Upload(overview::Slot::Icon),
    );
    update(&mut app, &mut state, overview::Message::ChooseGif);
    assert!(overview::escape(&mut state.overview, &app).is_some());
    assert!(state.overview.gif.is_none(), "Escape closes the picker");

    update(
        &mut app,
        &mut state,
        overview::Message::Upload(overview::Slot::Icon),
    );
    update(&mut app, &mut state, overview::Message::ChooseGif);
    // The second featured GIF has no GIF file.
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
    update(
        &mut app,
        &mut state,
        overview::Message::Gif(gifs::Message::Pick(second)),
    );
    assert_eq!(state.overview.take_download_request(), None);
    assert!(state.overview.gif_failed);
    let texts = texts_of(&app, &state);
    assert!(
        texts.iter().any(|text| text == overview::INVALID_IMAGE),
        "{texts:?}"
    );
    assert!(overview::escape(&mut state.overview, &app).is_some());
    assert!(!state.overview.gif_failed);

    // The shell's answer when no file came.
    update(&mut app, &mut state, overview::Message::GifFailed);
    assert!(state.overview.gif_failed);
    update(&mut app, &mut state, overview::Message::DismissGifFailed);
    assert!(!state.overview.gif_failed);
}

/// `collectImageTargets` and `sanitizeGifFileBaseName`.
#[test]
fn candidates_and_file_names() {
    let app = owner();
    let featured = app
        .chat
        .expressions
        .gifs
        .featured
        .as_ref()
        .expect("featured");
    let plain = &featured.gifs[1];
    // MP4 and WebP only, and its own file an MP4: nothing to download.
    assert!(
        overview::download_candidates(plain).is_empty(),
        "{:?}",
        overview::download_candidates(plain)
    );
    let mut own = plain.clone();
    own.proxy_src = "https://media.example.invalid/external/1/x.GIF".to_owned();
    own.src = own.proxy_src.clone();
    assert_eq!(
        overview::download_candidates(&own)
            .iter()
            .map(Url::as_str)
            .collect::<Vec<_>>(),
        ["https://media.example.invalid/external/1/x.GIF"],
        "its own .gif, once"
    );
    assert_eq!(overview::gif_file_name("Cat Wave!!", ""), "cat-wave-.gif");
    assert_eq!(overview::gif_file_name("", "slug_1"), "slug_1.gif");
    assert_eq!(overview::gif_file_name("", ""), "gif.gif");
    assert_eq!(
        overview::gif_file_name(&"a".repeat(80), ""),
        format!("{}.gif", "a".repeat(64))
    );
}
