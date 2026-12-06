//! The stream button (Game activity plan, Task 16; spec §10): "Stream <game>" under the share
//! button of the voice connection panel and as the first row of the call view's share menu,
//! there exactly when `rules::quick_share` offers it, the name ellipsised, emitting
//! `UserAction::QuickShareGame`; without an in-app picker it says that it opens the system's
//! dialog, as does the "Stream the game I'm playing" row of the Shortcuts page. Made-up games
//! only ("Example Quest", app id 4242420, made-up process ids); no real process is looked at.

use flaxative_core::games::rules;
use flaxative_core::games::{
    GameKey, GamesAction, GamesEvent, GamesSettingChange, SeenGame, Source,
};
use flaxative_core::notif_settings::Clock;
use flaxative_core::shell::ShortcutAction;
use flaxative_core::voice::{
    CaptureCapabilities, CaptureEvent, CaptureSourceInfo, CaptureSources, SourceChoice, SourceKind,
};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::screenshare::{
    self, Entry, MenuOrigin, STREAM_SYSTEM_DIALOG, stream_game_label,
};
use flaxative_ui::screens::main::status_popout::{self, ActivityItem};
use flaxative_ui::screens::main::{self, voice_panel};
use flaxative_ui::screens::settings::keybinds;
use fluxer_proto::{GatewayEvent, Timestamp};
use iced::widget::container;
use iced::{Point, mouse};
use serde_json::Value;

mod common;
mod headless;
use common::{CHARLIE, GUILD, HANGOUT, app_with_history_in_zone, user, voice_state, voice_update};
use headless::Harness;

const NAME: &str = "Example Quest";
const APP_ID: u32 = 4_242_420;
/// 2026-11-21T19:00:00Z.
const T0: i64 = 1_795_287_600_000;
const SCAN: i64 = 15_000;
/// The connection id of `fixtures/gateway/voice_server_update.json`.
const MINE: &str = "amber-kestrel";

/// `UserAction` has no `PartialEq`: compares what `Debug` prints.
macro_rules! assert_actions {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_unix_millis(ms).expect("a timestamp")
}

fn game(name: &str) -> SeenGame {
    SeenGame {
        key: GameKey::Steam(APP_ID),
        name: name.to_owned(),
        source: Source::Steam,
        pids: vec![4_101, 4_102],
        started_ms: None,
    }
}

/// Logged in as charlie with the settings loaded, detection on and `name` seen by two
/// scans 15 s apart; not in voice.
fn playing(name: &str) -> App {
    let mut app = app_with_history_in_zone(0, Vec::new());
    app.notif_settings.set_clock(Clock::Fixed(ts(T0)));
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::Detect(true))),
    );
    for at in [T0, T0 + SCAN] {
        app.notif_settings.set_clock(Clock::Fixed(ts(at)));
        app.apply(CoreEvent::Games(GamesEvent::Scan {
            at_ms: u64::try_from(at).expect("after 1970"),
            games: vec![game(name)],
        }));
    }
    assert!(rules::current(&app).is_some(), "the game is detected");
    app
}

/// Joins #Hangout up to the room's `Connected` and looks at it; charlie owns "Forked", so
/// he may stream.
fn join(app: &mut App) {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/voice_server_update.json"
    ))
    .expect("fixture frame");
    let event = GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", frame["d"].clone())
        .expect("a voice server update");
    app.apply(CoreEvent::Gateway(event));
    app.apply(CoreEvent::Voice(
        flaxative_core::voice::VoiceEvent::Connected,
    ));
    voice_update(app, voice_state(CHARLIE, MINE));
    user(app, UserAction::SelectChannel(HANGOUT));
}

/// In #Hangout, "Example Quest" running.
fn in_voice_playing() -> App {
    let mut app = playing(NAME);
    join(&mut app);
    app
}

/// The capture backend says whether it has an in-app picker, as it does at start
/// (`capture_rt`: a backend without one reports it with no sources).
fn picker(app: &mut App, in_app_picker: bool) {
    app.apply(CoreEvent::Capture(CaptureEvent::Sources(CaptureSources {
        sources: Vec::new(),
        capabilities: CaptureCapabilities {
            in_app_picker,
            window_audio: in_app_picker,
        },
    })));
}

fn panel_button(app: &App) -> Option<screenshare::QuickShareButton> {
    voice_panel::model(app).and_then(|panel| panel.stream_game)
}

