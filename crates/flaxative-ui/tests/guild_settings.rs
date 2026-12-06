//! The community settings screen and its Overview tab (Server administration 23;
//! `DesktopGuildSettingsView.tsx`, `GT/guild_overview_tab/*`), without a window, over the
//! devserver `serveradmin` scenario's READY (`fixtures/gateway/serveradmin_ready.json`:
//! the user owns "Forked", which has ANIMATED_ICON and BANNER) and its moderator variant.

use std::sync::Arc;

use flaxative_core::admin::guild::GuildTab;
use flaxative_core::admin::{
    AdminAction, BanListAction, FieldEdit, FormAction, ImageValue, InviteListAction, SettingsTabRef,
};
use flaxative_core::chat::Confirm;
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{ApiRequest, ApiResult, App, CoreConfig, CoreEvent, Effect, UserAction};
use flaxative_ui::screens::entity_settings::guild::{self, Message, bans, invites, overview};
use flaxative_ui::screens::entity_settings::invite_list;
use flaxative_ui::screens::main::media;
use fluxer_proto::models::{GuildBan, InviteMetadata, MessageNotifications};
use fluxer_proto::{ExplicitContentFilter, Snowflake, VerificationLevel};
use iced::keyboard::{self, Modifiers, key};
use iced::{Event, Rectangle, mouse};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

mod common;
mod headless;
use common::{GUILD, LOGIN_OK, WELL_KNOWN, dispatch};
use headless::Harness;

const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
const MODERATOR_READY: &str =
    include_str!("../../../fixtures/gateway/serveradmin_moderator_ready.json");
/// The Moderators role of "Forked".
const MODERATORS: &str = "1554245932155928576";

/// Logged in to `ready`, community settings of "Forked" not open yet.
fn logged_in(ready: &str) -> App {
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
    app.apply(CoreEvent::Gateway(dispatch(ready)));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app
}

fn open(app: &mut App, tab: Option<GuildTab>) {
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab,
        },
    )));
}

/// The owner's community settings on the Overview.
fn owner() -> App {
    let mut app = logged_in(READY);
    open(&mut app, Some(GuildTab::Overview));
    app
}

/// The moderator of `serveradmin_moderator`, whose Moderators role also gets MANAGE_GUILD,
/// on the Overview.
fn moderator_with_manage_guild() -> App {
    let mut app = logged_in(MODERATOR_READY);
    grant_manage_guild(&mut app);
    open(&mut app, Some(GuildTab::Overview));
    app
}

fn grant_manage_guild(app: &mut App) {
    let ready: Value = serde_json::from_str(MODERATOR_READY).expect("READY");
    let mut role = ready["d"]["guilds"][0]["roles"]
        .as_array()
        .expect("roles")
        .iter()
        .find(|role| role["id"] == MODERATORS)
        .cloned()
        .expect("the Moderators role");
    let permissions: u64 = role["permissions"]
        .as_str()
        .expect("permissions")
        .parse()
        .expect("a number");
    role["permissions"] = json!((permissions | (1 << 5)).to_string());
    let frame = json!({
        "op": 0,
        "t": "GUILD_ROLE_UPDATE",
        "d": {"guild_id": GUILD.to_string(), "role": role},
    });
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
}

/// Applies the screen's actions to the store; the effects they asked for.
fn apply(app: &mut App, actions: Vec<UserAction>) -> Vec<Effect> {
    actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect()
}

fn texts_of(app: &App, state: &guild::State) -> Vec<String> {
    let model = guild::model(app).expect("community settings are open");
    let media = media::State::default();
    let mut harness = Harness::new();
    let mut frame = harness.frame(guild::view(app, &model, state, &media));
    harness.texts(&mut frame)
}

fn bounds_of(placed: &[(String, Rectangle)], label: &str) -> Rectangle {
    placed
        .iter()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("no text {label:?} in {placed:?}"))
}

/// Clicks the text `label` of the screen and returns what it published.
fn click(app: &App, state: &guild::State, label: &str) -> Vec<Message> {
    let model = guild::model(app).expect("community settings are open");
    let media = media::State::default();
    // Tall enough for the whole page, which scrolls in a window.
    let mut harness = Harness::sized(iced::Size::new(1280.0, 2400.0));
    let mut frame = harness.frame(guild::view(app, &model, state, &media));
    let placed = harness.placed(&mut frame);
    let at = bounds_of(&placed, label).center();
    harness.click(&mut frame, at, mouse::Button::Left)
}

fn sidebar(texts: &[String]) -> Vec<&str> {
    let start = texts
        .iter()
        .position(|text| text == "Forked")
        .expect("the sidebar title");
    let end = texts
        .iter()
        .position(|text| text == "Branding")
        .expect("the Overview page");
    texts[start..end]
        .iter()
        .map(String::as_str)
        .filter(|text| !text.is_empty())
        .collect()
}

#[test]
fn sidebar_rows_follow_core_tabs() {
    let state = guild::State::default();
    // The owner: every tab of this plan, "People" with the Members link, the danger row;
    // the header repeats the open tab's name.
    let app = owner();
    let texts = texts_of(&app, &state);
    assert_eq!(
        sidebar(&texts),
        [
            "Forked",
            "Overview",
            "Roles",
            "Moderation",
            // The Soundboard tab (#1573).
            "EXPRESSIONS",
            "Soundboard",
            "PEOPLE",
            "Members",
            "Invites",
            "Bans",
            "Delete community",
            "Overview",
        ],
        "{texts:?}"
    );
    // The rows are the store's tabs, in its order.
    let model = guild::model(&app).expect("open");
    let tabs: Vec<GuildTab> = model
        .nav
        .iter()
        .flat_map(|group| group.tabs.clone())
        .collect();
    assert_eq!(
        tabs,
        [
            GuildTab::Overview,
            GuildTab::Roles,
            GuildTab::Moderation,
            GuildTab::Soundboard,
            GuildTab::Members,
            GuildTab::Invites,
            GuildTab::Bans,
        ]
    );
    // A tab row selects its tab through the store.
    assert!(matches!(
        click(&app, &state, "Roles").as_slice(),
        [Message::Tab(GuildTab::Roles)]
    ));

    // A moderator with MANAGE_GUILD but not the owner: no "Delete community".
    let app = moderator_with_manage_guild();
    let texts = texts_of(&app, &state);
    let rows = sidebar(&texts);
    assert!(!rows.contains(&"Delete community"), "{rows:?}");
    assert_eq!(rows[1], "Overview", "{rows:?}");
}

