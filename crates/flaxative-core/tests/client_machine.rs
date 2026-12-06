//! Only `Client` writes the machine (multi-instance plan, Task 10): events sorted by scope,
//! `App::apply_account` returning machine requests instead of writing the machine, machine
//! events running the machine's reducers once, `App::machine_changed` answering a machine
//! change, and one account under `Client` behaving exactly as the store on its own.
//!
//! The replay of `client_with_one_account_matches_solo_apply` is a corpus of the event
//! sequences the core tests build (login, the startup load, chat and the media players, voice
//! and its switches, the window, idle, games, streaming privacy, the shell, the updater, the
//! machine-local settings, timers, logout), each fed to a store on its own and to a client.

use std::sync::Arc;
use std::time::Duration;

use flaxative_core::chat::{MediaCommand, MediaEvent, PlayerId};
use flaxative_core::client::ClientView;
use flaxative_core::games::{GamesAction, GamesAvailability, GamesEvent, GamesSettingChange};
use flaxative_core::machine::{Scope, apply_request, scope};
use flaxative_core::notif_settings::Clock;
use flaxative_core::overlay::OverlayEvent;
use flaxative_core::settings::SettingsAction;
use flaxative_core::settings::local::LocalChange;
use flaxative_core::settings::streamer::StreamerEvent;
use flaxative_core::shell::notif_prefs::NotificationPrefsAction;
use flaxative_core::shell::{KeybindAction, ShellAction, ShellEvent, ShortcutAction, TrayAction};
use flaxative_core::update::{UpdateAction, UpdateEvent};
use flaxative_core::voice::camera::CameraEvent;
use flaxative_core::voice::{
    AudioEvent, CaptureEvent, DeviceId, VoiceConnection, VoiceSettingChange,
};
use flaxative_core::{
    AccountKey, ApiResult, App, Client, ClientEvent, CoreEvent, Effect, Machine, MachineRequest,
    TimerId, UserAction,
};
use fluxer_proto::{Envelope, Opcode, Timestamp};
use secrecy::SecretString;
use serde_json::{Value, json};

mod solo_replay;

use solo_replay::*;

/// A client with one account and a store on its own that starts as that account's copy.
fn pair() -> (Client, App) {
    let mut client = Client::new(config());
    client.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(T0).expect("timestamp"),
    ));
    let solo = (*client.shown().app).clone();
    (client, solo)
}

#[test]
fn client_with_one_account_matches_solo_apply() {
    for (name, events) in corpus() {
        let (mut client, mut solo) = pair();
        let mut pending = Vec::new();
        for event in &events {
            pending.extend(step(&mut client, &mut solo, name, event));
        }
        // Every timer the sequence started fires, and those they start, a few rounds deep.
        for _ in 0..3 {
            for timer in std::mem::take(&mut pending) {
                pending.extend(step(&mut client, &mut solo, name, &CoreEvent::Timer(timer)));
            }
        }
    }
}

#[test]
fn apply_account_never_writes_machine() {
    let (client, _) = pair();
    let mut app = (*client.shown().app).clone();
    let mut next_id = 1;
    let mut writes = 0;
    for (_, events) in corpus() {
        for event in events {
            let before = Arc::clone(&app.machine);
            if scope(&event) == Scope::Machine {
                // Machine events are not the account's; the machine applies them.
                app.apply(event);
                continue;
            }
            // What the store on its own makes of the event, machine writes included.
            let mut solo = app.clone();
            solo.apply(event.clone());
            let output = app.apply_account(event.clone(), &mut next_id);
            assert!(
                Arc::ptr_eq(&before, &app.machine),
                "the account wrote the machine on {event:?}"
            );
            // The client's part, done here as the client does it: the requests, then the
            // follow-ups. The requests carry every machine write the account's reducers made.
            let mut machine = (*app.machine).clone();
            for request in output.requests {
                if matches!(request, MachineRequest::Write(_)) {
                    writes += 1;
                }
                apply_request(
                    &mut machine,
                    AccountKey::FIRST,
                    request,
                    &ClientView::solo(&app),
                    &mut next_id,
                );
            }
            app.machine = Arc::new(machine);
            for follow_up in output.follow_ups {
                app.apply(follow_up);
            }
            same_machine(&solo.machine, &app.machine, &format!("{event:?}"));
        }
    }
    assert!(writes > 0, "some account events change machine state");
}