/// Every distinct message a left click anywhere over the connection panel publishes.
fn panel_clicks(app: &App) -> Vec<voice_panel::Message> {
    let panel = voice_panel::model(app).expect("in voice");
    let mut harness = Harness::new();
    let mut hits: Vec<voice_panel::Message> = Vec::new();
    for y in (0u16..200).step_by(3) {
        for x in (0u16..240).step_by(6) {
            let mut frame = harness.frame(container(voice_panel::view(&panel)).width(240));
            let at = Point::new(f32::from(x), f32::from(y));
            for message in harness.click(&mut frame, at, mouse::Button::Left) {
                if !hits.contains(&message) {
                    hits.push(message);
                }
            }
        }
    }
    hits
}

/// The call view's share menu, opened from the control bar's caret.
fn bar_menu(app: &App) -> screenshare::MenuModel {
    let mut local = Local::default();
    main::update(
        &mut local,
        main::Message::ScreenShare(screenshare::Message::OpenMenu {
            origin: MenuOrigin::ControlBar,
            anchor: Point::ORIGIN,
        }),
        app,
    );
    screenshare::menu(app, &local.screenshare).expect("the menu is open")
}

fn shortcut_note(app: &App) -> Option<&'static str> {
    keybinds::model(app)
        .rows
        .into_iter()
        .find(|row| row.action == ShortcutAction::QuickShareGame)
        .expect("a row for the shortcut")
        .note
}

