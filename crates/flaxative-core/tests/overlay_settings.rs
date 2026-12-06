//! The overlay's ports (Overlay plan, Task 3; spec §5.1, §6.4, §9): its settings, stored as
//! the `[overlay]` table and read value by value; the actions, events and command; the
//! "Toggle voice overlay" shortcut; `app.machine.overlay`'s state and its reducers. Driven through
//! `App::apply` with the scrubbed fixtures in `fixtures/`.

use flaxative_core::MachineSettings;
use flaxative_core::overlay::{
    CaptureExclusion, OFFSET_MAX, OPACITY_DEFAULT, OPACITY_MAX, OPACITY_MIN, OverlayAction,
    OverlayAvailability, OverlayBackend, OverlayCommand, OverlayCorner, OverlayEvent, OverlayList,
    OverlayOutput, OverlaySettingChange, OverlaySettingKey, OverlaySettings, OverlaySize, ShowWhen,
    Unavailable,
};
use flaxative_core::persist::PersistResult;
use flaxative_core::shell::keybinds::ShortcutKind;
use flaxative_core::shell::{KeyCombo, ShellEvent, ShortcutAction, ShortcutEvent};
use flaxative_core::voice::{StoredValue, VoiceConnection, VoiceEvent};
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, Effect, LocalSettings, PersistOp, UserAction,
};
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    app.apply(CoreEvent::Gateway(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn overlay(app: &mut App, action: OverlayAction) -> Vec<Effect> {
    user(app, UserAction::Overlay(action))
}

fn set(app: &mut App, change: OverlaySettingChange) -> Vec<Effect> {
    overlay(app, OverlayAction::Set(change))
}

fn shortcut(app: &mut App, action: ShortcutAction, pressed: bool) -> Vec<Effect> {
    app.apply(CoreEvent::Shell(ShellEvent::Shortcut(ShortcutEvent {
        action,
        pressed,
    })))
}

/// The settings the store holds.
fn settings(app: &App) -> &OverlaySettings {
    &app.machine
        .settings
        .as_ref()
        .expect("settings loaded")
        .overlay
}

/// A store with the settings loaded and nobody logged in.
fn loaded() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    app
}

/// Logged in with the fixtures.
fn logged_in() -> App {
    let mut app = loaded();
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "charlie@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    dispatch(&mut app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

/// Joins "Hangout" through the voice reducers, up to the room's `Connected`.
fn join(app: &mut App) {
    user(
        app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    dispatch(
        app,
        "VOICE_STATE_UPDATE",
        json!({
            "guild_id": FORKED.0.to_string(),
            "channel_id": HANGOUT.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": MINE,
            "mute": false,
            "deaf": false,
            "self_mute": false,
            "self_deaf": false,
            "self_video": false,
            "self_stream": false,
        }),
    );
    dispatch(app, "VOICE_SERVER_UPDATE", payload(VOICE_SERVER_UPDATE));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
}

fn saved_settings(effects: &[Effect]) -> Vec<MachineSettings> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Persist(PersistOp::SaveMachineSettings(settings)) => {
                Some(settings.as_ref().clone())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn defaults_are_the_specs() {
    // Spec §5.1, with the recommended answers of §18 (Q1-Q7).
    let defaults = OverlaySettings::default();
    assert_eq!(
        defaults,
        OverlaySettings {
            enabled: false,
            corner: OverlayCorner::TopLeft,
            size: OverlaySize::Medium,
            opacity: 85,
            list: OverlayList::Everyone,
            show_when: ShowWhen::Unfocused,
            show_self: true,
            media_marks: true,
            join_leave_notes: true,
            in_captures: false,
            output: None,
            offset_x: 0,
            offset_y: 0,
        }
    );
    assert_eq!(OPACITY_DEFAULT, 85);
    assert_eq!((OPACITY_MIN, OPACITY_MAX), (30, 100));
    assert!((OverlaySize::Small.scale() - 0.85).abs() < f32::EPSILON);
    assert!((OverlaySize::Medium.scale() - 1.0).abs() < f32::EPSILON);
    assert!((OverlaySize::Large.scale() - 1.25).abs() < f32::EPSILON);
    // A fresh profile carries them, and the store before any event knows nothing of a
    // back end yet.
    let settings = LocalSettings::new(Uuid::nil(), String::new());
    assert_eq!(*settings.overlay, defaults);
    let app = loaded();
    assert_eq!(*settings_of(&app), defaults);
    assert!(!app.machine.overlay.hidden);
    assert_eq!(
        app.machine.overlay.availability,
        OverlayAvailability::Unknown
    );
    assert!(app.machine.overlay.outputs.is_empty());
}

fn settings_of(app: &App) -> &OverlaySettings {
    settings(app)
}

#[test]
fn stored_keys_round_trip() {
    // The `[overlay]` table's names, in the order of the settings file (append-only).
    let names: Vec<&str> = OverlaySettingKey::ALL
        .into_iter()
        .map(OverlaySettingKey::as_str)
        .collect();
    assert_eq!(
        names,
        [
            "enabled",
            "corner",
            "size",
            "opacity",
            "list",
            "show_when",
            "show_self",
            "media_marks",
            "join_leave_notes",
            "in_captures",
            "output",
            "offset_x",
            "offset_y",
        ]
    );
    for key in OverlaySettingKey::ALL {
        assert_eq!(OverlaySettingKey::parse(key.as_str()), Some(key));
    }
    assert_eq!(OverlaySettingKey::parse("game_focused"), None);

    // Every value of every enum survives the file.
    for corner in OverlayCorner::ALL {
        assert_eq!(OverlayCorner::parse(corner.as_str()), Some(corner));
    }
    for size in OverlaySize::ALL {
        assert_eq!(OverlaySize::parse(size.as_str()), Some(size));
    }
    for list in OverlayList::ALL {
        assert_eq!(OverlayList::parse(list.as_str()), Some(list));
    }
    for when in ShowWhen::ALL {
        assert_eq!(ShowWhen::parse(when.as_str()), Some(when));
    }

    let changed = OverlaySettings {
        enabled: true,
        corner: OverlayCorner::BottomRight,
        size: OverlaySize::Large,
        opacity: 42,
        list: OverlayList::SpeakingOnly,
        show_when: ShowWhen::Always,
        show_self: false,
        media_marks: false,
        join_leave_notes: false,
        in_captures: true,
        output: Some("DP-1".to_owned()),
        offset_x: 300,
        offset_y: 45,
    };
    let stored = changed.stored();
    let stored_names: Vec<&str> = stored.iter().map(|(name, _)| *name).collect();
    assert_eq!(stored_names, names, "one entry per key, in order");
    assert_eq!(
        stored,
        vec![
            ("enabled", StoredValue::Bool(true)),
            ("corner", StoredValue::Text("bottom_right".to_owned())),
            ("size", StoredValue::Text("large".to_owned())),
            ("opacity", StoredValue::Int(42)),
            ("list", StoredValue::Text("speaking_only".to_owned())),
            ("show_when", StoredValue::Text("always".to_owned())),
            ("show_self", StoredValue::Bool(false)),
            ("media_marks", StoredValue::Bool(false)),
            ("join_leave_notes", StoredValue::Bool(false)),
            ("in_captures", StoredValue::Bool(true)),
            ("output", StoredValue::Text("DP-1".to_owned())),
            ("offset_x", StoredValue::Int(300)),
            ("offset_y", StoredValue::Int(45)),
        ]
    );
    let mut from_file = OverlaySettings::default();
    from_file.apply_stored(stored);
    assert_eq!(from_file, changed);

    // "Automatic" is stored as an empty name and read back as `None`.
    let defaults = OverlaySettings::default();
    assert!(
        defaults
            .stored()
            .contains(&("output", StoredValue::Text(String::new())))
    );
    let mut back = changed.clone();
    back.apply_stored(defaults.stored());
    assert_eq!(back, defaults);

    // Each change sets what it names, and says which key it is.
    let changes = [
        OverlaySettingChange::Enabled(true),
        OverlaySettingChange::Corner(OverlayCorner::BottomRight),
        OverlaySettingChange::Size(OverlaySize::Large),
        OverlaySettingChange::Opacity(42),
        OverlaySettingChange::List(OverlayList::SpeakingOnly),
        OverlaySettingChange::ShowWhen(ShowWhen::Always),
        OverlaySettingChange::ShowSelf(false),
        OverlaySettingChange::MediaMarks(false),
        OverlaySettingChange::JoinLeaveNotes(false),
        OverlaySettingChange::InCaptures(true),
        OverlaySettingChange::Output(Some("DP-1".to_owned())),
        OverlaySettingChange::OffsetX(300),
        OverlaySettingChange::OffsetY(45),
    ];
    let keys: Vec<OverlaySettingKey> = changes.iter().map(OverlaySettingChange::key).collect();
    assert_eq!(keys, OverlaySettingKey::ALL);
    let mut applied = OverlaySettings::default();
    for change in changes {
        applied.apply(change);
    }
    assert_eq!(applied, changed);

    // Through the store: a change is written at once, in the `[overlay]` table's carrier.
    let mut app = loaded();
    let effects = set(
        &mut app,
        OverlaySettingChange::Corner(OverlayCorner::TopRight),
    );
    assert_eq!(settings_of(&app).corner, OverlayCorner::TopRight);
    let saved = saved_settings(&effects);
    assert_eq!(saved.len(), 1, "{effects:#?}");
    assert_eq!(saved[0].overlay.corner, OverlayCorner::TopRight);
    // The same value again writes nothing.
    let effects = set(
        &mut app,
        OverlaySettingChange::Corner(OverlayCorner::TopRight),
    );
    assert!(saved_settings(&effects).is_empty(), "{effects:#?}");
    // A change before the startup load is not written (the file is about to be read).
    let mut early = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let effects = early.apply(CoreEvent::User(UserAction::Overlay(OverlayAction::Set(
        OverlaySettingChange::Enabled(true),
    ))));
    assert!(saved_settings(&effects).is_empty(), "{effects:#?}");
}

#[test]
fn old_file_loads_defaults() {
    // A file from before the overlay has no `[overlay]` table at all.
    let mut settings = OverlaySettings::default();
    settings.apply_stored(Vec::<(&str, StoredValue)>::new());
    assert_eq!(settings, OverlaySettings::default());

    // A newer version's names are skipped; a value of the wrong type leaves that one
    // setting as it was, never the others.
    let mut settings = OverlaySettings::default();
    settings.apply_stored([
        ("game_focused_only", StoredValue::Bool(true)),
        ("enabled", StoredValue::Text("yes".to_owned())),
        ("show_self", StoredValue::Int(0)),
        ("opacity", StoredValue::Bool(true)),
        ("output", StoredValue::Bool(false)),
        ("in_captures", StoredValue::Bool(true)),
    ]);
    assert_eq!(
        settings,
        OverlaySettings {
            in_captures: true,
            ..OverlaySettings::default()
        }
    );

    // Through the startup load: the store takes them as they are.
    let mut file = LocalSettings::new(Uuid::nil(), "token".to_owned());
    file.overlay.enabled = true;
    file.overlay.corner = OverlayCorner::BottomLeft;
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: file,
        cached_ready: None,
    }));
    assert!(settings_of(&app).enabled);
    assert_eq!(settings_of(&app).corner, OverlayCorner::BottomLeft);
}

#[test]
fn opacity_is_clamped_on_load() {
    for (stored, expected) in [
        (-5, OPACITY_MIN),
        (0, OPACITY_MIN),
        (29, OPACITY_MIN),
        (30, 30),
        (64, 64),
        (100, 100),
        (101, OPACITY_MAX),
        (i64::MAX, OPACITY_MAX),
        (i64::MIN, OPACITY_MIN),
    ] {
        let mut settings = OverlaySettings::default();
        settings.apply_stored([("opacity", StoredValue::Int(stored))]);
        assert_eq!(settings.opacity, expected, "{stored}");
    }
    // A change outside the range is brought into it too.
    let mut settings = OverlaySettings::default();
    settings.apply(OverlaySettingChange::Opacity(5));
    assert_eq!(settings.opacity, OPACITY_MIN);
    settings.apply(OverlaySettingChange::Opacity(250));
    assert_eq!(settings.opacity, OPACITY_MAX);

    // The startup load clamps a value the carrier holds out of range.
    let mut file = LocalSettings::new(Uuid::nil(), "token".to_owned());
    file.overlay.opacity = 7;
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: file,
        cached_ready: None,
    }));
    assert_eq!(settings_of(&app).opacity, OPACITY_MIN);
}

