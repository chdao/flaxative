//! The Background row of "Camera preview" (camera backgrounds plan Task 10; spec §3.6,
//! §5.2, §5.5): "Background" and "Change background" in both uses of the modal (the call's
//! and the settings' camera test), whatever the picture shows; the "Blur strength" slider
//! only while "Blur" is chosen, with its value and the reset to 50; and the line that says
//! the effect cannot run. The store is driven through `App::apply` with the fixtures; the
//! widgets run through iced's widget protocol with the software renderer. No camera is
//! opened: the backend's answers are `CoreEvent` values.

use flaxative_core::voice::camera::backgrounds::{
    BackgroundAction, CameraFxEvent, FxState, UNAVAILABLE,
};
use flaxative_core::voice::camera::{CameraAction, CameraEvent, CameraFailure};
use flaxative_core::voice::settings::CameraBackground;
use flaxative_core::voice::{DeviceId, VoiceSettingChange};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::screens::main::camera_preview::{
    self, BACKGROUND, BLUR_STRENGTH, BackgroundRow, CHANGE_BACKGROUND, Picture, PreviewModel,
    RESET_SLIDER,
};
use flaxative_ui::screens::main::{self, Message};
use flaxative_ui::screens::settings::voice_video::camera as settings_camera;
use flaxative_ui::{Element, Local};
use flaxative_video::FrameBus;
use iced::widget::space;
use iced::{Point, Rectangle, Size, mouse};

mod common;
mod headless;
use common::{app_with_history, user};
use headless::Harness;

/// A window tall enough for the whole modal with the slider.
const WINDOW: Size = Size::new(1280.0, 800.0);

fn previewing() -> App {
    let mut app = app_with_history(Vec::new());
    user(&mut app, UserAction::Camera(CameraAction::OpenPreview));
    app
}

fn started(app: &mut App) {
    app.apply(CoreEvent::Camera(CameraEvent::Started {
        width: 1280,
        height: 720,
        fps: 30,
    }));
}

fn choose(app: &mut App, background: CameraBackground) {
    user(
        app,
        UserAction::SetVoiceSetting(VoiceSettingChange::CameraBackground(background)),
    );
}

fn preview(app: &App, turn_on: bool) -> PreviewModel {
    camera_preview::model(app, turn_on).expect("the preview is open")
}

fn view<'a>(model: &PreviewModel, bus: &'a FrameBus) -> Element<'a, camera_preview::Message> {
    camera_preview::over(
        space().width(iced::Fill).height(iced::Fill).into(),
        model,
        Some(bus),
        |message| message,
    )
}

/// The texts the modal draws over an empty screen.
fn texts(model: &PreviewModel) -> Vec<String> {
    let bus = FrameBus::new();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(view(model, &bus));
    harness.texts(&mut frame)
}

/// Every message a click anywhere on the modal sends (each sent once).
fn clicks(model: &PreviewModel) -> Vec<camera_preview::Message> {
    let bus = FrameBus::new();
    let mut harness = Harness::sized(WINDOW);
    let mut hits: Vec<camera_preview::Message> = Vec::new();
    for y in (0u16..800).step_by(4) {
        for x in (330u16..950).step_by(6) {
            let mut frame = harness.frame(view(model, &bus));
            for hit in harness.click(
                &mut frame,
                Point::new(f32::from(x), f32::from(y)),
                mouse::Button::Left,
            ) {
                if !hits.contains(&hit) {
                    hits.push(hit);
                }
            }
        }
    }
    hits
}

/// What the store is told of `message` from the call's modal.
fn told(app: &App, message: camera_preview::Message) -> Vec<String> {
    main::update(&mut Local::default(), Message::CameraPreview(message), app)
        .into_iter()
        .map(|action| format!("{action:?}"))
        .collect()
}

fn has(drawn: &[String], text: &str) -> bool {
    drawn.iter().any(|drawn| drawn == text)
}

