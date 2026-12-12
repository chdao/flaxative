//! The "Choose background" gallery (camera backgrounds plan Task 11; spec §3.6, §5.3): its
//! two layouts (the limit of one, and the grid), the tiles and the chosen one's check,
//! picking, uploading through the dialog or a drop, removing (the trash, the context menu),
//! the counter, the upsell, the confirm, every message and toast, a tile whose thumbnail is
//! not on the bus, and Escape. The store is driven through `App::apply` with the fixtures;
//! the widgets run through iced's widget protocol with the software renderer; the shell runs
//! headless (`TestDaemon`) with fake dialogs and files. No camera is opened and no file is
//! read: thumbnails are the camera test pattern on a `FrameBus`.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::voice::VoiceSettingChange;
use flaxative_core::voice::camera::backgrounds::{
    ADD_FAILED, BackgroundAction, BackgroundEntry, BackgroundId, CameraFxEvent, GalleryNotice,
    ImportFailure, MediaKind, REMOVE_FAILED, REMOVED, REPLACE_BODY, REPLACE_TITLE, REPLACED,
    TOO_LARGE, UNSUPPORTED, UPLOADED, maximum_reached,
};
use flaxative_core::voice::camera::{CameraAction, CameraEvent};
use flaxative_core::voice::settings::CameraBackground;
use flaxative_core::{App, CoreEvent, SettingsTab, UserAction};
use flaxative_ui::screens::main::background_gallery::{
    self, ACCEPTED_EXTENSIONS, BLUR, CHOOSE_BACKGROUND, FAILED_TO_LOAD, FILE_FILTER, GalleryModel,
    Layout, MAX_SIZE, Message, NO_BACKGROUND, REMOVE_BACKGROUND, REPLACE, REPLACE_BACKGROUND,
    State, TRY_AGAIN, Tile, UPLOAD, UPLOAD_CUSTOM_BACKGROUND, UPSELL_DESCRIPTION,
};
use flaxative_ui::screens::main::{self, camera_preview};
use flaxative_ui::{Element, Local, UiMessage, WindowEvent};
use flaxative_video::pattern::TestPattern;
use flaxative_video::{FrameBus, VideoKey};
use fluxer_proto::limits::LimitConfig;
use iced::futures::future::BoxFuture;
use iced::keyboard::{self, key};
use iced::widget::space;
use iced::{Event, Point, Rectangle, Size, mouse};
use serde_json::json;

mod common;
mod headless;
use common::{app_with_history, user};
use headless::{Harness, pixel};

/// A window wide enough for three columns and tall enough for the whole gallery.
const WINDOW: Size = Size::new(1280.0, 1000.0);
/// The custom backgrounds of the fixtures: an id and when it was added. The second is the
/// newest.
const OLDER: (&str, u64) = ("0f1e2d3c4b5a6978", 1_764_806_400_000);
const NEWER: (&str, u64) = ("8796a5b4c3d2e1f0", 1_764_892_800_000);

fn id(raw: &str) -> BackgroundId {
    BackgroundId(raw.to_owned())
}

/// The basic scenario with "Camera preview" open on a started camera, the limit `max`, the
/// gallery holding `entries` and open.
fn gallery(max: u32, entries: &[(&str, u64)]) -> App {
    let mut app = app_with_history(Vec::new());
    let config: LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": { "max_custom_backgrounds": max } }
    ] }))
    .expect("limit document");
    app.session.limits = Some(Box::new(config));
    user(&mut app, UserAction::Camera(CameraAction::OpenPreview));
    app.apply(CoreEvent::Camera(CameraEvent::Started {
        width: 1280,
        height: 720,
        fps: 30,
    }));
    user(
        &mut app,
        UserAction::CameraBackground(BackgroundAction::OpenGallery),
    );
    app.apply(CoreEvent::CameraFx(CameraFxEvent::Listed(
        entries
            .iter()
            .map(|(raw, at)| BackgroundEntry {
                id: id(raw),
                created_at_ms: *at,
                kind: MediaKind::Static,
            })
            .collect(),
    )));
    app
}

fn choose(app: &mut App, background: CameraBackground) {
    user(
        app,
        UserAction::SetVoiceSetting(VoiceSettingChange::CameraBackground(background)),
    );
}

fn model(app: &App) -> GalleryModel {
    background_gallery::model(app).expect("the gallery is open")
}

/// A bus with the thumbnail of every background of `ids`.
fn thumbnails(ids: &[&str]) -> FrameBus {
    let bus = FrameBus::new();
    for raw in ids {
        bus.publish(
            VideoKey::CameraBackground {
                id: (*raw).to_owned(),
            },
            TestPattern::camera(320, 180).frame(1),
        );
    }
    bus
}

fn view<'a>(model: &GalleryModel, state: &State, bus: &'a FrameBus) -> Element<'a, Message> {
    background_gallery::over(
        space().width(iced::Fill).height(iced::Fill).into(),
        model,
        state,
        Some(bus),
        |message| message,
    )
}

fn texts(model: &GalleryModel, bus: &FrameBus) -> Vec<String> {
    let mut harness = Harness::sized(WINDOW);
    let state = State::default();
    let mut frame = harness.frame(view(model, &state, bus));
    harness.texts(&mut frame)
}

fn placed(model: &GalleryModel, bus: &FrameBus, wanted: &str) -> Rectangle {
    let mut harness = Harness::sized(WINDOW);
    let state = State::default();
    let mut frame = harness.frame(view(model, &state, bus));
    harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == wanted)
        .map(|(_, bounds)| bounds)
        .unwrap_or_else(|| panic!("{wanted} is drawn"))
}

/// Every message a click (of `button`) anywhere on the card sends, each once.
fn clicks(model: &GalleryModel, bus: &FrameBus, button: mouse::Button) -> Vec<Message> {
    let mut harness = Harness::sized(WINDOW);
    let state = State::default();
    let mut hits: Vec<Message> = Vec::new();
    for y in (0u16..1000).step_by(6) {
        for x in (340u16..940).step_by(8) {
            let mut frame = harness.frame(view(model, &state, bus));
            for hit in harness.click(&mut frame, Point::new(f32::from(x), f32::from(y)), button) {
                if !hits.contains(&hit) {
                    hits.push(hit);
                }
            }
        }
    }
    hits
}

/// What a click on the text `label` sends.
fn click_on(model: &GalleryModel, bus: &FrameBus, label: &str) -> Vec<Message> {
    let at = placed(model, bus, label);
    let mut harness = Harness::sized(WINDOW);
    let state = State::default();
    let mut frame = harness.frame(view(model, &state, bus));
    harness.click(
        &mut frame,
        Point::new(at.center_x(), at.center_y()),
        mouse::Button::Left,
    )
}

