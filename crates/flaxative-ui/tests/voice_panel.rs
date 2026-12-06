//! The voice connection panel above the user area and the user area's mute, deafen and
//! settings buttons (Voice plan, Task 17). The store is driven through `App::apply` with the
//! fixtures; the widgets run through iced's widget protocol with the software renderer.
//!
//! The rules that need no renderer are also unit tests of `voice_panel`, `voice_details` and
//! `user_area`, which run everywhere.

use std::time::Duration;

use flaxative_core::notif_settings::Clock;
use flaxative_core::voice::{DisconnectReason, VoiceEvent, VoiceFailure};
use flaxative_core::{App, CoreEvent, SettingsTab, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::user_area::{self, ControlsModel};
use flaxative_ui::screens::main::voice_details;
use flaxative_ui::screens::main::voice_panel::{
    self, CONNECTED, CONNECTING, CONNECTION_FAILED, PanelStatus, SignalState, SignalTone,
};
use flaxative_ui::screens::main::{self, Message, call};
use flaxative_ui::theme::icons::IconName;
use fluxer_proto::{GatewayEvent, Timestamp};
use iced::{Point, mouse};
use serde_json::{Value, json};

mod common;
mod headless;
use common::{CHARLIE, DM_ADA, GUILD, HANGOUT, app_with_history, user, voice_state, voice_update};
use headless::Harness;

/// The connection id of `fixtures/gateway/voice_server_update.json`.
const MINE: &str = "amber-kestrel";

/// Logged in as charlie, "Forked" selected, #general open; not in voice.
fn app() -> App {
    app_with_history(Vec::new())
}

fn join(app: &mut App) {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
}

fn server_update(app: &mut App) {
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/voice_server_update.json"
    ))
    .expect("fixture frame");
    let event = GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", frame["d"].clone())
        .expect("a voice server update");
    app.apply(CoreEvent::Gateway(event));
}

fn room(app: &mut App, event: VoiceEvent) {
    app.apply(CoreEvent::Voice(event));
}

/// In #Hangout: joined, the server answered, the room is up and the gateway reported the
/// own voice state.
fn connected_app() -> App {
    let mut app = app();
    join(&mut app);
    server_update(&mut app);
    room(&mut app, VoiceEvent::Connected);
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    app
}

/// The own voice state with `flag` set by the server.
fn own_state_with(flag: &str) -> Value {
    let mut state = voice_state(CHARLIE, MINE);
    state[flag] = json!(true);
    state
}

fn panel(app: &App) -> voice_panel::VoicePanelModel {
    voice_panel::model(app).expect("the panel shows")
}

/// Clicks `button` on a grid over the bottom of the sidebar (the user area and the panel
/// above it) and returns every message published. Every click is on a frame no other click changed
/// (`Harness::click_each`).
fn probe(harness: &mut Harness, app: &App, local: &Local, button: mouse::Button) -> Vec<Message> {
    let mut hits = Vec::new();
    let model = main::model(app);
    let clicks = harness.click_each(
        || main::view(&model, &main::RailModel::solo(app), local, app),
        headless::grid((76u16..392).step_by(4), (360u16..600).step_by(4)),
        button,
    );
    for (_, published) in clicks {
        for message in published {
            if !hits.contains(&message) {
                hits.push(message);
            }
        }
    }
    hits
}

/// Draws the main screen of `app`; with `FLUXER_UI_DUMP_DIR` set, writes it as `name`.png.
fn draw(harness: &mut Harness, app: &App, local: &Local, name: &str) {
    let model = main::model(app);
    let frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.draw(&frame, Point::ORIGIN, name);
}