#[test]
fn machine_actions_never_reach_apply_account() {
    let mut client = Client::new(config());
    for event in login() {
        client.apply(ClientEvent::Front(event));
    }
    let taken = |client: &Client| client.shown().app.account_events_applied();
    let mut machine_seen = 0;
    for (_, events) in corpus() {
        for event in events {
            let before = taken(&client);
            let machine = scope(&event) == Scope::Machine;
            let tray = matches!(
                &event,
                CoreEvent::User(UserAction::Shell(ShellAction::Tray(_)))
            );
            client.apply(ClientEvent::Front(event.clone()));
            let after = taken(&client);
            if machine {
                machine_seen += 1;
                assert_eq!(before, after, "{event:?} reached apply_account");
            } else if !tray {
                // An account event reaches it (with its follow-ups, if any).
                assert!(after > before, "{event:?} did not reach apply_account");
            }
        }
    }
    // Sent as a machine event, an account-scope event does not reach it either.
    let before = taken(&client);
    client.apply(ClientEvent::Machine(devices()));
    assert_eq!(taken(&client), before);
    assert!(machine_seen > 20);
}

#[test]
fn scope_table_matches_scope_fn() {
    let machine = [
        devices(),
        CoreEvent::Capture(CaptureEvent::Stalled),
        CoreEvent::Camera(CameraEvent::Stalled),
        CoreEvent::Update(UpdateEvent::Quitting),
        idle(1),
        CoreEvent::Shell(ShellEvent::Displays(Vec::new())),
        CoreEvent::Overlay(OverlayEvent::Outputs(Vec::new())),
        CoreEvent::Games(GamesEvent::Availability(GamesAvailability::Ready)),
        CoreEvent::Streamer(StreamerEvent::Detected(true)),
        CoreEvent::SystemUtcOffset { minutes: -300 },
        user(UserAction::Settings(SettingsAction::Appearance(
            flaxative_core::settings::appearance::AppearanceAction::ZoomIn,
        ))),
        user(UserAction::SetVoiceSetting(
            VoiceSettingChange::OutputVolume(10),
        )),
        user(UserAction::Shell(ShellAction::Keybind(
            KeybindAction::Record(ShortcutAction::ToggleMute),
        ))),
        user(UserAction::Shell(ShellAction::NotificationPrefs(
            NotificationPrefsAction::SetMasterVolume(1),
        ))),
        user(UserAction::Update(UpdateAction::CheckNow)),
        user(UserAction::SidebarResized(250)),
        user(UserAction::WindowFocus(true)),
        user(UserAction::WindowVisible(true)),
        user(UserAction::ToggleSelfMute),
        user(UserAction::ToggleSelfDeaf),
        user(UserAction::SetInputDevice(DeviceId("a".to_owned()))),
        user(UserAction::SetOutputDevice(DeviceId("b".to_owned()))),
        user(UserAction::SetStreamOutputDevice(None)),
        user(UserAction::PttKey { down: true }),
        user(UserAction::StartMicTest),
        user(UserAction::StopMicTest),
        user(UserAction::RefreshAudioSources),
        user(UserAction::SetNotificationsEnabled(true)),
        user(UserAction::SetStatusApiEnabled(true)),
        user(UserAction::RegenerateStatusToken),
        user(UserAction::SystemReducedMotion(None)),
        user(UserAction::Settings(SettingsAction::Local(
            LocalChange::Zoom(100),
        ))),
    ];
    let mut account = login();
    account.extend(open_text_and_play());
    account.extend(join_hangout());
    account.extend([
        loaded(),
        CoreEvent::Timer(TimerId(1)),
        CoreEvent::Media(MediaEvent::Ended(PlayerId(1))),
        user(UserAction::Logout),
        user(UserAction::LeaveVoice),
        user(UserAction::CloseSettings),
        user(UserAction::OpenSettings(None)),
        user(UserAction::SetMuteStreamAudio(true)),
        user(UserAction::Settings(SettingsAction::CopyVoiceDiagnostics)),
        user(UserAction::Shell(ShellAction::Tray(TrayAction::ToggleMute))),
        user(UserAction::Shell(ShellAction::Link(
            "fluxer://x".to_owned(),
        ))),
    ]);
    for event in &machine {
        assert_eq!(scope(event), Scope::Machine, "{event:?}");
    }
    for event in &account {
        assert_eq!(scope(event), Scope::Account, "{event:?}");
    }
}