#[test]
fn the_row_is_in_both_uses_of_the_modal() {
    assert_eq!(BACKGROUND, "Background");
    assert_eq!(CHANGE_BACKGROUND, "Change background");
    let mut app = previewing();
    started(&mut app);
    for turn_on in [true, false] {
        let model = preview(&app, turn_on);
        assert_eq!(
            model.background,
            BackgroundRow {
                slider: None,
                unavailable: false
            }
        );
        let drawn = texts(&model);
        assert!(has(&drawn, BACKGROUND), "{turn_on}: {drawn:?}");
        assert!(has(&drawn, CHANGE_BACKGROUND), "{turn_on}: {drawn:?}");
    }
    // The settings' camera test draws the same modal: its messages reach the store.
    for (message, expected) in [
        (
            camera_preview::Message::ChangeBackground,
            UserAction::CameraBackground(BackgroundAction::OpenGallery),
        ),
        (
            camera_preview::Message::BlurStrength(30),
            UserAction::SetVoiceSetting(VoiceSettingChange::BackgroundBlurStrength(30)),
        ),
    ] {
        let page = settings_camera::from_preview(message);
        let actions: Vec<String> = settings_camera::update(page, &app)
            .into_iter()
            .map(|action| format!("{action:?}"))
            .collect();
        assert_eq!(actions, [format!("{expected:?}")]);
    }
}

#[test]
fn the_slider_shows_only_for_blur() {
    assert_eq!(BLUR_STRENGTH, "Blur strength");
    let mut app = previewing();
    started(&mut app);
    for (background, slider) in [
        (CameraBackground::None, None),
        (CameraBackground::Blur, Some(50)),
        (
            CameraBackground::Image(flaxative_core::voice::camera::backgrounds::BackgroundId(
                "00112233aabbccdd".to_owned(),
            )),
            None,
        ),
    ] {
        choose(&mut app, background.clone());
        let model = preview(&app, true);
        assert_eq!(model.background.slider, slider, "{background:?}");
        let drawn = texts(&model);
        assert_eq!(
            has(&drawn, BLUR_STRENGTH),
            slider.is_some(),
            "{background:?}: {drawn:?}"
        );
        assert_eq!(
            has(&drawn, "50%"),
            slider.is_some(),
            "{background:?}: {drawn:?}"
        );
    }
    // The value follows the setting, shown as a percentage.
    choose(&mut app, CameraBackground::Blur);
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::BackgroundBlurStrength(73)),
    );
    let model = preview(&app, true);
    assert_eq!(model.background.slider, Some(73));
    assert!(has(&texts(&model), "73%"));
}

#[test]
fn the_slider_sends_its_value_and_reset_sends_50() {
    assert_eq!(RESET_SLIDER, "Reset slider to default value");
    let mut app = previewing();
    started(&mut app);
    choose(&mut app, CameraBackground::Blur);

    // At the default there is nothing to reset; the track sends the value it is set to.
    let model = preview(&app, true);
    let hits = clicks(&model);
    let values: Vec<u8> = hits
        .iter()
        .filter_map(|hit| match hit {
            camera_preview::Message::BlurStrength(value) => Some(*value),
            _ => None,
        })
        .collect();
    assert!(values.len() > 10, "the track sends values: {hits:?}");
    assert!(values.iter().all(|value| *value <= 100), "{values:?}");
    assert!(values.contains(&0) || values.iter().any(|value| *value < 10));
    assert!(values.iter().any(|value| *value > 90), "{values:?}");

    // Away from it, the reset button sends 50.
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::BackgroundBlurStrength(80)),
    );
    let model = preview(&app, true);
    let bus = FrameBus::new();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(view(&model, &bus));
    let placed = harness.placed(&mut frame);
    let label = placed
        .iter()
        .find(|(text, _)| text == BLUR_STRENGTH)
        .map(|(_, bounds)| *bounds)
        .expect("the label is drawn");
    // The reset button is on the label's line, at the right of the content.
    let mut reset = Vec::new();
    for x in (900u16..960).step_by(2) {
        let mut frame = harness.frame(view(&model, &bus));
        reset.extend(harness.click(
            &mut frame,
            Point::new(f32::from(x), label.center_y()),
            mouse::Button::Left,
        ));
    }
    assert!(
        reset.contains(&camera_preview::Message::BlurStrength(50)),
        "{reset:?}"
    );

    // Every value goes to the store as the setting.
    for value in [0, 37, 50, 100] {
        assert_eq!(
            told(&app, camera_preview::Message::BlurStrength(value)),
            [format!(
                "{:?}",
                UserAction::SetVoiceSetting(VoiceSettingChange::BackgroundBlurStrength(value))
            )]
        );
    }
    user(
        &mut app,
        UserAction::SetVoiceSetting(VoiceSettingChange::BackgroundBlurStrength(50)),
    );
    assert_eq!(preview(&app, true).background.slider, Some(50));
}