#[test]
fn each_connection_state_renders_its_line() {
    let mut app = app();
    let local = Local::default();
    let mut harness = Harness::new();
    assert_eq!(voice_panel::model(&app), None, "no panel outside voice");

    // Op 4 sent, waiting for the server.
    join(&mut app);
    let waiting = panel(&app);
    assert_eq!(waiting.status, PanelStatus::Connecting);
    assert_eq!(waiting.status.text(), CONNECTING);
    assert_eq!(CONNECTING, "Connecting...");
    let source = waiting.channel.expect("the channel line");
    assert_eq!(source.channel, "Hangout");
    assert_eq!(source.guild.as_deref(), Some("Forked"));
    assert_eq!(waiting.signal, None, "no ping before the room is up");
    assert!(waiting.can_disconnect);

    // The server answered; the room is being joined.
    server_update(&mut app);
    assert_eq!(panel(&app).status, PanelStatus::Connecting);

    // In the room: no round trip measured yet.
    room(&mut app, VoiceEvent::Connected);
    let connected = panel(&app);
    assert_eq!(connected.status, PanelStatus::Connected);
    assert_eq!(connected.status.text(), CONNECTED);
    assert_eq!(CONNECTED, "In voice chat");
    let signal = connected.signal.expect("the signal icon");
    assert_eq!(signal.state, SignalState::Loading);
    assert_eq!(signal.tooltip, "Measuring latency...");

    // A ping.
    room(&mut app, VoiceEvent::Rtt(Duration::from_millis(42)));
    let signal = panel(&app).signal.expect("the signal icon");
    assert_eq!(signal.tooltip, "Ping: 42ms");
    assert_eq!(
        signal.state,
        SignalState::Value {
            filled: 4,
            tone: SignalTone::Green
        }
    );
    // Far above what it was: the quality drops.
    for _ in 0..10 {
        room(&mut app, VoiceEvent::Rtt(Duration::from_millis(40)));
    }
    room(&mut app, VoiceEvent::Rtt(Duration::from_millis(400)));
    let signal = panel(&app).signal.expect("the signal icon");
    assert_eq!(signal.tooltip, "Ping: 400ms");
    assert_eq!(
        signal.state,
        SignalState::Value {
            filled: 1,
            tone: SignalTone::Red
        }
    );
    // The view draws every state without panicking.
    draw(&mut harness, &app, &local, "voice_panel_connected");

    // The room dropped and is being restored: the original says "Connecting..." again.
    room(&mut app, VoiceEvent::Reconnecting);
    assert_eq!(panel(&app).status, PanelStatus::Connecting);
    assert_eq!(panel(&app).status.text(), CONNECTING);
    room(&mut app, VoiceEvent::Reconnected);
    assert_eq!(panel(&app).status, PanelStatus::Connected);

    // Lost for good.
    room(
        &mut app,
        VoiceEvent::Disconnected {
            reason: DisconnectReason::ConnectionLost,
        },
    );
    let failed = panel(&app);
    assert_eq!(failed.status, PanelStatus::Failed);
    assert_eq!(failed.status.text(), CONNECTION_FAILED);
    assert_eq!(CONNECTION_FAILED, "Connection failed");
    assert_eq!(failed.signal, None);
    draw(&mut harness, &app, &local, "voice_panel_failed");

    // Dismissed: no panel.
    user(&mut app, UserAction::DismissVoiceError);
    assert_eq!(voice_panel::model(&app), None);
}

#[test]
fn failed_state_offers_retry_and_dismiss() {
    let mut app = app();
    let local = Local::default();
    let mut harness = Harness::new();
    join(&mut app);
    server_update(&mut app);
    room(
        &mut app,
        VoiceEvent::ConnectFailed {
            error: "no route".to_owned(),
        },
    );
    assert!(matches!(
        app.voice.connection,
        flaxative_core::voice::VoiceConnection::Failed {
            reason: VoiceFailure::Room(_),
            ..
        }
    ));

    let failed = panel(&app);
    assert!(failed.can_retry && failed.can_dismiss);
    assert!(
        !failed.can_disconnect,
        "a failed connection has nothing to leave"
    );
    assert_eq!(failed.channel, None, "as the original, no channel line");
    assert_eq!(failed.failure_message, None, "a room error has no advice");

    let hits = probe(&mut harness, &app, &local, mouse::Button::Left);
    let retry = Message::Voice(voice_panel::Message::Retry);
    let dismiss = Message::Voice(voice_panel::Message::Dismiss);
    assert!(hits.contains(&retry), "Try again is offered: {hits:?}");
    assert!(hits.contains(&dismiss), "Dismiss is offered: {hits:?}");
    assert!(!hits.contains(&Message::Voice(voice_panel::Message::Disconnect)));
    assert!(matches!(
        retry.clone().into_action(),
        Some(UserAction::RetryVoice)
    ));
    assert!(matches!(
        dismiss.into_action(),
        Some(UserAction::DismissVoiceError)
    ));

    // "Try again" goes back to waiting for the server.
    user(&mut app, UserAction::RetryVoice);
    assert_eq!(panel(&app).status, PanelStatus::Connecting);

    // While connected, the panel offers the disconnect button, which leaves.
    let app = connected_app();
    let hits = probe(&mut harness, &app, &local, mouse::Button::Left);
    let disconnect = Message::Voice(voice_panel::Message::Disconnect);
    assert!(
        hits.contains(&disconnect),
        "Disconnect is offered: {hits:?}"
    );
    assert!(!hits.contains(&retry));
    assert!(matches!(
        disconnect.into_action(),
        Some(UserAction::LeaveVoice)
    ));
    // The status line opens the connection details.
    assert!(hits.contains(&Message::Voice(voice_panel::Message::ToggleDetails)));
}