#[test]
fn overview_fields_emit_edits() {
    let mut app = owner();
    let mut state = guild::State::default();
    let edit = |edit: FieldEdit| vec![UserAction::Admin(AdminAction::Form(FormAction::Edit(edit)))];
    let send = |app: &mut App, state: &mut guild::State, message: overview::Message| {
        guild::update(state, Message::Overview(message), app)
    };
    let actions = send(
        &mut app,
        &mut state,
        overview::Message::Name("Forked & co".to_owned()),
    );
    assert_eq!(
        format!("{actions:?}"),
        format!("{:?}", edit(FieldEdit::Name("Forked & co".to_owned())))
    );
    let cases: Vec<(overview::Message, FieldEdit)> = vec![
        (
            overview::Message::AfkTimeout(1800),
            FieldEdit::AfkTimeout(1800),
        ),
        (
            overview::Message::AfkChannel(None),
            FieldEdit::AfkChannel(None),
        ),
        (
            overview::Message::SystemChannel(None),
            FieldEdit::SystemChannel(None),
        ),
        (
            overview::Message::HideJoinMessages(false),
            FieldEdit::HideJoinMessages(false),
        ),
        (
            overview::Message::DefaultNotifications(MessageNotifications::AllMessages),
            FieldEdit::DefaultNotifications(MessageNotifications::AllMessages),
        ),
        (
            overview::Message::DetachedBanner(true),
            FieldEdit::DetachedBanner(true),
        ),
        (
            overview::Message::FlexibleChannelNames(true),
            FieldEdit::FlexibleChannelNames(true),
        ),
        (
            overview::Message::HideOwnerCrown(true),
            FieldEdit::HideOwnerCrown(true),
        ),
        (
            overview::Message::Remove(overview::Slot::Icon),
            FieldEdit::Icon(None),
        ),
    ];
    for (message, expected) in cases {
        let actions = send(&mut app, &mut state, message.clone());
        assert_eq!(
            format!("{actions:?}"),
            format!("{:?}", edit(expected)),
            "{message:?}"
        );
    }

    // "Upload icon" opens the source picker ("Change icon", #748), whose "Upload a file"
    // asks the shell for the open dialog, once; nothing for the store yet.
    let clicked = click(&app, &state, "Upload icon");
    assert!(
        matches!(
            clicked.as_slice(),
            [Message::Overview(overview::Message::Upload(
                overview::Slot::Icon
            ))]
        ),
        "{clicked:?}"
    );
    for message in clicked {
        assert!(guild::update(&mut state, message, &app).is_empty());
    }
    assert_eq!(state.overview.take_pick_request(), None);
    assert_eq!(state.overview.source, Some(overview::Slot::Icon));
    let texts = texts_of(&app, &state);
    for shown in [overview::CHANGE_ICON, "Upload a file"] {
        assert!(texts.iter().any(|text| text == shown), "{shown}: {texts:?}");
    }
    // ANIMATED_ICON: the formats with GIF and APNG; the account's limit; 512×512.
    assert!(
        texts
            .iter()
            .any(|text| text.starts_with("PNG, JPEG, WebP, GIF, APNG")
                && text.ends_with("Recommended: 512×512px")),
        "{texts:?}"
    );
    let clicked = click(&app, &state, "Upload a file");
    assert!(
        matches!(
            clicked.as_slice(),
            [Message::Overview(overview::Message::UploadFile)]
        ),
        "{clicked:?}"
    );
    for message in clicked {
        assert!(guild::update(&mut state, message, &app).is_empty());
    }
    assert_eq!(state.overview.source, None, "the picker closes");
    assert_eq!(
        state.overview.take_pick_request(),
        Some(overview::Slot::Icon)
    );
    assert_eq!(state.overview.take_pick_request(), None);

    // A still picture is read, then cropped: "Save icon" hands the PNG to the shell, which
    // names it; the named file is the icon the store gets.
    let png = {
        let picture = ::image::RgbaImage::from_pixel(64, 32, ::image::Rgba([200, 30, 30, 255]));
        let mut bytes = Vec::new();
        ::image::DynamicImage::ImageRgba8(picture)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                ::image::ImageFormat::Png,
            )
            .expect("encode");
        bytes
    };
    let picked = FileRef {
        id: 7,
        source: FileSource::Path("/tmp/icon.png".into()),
        name: "icon.png".to_owned(),
        size: png.len() as u64,
        content_type: "image/png".to_owned(),
    };
    let actions = send(
        &mut app,
        &mut state,
        overview::Message::Picked(overview::Slot::Icon, Some(picked.clone())),
    );
    assert!(actions.is_empty(), "{actions:?}");
    let request = state.overview.take_read_request().expect("a read");
    assert_eq!(request.file, picked);
    let actions = send(
        &mut app,
        &mut state,
        overview::Message::Read {
            slot: overview::Slot::Icon,
            file: picked,
            bytes: Some(Arc::new(png)),
        },
    );
    assert!(actions.is_empty());
    assert!(state.overview.crop.is_some(), "the crop step opens");
    let texts = texts_of(&app, &state);
    assert!(
        texts.iter().any(|text| text == overview::CROP_TITLE),
        "{texts:?}"
    );
    let actions = send(
        &mut app,
        &mut state,
        overview::Message::Crop(
            flaxative_ui::screens::main::dms::group_settings::Message::CropSave,
        ),
    );
    assert!(actions.is_empty());
    assert!(
        state.overview.take_crop_output().is_some(),
        "the cropped PNG"
    );
    let named = FileRef {
        id: 8,
        source: FileSource::Path("/tmp/cropped.png".into()),
        name: "cropped.png".to_owned(),
        size: 400,
        content_type: "image/png".to_owned(),
    };
    let actions = send(
        &mut app,
        &mut state,
        overview::Message::Cropped(named.clone()),
    );
    assert_eq!(
        format!("{actions:?}"),
        format!("{:?}", edit(FieldEdit::Icon(Some(named.clone()))))
    );
    assert!(state.overview.preview(named.id).is_some(), "its preview");

    // A GIF is read, then (the community has ANIMATED_ICON) confirmed, as it cannot be
    // cropped: "Cancel" drops it, "Continue" sends it as picked (#748).
    let gif = FileRef {
        id: 9,
        content_type: "image/gif".to_owned(),
        ..named
    };
    let gif_bytes = Arc::new(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;".to_vec());
    let pick_gif = |app: &mut App, state: &mut guild::State| {
        let actions = send(
            app,
            state,
            overview::Message::Picked(overview::Slot::Icon, Some(gif.clone())),
        );
        assert!(actions.is_empty(), "{actions:?}");
        assert!(state.overview.take_read_request().is_some(), "read first");
        let actions = send(
            app,
            state,
            overview::Message::Read {
                slot: overview::Slot::Icon,
                file: gif.clone(),
                bytes: Some(Arc::clone(&gif_bytes)),
            },
        );
        assert!(actions.is_empty(), "{actions:?}");
        assert!(state.overview.crop.is_none(), "not cropped");
    };
    pick_gif(&mut app, &mut state);
    let notice = overview::animated_notice("GIF");
    assert_eq!(
        notice,
        "Cropping animated GIF files isn't supported yet. The original image will be used."
    );
    let texts = texts_of(&app, &state);
    assert!(texts.contains(&notice), "{texts:?}");
    assert!(send(&mut app, &mut state, overview::Message::DropAnimated).is_empty());
    assert!(state.overview.animated.is_none());
    pick_gif(&mut app, &mut state);
    let actions = send(&mut app, &mut state, overview::Message::UseAnimated);
    assert_eq!(
        format!("{actions:?}"),
        format!("{:?}", edit(FieldEdit::Icon(Some(gif.clone()))))
    );

    // "Advanced" is collapsed until its header is clicked.
    assert!(
        !texts_of(&app, &state)
            .iter()
            .any(|text| text == overview::FLEXIBLE_NAMES)
    );
    for message in click(&app, &state, overview::ADVANCED) {
        guild::update(&mut state, message, &app);
    }
    let texts = texts_of(&app, &state);
    for shown in [overview::FLEXIBLE_NAMES, overview::HIDE_OWNER_CROWN] {
        assert!(texts.iter().any(|text| text == shown), "{shown}: {texts:?}");
    }
}