#[test]
fn change_background_opens_the_gallery() {
    let mut app = previewing();
    started(&mut app);
    let model = preview(&app, true);
    assert!(
        clicks(&model).contains(&camera_preview::Message::ChangeBackground),
        "the button sends ChangeBackground"
    );
    assert_eq!(
        told(&app, camera_preview::Message::ChangeBackground),
        [format!(
            "{:?}",
            UserAction::CameraBackground(BackgroundAction::OpenGallery)
        )]
    );
    for action in main::update(
        &mut Local::default(),
        Message::CameraPreview(camera_preview::Message::ChangeBackground),
        &app,
    ) {
        user(&mut app, action);
    }
    assert!(app.machine.voice.backgrounds.gallery_open);
    // The preview stays open under it.
    assert!(camera_preview::model(&app, true).is_some());
}

#[test]
fn the_unavailable_line_shows_when_the_store_says_so() {
    let mut app = previewing();
    started(&mut app);
    choose(&mut app, CameraBackground::Blur);
    let model = preview(&app, true);
    assert!(!model.background.unavailable);
    assert!(!has(&texts(&model), UNAVAILABLE));

    app.apply(CoreEvent::CameraFx(CameraFxEvent::State(
        FxState::Unavailable,
    )));
    let model = preview(&app, true);
    assert!(model.background.unavailable);
    assert!(has(&texts(&model), UNAVAILABLE), "{:?}", texts(&model));
    // In the settings' camera test too.
    assert!(preview(&app, false).background.unavailable);

    // The effect runs again: the line goes.
    app.apply(CoreEvent::CameraFx(CameraFxEvent::State(FxState::Ready)));
    let model = preview(&app, true);
    assert!(!model.background.unavailable);
    assert!(!has(&texts(&model), UNAVAILABLE));
}

#[test]
fn the_row_is_there_while_initializing_and_on_error() {
    let mut app = previewing();
    choose(&mut app, CameraBackground::Blur);
    let model = preview(&app, true);
    assert_eq!(model.picture, Picture::Initializing);
    let drawn = texts(&model);
    for text in [BACKGROUND, CHANGE_BACKGROUND, BLUR_STRENGTH] {
        assert!(has(&drawn, text), "initializing: {text} in {drawn:?}");
    }

    app.apply(CoreEvent::Camera(CameraEvent::Failed(CameraFailure::Busy)));
    let model = preview(&app, true);
    assert!(matches!(model.picture, Picture::Error(_)));
    let drawn = texts(&model);
    for text in [BACKGROUND, CHANGE_BACKGROUND, BLUR_STRENGTH] {
        assert!(has(&drawn, text), "error: {text} in {drawn:?}");
    }
    // The device box is still first.
    assert_eq!(
        model
            .devices
            .options
            .first()
            .map(|option| option.id.clone()),
        Some(DeviceId::system_default())
    );
}

/// The client's smallest window (`MIN_WINDOW_SIZE`, the original's 800 x 600).
const SMALL_WINDOW: Size = Size::new(800.0, 600.0);

/// Where `label` is drawn in a frame of `model` laid out in the smallest window.
fn placed_in_small_window(model: &PreviewModel, label: &str) -> Option<Rectangle> {
    let bus = FrameBus::new();
    let mut harness = Harness::sized(SMALL_WINDOW);
    let mut frame = harness.frame(view(model, &bus));
    harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| bounds)
}