/// `UserAction` has no `PartialEq`: actions are compared as they print.
fn debug(actions: &[UserAction]) -> Vec<String> {
    actions.iter().map(|action| format!("{action:?}")).collect()
}

fn has(drawn: &[String], text: &str) -> bool {
    drawn.iter().any(|drawn| drawn == text)
}

fn told(app: &App, message: Message) -> Vec<UserAction> {
    background_gallery::update(&mut State::default(), message, app)
}

fn a_file(name: &str) -> FileRef {
    FileRef {
        id: 7,
        source: FileSource::Path(PathBuf::from(name)),
        name: name.to_owned(),
        size: 2_048,
        content_type: "image/png".to_owned(),
    }
}

fn escape() -> Event {
    Event::Keyboard(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(key::Named::Escape),
        modified_key: keyboard::Key::Named(key::Named::Escape),
        physical_key: key::Physical::Code(key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    })
}

#[test]
fn limit_one_empty_shows_the_placeholder_and_the_two_built_ins() {
    assert_eq!(CHOOSE_BACKGROUND, "Choose background");
    assert_eq!(UPLOAD_CUSTOM_BACKGROUND, "Upload custom background");
    assert_eq!(MAX_SIZE, "Max size: 10 MB.");
    let app = gallery(1, &[]);
    let gallery = model(&app);
    assert_eq!(gallery.layout, Layout::One { custom: None });
    assert_eq!(gallery.tiles, [Tile::None, Tile::Blur]);
    let bus = FrameBus::new();
    let drawn = texts(&gallery, &bus);
    for text in [
        CHOOSE_BACKGROUND,
        UPLOAD_CUSTOM_BACKGROUND,
        NO_BACKGROUND,
        BLUR,
        "0 / 1 custom backgrounds",
        MAX_SIZE,
    ] {
        assert!(has(&drawn, text), "{text} in {drawn:?}");
    }
    assert!(!has(&drawn, UPLOAD), "no upload tile: {drawn:?}");
    // The placeholder opens the dialog.
    assert_eq!(
        click_on(&gallery, &bus, UPLOAD_CUSTOM_BACKGROUND),
        [Message::Upload]
    );
    // "No background" and "Blur" side by side under it.
    let none = placed(&gallery, &bus, NO_BACKGROUND);
    let blur = placed(&gallery, &bus, BLUR);
    let upload = placed(&gallery, &bus, UPLOAD_CUSTOM_BACKGROUND);
    assert!((none.center_y() - blur.center_y()).abs() < 1.0);
    assert!(none.center_x() < blur.center_x());
    assert!(upload.y < none.y);
}

#[test]
fn limit_one_set_shows_replace_and_remove() {
    assert_eq!(REPLACE_BACKGROUND, "Replace background");
    assert_eq!(REMOVE_BACKGROUND, "Remove background");
    let app = gallery(1, &[OLDER]);
    let gallery = model(&app);
    assert_eq!(
        gallery.layout,
        Layout::One {
            custom: Some(id(OLDER.0))
        }
    );
    let bus = thumbnails(&[OLDER.0]);
    let drawn = texts(&gallery, &bus);
    assert!(!has(&drawn, UPLOAD_CUSTOM_BACKGROUND), "{drawn:?}");
    assert!(has(&drawn, "1 / 1 custom background"), "{drawn:?}");
    let hits = clicks(&gallery, &bus, mouse::Button::Left);
    for expected in [
        // "Replace background" opens the dialog; the store then asks to replace.
        Message::Upload,
        Message::Remove(id(OLDER.0)),
        Message::Select(CameraBackground::Image(id(OLDER.0))),
        Message::Select(CameraBackground::None),
        Message::Select(CameraBackground::Blur),
    ] {
        assert!(hits.contains(&expected), "{expected:?} in {hits:?}");
    }
}

#[test]
fn the_grid_lists_built_ins_then_customs_newest_first() {
    let app = gallery(15, &[OLDER, NEWER]);
    let gallery = model(&app);
    assert_eq!(gallery.layout, Layout::Grid);
    assert_eq!(
        gallery.tiles,
        [
            Tile::None,
            Tile::Blur,
            Tile::Upload { replace: false },
            Tile::Gif,
            Tile::Custom {
                id: id(NEWER.0),
                kind: MediaKind::Static
            },
            Tile::Custom {
                id: id(OLDER.0),
                kind: MediaKind::Static
            },
        ]
    );
    let bus = thumbnails(&[OLDER.0, NEWER.0]);
    let drawn = texts(&gallery, &bus);
    let order: Vec<&str> = drawn
        .iter()
        .map(String::as_str)
        .filter(|text| [NO_BACKGROUND, BLUR, UPLOAD].contains(text))
        .collect();
    assert_eq!(order, [NO_BACKGROUND, BLUR, UPLOAD]);
    // Three in a row from a 1024 px wide window, two from 640 px, one below.
    assert_eq!(background_gallery::columns(1280.0), 3);
    assert_eq!(background_gallery::columns(1024.0), 3);
    assert_eq!(background_gallery::columns(800.0), 2);
    assert_eq!(background_gallery::columns(639.0), 1);
    let none = placed(&gallery, &bus, NO_BACKGROUND);
    let upload = placed(&gallery, &bus, UPLOAD);
    assert!((none.center_y() - upload.center_y()).abs() < 1.0, "one row");
    // The newest custom background comes first: under "No background".
    let hits = clicks(&gallery, &bus, mouse::Button::Left);
    let customs: Vec<&Message> = hits
        .iter()
        .filter(|hit| matches!(hit, Message::Select(CameraBackground::Image(_))))
        .collect();
    assert_eq!(
        customs,
        [
            &Message::Select(CameraBackground::Image(id(NEWER.0))),
            &Message::Select(CameraBackground::Image(id(OLDER.0))),
        ]
    );
    assert!(hits.contains(&Message::Upload), "{hits:?}");
}

/// The brand pixels (the check badge, the chosen border) left and right of the window's
/// middle, the gallery drawn in the harness's 900 px window (two columns).
fn brand_sides(app: &App) -> (usize, usize) {
    let gallery = model(app);
    let bus = FrameBus::new();
    let state = State::default();
    let mut harness = Harness::new();
    let frame = harness.frame(view(&gallery, &state, &bus));
    let pixels = harness.draw(&frame, Point::new(5.0, 5.0), "background_gallery_check");
    let brand = flaxative_ui::theme::Theme::DARK.colors().brand_primary;
    let near = |[r, g, b, _]: [u8; 4]| {
        let close = |channel: u8, want: f32| (f32::from(channel) / 255.0 - want).abs() < 0.03;
        close(r, brand.r) && close(g, brand.g) && close(b, brand.b)
    };
    let (mut left, mut right) = (0, 0);
    for y in 0..600 {
        for x in 150..750 {
            if near(pixel(&pixels, x, y)) {
                if x < 450 {
                    left += 1;
                } else {
                    right += 1;
                }
            }
        }
    }
    (left, right)
}