/// A PNG of `width` × `height`.
fn png(width: u32, height: u32) -> Vec<u8> {
    let picture = ::image::RgbaImage::from_pixel(width, height, ::image::Rgba([30, 120, 200, 255]));
    let mut bytes = Vec::new();
    ::image::DynamicImage::ImageRgba8(picture)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            ::image::ImageFormat::Png,
        )
        .expect("encode");
    bytes
}

/// A still banner is read, then cropped to 16:9 ("Crop banner", #747): "Save banner" hands
/// the PNG to the shell, which names it; the named file is the banner the store gets. An
/// untouched 16:9 picture within 2048 × 1152 goes as picked.
#[test]
fn banner_is_cropped_to_sixteen_by_nine() {
    use flaxative_ui::screens::main::dms::group_settings::Message as CropMessage;
    let mut app = owner();
    let mut state = guild::State::default();
    let send = |app: &mut App, state: &mut guild::State, message: overview::Message| {
        guild::update(state, Message::Overview(message), app)
    };
    let bytes = png(1200, 1000);
    let picked = FileRef {
        id: 21,
        source: FileSource::Path("/tmp/banner.png".into()),
        name: "banner.png".to_owned(),
        size: bytes.len() as u64,
        content_type: "image/png".to_owned(),
    };
    let actions = send(
        &mut app,
        &mut state,
        overview::Message::Picked(overview::Slot::Banner, Some(picked.clone())),
    );
    assert!(
        actions.is_empty(),
        "nothing is sent before the crop: {actions:?}"
    );
    let request = state.overview.take_read_request().expect("a read");
    assert_eq!(request.slot, overview::Slot::Banner);
    send(
        &mut app,
        &mut state,
        overview::Message::Read {
            slot: overview::Slot::Banner,
            file: picked,
            bytes: Some(Arc::new(bytes)),
        },
    );
    let open = state.overview.crop.as_ref().expect("the crop step opens");
    assert_eq!(open.slot, overview::Slot::Banner);
    assert!(!open.crop.skip, "not 16:9");
    let texts = texts_of(&app, &state);
    for shown in [
        overview::BANNER_CROP_TITLE,
        overview::BANNER_CROP_DESCRIPTION,
        overview::SAVE_BANNER,
        "Height",
    ] {
        assert!(texts.iter().any(|text| text == shown), "{shown}: {texts:?}");
    }
    send(
        &mut app,
        &mut state,
        overview::Message::Crop(CropMessage::CropSave),
    );
    let out = state.overview.take_crop_output().expect("the cropped PNG");
    let out = ::image::load_from_memory(&out).expect("a PNG");
    // The whole width, 16:9 (1200 × 675).
    assert_eq!((out.width(), out.height()), (1200, 675));
    let named = FileRef {
        id: 22,
        source: FileSource::Path("/tmp/cropped-banner.png".into()),
        name: "cropped-banner.png".to_owned(),
        size: 400,
        content_type: "image/png".to_owned(),
    };
    let actions = send(
        &mut app,
        &mut state,
        overview::Message::Cropped(named.clone()),
    );
    assert_eq!(
        format!("{actions:?}"),
        format!(
            "{:?}",
            vec![UserAction::Admin(AdminAction::Form(FormAction::Edit(
                FieldEdit::Banner(Some(named.clone()))
            )))]
        )
    );
    assert!(state.overview.preview(named.id).is_some(), "its preview");

    // The "Height" slider halves the rectangle's height at most: 32:9.
    let bytes = png(1600, 1000);
    let picked = FileRef {
        id: 23,
        source: FileSource::Path("/tmp/wide.png".into()),
        name: "wide.png".to_owned(),
        size: bytes.len() as u64,
        content_type: "image/png".to_owned(),
    };
    send(
        &mut app,
        &mut state,
        overview::Message::Picked(overview::Slot::Banner, Some(picked.clone())),
    );
    send(
        &mut app,
        &mut state,
        overview::Message::Read {
            slot: overview::Slot::Banner,
            file: picked,
            bytes: Some(Arc::new(bytes)),
        },
    );
    send(
        &mut app,
        &mut state,
        overview::Message::Crop(CropMessage::CropHeight(0.1)),
    );
    let crop = &state.overview.crop.as_ref().expect("open").crop;
    assert!(
        (crop.height - 0.5).abs() < f32::EPSILON,
        "kept within 50-100 %"
    );
    assert!(crop.has_edits());
    send(
        &mut app,
        &mut state,
        overview::Message::Crop(CropMessage::CropSave),
    );
    let out = state.overview.take_crop_output().expect("the cropped PNG");
    let out = ::image::load_from_memory(&out).expect("a PNG");
    assert_eq!((out.width(), out.height()), (1600, 450));

    // A 16:9 picture within 2048 × 1152, untouched: "Save banner" sends it as picked.
    let bytes = png(1280, 720);
    let picked = FileRef {
        id: 24,
        source: FileSource::Path("/tmp/exact.png".into()),
        name: "exact.png".to_owned(),
        size: bytes.len() as u64,
        content_type: "image/png".to_owned(),
    };
    send(
        &mut app,
        &mut state,
        overview::Message::Picked(overview::Slot::Banner, Some(picked.clone())),
    );
    send(
        &mut app,
        &mut state,
        overview::Message::Read {
            slot: overview::Slot::Banner,
            file: picked.clone(),
            bytes: Some(Arc::new(bytes)),
        },
    );
    assert!(
        state
            .overview
            .crop
            .as_ref()
            .is_some_and(|open| open.crop.skip)
    );
    let actions = send(
        &mut app,
        &mut state,
        overview::Message::Crop(CropMessage::CropSave),
    );
    assert!(state.overview.take_crop_output().is_none());
    assert_eq!(
        format!("{actions:?}"),
        format!(
            "{:?}",
            vec![UserAction::Admin(AdminAction::Form(FormAction::Edit(
                FieldEdit::Banner(Some(picked))
            )))]
        )
    );

    // An animated banner is not cropped; without ANIMATED_BANNER it goes as picked after its
    // read (the store refuses it with the original's message).
    let gif = FileRef {
        id: 25,
        source: FileSource::Path("/tmp/banner.gif".into()),
        name: "banner.gif".to_owned(),
        size: 100,
        content_type: "image/gif".to_owned(),
    };
    let actions = send(
        &mut app,
        &mut state,
        overview::Message::Picked(overview::Slot::Banner, Some(gif.clone())),
    );
    assert!(actions.is_empty(), "{actions:?}");
    assert!(state.overview.take_read_request().is_some(), "read first");
    let actions = send(
        &mut app,
        &mut state,
        overview::Message::Read {
            slot: overview::Slot::Banner,
            file: gif.clone(),
            bytes: Some(Arc::new(b"GIF89a\x01\x00\x01\x00".to_vec())),
        },
    );
    assert!(state.overview.crop.is_none() && state.overview.animated.is_none());
    assert_eq!(
        format!("{actions:?}"),
        format!(
            "{:?}",
            vec![UserAction::Admin(AdminAction::Form(FormAction::Edit(
                FieldEdit::Banner(Some(gif))
            )))]
        )
    );
}