#[test]
fn button_only_when_offered() {
    let app = in_voice_playing();
    let button = panel_button(&app).expect("offered in voice with a game running");
    assert_eq!(button.label, "Stream Example Quest");
    assert!(
        !format!("{button:?}").contains(NAME),
        "Debug names no game: {button:?}"
    );

    // Not in voice: no panel, no button.
    assert!(voice_panel::model(&playing(NAME)).is_none());

    // In voice without a game.
    let mut app = app_with_history_in_zone(0, Vec::new());
    join(&mut app);
    assert!(voice_panel::model(&app).is_some());
    assert!(panel_button(&app).is_none());

    // "Stream button" switched off.
    let mut app = in_voice_playing();
    user(
        &mut app,
        UserAction::Games(GamesAction::Set(GamesSettingChange::QuickShare(false))),
    );
    assert!(panel_button(&app).is_none());

    // A hidden game is still offered (quick share is local).
    let mut app = in_voice_playing();
    user(
        &mut app,
        UserAction::Games(GamesAction::Hide(GameKey::Steam(APP_ID))),
    );
    assert!(panel_button(&app).is_some());

    // Not while a share is starting or live.
    let mut app = in_voice_playing();
    picker(&mut app, true);
    app.apply(CoreEvent::Capture(CaptureEvent::Sources(CaptureSources {
        sources: vec![CaptureSourceInfo {
            id: "screen-1".to_owned(),
            kind: SourceKind::Screen,
            title: "Screen 1".to_owned(),
            app_name: None,
            pid: None,
            hints: Default::default(),
        }],
        capabilities: CaptureCapabilities {
            in_app_picker: true,
            window_audio: true,
        },
    })));
    user(
        &mut app,
        UserAction::OpenScreenSharePicker { switch: false },
    );
    assert!(panel_button(&app).is_none(), "not while the picker is open");
    user(
        &mut app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    assert!(panel_button(&app).is_none(), "not while the share starts");
    app.apply(CoreEvent::Capture(CaptureEvent::Started {
        width: 1920,
        height: 1080,
    }));
    assert!(panel_button(&app).is_none(), "not while the share is live");
    let menu = bar_menu(&app);
    assert!(
        !menu
            .entries
            .iter()
            .any(|entry| matches!(entry, Entry::QuickShare { .. })),
        "nor in the menu"
    );
}

#[test]
fn button_emits_quick_share() {
    let app = in_voice_playing();
    let hits = panel_clicks(&app);
    assert!(
        hits.contains(&voice_panel::Message::StreamGame),
        "a click on the button streams the game: {hits:?}"
    );
    assert_actions!(
        voice_panel::Message::StreamGame.into_action(),
        Some(UserAction::QuickShareGame)
    );
    let mut local = Local::default();
    assert_actions!(
        main::update(
            &mut local,
            main::Message::Voice(voice_panel::Message::StreamGame),
            &app
        ),
        vec![UserAction::QuickShareGame]
    );

    // The menu's row: the same action, and the menu closes.
    let menu = bar_menu(&app);
    let Some(Entry::QuickShare { on_press, .. }) = menu.entries.first() else {
        panic!("the menu starts with the row: {:?}", menu.labels());
    };
    let mut local = Local::default();
    main::update(
        &mut local,
        main::Message::ScreenShare(screenshare::Message::OpenMenu {
            origin: MenuOrigin::ControlBar,
            anchor: Point::ORIGIN,
        }),
        &app,
    );
    let actions = main::update(
        &mut local,
        main::Message::ScreenShare(on_press.clone()),
        &app,
    );
    assert_actions!(actions, vec![UserAction::QuickShareGame]);
    assert!(local.screenshare.menu.is_none(), "the pick closes the menu");

    // The own line's menu: "Stream <game>" before "Game activity settings".
    let items = status_popout::activity_menu(&app);
    assert_eq!(
        items.iter().map(|(item, _)| *item).collect::<Vec<_>>(),
        [
            ActivityItem::DontShow,
            ActivityItem::StopShowing,
            ActivityItem::Stream,
            ActivityItem::Settings,
        ]
    );
    assert!(items.contains(&(ActivityItem::Stream, "Stream Example Quest".to_owned())));
    let mut state = status_popout::State::default();
    status_popout::update(
        &mut state,
        status_popout::Message::ActivityMenu(iced::Rectangle::default()),
        &app,
    );
    assert_actions!(
        status_popout::update(
            &mut state,
            status_popout::Message::Activity(ActivityItem::Stream),
            &app
        ),
        vec![UserAction::QuickShareGame]
    );
    // Out of voice the own line's menu has no "Stream".
    assert!(
        !status_popout::activity_menu(&playing(NAME))
            .iter()
            .any(|(item, _)| *item == ActivityItem::Stream)
    );
}

#[test]
fn long_name_is_ellipsised() {
    let long = "Example Quest: The Extraordinarily Long Subtitle of the Deluxe Anniversary Edition";
    let mut app = playing(long);
    join(&mut app);
    let button = panel_button(&app).expect("offered");
    assert_eq!(button.label, stream_game_label(long));
    let shown = voice_panel::stream_game_text(&button.label, 180.0);
    assert!(shown.starts_with("Stream Example"), "{shown}");
    assert!(shown.ends_with('…'), "{shown}");
    assert!(shown.chars().count() < button.label.chars().count());
    // A short one is whole.
    assert_eq!(
        voice_panel::stream_game_text("Stream Example Quest", 180.0),
        "Stream Example Quest"
    );
    // The panel keeps its height rules: the button's row is one line, whatever the name.
    let hits = panel_clicks(&app);
    assert!(hits.contains(&voice_panel::Message::StreamGame));
}

#[test]
fn portal_tooltip_only_without_in_app_picker() {
    // Before the backend said anything, and with an in-app picker: no tooltip, no note.
    let mut app = in_voice_playing();
    assert_eq!(panel_button(&app).expect("offered").tooltip, None);
    assert_eq!(shortcut_note(&app), None);
    picker(&mut app, true);
    assert_eq!(panel_button(&app).expect("offered").tooltip, None);
    assert_eq!(shortcut_note(&app), None);
    let Some(Entry::QuickShare { hint, .. }) = bar_menu(&app).entries.first().cloned() else {
        panic!("the row is first");
    };
    assert_eq!(hint, None);

    // Without one (Wayland: the portal's dialog).
    let mut app = in_voice_playing();
    picker(&mut app, false);
    assert_eq!(
        panel_button(&app).expect("offered").tooltip,
        Some(STREAM_SYSTEM_DIALOG)
    );
    assert_eq!(
        STREAM_SYSTEM_DIALOG,
        "Opens your system's screen sharing dialog"
    );
    assert_eq!(shortcut_note(&app), Some(STREAM_SYSTEM_DIALOG));
    let Some(Entry::QuickShare { hint, .. }) = bar_menu(&app).entries.first().cloned() else {
        panic!("the row is first");
    };
    assert_eq!(hint, Some(STREAM_SYSTEM_DIALOG));
}

#[test]
fn menu_entry_first() {
    let mut app = in_voice_playing();
    let menu = bar_menu(&app);
    let labels = menu.labels();
    assert_eq!(
        labels.first().map(String::as_str),
        Some("Stream Example Quest")
    );
    assert_eq!(menu.entries.get(1), Some(&Entry::Separator));
    // Before "Share a capture device…" where that row is offered.
    picker(&mut app, false);
    let labels = bar_menu(&app).labels();
    assert_eq!(labels[0], "Stream Example Quest");
    assert_eq!(labels[1], screenshare::SHARE_CAPTURE_DEVICE);

    // Without a game, the menu is today's.
    let mut app = app_with_history_in_zone(0, Vec::new());
    join(&mut app);
    let menu = bar_menu(&app);
    assert!(
        !menu
            .entries
            .iter()
            .any(|entry| matches!(entry, Entry::QuickShare { .. }))
    );
    assert_ne!(menu.entries.first(), Some(&Entry::Separator));
}