/// A store logged in through the client, in "Hangout" when `in_call`.
fn logged_in_client(in_call: bool) -> Client {
    let mut client = Client::new(config());
    client.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(T0).expect("timestamp"),
    ));
    client.apply(ClientEvent::Front(loaded()));
    for event in login() {
        client.apply(ClientEvent::Front(event));
    }
    if in_call {
        for event in join_hangout() {
            client.apply(ClientEvent::Front(event));
        }
        assert!(matches!(
            client.shown().app.voice.connection,
            VoiceConnection::Connected { .. }
        ));
    }
    client
}

/// The op 4 frames among the effects, as their `d`.
fn op4(effects: &[Effect]) -> Vec<Value> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(Envelope {
                op: Opcode::VoiceStateUpdate,
                d,
                ..
            }) => d.clone(),
            _ => None,
        })
        .collect()
}

/// A machine like `old` with the mute switched.
fn muted(old: &Machine) -> Arc<Machine> {
    let mut new = old.clone();
    new.voice.local.self_mute = !new.voice.local.self_mute;
    Arc::new(new)
}

#[test]
fn mute_change_makes_the_call_owner_send_op4() {
    let client = logged_in_client(true);
    // Joining made the account the call's owner.
    assert_eq!(
        client.machine().voice.owner,
        Some(AccountKey::FIRST),
        "{:?}",
        client.machine().voice
    );
    // A mute that another account's reducers (or the machine) made: the owner says it.
    let mut owner = (*client.shown().app).clone();
    let old = (*owner.machine).clone();
    let mut next_id = 1_000;
    let effects = owner.machine_changed(&old, muted(&old), &mut next_id);
    let frames = op4(&effects);
    assert_eq!(frames.len(), 1, "{effects:?}");
    assert_eq!(frames[0]["self_mute"], json!(true));
    assert_eq!(frames[0]["channel_id"], json!(HANGOUT.0.to_string()));
    // An account in no call has nothing to say.
    let idle_client = logged_in_client(false);
    let mut bystander = (*idle_client.shown().app).clone();
    let old = (*bystander.machine).clone();
    let effects = bystander.machine_changed(&old, muted(&old), &mut next_id);
    assert!(op4(&effects).is_empty(), "{effects:?}");
    // Through the client, the mute button is a machine action and the owner's op 4 goes out.
    let mut client = client;
    let effects = untagged(client.apply(ClientEvent::Front(user(UserAction::ToggleSelfMute))));
    let frames = op4(&effects);
    assert_eq!(frames.len(), 1, "{effects:?}");
    assert_eq!(frames[0]["self_mute"], json!(true));
    // Leaving the call gives up the ownership.
    client.apply(ClientEvent::Front(user(UserAction::LeaveVoice)));
    assert_eq!(client.machine().voice.owner, None);
}