#[test]
fn the_selected_tile_has_the_check() {
    let mut app = gallery(1, &[]);
    // The placeholder's "or pick a GIF from …" is in the brand colour too (Task 14).
    app.session.gif = None;
    assert_eq!(model(&app).selected, CameraBackground::None);
    let (left, right) = brand_sides(&app);
    assert!(
        left > 50 && right == 0,
        "No background chosen: {left} / {right}"
    );
    choose(&mut app, CameraBackground::Blur);
    assert_eq!(model(&app).selected, CameraBackground::Blur);
    let (left, right) = brand_sides(&app);
    assert!(left == 0 && right > 50, "Blur chosen: {left} / {right}");
    // An id the gallery does not hold is "No background".
    choose(&mut app, CameraBackground::Image(id("ffffffffffffffff")));
    assert_eq!(model(&app).selected, CameraBackground::None);
}

#[test]
fn picking_a_tile_selects_and_closes() {
    let mut app = gallery(15, &[OLDER]);
    for (message, choice) in [
        (
            Message::Select(CameraBackground::Blur),
            CameraBackground::Blur,
        ),
        (
            Message::Select(CameraBackground::Image(id(OLDER.0))),
            CameraBackground::Image(id(OLDER.0)),
        ),
        (
            Message::Select(CameraBackground::None),
            CameraBackground::None,
        ),
    ] {
        user(
            &mut app,
            UserAction::CameraBackground(BackgroundAction::OpenGallery),
        );
        let actions = told(&app, message);
        assert_eq!(
            debug(&actions),
            debug(&[UserAction::CameraBackground(BackgroundAction::Select(
                choice.clone()
            ))])
        );
        for action in actions {
            user(&mut app, action);
        }
        assert_eq!(app.machine.voice.settings.video.background, choice);
        assert!(background_gallery::model(&app).is_none(), "closed");
        // The preview stays open under it.
        assert!(camera_preview::model(&app, true).is_some());
    }
}

/// The sound files of the shell: never read here.
struct NoFiles;

impl flaxative_ui::files::SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<flaxative_core::voice::SoundBytes, flaxative_ui::files::FileError>>
    {
        Box::pin(async { Err(flaxative_ui::files::FileError::Unsupported) })
    }
}

/// Opens no dialog; records the filters asked for.
#[derive(Default)]
struct FilterRecorder {
    filters: Mutex<Vec<Option<flaxative_ui::files::FileFilter>>>,
}

impl flaxative_ui::files::Dialogs for FilterRecorder {
    fn pick_files(
        &self,
        _multiple: bool,
    ) -> BoxFuture<'static, Vec<flaxative_ui::files::PickedFile>> {
        self.filters.lock().expect("filters").push(None);
        Box::pin(std::future::pending())
    }

    fn pick_filtered(
        &self,
        _multiple: bool,
        filter: flaxative_ui::files::FileFilter,
    ) -> BoxFuture<'static, Vec<flaxative_ui::files::PickedFile>> {
        self.filters.lock().expect("filters").push(Some(filter));
        Box::pin(std::future::pending())
    }

    fn save_file(&self, _suggested: String) -> BoxFuture<'static, flaxative_ui::files::SaveTarget> {
        Box::pin(std::future::pending())
    }
}

/// Names nothing; records the paths it was asked to describe.
#[derive(Default)]
struct DescribeRecorder {
    asked: Mutex<Vec<Vec<PathBuf>>>,
}

impl flaxative_ui::files::LocalFiles for DescribeRecorder {
    fn describe(&self, paths: Vec<PathBuf>) -> BoxFuture<'static, Vec<FileRef>> {
        self.asked.lock().expect("asked").push(paths);
        Box::pin(async { Vec::new() })
    }

    fn keep_pasted(&self, _png: flaxative_ui::files::PngBytes) -> FileRef {
        unreachable!("nothing is pasted")
    }
}

/// The shell over `app`, with the recorders as its dialogs and files.
fn daemon(
    app: App,
    dialogs: Arc<FilterRecorder>,
    files: Arc<DescribeRecorder>,
) -> (
    flaxative_ui::app::TestDaemon,
    tokio::sync::mpsc::Receiver<flaxative_core::ClientEvent>,
) {
    daemon_on(
        app,
        dialogs,
        files,
        flaxative_ui::shell::WindowSystem::X11,
        false,
    )
}

/// [`daemon`] on `system`, with a platform source of file drops when `platform_drops`
/// (`Services::file_drops`, as `apps/flaxative` sets on Linux, #1588).
fn daemon_on(
    app: App,
    dialogs: Arc<FilterRecorder>,
    files: Arc<DescribeRecorder>,
    system: flaxative_ui::shell::WindowSystem,
    platform_drops: bool,
) -> (
    flaxative_ui::app::TestDaemon,
    tokio::sync::mpsc::Receiver<flaxative_core::ClientEvent>,
) {
    use flaxative_ui::app::{Services, TestDaemon};
    let (snapshots_tx, snapshots) = tokio::sync::watch::channel(flaxative_ui::testing::solo(app));
    std::mem::forget(snapshots_tx);
    let (events, received) = tokio::sync::mpsc::channel(256);
    let mut services = Services::new(Arc::new(NoFiles), FrameBus::new());
    services.dialogs = Some(dialogs);
    services.local_files = Some(files);
    if platform_drops {
        let (sender, drops) = tokio::sync::mpsc::unbounded_channel();
        std::mem::forget(sender);
        services.file_drops = Some(drops);
    }
    (
        TestDaemon::boot(snapshots, events, services, system),
        received,
    )
}

fn sent(received: &mut tokio::sync::mpsc::Receiver<flaxative_core::ClientEvent>) -> Vec<String> {
    let mut sent = Vec::new();
    while let Ok(event) = received.try_recv() {
        sent.push(format!("{event:?}"));
    }
    sent
}

#[test]
fn upload_opens_the_filtered_dialog_and_adds_the_file() {
    assert_eq!(
        ACCEPTED_EXTENSIONS,
        ["jpg", "jpeg", "png", "gif", "webp", "mp4", "webm"]
    );
    assert_eq!(FILE_FILTER.extensions, ACCEPTED_EXTENSIONS);
    let app = gallery(15, &[]);
    // The grid's "Upload" tile asks for the dialog.
    let bus = FrameBus::new();
    assert_eq!(click_on(&model(&app), &bus, UPLOAD), [Message::Upload]);

    let dialogs = Arc::new(FilterRecorder::default());
    let files = Arc::new(DescribeRecorder::default());
    let (mut daemon, _received) = daemon(app.clone(), dialogs.clone(), files);
    daemon.update(UiMessage::Main(main::Message::BackgroundGallery(
        Message::Upload,
    )));
    assert_eq!(
        *dialogs.filters.lock().expect("filters"),
        vec![Some(FILE_FILTER)]
    );
    // Once only.
    daemon.update(UiMessage::Main(main::Message::BackgroundGallery(
        Message::CloseMenu,
    )));
    assert_eq!(dialogs.filters.lock().expect("filters").len(), 1);

    // The file picked goes to the store; a cancelled dialog sends nothing.
    let file = a_file("backdrop.png");
    assert_eq!(
        debug(&told(&app, Message::Picked(Some(file.clone())))),
        debug(&[UserAction::CameraBackground(BackgroundAction::Add(file))])
    );
    assert!(told(&app, Message::Picked(None)).is_empty());
}