#[test]
fn banner_section_only_with_feature() {
    let state = guild::State::default();
    let mut app = owner();
    let texts = texts_of(&app, &state);
    for shown in [
        overview::BANNER,
        overview::DETACHED_BANNER,
        overview::UPLOAD_BANNER,
    ] {
        assert!(texts.iter().any(|text| text == shown), "{shown}: {texts:?}");
    }
    // Without BANNER: neither the banner nor its switch.
    let ready: Value = serde_json::from_str(READY).expect("READY");
    let mut guild = ready["d"]["guilds"][0]["properties"].clone();
    guild["features"] = json!(["ANIMATED_ICON"]);
    let frame = json!({"op": 0, "t": "GUILD_UPDATE", "d": guild});
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
    let texts = texts_of(&app, &state);
    for gone in [
        overview::BANNER,
        overview::DETACHED_BANNER,
        overview::UPLOAD_BANNER,
    ] {
        assert!(!texts.iter().any(|text| text == gone), "{gone}: {texts:?}");
    }
    // "Upload banner" asks for nothing then.
    let mut state = guild::State::default();
    guild::update(
        &mut state,
        Message::Overview(overview::Message::Upload(overview::Slot::Banner)),
        &app,
    );
    assert_eq!(state.overview.take_pick_request(), None);
}

#[test]
fn bar_appears_when_dirty_and_saves() {
    let mut app = owner();
    let mut state = guild::State::default();
    let texts = texts_of(&app, &state);
    assert!(!texts.iter().any(|text| text == guild::UNSAVED_CHANGES));

    let actions = guild::update(
        &mut state,
        Message::Overview(overview::Message::Name("Forked HQ".to_owned())),
        &app,
    );
    assert!(
        apply(&mut app, actions).is_empty(),
        "nothing sent before Save"
    );
    let texts = texts_of(&app, &state);
    for shown in [guild::UNSAVED_CHANGES, guild::RESET, guild::SAVE_CHANGES] {
        assert!(texts.iter().any(|text| text == shown), "{shown}: {texts:?}");
    }

    // "Reset" restores the community's name.
    let reset = click(&app, &state, guild::RESET);
    let actions: Vec<UserAction> = reset
        .into_iter()
        .flat_map(|message| guild::update(&mut state, message, &app))
        .collect();
    apply(&mut app, actions);
    assert!(guild::model(&app).expect("open").bar.is_none());

    // Edited again, "Save changes" sends one guild PATCH with the name only.
    let actions = guild::update(
        &mut state,
        Message::Overview(overview::Message::Name("Forked HQ".to_owned())),
        &app,
    );
    apply(&mut app, actions);
    let save = click(&app, &state, guild::SAVE_CHANGES);
    let actions: Vec<UserAction> = save
        .into_iter()
        .flat_map(|message| guild::update(&mut state, message, &app))
        .collect();
    assert_eq!(
        format!("{actions:?}"),
        format!(
            "{:?}",
            vec![UserAction::Admin(AdminAction::Form(FormAction::Save))]
        )
    );
    let effects = apply(&mut app, actions);
    let patch = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                req:
                    ApiRequest::UpdateGuild {
                        guild_id, request, ..
                    },
                ..
            } => Some((*guild_id, request.clone())),
            _ => None,
        })
        .expect("a guild PATCH");
    assert_eq!(patch.0, GUILD);
    assert_eq!(patch.1.name.as_deref(), Some("Forked HQ"));
    assert_eq!(patch.1.afk_timeout, None);
    // The bar spins while the save is out.
    assert!(guild::model(&app).expect("open").bar.expect("bar").saving);
}