/// The microphone track's mutes among the effects, in order.
fn mic_mutes(effects: &[Effect]) -> Vec<bool> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Voice(flaxative_core::voice::VoiceCommand::SetMicrophoneMuted(muted)) => {
                Some(*muted)
            }
            _ => None,
        })
        .collect()
}

/// #1353 across accounts: the microphone test is the machine's (`MachineVoice::mic_test`),
/// so one started from another account's settings mutes the call owner's microphone track
/// (without an op 4: the others are not told), and its end gives the track back.
#[test]
fn a_mic_test_started_elsewhere_mutes_the_call_owner_s_track() {
    let client = logged_in_client(true);
    let mut owner = (*client.shown().app).clone();
    let old = (*owner.machine).clone();
    let mut testing = old.clone();
    testing.voice.mic_test = true;
    let testing = Arc::new(testing);
    let mut next_id = 1_000;
    let effects = owner.machine_changed(&old, Arc::clone(&testing), &mut next_id);
    assert_eq!(mic_mutes(&effects), vec![true], "{effects:?}");
    assert!(op4(&effects).is_empty(), "{effects:?}");
    let effects = owner.machine_changed(&testing, Arc::new(old), &mut next_id);
    assert_eq!(mic_mutes(&effects), vec![false], "{effects:?}");
    assert!(op4(&effects).is_empty(), "{effects:?}");
}

/// The presence frames (op 3) among the effects, as their `d`.
fn op3(effects: &[Effect]) -> Vec<Value> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::SendGateway(Envelope {
                op: Opcode::PresenceUpdate,
                d,
                ..
            }) => d.clone(),
            _ => None,
        })
        .collect()
}

#[test]
fn idle_change_updates_every_accounts_presence() {
    let mut client = logged_in_client(false);
    let effects = untagged(client.apply(ClientEvent::Machine(idle(15 * 60))));
    let frames = op3(&effects);
    assert_eq!(frames.len(), 1, "{effects:?}");
    assert_eq!(frames[0]["status"], json!("idle"));
    let effects = untagged(client.apply(ClientEvent::Machine(idle(0))));
    let frames = op3(&effects);
    assert_eq!(frames.len(), 1, "{effects:?}");
    assert_eq!(frames[0]["status"], json!("online"));
    // A game the machine stops seeing leaves the presence of an account that did not see the
    // scans at once (one account here; plan Task 26 adds several).
    let mut app = showing_a_game();
    let old = (*app.machine).clone();
    assert!(!old.games.running.is_empty());
    let mut stopped = old.clone();
    stopped.games.running.clear();
    let mut next_id = 1_000;
    let effects = app.machine_changed(&old, Arc::new(stopped.clone()), &mut next_id);
    let frames = op3(&effects);
    assert_eq!(frames.len(), 1, "{effects:?}");
    assert_eq!(frames[0]["activities"], json!([]));
    // Idle that the machine measured through another account: this one goes idle too, and
    // comes back. A while later: the settings' frame, the show and the clear are three op 3s
    // of the gateway's budget, and a fifth that only changes waits for the window (#1154).
    clock_at(&mut app, 40);
    let mut away = stopped.clone();
    away.idle_for = Duration::from_secs(15 * 60);
    let effects = app.machine_changed(&stopped, Arc::new(away.clone()), &mut next_id);
    let frames = op3(&effects);
    assert_eq!(frames.len(), 1, "{effects:?}");
    assert_eq!(frames[0]["status"], json!("idle"));
    let mut back = away.clone();
    back.idle_for = Duration::ZERO;
    let effects = app.machine_changed(&away, Arc::new(back), &mut next_id);
    let frames = op3(&effects);
    assert_eq!(frames.len(), 1, "{effects:?}");
    assert_eq!(frames[0]["status"], json!("online"));
}

/// The store's clock `seconds` after [`T0`].
fn clock_at(app: &mut App, seconds: i64) {
    app.notif_settings.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(T0 + seconds * 1000).expect("timestamp"),
    ));
}