#[test]
fn a_drop_adds_only_the_first_file() {
    let app = gallery(15, &[]);
    let dialogs = Arc::new(FilterRecorder::default());
    let files = Arc::new(DescribeRecorder::default());
    let (mut daemon, _received) = daemon(app, dialogs, files.clone());
    daemon.update(UiMessage::Window(WindowEvent::FileHovered));
    assert!(daemon.local().gallery.dragging, "the drop target shows");
    daemon.update(UiMessage::Window(WindowEvent::FileDropped(PathBuf::from(
        "first.png",
    ))));
    daemon.update(UiMessage::Window(WindowEvent::FileDropped(PathBuf::from(
        "second.png",
    ))));
    daemon.update(UiMessage::Window(WindowEvent::DropsEnded));
    assert_eq!(
        *files.asked.lock().expect("asked"),
        vec![vec![PathBuf::from("first.png")]]
    );
    assert!(!daemon.local().gallery.dragging);

    // The model shows the drop target while files are over the window.
    let mut state = State::default();
    state.hovered();
    let app = gallery(15, &[]);
    let mut drawn = model(&app);
    drawn.dropping = state.dragging;
    let bus = FrameBus::new();
    assert!(has(
        &texts(&drawn, &bus),
        background_gallery::DROP_TO_UPLOAD
    ));
}

#[test]
fn a_platform_drop_is_handled_as_iced_s_file_events() {
    use flaxative_ui::shell::{FileDrop, WindowSystem};
    let files = Arc::new(DescribeRecorder::default());
    let (mut daemon, _received) = daemon_on(
        gallery(15, &[]),
        Arc::new(FilterRecorder::default()),
        files.clone(),
        WindowSystem::Wayland,
        true,
    );
    daemon.update(UiMessage::FileDrop(FileDrop::Hovered));
    assert!(daemon.local().gallery.dragging, "the drop target shows");
    daemon.update(UiMessage::FileDrop(FileDrop::Left));
    assert!(!daemon.local().gallery.dragging, "a cancel hides it");

    // One drop of two files: both reach the window, in order, before the end of the drop.
    daemon.update(UiMessage::FileDrop(FileDrop::Hovered));
    daemon.update(UiMessage::FileDrop(FileDrop::Dropped(vec![
        PathBuf::from("first.png"),
        PathBuf::from("second.png"),
    ])));
    daemon.update(UiMessage::Window(WindowEvent::DropsEnded));
    assert_eq!(
        *files.asked.lock().expect("asked"),
        vec![vec![PathBuf::from("first.png")]]
    );
    assert!(!daemon.local().gallery.dragging);
}

#[test]
fn iced_s_own_drops_are_ignored_only_on_wayland_with_platform_drops() {
    use flaxative_ui::shell::WindowSystem;
    for (system, platform_drops, taken) in [
        // A winit that reports Wayland drops too would drop every file twice.
        (WindowSystem::Wayland, true, false),
        // X11 (XWayland too) and Windows keep winit's drops.
        (WindowSystem::X11, true, true),
        (WindowSystem::Windows, true, true),
        (WindowSystem::Wayland, false, true),
    ] {
        let (mut daemon, _received) = daemon_on(
            gallery(15, &[]),
            Arc::new(FilterRecorder::default()),
            Arc::new(DescribeRecorder::default()),
            system,
            platform_drops,
        );
        daemon.update(UiMessage::Window(WindowEvent::FileHovered));
        assert_eq!(
            daemon.local().gallery.dragging,
            taken,
            "{system:?}, platform drops: {platform_drops}"
        );
    }
}

#[test]
fn trash_and_the_context_menu_remove() {
    let app = gallery(15, &[OLDER]);
    let gallery = model(&app);
    let bus = thumbnails(&[OLDER.0]);
    // The trash, on hover.
    let hits = clicks(&gallery, &bus, mouse::Button::Left);
    assert!(hits.contains(&Message::Remove(id(OLDER.0))), "{hits:?}");
    // A right press opens the menu where the pointer is.
    let hits = clicks(&gallery, &bus, mouse::Button::Right);
    let opened: Vec<&Message> = hits
        .iter()
        .filter(|hit| matches!(hit, Message::OpenMenu(..)))
        .collect();
    assert!(!opened.is_empty(), "{hits:?}");
    assert!(
        opened
            .iter()
            .all(|hit| matches!(hit, Message::OpenMenu(target, _) if *target == id(OLDER.0)))
    );
    // The menu's one item, in the danger colour.
    let mut state = State::default();
    let at = Point::new(700.0, 500.0);
    assert!(
        background_gallery::update(&mut state, Message::OpenMenu(id(OLDER.0), at), &app).is_empty()
    );
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(view(&gallery, &state, &bus));
    let item = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == REMOVE_BACKGROUND)
        .map(|(_, bounds)| bounds)
        .expect("the menu's item");
    let mut frame = harness.frame(view(&gallery, &state, &bus));
    let pressed = harness.click(
        &mut frame,
        Point::new(item.center_x(), item.center_y()),
        mouse::Button::Left,
    );
    assert!(
        pressed.contains(&Message::Remove(id(OLDER.0))),
        "{pressed:?}"
    );
    // Removing tells the store and closes the menu.
    assert_eq!(
        debug(&background_gallery::update(
            &mut state,
            Message::Remove(id(OLDER.0)),
            &app
        )),
        debug(&[UserAction::CameraBackground(BackgroundAction::Remove(id(
            OLDER.0
        )))])
    );
    assert!(state.menu.is_none());
}

#[test]
fn the_counter_is_singular_and_plural() {
    assert_eq!(
        background_gallery::counter(1, 15),
        "1 / 15 custom background"
    );
    assert_eq!(background_gallery::counter(1, 1), "1 / 1 custom background");
    assert_eq!(
        background_gallery::counter(0, 1),
        "0 / 1 custom backgrounds"
    );
    assert_eq!(
        background_gallery::counter(3, 15),
        "3 / 15 custom backgrounds"
    );
    let app = gallery(15, &[OLDER, NEWER]);
    assert!(has(
        &texts(&model(&app), &FrameBus::new()),
        "2 / 15 custom backgrounds"
    ));
}