#[test]
fn escape_with_dirty_form_flashes() {
    let mut app = owner();
    let mut state = guild::State::default();
    let escape = |app: &App, state: &guild::State| -> Vec<Message> {
        let model = guild::model(app).expect("open");
        let media = media::State::default();
        let mut harness = Harness::new();
        let mut frame = harness.frame(guild::view(app, &model, state, &media));
        harness.event(
            &mut frame,
            iced::Point::new(1.0, 1.0),
            &Event::Keyboard(keyboard::Event::KeyPressed {
                key: keyboard::Key::Named(key::Named::Escape),
                modified_key: keyboard::Key::Named(key::Named::Escape),
                physical_key: key::Physical::Code(key::Code::Escape),
                location: keyboard::Location::Standard,
                modifiers: Modifiers::empty(),
                text: None,
                repeat: false,
            }),
        )
    };
    let actions = guild::update(
        &mut state,
        Message::Overview(overview::Message::Name("Forked HQ".to_owned())),
        &app,
    );
    apply(&mut app, actions);

    // Dirty: Escape asks to close; the store flashes the bar and stays.
    let messages = escape(&app, &state);
    assert!(
        matches!(
            messages.as_slice(),
            [Message::Shell(
                flaxative_ui::screens::entity_settings::Message::Close
            )]
        ),
        "{messages:?}"
    );
    for message in messages {
        let actions = guild::update(&mut state, message, &app);
        apply(&mut app, actions);
    }
    let settings = app.admin.guild_settings.as_ref().expect("still open");
    assert_eq!(settings.flash, 1);
    assert_eq!(guild::model(&app).expect("open").bar.expect("bar").flash, 1);
    // The same for a tab row and "Delete community".
    for label in ["Roles", "Delete community"] {
        for message in click(&app, &state, label) {
            let actions = guild::update(&mut state, message, &app);
            apply(&mut app, actions);
        }
    }
    let settings = app.admin.guild_settings.as_ref().expect("still open");
    assert_eq!((settings.tab, settings.flash), (GuildTab::Overview, 3));

    // Clean: Escape closes.
    for message in click(&app, &state, guild::RESET) {
        let actions = guild::update(&mut state, message, &app);
        apply(&mut app, actions);
    }
    for message in escape(&app, &state) {
        let actions = guild::update(&mut state, message, &app);
        apply(&mut app, actions);
    }
    assert!(app.admin.guild_settings.is_none());
}

#[test]
fn members_row_emits_open_members_page() {
    let mut app = owner();
    let mut state = guild::State::default();
    let messages = click(&app, &state, "Members");
    assert!(
        matches!(messages.as_slice(), [Message::Tab(GuildTab::Members)]),
        "{messages:?}"
    );
    let actions: Vec<UserAction> = messages
        .into_iter()
        .flat_map(|message| guild::update(&mut state, message, &app))
        .collect();
    assert_eq!(
        format!("{actions:?}"),
        format!(
            "{:?}",
            vec![UserAction::Admin(AdminAction::SelectTab(
                SettingsTabRef::Guild(GuildTab::Members)
            ))]
        )
    );
    apply(&mut app, actions);
    assert!(app.admin.guild_settings.is_none(), "the settings close");
    assert_eq!(
        app.admin.members_page.as_ref().map(|page| page.guild_id),
        Some(GUILD)
    );
}

#[test]
fn screen_replaces_the_main_screen_and_refusals_show() {
    let mut app = owner();
    let mut local = flaxative_ui::Local::default();
    let mut harness = Harness::new();
    let texts = {
        let mut frame = harness.frame(flaxative_ui::view(&app, &local));
        harness.texts(&mut frame)
    };
    assert!(
        texts.iter().any(|text| text == overview::BRANDING),
        "{texts:?}"
    );
    // A picked icon the store refuses: the original's alert over the screen.
    let huge = FileRef {
        id: 3,
        source: FileSource::Path("/tmp/huge.png".into()),
        name: "huge.png".to_owned(),
        size: 1 << 30,
        content_type: "image/png".to_owned(),
    };
    let actions = guild::update(
        &mut local.account.guild_settings,
        Message::Overview(overview::Message::Picked(overview::Slot::Icon, Some(huge))),
        &app,
    );
    apply(&mut app, actions);
    let error = app.admin.error.clone().expect("a refusal");
    let mut frame = harness.frame(flaxative_ui::view(&app, &local));
    let texts = harness.texts(&mut frame);
    for shown in [flaxative_core::admin::guild::IMAGE_REFUSED, error.as_str()] {
        assert!(texts.iter().any(|text| text == shown), "{shown}: {texts:?}");
    }
    let icon = &app
        .admin
        .guild_settings
        .as_ref()
        .expect("open")
        .overview
        .draft
        .icon;
    assert!(matches!(
        icon,
        ImageValue::Server(Some(_)) | ImageValue::Server(None)
    ));
}

/// `admin.error` is the store's general failure field: a failure the Overview did not cause
/// (a channel move refused before the settings opened, a pause of invites) is not drawn as
/// the image alert, and Escape does not dismiss it unseen. Only the refusal of an image the
/// Overview just sent is, and only on the Overview.
#[test]
fn only_an_image_refusal_shows_as_the_image_alert() {
    let mut app = owner();
    let mut state = guild::State::default();
    app.admin.error = Some(flaxative_core::admin::reorder::CATEGORY_FULL_TEXT.to_owned());
    let texts = texts_of(&app, &state);
    assert!(
        !texts
            .iter()
            .any(|text| text == flaxative_core::admin::guild::IMAGE_REFUSED),
        "{texts:?}"
    );
    assert!(
        guild::escape(&mut state, &app).is_none(),
        "Escape is the screen's"
    );
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::DismissError,
    )));

    // The refusal of a picked icon shows; on another tab it is not drawn and Escape is the
    // screen's.
    let huge = FileRef {
        id: 3,
        source: FileSource::Path("/tmp/huge.png".into()),
        name: "huge.png".to_owned(),
        size: 1 << 30,
        content_type: "image/png".to_owned(),
    };
    let actions = guild::update(
        &mut state,
        Message::Overview(overview::Message::Picked(overview::Slot::Icon, Some(huge))),
        &app,
    );
    apply(&mut app, actions);
    assert!(app.admin.error.is_some(), "the store refused it");
    let texts = texts_of(&app, &state);
    assert!(
        texts
            .iter()
            .any(|text| text == flaxative_core::admin::guild::IMAGE_REFUSED),
        "{texts:?}"
    );
    app.admin.guild_settings.as_mut().expect("open").tab = GuildTab::Moderation;
    let texts = texts_of(&app, &state);
    assert!(
        !texts
            .iter()
            .any(|text| text == flaxative_core::admin::guild::IMAGE_REFUSED),
        "{texts:?}"
    );
    assert!(
        guild::escape(&mut state, &app).is_none(),
        "no hidden error is dismissed"
    );
    app.admin.guild_settings.as_mut().expect("open").tab = GuildTab::Overview;
    assert!(
        guild::escape(&mut state, &app).is_some(),
        "back on the Overview, Escape closes the alert"
    );
}