/// What a click at `at` sends in the smallest window, after the wheel scrolled the content
/// down by `scrolled` pixels over the middle of the modal.
fn click_after_scroll(
    model: &PreviewModel,
    at: Point,
    scrolled: f32,
) -> Vec<camera_preview::Message> {
    let bus = FrameBus::new();
    let mut harness = Harness::sized(SMALL_WINDOW);
    let mut frame = harness.frame(view(model, &bus));
    if scrolled > 0.0 {
        let published = harness.event(
            &mut frame,
            Point::new(400.0, 300.0),
            &iced::Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Pixels {
                    x: 0.0,
                    y: -scrolled,
                },
            }),
        );
        assert!(published.is_empty(), "scrolling sends nothing");
        let tree = frame.into_tree();
        frame = harness.frame_after(view(model, &bus), tree);
    }
    harness.click(&mut frame, at, mouse::Button::Left)
}

/// With "Blur" chosen the modal is taller than the client's smallest window: the header and
/// the footer stay inside it (the original's `.root { max-height: calc(100svh - 3rem) }`),
/// the content between them scrolls (`Modal.Content`), and the footer's buttons work. In
/// both uses of the modal (the settings' camera test has no "Turn on camera").
#[test]
fn the_footer_stays_reachable_in_the_smallest_window() {
    use flaxative_core::voice::camera::limits::TURN_ON_CAMERA;
    let mut app = previewing();
    started(&mut app);
    choose(&mut app, CameraBackground::Blur);
    for turn_on in [true, false] {
        let model = preview(&app, turn_on);
        let inside = |bounds: Rectangle| bounds.y >= 0.0 && bounds.y + bounds.height <= 600.0;
        let title =
            placed_in_small_window(&model, camera_preview::CAMERA_PREVIEW).expect("the title");
        let cancel =
            placed_in_small_window(&model, camera_preview::CANCEL).expect("Cancel is drawn");
        assert!(inside(title), "{turn_on}: the title {title:?}");
        assert!(inside(cancel), "{turn_on}: Cancel {cancel:?}");
        // 24 px from the window's edges (3 rem in all).
        assert!(title.y >= 24.0, "{title:?}");
        assert!(cancel.y + cancel.height <= 600.0 - 24.0, "{cancel:?}");
        if turn_on {
            let button = placed_in_small_window(&model, TURN_ON_CAMERA).expect("the button");
            assert!(inside(button), "{button:?}");
        }
        // Cancel answers where it is drawn, before and after a scroll: the footer stays.
        let on_cancel = Point::new(cancel.center_x(), cancel.center_y());
        for scrolled in [0.0, 40.0, 400.0] {
            assert_eq!(
                click_after_scroll(&model, on_cancel, scrolled),
                [camera_preview::Message::Cancel],
                "{turn_on}: scrolled {scrolled}"
            );
        }
        // The content scrolls under the header: 40 px up, "Change background" is where the
        // "Background" label was.
        let button = placed_in_small_window(&model, CHANGE_BACKGROUND).expect("the row");
        let above = Point::new(button.center_x(), button.center_y() - 40.0);
        assert!(click_after_scroll(&model, above, 0.0).is_empty());
        assert_eq!(
            click_after_scroll(&model, above, 40.0),
            [camera_preview::Message::ChangeBackground],
            "{turn_on}: the content scrolled"
        );
    }

    // A window tall enough: the whole modal, nothing scrolls, as before.
    let model = preview(&app, true);
    let bus = FrameBus::new();
    let mut harness = Harness::sized(WINDOW);
    let mut frame = harness.frame(view(&model, &bus));
    let placed = harness.placed(&mut frame);
    let title = placed
        .iter()
        .find(|(text, _)| text == camera_preview::CAMERA_PREVIEW)
        .map(|(_, bounds)| *bounds)
        .expect("the title");
    let cancel = placed
        .iter()
        .find(|(text, _)| text == camera_preview::CANCEL)
        .map(|(_, bounds)| *bounds)
        .expect("Cancel");
    // Centred, the modal's height (~674 px) between the title and the footer.
    assert!(cancel.y - title.y > 600.0, "{title:?} {cancel:?}");
    assert!(
        (title.y - (800.0 - (cancel.y + cancel.height))).abs() < 24.0,
        "centred: {title:?} {cancel:?}"
    );
}