#[test]
fn the_upsell_shows_only_at_limit_one_where_premium_is_shown() {
    let title = "Unlock more backgrounds with Plutonium";
    let get = "Get Plutonium";
    assert_eq!(background_gallery::unlock_more("Plutonium"), title);
    assert_eq!(background_gallery::get_premium("Plutonium"), get);
    for (max, premium, shown) in [(1, true, true), (1, false, false), (15, true, false)] {
        let mut app = gallery(max, &[]);
        app.session.premium_features = premium;
        let gallery = model(&app);
        assert_eq!(gallery.upsell.is_some(), shown, "{max} {premium}");
        let drawn = texts(&gallery, &FrameBus::new());
        for text in [title, UPSELL_DESCRIPTION, get] {
            assert_eq!(has(&drawn, text), shown, "{max} {premium}: {text}");
        }
        if shown {
            assert_eq!(
                click_on(&gallery, &FrameBus::new(), get),
                [Message::GetPremium]
            );
            assert_eq!(
                debug(&told(&app, Message::GetPremium)),
                debug(&[
                    UserAction::CameraBackground(BackgroundAction::CloseGallery),
                    UserAction::Camera(CameraAction::ClosePreview),
                    UserAction::OpenSettings(Some(SettingsTab::Plutonium)),
                ])
            );
        }
    }
}

/// `base` with the gallery's layer of the shell over it, drawn for `app`.
fn layer_texts(app: &App) -> Vec<String> {
    layer_texts_with(app, &State::default())
}

/// [`layer_texts`] with the gallery's window state `state`.
fn layer_texts_with(app: &App, state: &State) -> Vec<String> {
    let media = flaxative_ui::screens::main::media::State::default();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(background_gallery::layer(
        space().width(iced::Fill).height(iced::Fill).into(),
        app,
        state,
        &media,
        |message| message,
    ));
    harness.texts(&mut frame)
}

#[test]
fn the_replace_confirm_has_its_three_strings() {
    assert_eq!(REPLACE_TITLE, "Replace background?");
    assert_eq!(
        REPLACE_BODY,
        "You can only have one custom background on the free tier. Picking a new one will \
         replace your existing background."
    );
    assert_eq!(REPLACE, "Replace");
    let mut app = gallery(1, &[OLDER]);
    let file = a_file("next.png");
    for action in told(&app, Message::Picked(Some(file))) {
        user(&mut app, action);
    }
    assert_eq!(
        background_gallery::notice(&app),
        Some(GalleryNotice::ConfirmReplace)
    );
    let drawn = layer_texts(&app);
    for text in [REPLACE_TITLE, REPLACE_BODY, REPLACE, camera_preview::CANCEL] {
        assert!(has(&drawn, text), "{text} in {drawn:?}");
    }
    // Its buttons.
    let media = flaxative_ui::screens::main::media::State::default();
    let state = State::default();
    let mut harness = Harness::sized(WINDOW);
    let view = || {
        background_gallery::layer(
            space().width(iced::Fill).height(iced::Fill).into(),
            &app,
            &state,
            &media,
            |message| message,
        )
    };
    let mut frame = harness.frame(view());
    let placed = harness.placed(&mut frame);
    let at = |label: &str| {
        placed
            .iter()
            .rev()
            .find(|(text, _)| text == label)
            .map(|(_, bounds)| Point::new(bounds.center_x(), bounds.center_y()))
            .expect("a button")
    };
    let mut frame = harness.frame(view());
    assert_eq!(
        harness.click(&mut frame, at(REPLACE), mouse::Button::Left),
        [Message::ConfirmReplace]
    );
    let mut frame = harness.frame(view());
    assert_eq!(
        harness.click(&mut frame, at(camera_preview::CANCEL), mouse::Button::Left),
        [Message::CancelReplace]
    );
    let mut frame = harness.frame(view());
    assert_eq!(
        harness.event(&mut frame, Point::new(5.0, 5.0), &escape()),
        [Message::CancelReplace]
    );
    assert_eq!(
        debug(&told(&app, Message::ConfirmReplace)),
        debug(&[UserAction::CameraBackground(
            BackgroundAction::ConfirmReplace
        )])
    );
}

#[test]
fn every_error_and_toast_is_shown_with_its_text() {
    let something = flaxative_ui::screens::main::message_actions::confirm::SOMETHING_WENT_WRONG;
    // The errors: "Something went wrong" and the message, closed with DismissNotice.
    for (event, message) in [
        (
            CameraFxEvent::ImportFailed(ImportFailure::Unsupported),
            UNSUPPORTED.to_owned(),
        ),
        (
            CameraFxEvent::ImportFailed(ImportFailure::TooLarge),
            TOO_LARGE.to_owned(),
        ),
        (
            CameraFxEvent::ImportFailed(ImportFailure::Failed),
            ADD_FAILED.to_owned(),
        ),
        (CameraFxEvent::DeleteFailed, REMOVE_FAILED.to_owned()),
    ] {
        let mut app = gallery(15, &[OLDER]);
        app.apply(CoreEvent::CameraFx(event));
        assert_eq!(
            background_gallery::notice(&app),
            Some(GalleryNotice::Error(message.clone()))
        );
        let drawn = layer_texts(&app);
        assert!(has(&drawn, something), "{drawn:?}");
        assert!(has(&drawn, &message), "{message} in {drawn:?}");
    }
    assert_eq!(
        UNSUPPORTED, "Unsupported file format.",
        "the original's text"
    );
    // The maximum, above the limit of one.
    let mut app = gallery(2, &[OLDER, NEWER]);
    for action in told(&app, Message::Picked(Some(a_file("third.png")))) {
        user(&mut app, action);
    }
    let drawn = layer_texts(&app);
    assert!(has(&drawn, &maximum_reached(2)), "{drawn:?}");
    assert_eq!(
        debug(&told(&app, Message::DismissNotice)),
        debug(&[UserAction::CameraBackground(
            BackgroundAction::DismissNotice
        )])
    );

    // The toasts join the client's toast, once each; the store is told it was shown.
    let mut app = gallery(15, &[OLDER]);
    let mut local = Local::default();
    let dismiss = vec![UserAction::CameraBackground(
        BackgroundAction::DismissNotice,
    )];
    let entry = |raw: &str| BackgroundEntry {
        id: id(raw),
        created_at_ms: NEWER.1,
        kind: MediaKind::Static,
    };
    for (event, toast) in [
        (
            CameraFxEvent::Imported {
                entry: entry(NEWER.0),
                replaced: false,
            },
            UPLOADED,
        ),
        (
            CameraFxEvent::Imported {
                entry: entry("aaaaaaaaaaaaaaaa"),
                replaced: true,
            },
            REPLACED,
        ),
        (CameraFxEvent::Deleted(id(OLDER.0)), REMOVED),
        // The same toast twice in a row shows twice.
        (CameraFxEvent::Deleted(id(NEWER.0)), REMOVED),
    ] {
        app.apply(CoreEvent::CameraFx(event));
        let actions = main::sync_camera(&mut local, &app);
        assert_eq!(debug(&actions), debug(&dismiss), "{toast}");
        assert_eq!(local.account.menus.toast(0), Some(toast));
        // Shown once.
        assert!(main::sync_camera(&mut local, &app).is_empty());
        for action in actions {
            user(&mut app, action);
        }
        assert!(main::sync_camera(&mut local, &app).is_empty());
    }
    assert_eq!(UPLOADED, "Background image uploaded successfully.");
    assert_eq!(REPLACED, "Background image replaced successfully.");
    assert_eq!(REMOVED, "Background image removed.");
}

