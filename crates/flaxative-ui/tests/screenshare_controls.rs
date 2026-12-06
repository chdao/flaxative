//! The screen-share controls (Screen share plan, Task 25): the control bar's button and its
//! caret, the connection panel's media button, the stream settings menu (full and compact
//! live variants) and the active-share menu. The store is driven through `App::apply` with
//! the fixtures; the widgets run through iced's widget protocol with the software renderer.

use flaxative_core::voice::LocalPublication;
use flaxative_core::voice::{
    CaptureCapabilities, CaptureEvent, CaptureSourceInfo, CaptureSources, SourceChoice, SourceKind,
    TrackSource, VoiceEvent,
};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::call::{self, control_bar};
use flaxative_ui::screens::main::screenshare::{
    self, CHANGE_STREAM, CONFIGURE_OR_END_SCREEN_SHARE, END_SCREEN_SHARE, Entry, MenuOrigin,
    NO_SCREEN_SHARE_PERMISSION, PREMIUM_REQUIRED, SCREEN_SHARE_SETTINGS, SHARE_YOUR_SCREEN,
    STOP_STREAMING, STREAM_QUALITY,
};
use flaxative_ui::screens::main::{self, Message, voice_panel};
use fluxer_proto::GatewayEvent;
use iced::widget::container;
use iced::{Point, mouse};
use serde_json::{Value, json};

mod common;
mod headless;
use common::{CHARLIE, GUILD, HANGOUT, READY, app_with_history, user, voice_state, voice_update};
use headless::Harness;

/// The connection id of `fixtures/gateway/voice_server_update.json`.
const MINE: &str = "amber-kestrel";

fn room(app: &mut App, event: VoiceEvent) {
    app.apply(CoreEvent::Voice(event));
}

fn capture(app: &mut App, event: CaptureEvent) {
    app.apply(CoreEvent::Capture(event));
}

/// In #Hangout and looking at it; charlie owns "Forked", so he may stream.
fn in_call() -> App {
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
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
    room(&mut app, VoiceEvent::Connected);
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    user(&mut app, UserAction::SelectChannel(HANGOUT));
    app
}

/// Takes STREAM away: ada becomes the owner of "Forked", and `@everyone` lacks STREAM.
fn lose_permission(app: &mut App) {
    let ready: Value = serde_json::from_str(READY).expect("the READY fixture");
    let mut guild = ready["d"]["guilds"][0]["properties"].clone();
    guild["owner_id"] = json!(common::ADA.to_string());
    let event = GatewayEvent::from_dispatch("GUILD_UPDATE", guild).expect("a guild update");
    app.apply(CoreEvent::Gateway(event));
}

