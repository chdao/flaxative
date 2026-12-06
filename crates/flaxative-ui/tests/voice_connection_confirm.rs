//! "Voice connection confirmation" (#1539, `VoiceConnectionConfirmModal.tsx`): the modal
//! over the main screen when the user joins a voice channel they are in on another device;
//! its title, its text with one and with several devices, its three buttons one under the
//! other (two at the connection limit), what each sends, and the X, the backdrop and Escape.

use std::sync::Arc;

use flaxative_core::voice::VoiceConnectionChoice;
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::app::{Services, TestDaemon};
use flaxative_ui::screens::main::modals::voice_connection_confirm::{self, Message as Confirm};
use flaxative_ui::screens::main::{self, Message};
use flaxative_ui::shell::WindowSystem;
use flaxative_ui::{Local, UiMessage, WindowEvent};
use iced::{Point, Rectangle, mouse};
use serde_json::json;
use tokio::sync::{mpsc, watch};

mod common;
mod headless;
use common::{CHARLIE, GUILD, HANGOUT, app_with_history, user, voice_state, voice_update};
use headless::Harness;

const TITLE: &str = "Voice connection confirmation";
const ONE: &str = "You're already connected to this voice channel from 1 other device. What \
                   would you like to do?";
const TWO: &str = "You're already connected to this voice channel from 2 other devices. What \
                   would you like to do?";
const SWITCH: &str = "Switch to this device";
const JUST_JOIN: &str = "Just join (keep other connections)";
const CANCEL: &str = "Do nothing, I don't want to join";

/// #general open; charlie is in Hangout on `devices` other devices and clicks it here.
fn asked(devices: &[&str]) -> App {
    let mut app = app_with_history(Vec::new());
    for (n, device) in devices.iter().enumerate() {
        let mut state = voice_state(CHARLIE, device);
        state["session_id"] = json!(format!("device-session-{n}"));
        voice_update(&mut app, state);
    }
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    app
}

fn view(app: &App, local: &Local) -> Vec<(String, Rectangle)> {
    let model = main::model(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.placed(&mut frame)
}

fn at<'a>(placed: &'a [(String, Rectangle)], text: &str) -> &'a Rectangle {
    &placed
        .iter()
        .find(|(shown, _)| shown == text)
        .unwrap_or_else(|| panic!("{text:?} is not shown: {placed:?}"))
        .1
}

/// What a left click at `point` on the main screen publishes.
fn click(app: &App, point: Point) -> Vec<Message> {
    let model = main::model(app);
    let local = Local::default();
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), &local, app));
    harness.click(&mut frame, point, mouse::Button::Left)
}

fn told(app: &App, messages: Vec<Message>) -> Vec<String> {
    let mut local = Local::default();
    messages
        .into_iter()
        .flat_map(|message| main::update(&mut local, message, app))
        .map(|action| format!("{action:?}"))
        .collect()
}

fn answer(choice: VoiceConnectionChoice) -> String {
    format!("{:?}", UserAction::ConfirmVoiceConnection(choice))
}

#[test]
fn one_other_device_title_text_and_three_stacked_buttons() {
    let app = asked(&["quiet-otter"]);
    assert_eq!(
        main::open_modals(&Local::default(), &app),
        vec![main::Modal::VoiceConnectionConfirm]
    );
    let placed = view(&app, &Local::default());
    at(&placed, TITLE);
    let text = at(&placed, ONE);
    let switch = at(&placed, SWITCH);
    let just_join = at(&placed, JUST_JOIN);
    let cancel = at(&placed, CANCEL);
    // The text above the buttons; the buttons one under the other, primary on top.
    assert!(text.y + text.height <= switch.y, "{text:?} {switch:?}");
    assert!(switch.y < just_join.y && just_join.y < cancel.y);
    // `stretchButtons`: the labels are centred in buttons as wide as the card, so they share
    // their centre line.
    let centre = |rect: &Rectangle| rect.x + rect.width / 2.0;
    assert!((centre(switch) - centre(just_join)).abs() < 1.0);
    assert!((centre(switch) - centre(cancel)).abs() < 1.0);
    // Each 36 px button with the 8 px gap.
    assert!(
        ((just_join.y - switch.y) - 44.0).abs() < 1.0,
        "{switch:?} {just_join:?}"
    );
}