// Server administration 24: the Moderation, Invites and Bans tabs (`GT/GuildModerationTab.tsx`,
// `GT/GuildInvitesTab.tsx`, `GT/GuildBansTab.tsx`, `BanDetailsModal.tsx`), and the store
// confirms they ask for, drawn over the screen.

const SERVERADMIN_BANS: &str = include_str!("../../../fixtures/serveradmin/bans.json");
const SERVERADMIN_INVITES: &str = include_str!("../../../fixtures/serveradmin/invites.json");
/// `spamfarm#1337` of `fixtures/serveradmin/bans.json`, banned with a reason.
const SPAMFARM: Snowflake = Snowflake(1_554_240_000_000_000_201);

/// The screen's messages turned into store actions, applied; the effects.
fn send(app: &mut App, state: &mut guild::State, messages: Vec<Message>) -> Vec<Effect> {
    let actions: Vec<UserAction> = messages
        .into_iter()
        .flat_map(|message| guild::update(state, message, app))
        .collect();
    apply(app, actions)
}

fn actions_of(state: &mut guild::State, app: &App, messages: Vec<Message>) -> String {
    let actions: Vec<UserAction> = messages
        .into_iter()
        .flat_map(|message| guild::update(state, message, app))
        .collect();
    format!("{actions:?}")
}

fn admin_actions(actions: Vec<AdminAction>) -> String {
    format!(
        "{:?}",
        actions
            .into_iter()
            .map(UserAction::Admin)
            .collect::<Vec<_>>()
    )
}

/// Clicks the last text `label` of the screen (a modal's button comes after its title).
fn click_last(app: &App, state: &guild::State, label: &str, button: mouse::Button) -> Vec<Message> {
    let model = guild::model(app).expect("community settings are open");
    let media = media::State::default();
    let mut harness = Harness::sized(iced::Size::new(1280.0, 2400.0));
    let mut frame = harness.frame(guild::view(app, &model, state, &media));
    let placed = harness.placed(&mut frame);
    let at = placed
        .iter()
        .rev()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| bounds.center())
        .unwrap_or_else(|| panic!("no text {label:?} in {placed:?}"));
    harness.click(&mut frame, at, button)
}

fn tall_texts(app: &App, state: &guild::State) -> Vec<String> {
    let model = guild::model(app).expect("community settings are open");
    let media = media::State::default();
    let mut harness = Harness::sized(iced::Size::new(1280.0, 2400.0));
    let mut frame = harness.frame(guild::view(app, &model, state, &media));
    harness.texts(&mut frame)
}

fn has(texts: &[String], label: &str) -> bool {
    texts.iter().any(|text| text == label)
}

/// The owner on the Invites tab with `fixtures/serveradmin/invites.json` loaded, the store's
/// clock on 15 November.
fn invites_open() -> App {
    let mut app = owner();
    app.notif_settings
        .set_clock(Clock::Fixed("2026-11-15T12:00:00Z".parse().expect("time")));
    open(&mut app, Some(GuildTab::Invites));
    let invites: Vec<InviteMetadata> =
        serde_json::from_str(SERVERADMIN_INVITES).expect("invites fixture");
    app.apply(CoreEvent::Api(ApiResult::GuildInvites {
        guild_id: GUILD,
        invites,
    }));
    app
}

/// The owner on the Bans tab with `fixtures/serveradmin/bans.json` loaded.
fn bans_open() -> App {
    let mut app = owner();
    open(&mut app, Some(GuildTab::Bans));
    let bans = GuildBan::list_from_value(serde_json::from_str(SERVERADMIN_BANS).expect("bans"));
    app.apply(CoreEvent::Api(ApiResult::Bans {
        guild_id: GUILD,
        bans,
    }));
    app
}

#[test]
fn moderation_radios_emit_edits() {
    let mut app = owner();
    open(&mut app, Some(GuildTab::Moderation));
    let mut state = guild::State::default();
    let texts = tall_texts(&app, &state);
    for label in [
        "Member verification",
        "None",
        "No verification is required.",
        "Low",
        "Requires a verified email address.",
        "Medium",
        "Requires a verified email address and an account that's at least 5 minutes old.",
        "High",
        "Requires everything in medium, plus being a member of the community for at least 10 minutes.",
        "Content filtering",
        "Off",
        "Let the community self-moderate",
        "Filter members without roles",
        "Suggested for most communities",
        "Filter everyone",
        "Maximum protection for family-friendly spaces",
    ] {
        assert!(has(&texts, label), "{label}: {texts:?}");
    }
    // Sub-project 10's mature-content section is not drawn.
    assert!(
        !has(&texts, "Mature content & content warnings"),
        "{texts:?}"
    );

    let messages = click(&app, &state, "Medium");
    assert_eq!(
        actions_of(&mut state, &app, messages.clone()),
        admin_actions(vec![AdminAction::Form(FormAction::Edit(
            FieldEdit::VerificationLevel(VerificationLevel::Medium)
        ))])
    );
    send(&mut app, &mut state, messages);
    let messages = click(&app, &state, "Filter everyone");
    assert_eq!(
        actions_of(&mut state, &app, messages.clone()),
        admin_actions(vec![AdminAction::Form(FormAction::Edit(
            FieldEdit::ContentFilter(ExplicitContentFilter::AllMembers)
        ))])
    );
    send(&mut app, &mut state, messages);
    let model = guild::model(&app).expect("open");
    let flaxative_core::admin::guild::GuildPage::Moderation(page) = &model.page else {
        panic!("the Moderation page: {:?}", model.page);
    };
    assert_eq!(page.verification_level, VerificationLevel::Medium);
    assert_eq!(
        page.explicit_content_filter,
        ExplicitContentFilter::AllMembers
    );
    // The bar shows: nothing is sent before "Save changes".
    assert!(has(&tall_texts(&app, &state), guild::SAVE_CHANGES));
}