/// Review of #1491: an account whose input has long been idle and that last spoke in its
/// call more than ten minutes ago, with no event of its own since, is idle by now. A machine
/// change that reaches it through `machine_changed` (here streaming privacy's detector) must
/// send that, in one frame, not the `online` of its last event (#1008, #1488).
#[test]
fn a_machine_change_sends_the_idle_that_time_made() {
    let client = logged_in_client(true);
    let mut app = (*client.shown().app).clone();
    clock_at(&mut app, 0);
    // A few words at T0, the input already idle for 20 min: speech keeps it online.
    for rms in [0.05, 0.05, 0.05, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0] {
        app.apply(CoreEvent::Audio(AudioEvent::LocalLevel {
            rms,
            gate_open: true,
            gate: None,
        }));
    }
    assert!(!app.voice.self_speaking(&app.machine.voice), "silent again");
    app.apply(idle(20 * 60));
    assert!(!app.presence.me.idle, "spoke just now");
    // Eleven minutes of silence and no event of its own; then another account's detector
    // sees a capture program.
    clock_at(&mut app, 11 * 60);
    let old = (*app.machine).clone();
    let mut streaming = old.clone();
    streaming.streamer.detected = !streaming.streamer.detected;
    let mut next_id = 1_000;
    let effects = app.machine_changed(&old, Arc::new(streaming), &mut next_id);
    let frames = op3(&effects);
    assert_eq!(frames.len(), 1, "{effects:?}");
    assert_eq!(frames[0]["status"], json!("idle"));
    assert_eq!(
        frames[0]["afk"],
        json!(true),
        "afk follows the default 600 s"
    );
}

/// One machine write that stops the shown game and reports the idle measured elsewhere:
/// one op 3 that says both.
#[test]
fn a_machine_change_of_game_and_idle_sends_one_frame() {
    let mut app = showing_a_game();
    let old = (*app.machine).clone();
    let mut changed = old.clone();
    changed.games.running.clear();
    changed.idle_for = Duration::from_secs(15 * 60);
    let mut next_id = 1_000;
    let effects = app.machine_changed(&old, Arc::new(changed), &mut next_id);
    let frames = op3(&effects);
    assert_eq!(frames.len(), 1, "{effects:?}");
    assert_eq!(frames[0]["activities"], json!([]));
    assert_eq!(frames[0]["status"], json!("idle"));
}

/// A store on its own, logged in on a server with presence activities, detecting games and
/// showing "Example Quest".
fn showing_a_game() -> App {
    let mut app = App::new(config());
    app.apply(loaded());
    app.apply(user(UserAction::SubmitLogin {
        login: "charlie@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN_ACTIVITIES).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.notif_settings.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(T0).expect("timestamp"),
    ));
    app.apply(gateway("READY", payload(READY_ACTIVITIES)));
    assert!(app.session.presence_activities);
    app.apply(user(UserAction::Games(GamesAction::Set(
        GamesSettingChange::Detect(true),
    ))));
    let at = u64::try_from(T0).expect("after 1970");
    // One scan is enough (#1549).
    let effects = app.apply(scan(at));
    assert_eq!(op3(&effects).len(), 1, "the game shows: {effects:?}");
    app
}

fn gateway_connects(effects: &[Effect]) -> Vec<bool> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::ConnectGateway { e2ee_capable, .. } => Some(*e2ee_capable),
            _ => None,
        })
        .collect()
}