#[test]
fn several_devices_say_how_many() {
    let app = asked(&["quiet-otter", "brave-heron"]);
    let placed = view(&app, &Local::default());
    at(&placed, TWO);
    assert!(!placed.iter().any(|(text, _)| text == ONE));
}

#[test]
fn each_button_sends_its_answer() {
    let app = asked(&["quiet-otter"]);
    let placed = view(&app, &Local::default());
    for (label, choice) in [
        (SWITCH, VoiceConnectionChoice::SwitchDevice),
        (JUST_JOIN, VoiceConnectionChoice::JustJoin),
        (CANCEL, VoiceConnectionChoice::Cancel),
    ] {
        let published = click(&app, at(&placed, label).center());
        assert_eq!(told(&app, published), vec![answer(choice)], "{label}");
    }
}

#[test]
fn the_x_and_the_backdrop_do_nothing() {
    let app = asked(&["quiet-otter"]);
    let placed = view(&app, &Local::default());
    let title = at(&placed, TITLE);
    // A click on the card's text does nothing.
    assert!(click(&app, at(&placed, ONE).center()).is_empty());
    // The X, in the header right after the title (which fills the header up to it): its
    // centre is half of its 32 px right of the title's end.
    let x = Point::new(title.x + title.width + 16.0, title.center_y());
    assert_eq!(
        told(&app, click(&app, x)),
        vec![answer(VoiceConnectionChoice::Cancel)]
    );
    // Beside the card.
    let published = click(&app, Point::new(5.0, 5.0));
    assert_eq!(
        told(&app, published),
        vec![answer(VoiceConnectionChoice::Cancel)]
    );
}

#[test]
fn at_the_connection_limit_two_buttons() {
    let mut app = app_with_history(Vec::new());
    // Hangout admits one connection per user.
    let channel_update = json!({
        "id": HANGOUT.to_string(),
        "guild_id": GUILD.to_string(),
        "type": 2,
        "name": "Hangout",
        "position": 3,
        "voice_connection_limit": 1,
    });
    app.apply(CoreEvent::Gateway(
        fluxer_proto::GatewayEvent::from_dispatch("CHANNEL_UPDATE", channel_update)
            .expect("CHANNEL_UPDATE"),
    ));
    let mut state = voice_state(CHARLIE, "quiet-otter");
    state["session_id"] = json!("phone");
    voice_update(&mut app, state);
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    let model = voice_connection_confirm::model(&app).expect("asked");
    assert_eq!(
        voice_connection_confirm::buttons(&model),
        vec![(SWITCH, Confirm::Switch), (CANCEL, Confirm::Cancel)]
    );
    let placed = view(&app, &Local::default());
    at(
        &placed,
        "You're already using the one allowed connection for this voice channel. Switch to \
         this device or cancel.",
    );
    assert!(!placed.iter().any(|(text, _)| text == JUST_JOIN));
}

#[test]
fn escape_is_do_nothing() {
    let app = asked(&["quiet-otter"]);
    let (_snapshots_tx, snapshots) = watch::channel(flaxative_ui::testing::solo(app));
    let (events, mut received) = mpsc::channel(64);
    let services = Services::new(Arc::new(NoFiles), flaxative_video::FrameBus::new());
    let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::Wayland);
    daemon.update(UiMessage::Window(WindowEvent::Escape));
    let mut sent = Vec::new();
    while let Some(event) = received
        .try_recv()
        .ok()
        .and_then(flaxative_ui::testing::account_event)
    {
        sent.push(format!("{event:?}"));
    }
    let cancel = format!(
        "{:?}",
        CoreEvent::User(UserAction::ConfirmVoiceConnection(
            VoiceConnectionChoice::Cancel
        ))
    );
    assert!(sent.contains(&cancel), "{sent:?}");
}

struct NoFiles;

impl flaxative_ui::files::SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> iced::futures::future::BoxFuture<
        'static,
        Result<flaxative_core::voice::SoundBytes, flaxative_ui::files::FileError>,
    > {
        Box::pin(async { Err(flaxative_ui::files::FileError::Unsupported) })
    }
}