#[test]
fn a_tile_without_a_frame_says_failed_to_load() {
    assert_eq!(FAILED_TO_LOAD, "Failed to load");
    assert_eq!(TRY_AGAIN, "Try again");
    let app = gallery(15, &[OLDER]);
    let gallery = model(&app);
    let empty = FrameBus::new();
    let drawn = texts(&gallery, &empty);
    assert!(has(&drawn, FAILED_TO_LOAD), "{drawn:?}");
    assert!(has(&drawn, TRY_AGAIN), "{drawn:?}");
    // "Try again" asks for the list (and with it the thumbnails) again.
    assert_eq!(click_on(&gallery, &empty, TRY_AGAIN), [Message::Retry]);
    assert_eq!(
        debug(&told(&app, Message::Retry)),
        debug(&[UserAction::CameraBackground(BackgroundAction::OpenGallery)])
    );
    // With its thumbnail on the bus, the picture.
    let drawn = texts(&gallery, &thumbnails(&[OLDER.0]));
    assert!(!has(&drawn, FAILED_TO_LOAD), "{drawn:?}");
}

#[test]
fn escape_closes_the_gallery_not_the_preview() {
    let mut app = gallery(15, &[]);
    let bus = FrameBus::new();
    let state = State::default();
    let preview = camera_preview::model(&app, true).expect("the preview");
    let open = model(&app);
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(background_gallery::over(
        camera_preview::over(
            space().width(iced::Fill).height(iced::Fill).into(),
            &preview,
            Some(&bus),
            main::Message::CameraPreview,
        ),
        &open,
        &state,
        Some(&bus),
        main::Message::BackgroundGallery,
    ));
    let pressed = harness.event(&mut frame, Point::new(5.0, 5.0), &escape());
    assert_eq!(
        pressed,
        [main::Message::BackgroundGallery(Message::Close)],
        "Escape is the gallery's"
    );
    let mut local = Local::default();
    for message in pressed {
        for action in main::update(&mut local, message, &app) {
            user(&mut app, action);
        }
    }
    assert!(
        background_gallery::model(&app).is_none(),
        "the gallery closed"
    );
    assert!(app.voice.camera.preview_open(), "the preview stays");

    // The window's Escape, when no widget took it: the gallery first, then the preview.
    let app = gallery(15, &[]);
    let (mut daemon, mut received) = daemon(
        app,
        Arc::new(FilterRecorder::default()),
        Arc::new(DescribeRecorder::default()),
    );
    daemon.update(UiMessage::Window(WindowEvent::Escape));
    let sent = sent(&mut received);
    assert!(
        sent.iter().any(|event| event.contains("CloseGallery")),
        "{sent:?}"
    );
    assert!(
        !sent.iter().any(|event| event.contains("ClosePreview")),
        "{sent:?}"
    );
}

// --- A GIF from the picker as a background (camera backgrounds plan Task 14) ---------------
//
// Every URL is a fixture's (`media.example.invalid`, `static.klipy.com`); nothing is fetched:
// the loader and the files are fakes.

const GIFS_FEATURED: &str = include_str!("../../../fixtures/rest/gifs_featured.json");

/// The fixture instance's GIF provider (`well_known.json`).
const PROVIDER: &str = "Klipy";

/// [`gallery`] with the featured GIFs; the first, `8812`, also has a `gif` and a `tinygif`
/// file on the media host; the second, `8813`, has no GIF file at all.
fn gallery_with_gifs(max: u32, entries: &[(&str, u64)]) -> App {
    let mut app = gallery(max, entries);
    let mut featured: serde_json::Value =
        serde_json::from_str(GIFS_FEATURED).expect("featured fixture");
    let media = &mut featured["gifs"][0]["media"];
    media["gif"] = json!({
        "src": "https://static.klipy.com/cat-wave.gif",
        "proxy_src": "https://media.example.invalid/external/8812/cat-wave.gif",
        "width": 498,
        "height": 280,
    });
    media["tinygif"] = json!({
        "src": "https://static.klipy.com/cat-wave-tiny.gif",
        "proxy_src": "https://media.example.invalid/external/8812/cat-wave-tiny.gif",
        "width": 220,
        "height": 124,
    });
    let featured: fluxer_proto::models::GifFeatured =
        serde_json::from_value(featured).expect("featured");
    app.apply(CoreEvent::Api(flaxative_core::ApiResult::GifsFeatured(
        Box::new(featured),
    )));
    app
}

/// A loader whose downloads answer from `answers` in turn (an error once they run out); it
/// records each URL and limit asked for.
#[derive(Default)]
struct FakeLoader {
    answers: Mutex<Vec<Result<Vec<u8>, String>>>,
    asked: Mutex<Vec<(String, u64)>>,
}

impl FakeLoader {
    fn answering(answers: Vec<Result<Vec<u8>, String>>) -> Arc<Self> {
        Arc::new(Self {
            answers: Mutex::new(answers),
            asked: Mutex::default(),
        })
    }
}

impl flaxative_ui::images::ImageLoader for FakeLoader {
    fn load(
        &self,
        _url: url::Url,
    ) -> BoxFuture<
        'static,
        Result<flaxative_ui::images::LoadedImage, flaxative_ui::images::ImageError>,
    > {
        Box::pin(async { Err(flaxative_ui::images::ImageError("not here".to_owned())) })
    }

    fn download(
        &self,
        url: url::Url,
        max_bytes: u64,
    ) -> BoxFuture<'static, Result<Vec<u8>, flaxative_ui::images::ImageError>> {
        self.asked
            .lock()
            .expect("asked")
            .push((url.to_string(), max_bytes));
        let mut answers = self.answers.lock().expect("answers");
        let answer = if answers.is_empty() {
            Err("no answer".to_owned())
        } else {
            answers.remove(0)
        };
        Box::pin(async move { answer.map_err(flaxative_ui::images::ImageError) })
    }
}

/// Files that keep a download (or not, `keeps: false`) and record what they were asked to
/// keep.
struct KeepRecorder {
    keeps: bool,
    kept: Mutex<Vec<(usize, String, String)>>,
}