/// The popout shows the endpoint and the duration for the whole call, a reconnection
/// included (#122, #109): the room's endpoint, and the time since the store's clock saw the
/// room joined.
#[test]
fn details_popout_shows_endpoint_and_duration_while_live() {
    let joined = 1_700_000_000_000;
    let mut app = app();
    join(&mut app);
    server_update(&mut app);
    let connecting = voice_details::model(&app, Some(joined)).expect("details while joining");
    assert_eq!(connecting.endpoint, "fluxer.example");
    assert_eq!(connecting.duration, None);

    app.notif_settings.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(joined).expect("a time"),
    ));
    room(&mut app, VoiceEvent::Connected);
    let details = voice_details::model(&app, Some(joined + 65_000)).expect("details");
    assert_eq!(details.endpoint, "fluxer.example");
    assert_eq!(details.duration.as_deref(), Some("1:05"));

    room(&mut app, VoiceEvent::Reconnecting);
    let details = voice_details::model(&app, Some(joined + 3_723_000)).expect("details");
    assert_eq!(details.endpoint, "fluxer.example");
    assert_eq!(details.duration.as_deref(), Some("1:02:03"));
}

#[test]
fn details_popout_shows_ping_history_and_participants() {
    let mut app = connected_app();
    for ms in [30, 50, 40] {
        room(&mut app, VoiceEvent::Rtt(Duration::from_millis(ms)));
    }
    let details = voice_details::model(&app, None).expect("details while connected");
    assert_eq!(details.graph, [30, 50, 40]);
    assert_eq!(details.current_ping, "40 ms");
    assert_eq!(details.average_ping.as_deref(), Some("40 ms"));
    assert_eq!(details.participants, 1);
    assert_eq!(details.connection_id.as_deref(), Some(MINE));

    // Opening and closing it is view state; the view draws it.
    let mut local = Local::default();
    let mut harness = Harness::new();
    let actions = main::update(
        &mut local,
        Message::Voice(voice_panel::Message::ToggleDetails),
        &app,
    );
    assert!(actions.is_empty());
    assert!(local.sidebar.voice_details_open());
    draw(&mut harness, &app, &local, "voice_details");
    main::update(
        &mut local,
        Message::Voice(voice_panel::Message::ToggleDetails),
        &app,
    );
    assert!(!local.sidebar.voice_details_open());

    // Nothing to show outside voice.
    assert_eq!(voice_details::model(&self::app(), None), None);
}