/// #1059: the offsets stay on the slider, `0..=OFFSET_MAX`, from the file and from a change.
#[test]
fn offsets_are_clamped() {
    for (stored, expected) in [
        (-5, 0),
        (0, 0),
        (250, 250),
        (i64::from(OFFSET_MAX), OFFSET_MAX),
        (i64::from(OFFSET_MAX) + 1, OFFSET_MAX),
        (i64::MAX, OFFSET_MAX),
    ] {
        let mut settings = OverlaySettings::default();
        settings.apply_stored([
            ("offset_x", StoredValue::Int(stored)),
            ("offset_y", StoredValue::Int(stored)),
        ]);
        assert_eq!(
            (settings.offset_x, settings.offset_y),
            (expected, expected),
            "{stored}"
        );
    }
    // A value of the wrong type keeps the setting.
    let mut settings = OverlaySettings {
        offset_x: 40,
        ..OverlaySettings::default()
    };
    settings.apply_stored([("offset_x", StoredValue::Text("far".to_owned()))]);
    assert_eq!(settings.offset_x, 40);
    settings.apply(OverlaySettingChange::OffsetY(u16::MAX));
    assert_eq!(settings.offset_y, OFFSET_MAX);
}

#[test]
fn unknown_enum_value_loads_default() {
    let mut settings = OverlaySettings {
        corner: OverlayCorner::BottomRight,
        size: OverlaySize::Small,
        list: OverlayList::SpeakingOnly,
        show_when: ShowWhen::Always,
        ..OverlaySettings::default()
    };
    // A value this version does not know (a newer version's `game_focused`, a typo) keeps
    // the setting as it was: here, over a fresh profile, the default.
    let mut fresh = OverlaySettings::default();
    let unknown = [
        ("corner", StoredValue::Text("center".to_owned())),
        ("size", StoredValue::Text("huge".to_owned())),
        ("list", StoredValue::Text("friends_only".to_owned())),
        ("show_when", StoredValue::Text("game_focused".to_owned())),
    ];
    fresh.apply_stored(unknown.clone());
    assert_eq!(fresh, OverlaySettings::default());
    settings.apply_stored(unknown);
    assert_eq!(settings.corner, OverlayCorner::BottomRight);
    assert_eq!(settings.size, OverlaySize::Small);
    assert_eq!(settings.list, OverlayList::SpeakingOnly);
    assert_eq!(settings.show_when, ShowWhen::Always);
    // The names are matched exactly.
    assert_eq!(OverlayCorner::parse("TopLeft"), None);
    assert_eq!(
        OverlayCorner::parse("top_left"),
        Some(OverlayCorner::TopLeft)
    );
}