/// Shares the first screen, through to the published video and sound.
fn go_live(app: &mut App) {
    capture(
        app,
        CaptureEvent::Sources(CaptureSources {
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
        }),
    );
    user(app, UserAction::OpenScreenSharePicker { switch: false });
    user(
        app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    capture(
        app,
        CaptureEvent::Started {
            width: 1920,
            height: 1080,
        },
    );
    let share = app
        .voice
        .streams
        .own_share()
        .expect("the share is publishing");
    room(
        app,
        VoiceEvent::LocalTrackPublished {
            sid: "TR_my_video".to_owned(),
            source: TrackSource::ScreenShare,
            publication: LocalPublication::Share(share),
        },
    );
    let share = app
        .voice
        .streams
        .own_share()
        .expect("the share is publishing");
    room(
        app,
        VoiceEvent::LocalTrackPublished {
            sid: "TR_my_audio".to_owned(),
            source: TrackSource::ScreenShareAudio,
            publication: LocalPublication::Share(share),
        },
    );
    assert!(app.voice.streams.outgoing.is_published());
}

/// Every distinct message a left (or right) click anywhere over the control bar, centred
/// in the headless window, publishes.
fn bar_clicks(app: &App, button: mouse::Button) -> Vec<call::Message> {
    let bar = control_bar::model(app);
    let mut harness = Harness::new();
    let mut hits: Vec<call::Message> = Vec::new();
    for y in (260u16..340).step_by(3) {
        for x in (250u16..650).step_by(3) {
            let mut frame = harness.frame(container(control_bar::view(&bar)).center(iced::Fill));
            let at = Point::new(f32::from(x), f32::from(y));
            for message in harness.click(&mut frame, at, button) {
                // A right-click reports the cursor: one message per spot is enough.
                let message = match message {
                    call::Message::ScreenShare(screenshare::Message::OpenMenu {
                        origin, ..
                    }) => call::Message::ScreenShare(screenshare::Message::OpenMenu {
                        origin,
                        anchor: Point::ORIGIN,
                    }),
                    other => other,
                };
                if !hits.contains(&message) {
                    hits.push(message);
                }
            }
        }
    }
    hits
}

/// Every distinct message a click anywhere over the connection panel publishes.
fn panel_clicks(app: &App, button: mouse::Button) -> Vec<voice_panel::Message> {
    let panel = voice_panel::model(app).expect("in voice");
    let mut harness = Harness::new();
    let mut hits: Vec<voice_panel::Message> = Vec::new();
    for y in (0u16..160).step_by(3) {
        for x in (0u16..240).step_by(6) {
            let mut frame = harness.frame(container(voice_panel::view(&panel)).width(240));
            let at = Point::new(f32::from(x), f32::from(y));
            for message in harness.click(&mut frame, at, button) {
                let message = match message {
                    voice_panel::Message::ScreenShare(screenshare::Message::OpenMenu {
                        origin,
                        ..
                    }) => voice_panel::Message::ScreenShare(screenshare::Message::OpenMenu {
                        origin,
                        anchor: Point::ORIGIN,
                    }),
                    other => other,
                };
                if !hits.contains(&message) {
                    hits.push(message);
                }
            }
        }
    }
    hits
}

fn share_messages<M>(
    hits: &[M],
    unwrap: impl Fn(&M) -> Option<&screenshare::Message>,
) -> Vec<screenshare::Message> {
    hits.iter().filter_map(|hit| unwrap(hit).cloned()).collect()
}

fn from_bar(message: &call::Message) -> Option<&screenshare::Message> {
    match message {
        call::Message::ScreenShare(message) => Some(message),
        _ => None,
    }
}

fn from_panel(message: &voice_panel::Message) -> Option<&screenshare::Message> {
    match message {
        voice_panel::Message::ScreenShare(message) => Some(message),
        _ => None,
    }
}

fn open_menu(origin: MenuOrigin) -> screenshare::Message {
    screenshare::Message::OpenMenu {
        origin,
        anchor: Point::ORIGIN,
    }
}

/// What the store is told for `message`, through the main screen's update.
fn told(local: &mut Local, app: &App, message: screenshare::Message) -> Vec<String> {
    main::update(local, Message::ScreenShare(message), app)
        .into_iter()
        .map(|action| format!("{action:?}"))
        .collect()
}

/// Opens the menu from `origin` and returns its model.
fn opened(local: &mut Local, app: &App, origin: MenuOrigin) -> screenshare::MenuModel {
    told(local, app, open_menu(origin));
    screenshare::menu(app, &local.screenshare).expect("the menu is open")
}

#[test]
fn button_states_and_tooltips() {
    let mut app = in_call();

    // Not sharing: "Share your screen", neutral, enabled.
    let bar = control_bar::model(&app).screen_share;
    assert!(!bar.sharing && bar.enabled);
    assert_eq!(bar.tooltip, SHARE_YOUR_SCREEN);
    assert_eq!(SHARE_YOUR_SCREEN, "Share your screen");
    let panel = voice_panel::model(&app)
        .and_then(|panel| panel.share)
        .expect("the media button");
    assert!(!panel.sharing && panel.enabled);
    assert_eq!(panel.tooltip, SHARE_YOUR_SCREEN);

    // A click on the bar's button opens the picker; on the panel's, too.
    let bar_hits = share_messages(&bar_clicks(&app, mouse::Button::Left), from_bar);
    assert!(
        bar_hits.contains(&screenshare::Message::OpenPicker),
        "{bar_hits:?}"
    );
    assert!(!bar_hits.contains(&screenshare::Message::Stop));
    let panel_hits = share_messages(&panel_clicks(&app, mouse::Button::Left), from_panel);
    assert_eq!(panel_hits, [screenshare::Message::OpenPicker]);
    let mut local = Local::default();
    assert_eq!(
        told(&mut local, &app, screenshare::Message::OpenPicker),
        ["OpenScreenSharePicker { switch: false }"]
    );

    // Sharing: "End screen share" in the success colours; the click ends it.
    go_live(&mut app);
    let bar = control_bar::model(&app).screen_share;
    assert!(bar.sharing && bar.enabled);
    assert_eq!(bar.tooltip, END_SCREEN_SHARE);
    assert_eq!(END_SCREEN_SHARE, "End screen share");
    let bar_hits = share_messages(&bar_clicks(&app, mouse::Button::Left), from_bar);
    assert!(
        bar_hits.contains(&screenshare::Message::Stop),
        "{bar_hits:?}"
    );
    assert!(!bar_hits.contains(&screenshare::Message::OpenPicker));
    assert_eq!(
        told(&mut local, &app, screenshare::Message::Stop),
        ["StopScreenShare"]
    );

    // The panel's button configures or ends it: a click opens the active-share menu.
    let panel = voice_panel::model(&app)
        .and_then(|panel| panel.share)
        .expect("the media button");
    assert!(panel.sharing);
    assert_eq!(panel.tooltip, CONFIGURE_OR_END_SCREEN_SHARE);
    assert_eq!(
        CONFIGURE_OR_END_SCREEN_SHARE,
        "Configure or end screen share"
    );
    let panel_hits = share_messages(&panel_clicks(&app, mouse::Button::Left), from_panel);
    assert_eq!(panel_hits, [open_menu(MenuOrigin::Panel)]);
}

#[test]
fn disabled_without_permission_with_reason() {
    let mut app = in_call();
    lose_permission(&mut app);
    assert!(flaxative_core::voice::stream::can_stream(&app).is_err());

    let bar = control_bar::model(&app).screen_share;
    assert!(!bar.enabled && !bar.sharing);
    assert_eq!(bar.tooltip, NO_SCREEN_SHARE_PERMISSION);
    assert_eq!(
        NO_SCREEN_SHARE_PERMISSION,
        "You can't share your screen in this channel"
    );
    let panel = voice_panel::model(&app)
        .and_then(|panel| panel.share)
        .expect("the media button");
    assert!(!panel.enabled);
    assert_eq!(panel.tooltip, NO_SCREEN_SHARE_PERMISSION);

    // Neither the button, its caret nor the panel's button does anything.
    for button in [mouse::Button::Left, mouse::Button::Right] {
        assert!(share_messages(&bar_clicks(&app, button), from_bar).is_empty());
        assert!(share_messages(&panel_clicks(&app, button), from_panel).is_empty());
    }
}

#[test]
fn caret_opens_menu() {
    let app = in_call();

    // The caret (a left click on it) and a right-click on the button open the menu.
    let left = share_messages(&bar_clicks(&app, mouse::Button::Left), from_bar);
    assert!(
        left.contains(&open_menu(MenuOrigin::ControlBar)),
        "{left:?}"
    );
    let right = share_messages(&bar_clicks(&app, mouse::Button::Right), from_bar);
    assert_eq!(right, [open_menu(MenuOrigin::ControlBar)]);
    // Not sharing, the panel's button has no menu.
    assert!(share_messages(&panel_clicks(&app, mouse::Button::Right), from_panel).is_empty());

    // Not sharing: the full stream settings menu, then "Screen share settings".
    let mut local = Local::default();
    assert!(screenshare::menu(&app, &local.screenshare).is_none());
    let menu = opened(&mut local, &app, MenuOrigin::ControlBar);
    assert_eq!(
        menu.labels(),
        [
            "Streaming mode",
            "Gaming",
            "Screen share",
            "Custom",
            "Capture desktop audio",
            // The Linux submenus (`stream_audio_sources.rs`): shown until the backend
            // says it has no PipeWire.
            "Audio sources: Entire system",
            "Capture",
            "Entire system audio",
            "None",
            "Refresh audio sources",
            "Audio settings",
            "Only speakers",
            "Only default speakers",
            "Ignore input media",
            "Ignore virtual",
            "Ignore hardware devices",
            "Granular selection",
            "Device selection",
            "Hide preview thumbnail",
            SCREEN_SHARE_SETTINGS,
        ]
    );
    // The original's two lines of each mode, for the free tier; Screen share is the default.
    let modes: Vec<(&str, &str, bool)> = menu
        .entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Mode {
                label,
                description,
                selected,
                ..
            } => Some((*label, *description, *selected)),
            _ => None,
        })
        .collect();
    assert_eq!(
        modes,
        [
            ("Gaming", "Smooth 30 FPS at up to 720p", false),
            ("Screen share", "Sharp text at 720p, up to 30 FPS", true),
            ("Custom", "Dial in your own numbers", false),
        ]
    );

    // "Screen share settings" opens Settings → Voice & video and closes the menu.
    assert_eq!(
        told(&mut local, &app, screenshare::Message::OpenSettings),
        ["OpenSettings(Some(VoiceVideo))"]
    );
    assert!(local.screenshare.menu.is_none());

    // A click outside closes it.
    opened(&mut local, &app, MenuOrigin::ControlBar);
    assert!(told(&mut local, &app, screenshare::Message::CloseMenu).is_empty());
    assert!(local.screenshare.menu.is_none());

    // The menu draws over the main screen.
    opened(&mut local, &app, MenuOrigin::ControlBar);
    let model = main::model(&app);
    let mut harness = Harness::new();
    let frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    harness.draw(&frame, Point::new(899.0, 599.0), "screenshare_menu");
}