#[test]
fn mute_button_reflects_effective_mute_and_server_mute() {
    let mut app = app();
    let local = Local::default();
    let mut harness = Harness::new();

    // Not in voice: the switches still work, as in the original.
    let ControlsModel { mic, deafen, .. } = user_area::controls(&app);
    assert_eq!(mic.icon, IconName::Microphone);
    assert!(!mic.active && !mic.locked);
    assert_eq!(mic.tooltip, "Mute microphone");
    assert_eq!(deafen.icon, IconName::SpeakerHigh);
    assert!(!deafen.active && !deafen.locked);
    assert_eq!(deafen.tooltip, "Deafen yourself");

    let hits = probe(&mut harness, &app, &local, mouse::Button::Left);
    assert!(hits.contains(&Message::ToggleSelfMute), "{hits:?}");
    assert!(hits.contains(&Message::ToggleSelfDeaf), "{hits:?}");
    assert!(hits.contains(&Message::OpenSettings), "{hits:?}");
    assert!(matches!(
        Message::ToggleSelfMute.into_action(),
        Some(UserAction::ToggleSelfMute)
    ));
    assert!(matches!(
        Message::ToggleSelfDeaf.into_action(),
        Some(UserAction::ToggleSelfDeaf)
    ));
    // A right-click on the microphone or the speaker opens the voice settings.
    let hits = probe(&mut harness, &app, &local, mouse::Button::Right);
    assert!(hits.contains(&Message::OpenVoiceSettings), "{hits:?}");
    assert!(matches!(
        Message::OpenVoiceSettings.into_action(),
        Some(UserAction::OpenSettings(Some(SettingsTab::VoiceVideo)))
    ));

    // Self-muted.
    user(&mut app, UserAction::ToggleSelfMute);
    let controls = user_area::controls(&app);
    assert_eq!(controls.mic.icon, IconName::MicrophoneSlash);
    assert!(controls.mic.active && !controls.mic.locked);
    assert_eq!(controls.mic.tooltip, "Unmute microphone");

    // Deafened: the microphone shows muted too.
    user(&mut app, UserAction::ToggleSelfMute);
    user(&mut app, UserAction::ToggleSelfDeaf);
    let controls = user_area::controls(&app);
    assert!(controls.mic.active, "deafen implies mute");
    assert_eq!(controls.mic.icon, IconName::MicrophoneSlash);
    assert_eq!(controls.deafen.icon, IconName::SpeakerSlash);
    assert!(controls.deafen.active && !controls.deafen.locked);
    assert_eq!(controls.deafen.tooltip, "Undeafen yourself");
    user(&mut app, UserAction::ToggleSelfDeaf);
    assert!(!user_area::controls(&app).mic.active, "undeafen restores");

    // Muted by a moderator: shown muted, and the button cannot unmute.
    let mut app = connected_app();
    voice_update(&mut app, own_state_with("mute"));
    let controls = user_area::controls(&app);
    assert!(controls.mic.active && controls.mic.locked);
    assert_eq!(controls.mic.icon, IconName::MicrophoneSlash);
    assert_eq!(controls.mic.tooltip, "Muted by moderators");
    assert!(!controls.deafen.active && !controls.deafen.locked);
    let hits = probe(&mut harness, &app, &local, mouse::Button::Left);
    assert!(
        !hits.contains(&Message::ToggleSelfMute),
        "a locked microphone button does nothing"
    );
    assert!(hits.contains(&Message::ToggleSelfDeaf));

    // Not allowed to speak.
    voice_update(&mut app, own_state_with("suppress"));
    let controls = user_area::controls(&app);
    assert!(controls.mic.active && controls.mic.locked);
    assert_eq!(controls.mic.tooltip, "You can't speak in this channel");

    // Deafened by a moderator: both locked.
    voice_update(&mut app, own_state_with("deaf"));
    let controls = user_area::controls(&app);
    assert!(controls.mic.active && controls.mic.locked);
    assert!(controls.deafen.active && controls.deafen.locked);
    assert_eq!(controls.mic.tooltip, "You were deafened by moderators");
    assert_eq!(controls.deafen.tooltip, "You were deafened by moderators");
    assert_eq!(controls.deafen.icon, IconName::SpeakerSlash);
}

#[test]
fn a_channel_that_requires_e2ee_says_where_to_enable_it() {
    let mut app = app();
    join(&mut app);
    app.apply(CoreEvent::GatewayError(
        fluxer_proto::gateway::GatewayError {
            code: fluxer_proto::gateway::GatewayErrorCode::VoiceE2eeRequired,
            message: String::new(),
        },
    ));
    let failed = panel(&app);
    assert_eq!(failed.status, PanelStatus::Failed);
    assert_eq!(
        failed.failure_message,
        Some(flaxative_core::voice::E2EE_REQUIRED_MESSAGE)
    );
    assert!(failed.can_retry && failed.can_dismiss);
}