#[test]
fn toggle_hidden_does_nothing_while_disabled() {
    let mut app = logged_in();
    join(&mut app);
    assert!(!settings(&app).enabled);
    let effects = overlay(&mut app, OverlayAction::ToggleHidden);
    assert!(!app.machine.overlay.hidden);
    assert!(saved_settings(&effects).is_empty(), "never stored");

    set(&mut app, OverlaySettingChange::Enabled(true));
    let effects = overlay(&mut app, OverlayAction::ToggleHidden);
    assert!(app.machine.overlay.hidden);
    assert!(
        saved_settings(&effects).is_empty(),
        "`hidden` is not stored"
    );
    overlay(&mut app, OverlayAction::ToggleHidden);
    assert!(!app.machine.overlay.hidden);
    overlay(&mut app, OverlayAction::ToggleHidden);
    assert!(app.machine.overlay.hidden);

    // Switched off, the shortcut no longer changes it.
    set(&mut app, OverlaySettingChange::Enabled(false));
    let hidden = app.machine.overlay.hidden;
    overlay(&mut app, OverlayAction::ToggleHidden);
    assert_eq!(app.machine.overlay.hidden, hidden);
}

#[test]
fn hidden_resets_on_join() {
    let mut app = logged_in();
    set(&mut app, OverlaySettingChange::Enabled(true));
    // Hidden outside a call: the next call shows it again.
    overlay(&mut app, OverlayAction::ToggleHidden);
    assert!(app.machine.overlay.hidden);
    join(&mut app);
    assert!(!app.machine.overlay.hidden, "joining a call resets it");

    // Hidden during the call: a reconnection is not a new call.
    overlay(&mut app, OverlayAction::ToggleHidden);
    assert!(app.machine.overlay.hidden);
    app.apply(CoreEvent::Voice(VoiceEvent::Reconnecting));
    app.apply(CoreEvent::Voice(VoiceEvent::Reconnected));
    assert!(matches!(
        app.voice.connection,
        VoiceConnection::Connected { .. }
    ));
    assert!(app.machine.overlay.hidden, "the same call goes on");

    // Leaving and joining again is.
    user(&mut app, UserAction::LeaveVoice);
    assert!(app.machine.overlay.hidden, "leaving alone changes nothing");
    join(&mut app);
    assert!(!app.machine.overlay.hidden);
}