#[test]
fn custom_mode_reveals_resolution_and_fps() {
    let mut app = in_call();
    let mut local = Local::default();
    opened(&mut local, &app, MenuOrigin::ControlBar);

    // Picking the selected mode again does nothing; picking Custom stores it.
    assert!(
        told(
            &mut local,
            &app,
            screenshare::Message::SetMode(flaxative_core::voice::StreamingMode::Screenshare)
        )
        .is_empty()
    );
    let actions = main::update(
        &mut local,
        Message::ScreenShare(screenshare::Message::SetMode(
            flaxative_core::voice::StreamingMode::Custom,
        )),
        &app,
    );
    let shown: Vec<String> = actions.iter().map(|action| format!("{action:?}")).collect();
    assert_eq!(shown, ["SetVoiceSetting(StreamingMode(Custom))"]);
    for action in actions {
        user(&mut app, action);
    }
    // A radio leaves the menu open.
    assert!(local.screenshare.menu.is_some());

    let menu = screenshare::menu(&app, &local.screenshare).expect("open");
    let submenu = |label: &str| -> Vec<(String, bool)> {
        menu.entries
            .iter()
            .find_map(|entry| match entry {
                Entry::Submenu {
                    label: name,
                    entries,
                } if *name == label => Some(
                    entries
                        .iter()
                        .filter_map(|entry| match entry {
                            Entry::Radio {
                                label, selected, ..
                            } => Some((label.clone(), *selected)),
                            _ => None,
                        })
                        .collect(),
                ),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {label} submenu in {:?}", menu.labels()))
    };
    // Free tier on an instance without premium: only 480p/720p and 15/30 FPS.
    assert_eq!(
        submenu("Resolution"),
        [("480p".to_owned(), false), ("720p".to_owned(), true)]
    );
    assert_eq!(
        submenu("Frame rate"),
        [("15 FPS".to_owned(), false), ("30 FPS".to_owned(), true)]
    );

    // Picking 480p stores it.
    let pick = menu
        .entries
        .iter()
        .find_map(|entry| match entry {
            Entry::Submenu { entries, .. } => entries.iter().find_map(|entry| match entry {
                Entry::Radio {
                    label, on_select, ..
                } if label == "480p" => Some(on_select.clone()),
                _ => None,
            }),
            _ => None,
        })
        .expect("the 480p radio");
    assert_eq!(
        told(&mut local, &app, pick),
        [
            "SetVoiceSetting(StreamingMode(Custom))",
            "SetVoiceSetting(ScreenshareResolution(Low480p))"
        ]
    );
}

#[test]
fn premium_options_badged_or_hidden() {
    let mut app = in_call();
    user(
        &mut app,
        UserAction::SetVoiceSetting(flaxative_core::voice::VoiceSettingChange::StreamingMode(
            flaxative_core::voice::StreamingMode::Custom,
        )),
    );
    let radios = |app: &App, local: &mut Local| -> Vec<(String, bool, screenshare::Message)> {
        let menu = opened(local, app, MenuOrigin::ControlBar);
        menu.entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Submenu { label, entries }
                    if label == "Resolution" || label == "Frame rate" =>
                {
                    Some(entries.clone())
                }
                _ => None,
            })
            .flatten()
            .filter_map(|entry| match entry {
                Entry::Radio {
                    label,
                    badge,
                    on_select,
                    ..
                } => Some((label, badge, on_select)),
                _ => None,
            })
            .collect()
    };

    // No premium on the instance: what needs it is not offered at all.
    let mut local = Local::default();
    let labels: Vec<String> = radios(&app, &mut local)
        .into_iter()
        .map(|(label, _, _)| label)
        .collect();
    assert_eq!(labels, ["480p", "720p", "15 FPS", "30 FPS"]);

    // With premium: offered with the atom badge; picking one opens the notice.
    app.session.premium_features = true;
    let all = radios(&app, &mut local);
    let badged: Vec<&str> = all
        .iter()
        .filter(|(_, badge, _)| *badge)
        .map(|(label, _, _)| label.as_str())
        .collect();
    assert_eq!(badged, ["1080p", "1440p", "Source", "60 FPS"]);
    let (_, _, pick) = all
        .iter()
        .find(|(label, _, _)| label == "1080p")
        .expect("1080p")
        .clone();
    assert!(told(&mut local, &app, pick).is_empty());
    let menu = screenshare::menu(&app, &local.screenshare).expect("still open");
    assert!(menu.entries.contains(&Entry::Notice(PREMIUM_REQUIRED)));
}