impl KeepRecorder {
    fn new(keeps: bool) -> Arc<Self> {
        Arc::new(Self {
            keeps,
            kept: Mutex::default(),
        })
    }
}

impl flaxative_ui::files::LocalFiles for KeepRecorder {
    fn describe(&self, _paths: Vec<PathBuf>) -> BoxFuture<'static, Vec<FileRef>> {
        Box::pin(async { Vec::new() })
    }

    fn keep_pasted(&self, _png: flaxative_ui::files::PngBytes) -> FileRef {
        unreachable!("nothing is pasted")
    }

    fn keep_downloaded(
        &self,
        bytes: Vec<u8>,
        name: String,
        content_type: String,
    ) -> Option<FileRef> {
        self.kept
            .lock()
            .expect("kept")
            .push((bytes.len(), name.clone(), content_type.clone()));
        self.keeps.then(|| FileRef {
            id: 41,
            source: FileSource::Path(PathBuf::from(&name)),
            size: bytes.len() as u64,
            name,
            content_type,
        })
    }
}

/// The smallest GIF there is.
const TINY_GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x00\x00\x00;";

fn run(
    loader: &Arc<FakeLoader>,
    files: &Arc<KeepRecorder>,
    request: background_gallery::GifDownload,
) -> Message {
    iced::futures::executor::block_on(background_gallery::download(
        loader.clone(),
        files.clone(),
        request,
    ))
}

/// The grid has the GIF provider's tile, named after it, after "Upload"; at the limit of
/// one the placeholder says "or pick a GIF from Klipy" and the custom background has
/// "Replace with a GIF". Each opens "Choose a GIF"; the link does not open the dialog. An
/// instance that names no provider is "GIFs".
#[test]
fn the_gif_tile_is_named_after_the_provider() {
    assert_eq!(background_gallery::REPLACE_WITH_A_GIF, "Replace with a GIF");
    assert_eq!(background_gallery::CHOOSE_A_GIF, "Choose a GIF");
    assert_eq!(
        background_gallery::or_pick_a_gif(PROVIDER),
        "or pick a GIF from Klipy"
    );
    // The grid.
    let app = gallery_with_gifs(15, &[OLDER]);
    let grid = model(&app);
    assert_eq!(grid.gif_provider.as_deref(), Some(PROVIDER));
    assert_eq!(
        grid.tiles[..4],
        [
            Tile::None,
            Tile::Blur,
            Tile::Upload { replace: false },
            Tile::Gif
        ]
    );
    let bus = thumbnails(&[OLDER.0]);
    let drawn = texts(&grid, &bus);
    let order: Vec<&str> = drawn
        .iter()
        .map(String::as_str)
        .filter(|text| [NO_BACKGROUND, BLUR, UPLOAD, PROVIDER].contains(text))
        .collect();
    assert_eq!(order, [NO_BACKGROUND, BLUR, UPLOAD, PROVIDER]);
    assert_eq!(click_on(&grid, &bus, PROVIDER), [Message::ChooseGif]);

    // The limit of one, empty: the link under the placeholder's title.
    let app = gallery_with_gifs(1, &[]);
    let one = model(&app);
    assert_eq!(
        one.tiles,
        [Tile::None, Tile::Blur],
        "no GIF tile in this layout"
    );
    let bus = FrameBus::new();
    let link = background_gallery::or_pick_a_gif(PROVIDER);
    let drawn = texts(&one, &bus);
    assert!(has(&drawn, &link), "{drawn:?}");
    assert!(
        placed(&one, &bus, UPLOAD_CUSTOM_BACKGROUND).y < placed(&one, &bus, &link).y,
        "under the title"
    );
    assert_eq!(click_on(&one, &bus, &link), [Message::ChooseGif]);
    assert_eq!(
        click_on(&one, &bus, UPLOAD_CUSTOM_BACKGROUND),
        [Message::Upload]
    );

    // The limit of one, set: "Replace with a GIF" among the custom one's buttons.
    let app = gallery_with_gifs(1, &[OLDER]);
    let set = model(&app);
    let hits = clicks(&set, &thumbnails(&[OLDER.0]), mouse::Button::Left);
    for expected in [
        Message::Upload,
        Message::ChooseGif,
        Message::Remove(id(OLDER.0)),
    ] {
        assert!(hits.contains(&expected), "{expected:?} in {hits:?}");
    }

    // A provider without a name is "GIFs".
    let mut app = gallery_with_gifs(15, &[]);
    if let Some(gif) = app.session.gif.as_mut() {
        gif.display_name = String::new();
    }
    let grid = model(&app);
    assert_eq!(grid.gif_provider.as_deref(), Some("GIFs"));
    assert!(has(&texts(&grid, &FrameBus::new()), "GIFs"));
}

/// The GIF tile opens "Choose a GIF" on the picker's default view, its previews wanted; a
/// pick closes it and asks the shell for the GIF's files, the media proxy's `gif` first,
/// within a background's 10 MiB. The shell downloads the first that comes whole (through
/// `ImageLoader::download`), keeps it as `8812.gif` (`LocalFiles::keep_downloaded`) and
/// hands it back as a picked file, which goes to the store as an upload does.
#[test]
fn choosing_a_gif_downloads_it_and_adds_it() {
    let app = gallery_with_gifs(15, &[]);
    let mut state = State::default();
    let actions = background_gallery::update(&mut state, Message::ChooseGif, &app);
    assert_eq!(
        debug(&actions),
        debug(&[UserAction::OpenGifView(
            flaxative_core::chat::GifView::Default
        )])
    );
    assert!(state.gif.is_some(), "the picker is open");
    let drawn = layer_texts_with(&app, &state);
    assert!(has(&drawn, background_gallery::CHOOSE_A_GIF), "{drawn:?}");
    assert!(
        has(&drawn, CHOOSE_BACKGROUND),
        "over the gallery: {drawn:?}"
    );
    let (wanted, _) = background_gallery::gif_wanted(&app, &state);
    assert!(!wanted.is_empty(), "the previews in view load");
    // Its X closes it.
    let mut closing = state.clone();
    assert!(background_gallery::update(&mut closing, Message::CloseGif, &app).is_empty());
    assert!(closing.gif.is_none());

    let actions = background_gallery::update(
        &mut state,
        Message::Gif(
            flaxative_ui::screens::main::expressions::gifs::Message::Pick("8812".to_owned()),
        ),
        &app,
    );
    assert!(actions.is_empty(), "{actions:?}");
    assert!(state.gif.is_none(), "the picker closes");
    assert!(!state.gif_failed);
    let request = state.take_download_request().expect("a download");
    assert_eq!(state.take_download_request(), None, "once");
    assert_eq!(request.name, "8812.gif");
    assert_eq!(request.max, 10 * 1024 * 1024);
    assert_eq!(
        request
            .urls
            .iter()
            .map(url::Url::as_str)
            .collect::<Vec<_>>(),
        [
            "https://media.example.invalid/external/8812/cat-wave.gif",
            "https://static.klipy.com/cat-wave.gif",
            "https://media.example.invalid/external/8812/cat-wave-tiny.gif",
            "https://static.klipy.com/cat-wave-tiny.gif",
        ]
    );
    assert!(!format!("{request:?}").contains("8812"), "no name in Debug");

    // The first file fails; the second comes whole and is kept.
    let loader = FakeLoader::answering(vec![Err("refused".to_owned()), Ok(TINY_GIF.to_vec())]);
    let files = KeepRecorder::new(true);
    let answer = run(&loader, &files, request);
    assert_eq!(
        *loader.asked.lock().expect("asked"),
        [
            (
                "https://media.example.invalid/external/8812/cat-wave.gif".to_owned(),
                10 * 1024 * 1024
            ),
            (
                "https://static.klipy.com/cat-wave.gif".to_owned(),
                10 * 1024 * 1024
            ),
        ]
    );
    assert_eq!(
        *files.kept.lock().expect("kept"),
        [(
            TINY_GIF.len(),
            "8812.gif".to_owned(),
            "image/gif".to_owned()
        )]
    );
    let Message::Picked(Some(file)) = answer else {
        panic!("a picked file, not {answer:?}");
    };
    assert_eq!(file.name, "8812.gif");
    assert_eq!(
        debug(&told(&app, Message::Picked(Some(file.clone())))),
        debug(&[UserAction::CameraBackground(BackgroundAction::Add(file))])
    );
}