#[test]
fn shortcut_is_last_in_all_and_has_its_id() {
    let all = ShortcutAction::ALL;
    // Appended: the actions before it keep their places (Shell §8.1, plan Global
    // Constraints); game activity's "Stream the game I'm playing" came after it.
    assert_eq!(all.len(), 13);
    assert_eq!(all[10], ShortcutAction::VoiceToggleCamera);
    assert_eq!(all[11], ShortcutAction::ToggleOverlay);
    let action = ShortcutAction::ToggleOverlay;
    assert_eq!(action.id(), "overlay_toggle");
    assert_eq!(ShortcutAction::from_id("overlay_toggle"), Some(action));
    assert_eq!(action.label(), "Toggle voice overlay");
    assert_eq!(action.kind(), ShortcutKind::Press);
    assert!(action.global_capable());
    // Ctrl+Shift+O, global (spec §18 Q9), next to Ctrl+Shift+M and D.
    assert_eq!(
        action.default_combos(),
        vec![KeyCombo {
            key: "o".to_owned(),
            ctrl: true,
            shift: true,
            global: true,
            ..KeyCombo::default()
        }]
    );
}

#[test]
fn toggle_shortcut_reduces_to_toggle_hidden() {
    let mut app = logged_in();
    join(&mut app);
    // Disabled: the press does nothing.
    shortcut(&mut app, ShortcutAction::ToggleOverlay, true);
    assert!(!app.machine.overlay.hidden);

    set(&mut app, OverlaySettingChange::Enabled(true));
    shortcut(&mut app, ShortcutAction::ToggleOverlay, true);
    assert!(app.machine.overlay.hidden);
    // A press action: the release does nothing.
    shortcut(&mut app, ShortcutAction::ToggleOverlay, false);
    assert!(app.machine.overlay.hidden);
    shortcut(&mut app, ShortcutAction::ToggleOverlay, true);
    assert!(!app.machine.overlay.hidden);
}