#[test]
fn mfa_section_owner_only() {
    let mut app = owner();
    open(&mut app, Some(GuildTab::Moderation));
    let state = guild::State::default();
    let texts = tall_texts(&app, &state);
    for label in [
        "2FA requirement",
        "Require two-factor authentication for moderators before they can ban, kick, time out, or remove messages.",
        "Require 2FA for moderation actions",
    ] {
        assert!(has(&texts, label), "{label}: {texts:?}");
    }
    // The owner has no authenticator: the switch is disabled (the tooltip says why).
    assert!(
        click(&app, &state, "Require 2FA for moderation actions").is_empty(),
        "a disabled switch sends nothing"
    );

    let mut app = moderator_with_manage_guild();
    open(&mut app, Some(GuildTab::Moderation));
    let texts = tall_texts(&app, &state);
    assert!(has(&texts, "Member verification"), "{texts:?}");
    assert!(!has(&texts, "2FA requirement"), "{texts:?}");
    assert!(
        !has(&texts, "Require 2FA for moderation actions"),
        "{texts:?}"
    );
}

#[test]
fn invite_rows_and_toggle() {
    let mut app = invites_open();
    let mut state = guild::State::default();
    let texts = tall_texts(&app, &state);
    for label in [
        "Invites",
        "View all invites for this community. To create a new invite, go to a channel and use the invite button.",
        "Pause invites",
        "Show creation date instead of expiration date",
        "INVITER",
        "CHANNEL",
        "CODE",
        "USES",
        "EXPIRES",
        "forked",
        "Hq7mPz2K",
        "tmpVisit",
        "general",
        "off-topic",
        "Lobby",
        "Quiet corner",
        "17",
        "3 / 10",
        "0 / 1",
        "Never",
        "03:20:00:00",
        "19:00:00",
    ] {
        assert!(has(&texts, label), "{label}: {texts:?}");
    }
    // The toggle: "Created" and each invite's age.
    let messages = click(
        &app,
        &state,
        "Show creation date instead of expiration date",
    );
    assert_eq!(
        actions_of(&mut state, &app, messages.clone()),
        admin_actions(vec![AdminAction::Invites(
            InviteListAction::ShowCreatedDate(true)
        )])
    );
    send(&mut app, &mut state, messages);
    let texts = tall_texts(&app, &state);
    for label in ["CREATED", "1mo", "3d", "5h"] {
        assert!(has(&texts, label), "{label}: {texts:?}");
    }
    assert!(!has(&texts, "EXPIRES"), "{texts:?}");

    // The empty state.
    app.apply(CoreEvent::Api(ApiResult::GuildInvites {
        guild_id: GUILD,
        invites: Vec::new(),
    }));
    let texts = tall_texts(&app, &state);
    for label in [
        "No invite links",
        "This community doesn't have any invite links yet. Go to a channel and create an invite to invite people.",
    ] {
        assert!(has(&texts, label), "{label}: {texts:?}");
    }
    assert!(!has(&texts, "INVITER"), "{texts:?}");
}

#[test]
fn revoke_invite_confirm_strings() {
    let mut app = invites_open();
    let mut state = guild::State::default();
    send(
        &mut app,
        &mut state,
        vec![Message::Invites(invites::Message::List(
            invite_list::Message::Revoke("Hq7mPz2K".to_owned()),
        ))],
    );
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::RevokeInvite {
            code: "Hq7mPz2K".to_owned()
        })
    );
    let texts = tall_texts(&app, &state);
    for label in [
        "Delete invite",
        "Delete this invite? Can't be undone.",
        "Cancel",
    ] {
        assert!(has(&texts, label), "{label}: {texts:?}");
    }
    // The primary button sends the revoke confirmed.
    let messages = click_last(&app, &state, "Delete invite", mouse::Button::Left);
    assert_eq!(
        actions_of(&mut state, &app, messages.clone()),
        admin_actions(vec![AdminAction::Invites(InviteListAction::Revoke {
            code: "Hq7mPz2K".to_owned(),
            confirmed: true,
        })])
    );
    let effects = send(&mut app, &mut state, messages);
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api { req: ApiRequest::DeleteInvite { code }, .. } if code == "Hq7mPz2K"
        )),
        "{effects:?}"
    );
    assert_eq!(app.chat.confirm, None);
    // Cancel closes the confirm without a request.
    send(
        &mut app,
        &mut state,
        vec![Message::Invites(invites::Message::List(
            invite_list::Message::Revoke("forked".to_owned()),
        ))],
    );
    let messages = click_last(&app, &state, "Cancel", mouse::Button::Left);
    assert_eq!(
        actions_of(&mut state, &app, messages),
        format!("{:?}", vec![UserAction::CloseConfirm])
    );
    // Escape closes it first, before the screen.
    assert_eq!(
        format!("{:?}", guild::escape(&mut state, &app)),
        format!("{:?}", Some(vec![UserAction::CloseConfirm]))
    );
}

#[test]
fn pause_confirm_strings() {
    let mut app = invites_open();
    let mut state = guild::State::default();
    let messages = click(&app, &state, "Pause invites");
    assert_eq!(
        actions_of(&mut state, &app, messages.clone()),
        admin_actions(vec![AdminAction::Invites(InviteListAction::SetPaused {
            guild_id: GUILD,
            paused: true,
            confirmed: false,
        })])
    );
    send(&mut app, &mut state, messages);
    let texts = tall_texts(&app, &state);
    for label in [
        "Pause invites for this community",
        "Pause invites? New users won't be able to join through invite links until you re-enable them. Existing members won't be affected.",
        "Pause",
        "Cancel",
    ] {
        assert!(has(&texts, label), "{label}: {texts:?}");
    }
    let messages = click_last(&app, &state, "Pause", mouse::Button::Left);
    assert_eq!(
        actions_of(&mut state, &app, messages),
        admin_actions(vec![AdminAction::Invites(InviteListAction::SetPaused {
            guild_id: GUILD,
            paused: true,
            confirmed: true,
        })])
    );

    // Paused: "Enable invites", the notice, and the other confirm.
    app.apply(CoreEvent::User(UserAction::CloseConfirm));
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("Forked")
        .guild
        .features
        .push("INVITES_DISABLED".to_owned());
    let texts = tall_texts(&app, &state);
    for label in ["Enable invites", "Invites are paused for this community."] {
        assert!(has(&texts, label), "{label}: {texts:?}");
    }
    let messages = click(&app, &state, "Enable invites");
    send(&mut app, &mut state, messages);
    let texts = tall_texts(&app, &state);
    for label in [
        "Enable invites for this community",
        "Enable invites? Users will be able to join this community through invite links again.",
        "Enable",
    ] {
        assert!(has(&texts, label), "{label}: {texts:?}");
    }
}