/// A GIF that cannot be had says the upload's error ("Something went wrong", "Failed to
/// upload background image. Try again."): a GIF with no GIF file, every download failing, a
/// download over the limit, files that keep nothing. Its close and Escape dismiss it.
#[test]
fn a_failed_download_shows_the_upload_error() {
    let something = flaxative_ui::screens::main::message_actions::confirm::SOMETHING_WENT_WRONG;
    let app = gallery_with_gifs(15, &[]);
    // `8813` has no GIF file: refused at once, no download.
    let mut state = State::default();
    let _ = background_gallery::update(&mut state, Message::ChooseGif, &app);
    let _ = background_gallery::update(
        &mut state,
        Message::Gif(
            flaxative_ui::screens::main::expressions::gifs::Message::Pick("8813".to_owned()),
        ),
        &app,
    );
    assert_eq!(state.take_download_request(), None);
    assert!(state.gif_failed);
    assert!(state.gif.is_none());
    let drawn = layer_texts_with(&app, &state);
    assert!(has(&drawn, something), "{drawn:?}");
    assert!(has(&drawn, ADD_FAILED), "{drawn:?}");
    assert!(background_gallery::update(&mut state, Message::DismissGifFailed, &app).is_empty());
    assert!(!state.gif_failed);
    assert!(!has(&layer_texts_with(&app, &state), ADD_FAILED));

    // The shell's answers.
    let request = || background_gallery::GifDownload {
        urls: vec![
            url::Url::parse("https://media.example.invalid/external/8812/cat-wave.gif")
                .expect("url"),
            url::Url::parse("https://static.klipy.com/cat-wave.gif").expect("url"),
        ],
        name: "8812.gif".to_owned(),
        max: 10 * 1024 * 1024,
    };
    // Every download fails.
    let loader = FakeLoader::answering(Vec::new());
    let files = KeepRecorder::new(true);
    assert_eq!(run(&loader, &files, request()), Message::GifFailed);
    assert_eq!(loader.asked.lock().expect("asked").len(), 2, "each tried");
    assert!(files.kept.lock().expect("kept").is_empty());
    // Empty, or over the limit (a loader that did not hold it): not kept.
    let loader = FakeLoader::answering(vec![Ok(Vec::new()), Ok(vec![0; 11])]);
    let small = background_gallery::GifDownload {
        max: 10,
        ..request()
    };
    assert_eq!(run(&loader, &files, small), Message::GifFailed);
    assert!(files.kept.lock().expect("kept").is_empty());
    // The files keep nothing.
    let loader = FakeLoader::answering(vec![Ok(TINY_GIF.to_vec())]);
    let none = KeepRecorder::new(false);
    assert_eq!(run(&loader, &none, request()), Message::GifFailed);

    // The shell's answer shows the error; Escape closes it before the gallery.
    let mut state = State::default();
    let _ = background_gallery::update(&mut state, Message::GifFailed, &app);
    assert!(state.gif_failed);
    assert!(has(&layer_texts_with(&app, &state), ADD_FAILED));
    let dialogs = Arc::new(FilterRecorder::default());
    let files = Arc::new(DescribeRecorder::default());
    let (mut daemon, mut received) = daemon(app, dialogs, files);
    daemon.update(UiMessage::Main(main::Message::BackgroundGallery(
        Message::GifFailed,
    )));
    daemon.update(UiMessage::Window(WindowEvent::Escape));
    assert!(
        !sent(&mut received)
            .iter()
            .any(|event| event.contains("CloseGallery")),
        "the error closes first"
    );
    daemon.update(UiMessage::Window(WindowEvent::Escape));
    let sent = sent(&mut received);
    assert!(
        sent.iter().any(|event| event.contains("CloseGallery")),
        "then the gallery: {sent:?}"
    );
}

/// On an instance without GIFs: no GIF tile, no "Replace with a GIF", no link, and
/// "Choose a GIF" does not open.
#[test]
fn without_a_gif_provider_the_tile_and_the_actions_are_absent() {
    let without = |max, entries: &[(&str, u64)]| {
        let mut app = gallery(max, entries);
        app.session.gif = None;
        app
    };
    let app = without(15, &[OLDER]);
    let grid = model(&app);
    assert_eq!(grid.gif_provider, None);
    assert!(!grid.tiles.contains(&Tile::Gif), "{:?}", grid.tiles);
    let bus = thumbnails(&[OLDER.0]);
    assert!(!clicks(&grid, &bus, mouse::Button::Left).contains(&Message::ChooseGif));

    let app = without(1, &[]);
    let drawn = texts(&model(&app), &FrameBus::new());
    assert!(
        !drawn.iter().any(|text| text.starts_with("or pick a GIF")),
        "{drawn:?}"
    );

    let app = without(1, &[OLDER]);
    let hits = clicks(&model(&app), &bus, mouse::Button::Left);
    assert!(!hits.contains(&Message::ChooseGif), "{hits:?}");
    assert!(hits.contains(&Message::Upload), "{hits:?}");

    let mut state = State::default();
    assert!(background_gallery::update(&mut state, Message::ChooseGif, &app).is_empty());
    assert!(state.gif.is_none());
}