#[test]
fn e2ee_change_reconnects_the_logged_in_account() {
    // Through the client: the switch is a machine action; the account identifies again.
    let mut client = logged_in_client(false);
    let effects = untagged(
        client.apply(ClientEvent::Front(user(UserAction::SetVoiceSetting(
            VoiceSettingChange::ExperimentalE2ee(true),
        )))),
    );
    assert_eq!(gateway_connects(&effects), vec![true], "{effects:?}");
    // An account that did not make the change hears of it through `machine_changed`.
    let client = logged_in_client(false);
    let mut account = (*client.shown().app).clone();
    let old = (*account.machine).clone();
    let mut new = old.clone();
    new.voice.settings.experimental_e2ee = true;
    let mut next_id = 1_000;
    let effects = account.machine_changed(&old, Arc::new(new.clone()), &mut next_id);
    assert_eq!(gateway_connects(&effects), vec![true], "{effects:?}");
    // The same machine again changes nothing.
    let effects = account.machine_changed(&new, Arc::new(new.clone()), &mut next_id);
    assert!(gateway_connects(&effects).is_empty(), "{effects:?}");
    // A logged-out account has no gateway to identify on.
    let mut logged_out = App::new(config());
    let old = (*logged_out.machine).clone();
    let mut new = old.clone();
    new.voice.settings.experimental_e2ee = true;
    let effects = logged_out.machine_changed(&old, Arc::new(new), &mut next_id);
    assert!(gateway_connects(&effects).is_empty(), "{effects:?}");
}

fn closes(effects: &[Effect]) -> Vec<PlayerId> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Media(MediaCommand::Close(id)) => Some(*id),
            _ => None,
        })
        .collect()
}

#[test]
fn leaving_the_front_closes_that_accounts_players() {
    let mut client = logged_in_client(false);
    let mut opened = Vec::new();
    for event in open_text_and_play() {
        for (_, effect) in client.apply(ClientEvent::Front(event)) {
            if let Effect::Media(MediaCommand::Open { id, .. }) = effect {
                opened.push(id);
            }
        }
    }
    assert_eq!(opened.len(), 1, "the song plays");
    let mut account = (*client.shown().app).clone();
    let old = (*account.machine).clone();
    assert_eq!(old.front, Some(AccountKey::FIRST));
    // Something else than the front changes: the players stay.
    let mut next_id = 1_000;
    let mut wider = old.clone();
    wider.ui.sidebar_width = 300;
    let effects = account.machine_changed(&old, Arc::new(wider.clone()), &mut next_id);
    assert!(closes(&effects).is_empty(), "{effects:?}");
    // Another account comes to the front: this one's players close.
    let mut elsewhere = wider.clone();
    elsewhere.front = AccountKey::from_stored(2);
    let effects = account.machine_changed(&wider, Arc::new(elsewhere.clone()), &mut next_id);
    assert_eq!(closes(&effects), opened, "{effects:?}");
    // Coming back opens nothing by itself, and closes nothing more.
    let effects = account.machine_changed(&elsewhere, Arc::new(wider), &mut next_id);
    assert!(closes(&effects).is_empty(), "{effects:?}");
}

/// The corpus's sign-ins do sign in, so the equivalence tests compare signed-in stores: the
/// authenticator login, the registration, the resume and the rejection reach what they name.
#[test]
fn the_corpus_reaches_what_it_names() {
    let signed_in = |events: Vec<CoreEvent>| {
        let mut app = App::new(config());
        app.apply(loaded());
        for event in events {
            app.apply(event);
        }
        app
    };
    let app = signed_in(totp_login());
    assert!(app.session.user().is_some(), "{:?}", app.session.auth);
    let app = signed_in(registration());
    assert!(app.session.user().is_some(), "{:?}", app.session.auth);
    let mut events = login();
    events.extend(resume());
    let mut app = signed_in(events);
    assert!(
        matches!(
            app.session.gateway,
            flaxative_core::GatewayState::Ready { .. }
        ),
        "{:?}",
        app.session.gateway
    );
    app.apply(gateway("MESSAGE_CREATE", payload(MESSAGE_CREATE)));
    let effects = app.apply(notification_click());
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Window(_))),
        "the click raises the window: {effects:?}"
    );
    assert_eq!(app.ui.selected_channel, Some(TEXT));
    app.apply(CoreEvent::GatewayState(
        flaxative_core::GatewayState::AuthFailed,
    ));
    assert!(app.session.user().is_none());
}