/// The media section's soundboard button (`LocalParticipantControls.tsx`): there once
/// connected to a guild's voice channel, "Soundboard" as its tooltip; a click opens the
/// soundboard popout exactly as the control bar's button does, anchored to the button.
#[test]
fn soundboard_button_opens_the_soundboard_like_the_control_bar() {
    // Not before the room is up (`isConnected`).
    let mut app = app();
    join(&mut app);
    server_update(&mut app);
    assert_eq!(
        panel(&app).soundboard,
        None,
        "no soundboard while connecting"
    );

    let app = connected_app();
    let button = panel(&app).soundboard.expect("the soundboard button");
    assert_eq!(button.tooltip, "Soundboard");
    assert!(!button.open);

    // The panel offers it, beside the screen share button.
    let mut harness = Harness::new();
    let local = Local::default();
    let hits = probe(&mut harness, &app, &local, mouse::Button::Left);
    let bounds = hits
        .iter()
        .find_map(|hit| match hit {
            Message::Voice(voice_panel::Message::OpenSoundboard(bounds)) => Some(*bounds),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the soundboard button is offered: {hits:?}"));
    assert!(
        (bounds.height - 32.0).abs() < 0.5,
        "a 2rem media button: {bounds:?}"
    );
    assert!(
        hits.iter()
            .any(|hit| matches!(hit, Message::Voice(voice_panel::Message::ScreenShare(_)))),
        "the screen share button stays: {hits:?}"
    );

    // The same as the control bar's button: the store is told the same, the popout opens.
    let told = |local: &mut Local, message: Message| -> Vec<String> {
        main::update(local, message, &app)
            .into_iter()
            .map(|action| format!("{action:?}"))
            .collect()
    };
    let mut from_panel = Local::default();
    let mut from_bar = Local::default();
    let panel_told = told(
        &mut from_panel,
        Message::Voice(voice_panel::Message::OpenSoundboard(bounds)),
    );
    let bar_told = told(&mut from_bar, Message::Call(call::Message::OpenSoundboard));
    assert_eq!(panel_told, bar_told);
    assert_eq!(panel_told, [format!("{:?}", UserAction::OpenSoundboard)]);
    assert!(from_panel.soundboard.open && from_bar.soundboard.open);
    assert_eq!(
        from_panel.soundboard.anchor,
        Some(bounds),
        "above the panel"
    );
    assert_eq!(from_bar.soundboard.anchor, None, "above the control bar");
    assert!(matches!(
        Message::Voice(voice_panel::Message::OpenSoundboard(bounds)).into_action(),
        Some(UserAction::OpenSoundboard)
    ));
    // Drawn open, with the popout above it (`FLUXER_UI_DUMP_DIR` shows it).
    draw(&mut harness, &app, &from_panel, "voice_panel_soundboard");
    assert!(
        panel(&app)
            .with_soundboard_open(true)
            .soundboard
            .is_some_and(|button| button.open)
    );

    // A click beside the popout closes it; so does the button again.
    let closed = told(
        &mut from_panel,
        Message::Soundboard(main::soundboard::Message::Close),
    );
    assert!(!from_panel.soundboard.open, "{closed:?}");
    told(
        &mut from_panel,
        Message::Voice(voice_panel::Message::OpenSoundboard(bounds)),
    );
    told(
        &mut from_panel,
        Message::Voice(voice_panel::Message::OpenSoundboard(bounds)),
    );
    assert!(!from_panel.soundboard.open && from_panel.soundboard.anchor.is_none());
}

/// A DM call has no soundboard (`guildId` is null): only the screen share button.
#[test]
fn a_dm_call_has_no_soundboard_button() {
    let mut app = app();
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: None,
            channel_id: DM_ADA,
        },
    );
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/voice_server_update.json"
    ))
    .expect("fixture frame");
    let mut data = frame["d"].clone();
    data["guild_id"] = Value::Null;
    data["channel_id"] = json!(DM_ADA.to_string());
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", data).expect("a voice server update"),
    ));
    room(&mut app, VoiceEvent::Connected);
    let dm = panel(&app);
    assert_eq!(dm.status, PanelStatus::Connected, "{dm:?}");
    assert_eq!(dm.soundboard, None);
    assert!(dm.share.is_some());
}

/// The texts drawn in the user area (the sidebar's bottom row) of the main screen.
fn user_area_texts(app: &App) -> Vec<String> {
    let mut harness = Harness::new();
    let model = main::model(app);
    let local = Local::default();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), &local, app));
    harness
        .placed(&mut frame)
        .into_iter()
        .filter(|(_, bounds)| bounds.x < 392.0 && bounds.y > 540.0)
        .map(|(text, _)| text)
        .collect()
}