#[test]
fn availability_event_is_stored() {
    let mut app = loaded();
    let ready = OverlayAvailability::Ready {
        backend: OverlayBackend::LayerShell,
        experimental: false,
        exclusion: CaptureExclusion::NotSupported,
    };
    let effects = app.apply(CoreEvent::Overlay(OverlayEvent::Availability(
        ready.clone(),
    )));
    assert_eq!(app.machine.overlay.availability, ready);
    assert!(saved_settings(&effects).is_empty(), "not stored");

    let unavailable = OverlayAvailability::Unavailable(Unavailable::Gnome);
    app.apply(CoreEvent::Overlay(OverlayEvent::Availability(
        unavailable.clone(),
    )));
    assert_eq!(app.machine.overlay.availability, unavailable);
    let failed = OverlayAvailability::Failed("the compositor went away".to_owned());
    app.apply(CoreEvent::Overlay(OverlayEvent::Availability(
        failed.clone(),
    )));
    assert_eq!(app.machine.overlay.availability, failed);
    assert!(!app.machine.overlay.availability.is_ready());
    let x11 = OverlayAvailability::Ready {
        backend: OverlayBackend::X11,
        experimental: true,
        exclusion: CaptureExclusion::NotSupported,
    };
    app.apply(CoreEvent::Overlay(OverlayEvent::Availability(x11.clone())));
    assert!(app.machine.overlay.availability.is_ready());

    // The outputs the back end reported, for the "Display" list.
    let outputs = vec![
        OverlayOutput {
            name: "DP-1".to_owned(),
            x: 0,
            y: 0,
            width: 2560,
            height: 1440,
        },
        OverlayOutput {
            name: "HDMI-A-1".to_owned(),
            x: 2560,
            y: 0,
            width: 1920,
            height: 1080,
        },
    ];
    app.apply(CoreEvent::Overlay(OverlayEvent::Outputs(outputs.clone())));
    assert_eq!(app.machine.overlay.outputs, outputs);
    // Neither the availability nor the outputs need a logged-in user, and the outputs
    // replace the last list.
    app.apply(CoreEvent::Overlay(OverlayEvent::Outputs(Vec::new())));
    assert!(app.machine.overlay.outputs.is_empty());
    assert_eq!(app.machine.overlay.availability, x11);

    // The preview asks the runtime, enabled or not (spec §7: the preview shows whatever
    // the rows above say but "no back end").
    let effects = overlay(&mut app, OverlayAction::Preview);
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Overlay(OverlayCommand::Preview))),
        "{effects:#?}"
    );
    assert!(saved_settings(&effects).is_empty());
}

