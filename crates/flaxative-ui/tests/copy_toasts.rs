//! The copies the shell makes or starts itself confirm with the original's toast (#638):
//! the lightbox's "Copy link" ("Link copied to clipboard", drawn over the lightbox) and
//! Ctrl+Shift+L ("Copied to clipboard", only with a channel to copy).

use std::sync::Arc;

use flaxative_core::{App, ClientEvent, ClientSnapshot, CoreEvent, NavAction, UserAction};
use flaxative_ui::app::TestDaemon;
use flaxative_ui::files::{FileError, SoundFileReader};
use flaxative_ui::keybinds::{self, Focus};
use flaxative_ui::screens::main::{self, media_viewer};
use flaxative_ui::shell::WindowSystem;
use flaxative_ui::{Services, UiMessage, WindowEvent};
use flaxative_video::FrameBus;
use fluxer_proto::{Message as ProtoMessage, Snowflake};
use iced::futures::future::BoxFuture;
use iced::keyboard::{self, Modifiers, key};
use serde_json::json;
use tokio::sync::{mpsc, watch};

mod common;
mod headless;
use common::{ADA, GENERAL, app_with_history, client_with};

const PICTURE: Snowflake = Snowflake(1_554_260_000_000_000_200);
const LINK: &str = "https://fluxer.forked.io/media/attachments/1/2/sticker.png";

struct NoFiles;

impl SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> BoxFuture<'static, Result<flaxative_core::voice::SoundBytes, FileError>> {
        Box::pin(async { Err(FileError::Unsupported) })
    }
}

/// A shell booted on `client`, with what it sends.
struct Booted {
    daemon: TestDaemon,
    sent: mpsc::Receiver<ClientEvent>,
    _snapshots: watch::Sender<Arc<ClientSnapshot>>,
}

impl Booted {
    fn new(app: App) -> Self {
        let (snapshots_tx, snapshots) = watch::channel(Arc::new(client_with(vec![app], 0)));
        let (events, sent) = mpsc::channel(256);
        let services = Services::new(Arc::new(NoFiles), FrameBus::new());
        let daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::X11);
        let mut booted = Self {
            daemon,
            sent,
            _snapshots: snapshots_tx,
        };
        let _ = booted.drain();
        booted
    }

    fn drain(&mut self) -> Vec<ClientEvent> {
        let mut sent = Vec::new();
        while let Ok(event) = self.sent.try_recv() {
            sent.push(event);
        }
        sent
    }

    /// The toast showing now.
    fn toast(&self) -> Option<String> {
        let local = self.daemon.local();
        local
            .account
            .menus
            .toast(local.account.messages.now_unix)
            .map(str::to_owned)
    }

    /// Ctrl+Shift+L with nothing focused, as the window hands a chord in.
    fn copy_channel_link(&mut self) {
        let chord = keybinds::chord(
            &keyboard::Key::Character("l".into()),
            key::Physical::Code(key::Code::KeyL),
            Modifiers::CTRL | Modifiers::SHIFT,
        )
        .expect("a chord");
        self.daemon.update(UiMessage::Window(WindowEvent::ChordIn {
            chord,
            captured: false,
            code: Some(key::Code::KeyL),
            text: None,
            focus: Focus::Nothing,
        }));
    }
}

fn asked_to_copy_the_link(sent: &[ClientEvent]) -> bool {
    sent.iter().any(|event| {
        matches!(
            event,
            ClientEvent::Account(
                _,
                CoreEvent::User(UserAction::Navigate(NavAction::CopyChannelLink))
            )
        )
    })
}

#[test]
fn copy_channel_link_key_toasts_with_a_channel() {
    // #general open.
    let mut booted = Booted::new(app_with_history(Vec::new()));
    assert_eq!(booted.daemon.app().ui.selected_channel, Some(GENERAL));
    booted.copy_channel_link();
    assert!(asked_to_copy_the_link(&booted.drain()));
    assert_eq!(booted.toast().as_deref(), Some("Copied to clipboard"));

    // No channel: nothing to copy, no toast.
    let mut app = app_with_history(Vec::new());
    app.apply(CoreEvent::User(UserAction::SelectGuild(None)));
    assert_eq!(app.ui.selected_channel, None);
    let mut booted = Booted::new(app);
    booted.copy_channel_link();
    assert_eq!(booted.toast(), None);
}

/// ada's one picture, open in the lightbox.
fn lightbox_app() -> App {
    let picture: ProtoMessage = serde_json::from_value(json!({
        "id": PICTURE.0.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "",
        "timestamp": "2026-11-11T14:00:00.000Z",
        "attachments": [{
            "id": "1554260000000000201",
            "filename": "sticker.png",
            "content_type": "image/png",
            "size": 364_500,
            "url": LINK,
            "proxy_url": LINK,
            "width": 1080,
            "height": 1350,
            "flags": 0
        }]
    }))
    .expect("a picture message");
    let mut app = app_with_history(vec![picture]);
    app.apply(CoreEvent::User(UserAction::OpenMedia {
        channel_id: GENERAL,
        message_id: PICTURE,
        index: 0,
    }));
    app
}

#[test]
fn lightbox_copy_link_toasts_over_the_lightbox() {
    let mut booted = Booted::new(lightbox_app());
    booted
        .daemon
        .update(UiMessage::Main(main::Message::MediaViewer(
            media_viewer::Message::CopyLink(LINK.to_owned()),
        )));
    assert_eq!(booted.toast().as_deref(), Some("Link copied to clipboard"));

    // Drawn last, over the lightbox (which covers every layer of the screen).
    let mut harness = headless::Harness::sized(iced::Size::new(1280.0, 720.0));
    let mut frame = harness.frame(booted.daemon.view());
    let texts = harness.texts(&mut frame);
    assert_eq!(
        texts.last().map(String::as_str),
        Some("Link copied to clipboard"),
        "{texts:?}"
    );
}