/// Without a custom status the line under the name is the status's name (`UserArea.tsx:
/// 309-314`, #599); a custom status takes its place.
#[test]
fn user_area_shows_the_status_without_a_custom_status() {
    use flaxative_core::CustomStatusDraft;
    use fluxer_proto::UserStatus;

    let mut app = app();
    let controls = user_area::controls(&app);
    assert_eq!(controls.status_label, Some("Online"));
    assert_eq!(
        user_area::shown_line(&controls),
        user_area::ShownLine::Status
    );
    let texts = user_area_texts(&app);
    assert!(texts.iter().any(|text| text == "Online"), "{texts:?}");

    user(
        &mut app,
        UserAction::SetStatus {
            status: UserStatus::Dnd,
            duration: None,
        },
    );
    assert_eq!(
        user_area::controls(&app).status_label,
        Some("Do not disturb")
    );
    let texts = user_area_texts(&app);
    assert!(
        texts.iter().any(|text| text == "Do not disturb"),
        "{texts:?}"
    );

    user(
        &mut app,
        UserAction::SetCustomStatus(Some(CustomStatusDraft {
            text: "heads down".to_owned(),
            emoji: None,
            clear_after: None,
        })),
    );
    let controls = user_area::controls(&app);
    assert_eq!(
        user_area::shown_line(&controls),
        user_area::ShownLine::CustomStatus
    );
    let texts = user_area_texts(&app);
    assert!(
        !texts.iter().any(|text| text == "Do not disturb"),
        "{texts:?}"
    );
}

/// Voice messages (plan Task 12, spec §6.1): "Muted while recording" under the connection
/// line, only while a voice message holds this call muted; the mute button keeps showing the
/// user's own choice.
#[test]
fn label_shows_only_while_held() {
    use flaxative_core::chat::voice_note::VoiceNoteAction;
    let mut app = connected_app();
    assert!(!panel(&app).muted_while_recording);
    user(
        &mut app,
        UserAction::VoiceNote(VoiceNoteAction::OpenModal {
            channel: common::GENERAL,
        }),
    );
    assert!(panel(&app).muted_while_recording);
    assert_eq!(
        main::voice_panel::MUTED_WHILE_RECORDING,
        "Muted while recording"
    );
    let mut harness = Harness::new();
    let model = panel(&app);
    let mut frame = harness.frame(main::voice_panel::view(&model));
    assert!(
        harness
            .texts(&mut frame)
            .iter()
            .any(|text| text == main::voice_panel::MUTED_WHILE_RECORDING)
    );
    user(&mut app, UserAction::VoiceNote(VoiceNoteAction::CloseModal));
    assert!(!panel(&app).muted_while_recording);
    let model = panel(&app);
    let mut frame = harness.frame(main::voice_panel::view(&model));
    assert!(
        !harness
            .texts(&mut frame)
            .iter()
            .any(|text| text == main::voice_panel::MUTED_WHILE_RECORDING)
    );
}

#[test]
fn mute_button_shows_the_users_own_choice() {
    use flaxative_core::chat::voice_note::VoiceNoteAction;
    let mut app = connected_app();
    user(
        &mut app,
        UserAction::VoiceNote(VoiceNoteAction::OpenModal {
            channel: common::GENERAL,
        }),
    );
    assert!(
        flaxative_core::voice::effective_mute(&app),
        "the call is held muted"
    );
    let controls = main::user_area::controls(&app);
    assert!(
        !controls.mic.active,
        "the button shows the user's own state: unmuted"
    );
    assert_eq!(controls.mic.icon, IconName::Microphone);
    user(&mut app, UserAction::ToggleSelfMute);
    assert!(
        main::user_area::controls(&app).mic.active,
        "their choice shows at once"
    );
}

/// The channel line is the original's "Jump to …" link (`channelSourceLink`, #1243): a press
/// on it opens the call's channel, from wherever the user is.
#[test]
fn the_channel_line_jumps_to_the_call() {
    let mut app = connected_app();
    assert_ne!(app.ui.selected_channel, Some(HANGOUT));
    let mut harness = Harness::new();
    let local = Local::default();
    let messages = probe(&mut harness, &app, &local, mouse::Button::Left);
    assert!(
        messages.contains(&Message::Voice(voice_panel::Message::JumpToCall)),
        "{messages:?}"
    );
    let action = voice_panel::Message::JumpToCall
        .into_action()
        .expect("the jump is the store's");
    user(&mut app, action);
    assert_eq!(app.ui.selected_channel, Some(HANGOUT));
}