#[test]
fn every_unavailable_reason_has_a_sentence() {
    let mut sentences = std::collections::HashSet::new();
    for reason in Unavailable::ALL {
        let sentence = reason.sentence();
        assert!(!sentence.is_empty(), "{reason:?}");
        assert!(sentence.ends_with('.'), "{reason:?}: {sentence}");
        assert!(sentences.insert(sentence), "{reason:?} repeats a sentence");
    }
    // Spec §6.4's own words.
    assert_eq!(
        Unavailable::GamescopeSession.sentence(),
        "The overlay does not work in a gamescope session (Steam Deck Game Mode) yet."
    );
    assert_eq!(
        Unavailable::NoDisplay.sentence(),
        "This desktop offers no way to show a window above a game."
    );
    assert_eq!(
        Unavailable::Gnome.sentence(),
        "The overlay is not available on GNOME."
    );
    // The registry is append-only: the first five keep their places.
    assert_eq!(
        Unavailable::ALL[..5],
        [
            Unavailable::Forbidden,
            Unavailable::Off,
            Unavailable::GamescopeSession,
            Unavailable::Gnome,
            Unavailable::NoDisplay,
        ]
    );
    // Exhaustive: a new reason must be listed in `ALL`.
    for reason in Unavailable::ALL {
        match reason {
            Unavailable::Forbidden
            | Unavailable::Off
            | Unavailable::GamescopeSession
            | Unavailable::Gnome
            | Unavailable::NoDisplay => {}
        }
    }
    assert_eq!(Unavailable::ALL.len(), 5);
}