#[test]
fn active_menu_actions_emit() {
    let mut app = in_call();
    go_live(&mut app);
    let mut local = Local::default();

    // From the control bar: the active-share menu, then "Screen share settings".
    let menu = opened(&mut local, &app, MenuOrigin::ControlBar);
    assert_eq!(
        menu.labels(),
        [
            STOP_STREAMING,
            CHANGE_STREAM,
            STREAM_QUALITY,
            "Frame rate",
            "15 FPS",
            "30 FPS",
            "Resolution",
            "480p",
            "720p",
            "Share stream audio",
            "Audio sources: Entire system",
            "Capture",
            "Entire system audio",
            "None",
            "Refresh audio sources",
            "Audio settings",
            "Only speakers",
            "Only default speakers",
            "Ignore input media",
            "Ignore virtual",
            "Ignore hardware devices",
            "Granular selection",
            "Device selection",
            SCREEN_SHARE_SETTINGS,
        ]
    );
    assert_eq!(
        (STOP_STREAMING, CHANGE_STREAM, STREAM_QUALITY),
        ("Stop streaming", "Change stream", "Stream quality")
    );
    assert!(menu.entries.contains(&Entry::Action {
        label: STOP_STREAMING,
        danger: true,
        on_press: screenshare::Message::Stop,
    }));

    // From the panel: the same without the tail.
    told(&mut local, &app, screenshare::Message::CloseMenu);
    let menu = opened(&mut local, &app, MenuOrigin::Panel);
    assert!(!menu.labels().contains(&SCREEN_SHARE_SETTINGS.to_owned()));
    assert_eq!(menu.labels()[0], STOP_STREAMING);

    // The sound of a screen share: the desktop audio, and the sharer's mute.
    assert_eq!(
        told(&mut local, &app, screenshare::Message::CaptureAudio(false)),
        [
            "SetVoiceSetting(ShareDesktopAudio(false))",
            "SetMuteStreamAudio(true)"
        ]
    );
    assert!(local.screenshare.menu.is_some());

    // "Change stream" opens the picker in switch mode; "Stop streaming" stops. Both close.
    assert_eq!(
        told(&mut local, &app, screenshare::Message::ChangeStream),
        ["OpenScreenSharePicker { switch: true }"]
    );
    assert!(local.screenshare.menu.is_none());
    opened(&mut local, &app, MenuOrigin::Panel);
    assert_eq!(
        told(&mut local, &app, screenshare::Message::Stop),
        ["StopScreenShare"]
    );
    assert!(local.screenshare.menu.is_none());

    // Once the share is over, a menu opened from the panel has nothing to show.
    opened(&mut local, &app, MenuOrigin::Panel);
    user(&mut app, UserAction::StopScreenShare);
    assert!(screenshare::menu(&app, &local.screenshare).is_none());
}