#[test]
fn ban_search_filters_rows() {
    let mut app = bans_open();
    let mut state = guild::State::default();
    let texts = tall_texts(&app, &state);
    for label in [
        "Banned users",
        "View and manage banned users.",
        "spamfarm",
        "spamfarm#1337",
        "Hot Head",
        "hothead#0007",
        "lurker",
    ] {
        assert!(has(&texts, label), "{label}: {texts:?}");
    }
    let messages = vec![Message::Bans(bans::Message::Search("hot".to_owned()))];
    assert_eq!(
        actions_of(&mut state, &app, messages.clone()),
        admin_actions(vec![AdminAction::Bans(BanListAction::Search(
            "hot".to_owned()
        ))])
    );
    send(&mut app, &mut state, messages);
    let texts = tall_texts(&app, &state);
    assert!(has(&texts, "Hot Head"), "{texts:?}");
    assert!(!has(&texts, "spamfarm"), "{texts:?}");
    assert!(!has(&texts, "lurker"), "{texts:?}");
    // No match: the notice.
    send(
        &mut app,
        &mut state,
        vec![Message::Bans(bans::Message::Search("zzz".to_owned()))],
    );
    let texts = tall_texts(&app, &state);
    assert!(
        has(&texts, "No bans found matching your search."),
        "{texts:?}"
    );
    // No bans at all: the slate.
    app.apply(CoreEvent::Api(ApiResult::Bans {
        guild_id: GUILD,
        bans: Vec::new(),
    }));
    let texts = tall_texts(&app, &state);
    for label in [
        "No banned users",
        "No users are currently banned from this community.",
    ] {
        assert!(has(&texts, label), "{label}: {texts:?}");
    }
}

#[test]
fn ban_row_menu_and_details() {
    let mut app = bans_open();
    let mut state = guild::State::default();
    // A right click on the row opens its menu where the cursor is.
    let messages = click(&app, &state, "spamfarm#1337");
    assert!(
        messages.is_empty(),
        "a left click does nothing: {messages:?}"
    );
    let messages = click_last(&app, &state, "spamfarm#1337", mouse::Button::Right);
    assert!(
        matches!(
            messages.as_slice(),
            [Message::Bans(bans::Message::Open { user_id, .. })] if *user_id == SPAMFARM
        ),
        "{messages:?}"
    );
    send(&mut app, &mut state, messages);
    let texts = tall_texts(&app, &state);
    assert!(has(&texts, "View details"), "{texts:?}");
    assert!(has(&texts, "Revoke ban"), "{texts:?}");
    // "View details" opens the modal through the store.
    let messages = click_last(&app, &state, "View details", mouse::Button::Left);
    assert_eq!(
        actions_of(&mut state.clone(), &app, messages.clone()),
        admin_actions(vec![AdminAction::Bans(BanListAction::Details(SPAMFARM))])
    );
    send(&mut app, &mut state, messages);
    let texts = tall_texts(&app, &state);
    assert!(!has(&texts, "View details"), "the menu closed: {texts:?}");
    for label in [
        "Ban details",
        "REASON",
        "Posting scam links",
        "BANNED ON",
        "Nov 10, 2026",
        "BANNED BY",
        "Charlie",
        "Close",
        "Revoke ban",
    ] {
        assert!(has(&texts, label), "{label}: {texts:?}");
    }
    // Escape closes the modal first.
    assert_eq!(
        format!("{:?}", guild::escape(&mut state, &app)),
        format!(
            "{:?}",
            Some(vec![UserAction::Admin(AdminAction::CloseModal)])
        )
    );
    // "Revoke ban" asks first, with the original's text.
    let messages = click_last(&app, &state, "Revoke ban", mouse::Button::Left);
    assert_eq!(
        actions_of(&mut state, &app, messages.clone()),
        admin_actions(vec![AdminAction::Bans(BanListAction::Revoke {
            user_id: SPAMFARM,
            confirmed: false,
        })])
    );
    send(&mut app, &mut state, messages);
    let texts = tall_texts(&app, &state);
    assert!(
        has(
            &texts,
            "Are you sure you want to revoke the ban for spamfarm? They will be able to rejoin the community."
        ),
        "{texts:?}"
    );
    assert!(!has(&texts, "Ban details"), "the modal closed: {texts:?}");
    let messages = click_last(&app, &state, "Revoke ban", mouse::Button::Left);
    assert_eq!(
        actions_of(&mut state, &app, messages),
        admin_actions(vec![AdminAction::Bans(BanListAction::Revoke {
            user_id: SPAMFARM,
            confirmed: true,
        })])
    );

    // The row's "…" button opens the same menu under itself.
    app.apply(CoreEvent::User(UserAction::CloseConfirm));
    let mut state = guild::State::default();
    let model = guild::model(&app).expect("open");
    let media = media::State::default();
    let mut harness = Harness::sized(iced::Size::new(1280.0, 2400.0));
    let mut frame = harness.frame(guild::view(&app, &model, &state, &media));
    let placed = harness.placed(&mut frame);
    let tag = bounds_of(&placed, "spamfarm#1337");
    // The button is at the row's end, level with the name and tag.
    let button_x = (1..320)
        .rev()
        .map(|x| x as f32 * 4.0)
        .find(|&x| {
            let at = iced::Point::new(x, tag.y);
            !harness
                .click(&mut frame, at, mouse::Button::Left)
                .is_empty()
        })
        .expect("the more button");
    let messages = harness.click(
        &mut frame,
        iced::Point::new(button_x, tag.y),
        mouse::Button::Left,
    );
    drop(frame);
    assert!(
        matches!(
            messages.as_slice(),
            [Message::Bans(bans::Message::More { user_id, .. })] if *user_id == SPAMFARM
        ),
        "{messages:?}"
    );
    send(&mut app, &mut state, messages);
    assert!(has(&tall_texts(&app, &state), "View details"));
}
