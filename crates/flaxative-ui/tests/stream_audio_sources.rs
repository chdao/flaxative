//! The Linux "Audio sources" and "Audio settings" submenus of the stream settings menu
//! (Text chat plan, Task 53; audio spec §1, §3.3;
//! `fork:fluxer_app/src/features/voice/components/{AudioSourcePickerLinux.tsx,StreamSettingsMenuContent.tsx:1068-1170}`):
//! when they show, their label and groups, and what picking in them tells the store. The
//! store is driven through `App::apply` with the fixtures.

use flaxative_core::voice::LocalPublication;
use std::collections::BTreeMap;

use flaxative_core::voice::stream::AudioTargets;
use flaxative_core::voice::{
    AudioNode, AudioSourceMatch, CaptureCapabilities, CaptureEvent, CaptureSourceInfo,
    CaptureSources, LinuxAudioCaptureChange, ScreenShareAudioSourceMode, SourceChoice, SourceKind,
    TrackSource, VoiceEvent, VoiceSettingChange, WindowShareAudioMode,
};
use flaxative_core::{App, CoreEvent, Effect, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::screenshare::settings_menu::{
    AUDIO_SETTINGS, CAPTURE, ENTIRE_SYSTEM_AUDIO, EXCLUDE_FROM_SYSTEM, INCLUDE_APPS, NO_AUDIO,
    REFRESH_AUDIO_SOURCES,
};
use flaxative_ui::screens::main::screenshare::{self, Entry, MenuModel, MenuOrigin};
use flaxative_ui::screens::main::{self, Message};
use fluxer_proto::GatewayEvent;
use iced::Point;
use serde_json::Value;

mod common;
use common::{CHARLIE, GUILD, HANGOUT, app_with_history, user, voice_state, voice_update};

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

/// Shares `kind` (a screen or a window), through to the published video.
fn go_live(app: &mut App, kind: SourceKind) {
    capture(
        app,
        CaptureEvent::Sources(CaptureSources {
            sources: vec![CaptureSourceInfo {
                id: "source-1".to_owned(),
                kind,
                title: "Source 1".to_owned(),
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
        UserAction::StartScreenShare(SourceChoice::Source("source-1".to_owned())),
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
    assert!(app.voice.streams.outgoing.is_published());
}

fn node(props: &[(&str, &str)]) -> AudioNode {
    AudioNode(
        props
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect::<BTreeMap<_, _>>(),
    )
}

/// What the fake capture backend lists: two playback streams and the speakers.
fn nodes() -> Vec<AudioNode> {
    vec![
        node(&[
            ("media.class", "Stream/Output/Audio"),
            ("application.name", "Firefox"),
            ("application.process.id", "4242"),
            ("node.name", "Firefox"),
            ("object.serial", "101"),
        ]),
        node(&[
            ("media.class", "Stream/Output/Audio"),
            ("application.name", "mpv"),
            ("application.process.id", "4343"),
            ("node.name", "mpv"),
            ("object.serial", "102"),
        ]),
        node(&[
            ("media.class", "Audio/Sink"),
            ("node.name", "alsa_output.pci-0000_00_1f.3.analog-stereo"),
            ("node.description", "Speakers"),
            ("object.serial", "40"),
        ]),
    ]
}

fn listed(app: &mut App) {
    capture(app, CaptureEvent::AudioTargets(Some(nodes())));
}

fn app_source(name: &str) -> AudioSourceMatch {
    AudioSourceMatch::from_props([("application.name", name)])
}

/// What the store is told for `message`, through the main screen's update.
fn told(local: &mut Local, app: &App, message: screenshare::Message) -> Vec<UserAction> {
    main::update(local, Message::ScreenShare(message), app)
}

fn debug(actions: &[UserAction]) -> Vec<String> {
    actions.iter().map(|action| format!("{action:?}")).collect()
}

/// Applies what the store is told for `message`.
fn act(local: &mut Local, app: &mut App, message: screenshare::Message) {
    for action in told(local, app, message) {
        user(app, action);
    }
}

/// Opens the menu from `origin` and returns its model.
fn opened(local: &mut Local, app: &App, origin: MenuOrigin) -> MenuModel {
    told(
        local,
        app,
        screenshare::Message::OpenMenu {
            origin,
            anchor: Point::ORIGIN,
        },
    );
    screenshare::menu(app, &local.screenshare).expect("the menu is open")
}

/// The open menu's model.
fn model(local: &Local, app: &App) -> MenuModel {
    screenshare::menu(app, &local.screenshare).expect("the menu is open")
}

/// The submenu whose label starts with `prefix`.
fn submenu<'m>(menu: &'m MenuModel, prefix: &str) -> Option<(&'m str, &'m [Entry])> {
    menu.entries.iter().find_map(|entry| match entry {
        Entry::Submenu { label, entries } if label.starts_with(prefix) => {
            Some((label.as_str(), entries.as_slice()))
        }
        _ => None,
    })
}

fn audio_sources(menu: &MenuModel) -> Option<(&str, &[Entry])> {
    submenu(menu, "Audio sources: ")
}

/// The rows of a submenu, as text: `[x]`/`[ ]` for a checkbox, `(o)`/`( )` for a radio.
fn rows(entries: &[Entry]) -> Vec<String> {
    entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Label { text, .. } => Some(format!("# {text}")),
            Entry::Radio {
                label, selected, ..
            } => Some(format!("({}) {label}", if *selected { "o" } else { " " })),
            Entry::Toggle { label, checked, .. } => {
                Some(format!("[{}] {label}", if *checked { "x" } else { " " }))
            }
            Entry::Action { label, .. } => Some((*label).to_owned()),
            _ => None,
        })
        .collect()
}

/// The message of the row of `entries` that says `text`.
fn pick(entries: &[Entry], text: &str) -> screenshare::Message {
    entries
        .iter()
        .find_map(|entry| match entry {
            Entry::Radio {
                label, on_select, ..
            } if label == text => Some(on_select.clone()),
            Entry::Toggle {
                label, on_toggle, ..
            } if label == text => Some(on_toggle.clone()),
            Entry::Action {
                label, on_press, ..
            } if *label == text => Some(on_press.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no row {text:?} in {:?}", rows(entries)))
}

#[test]
fn audio_sources_submenu_only_for_screen_share_with_sound() {
    let mut app = in_call();
    listed(&mut app);
    let mut local = Local::default();

    // Not sharing yet: the full menu, both submenus right after the sound checkbox.
    let menu = opened(&mut local, &app, MenuOrigin::ControlBar);
    let labels = menu.labels();
    let at = labels
        .iter()
        .position(|label| label == "Capture desktop audio")
        .expect("the sound checkbox");
    assert_eq!(labels[at + 1], "Audio sources: Entire system");
    assert!(submenu(&menu, AUDIO_SETTINGS).is_some());

    // Sound off: neither.
    act(
        &mut local,
        &mut app,
        screenshare::Message::CaptureAudio(false),
    );
    let menu = model(&local, &app);
    assert!(audio_sources(&menu).is_none(), "{:?}", menu.labels());
    assert!(submenu(&menu, AUDIO_SETTINGS).is_none());
    act(
        &mut local,
        &mut app,
        screenshare::Message::CaptureAudio(true),
    );

    // A screen share: the compact live menu has them too.
    go_live(&mut app, SourceKind::Screen);
    told(&mut local, &app, screenshare::Message::CloseMenu);
    let menu = opened(&mut local, &app, MenuOrigin::Panel);
    let labels = menu.labels();
    let at = labels
        .iter()
        .position(|label| label == "Share stream audio")
        .expect("the sound checkbox");
    assert_eq!(labels[at + 1], "Audio sources: Entire system");
    assert!(submenu(&menu, AUDIO_SETTINGS).is_some());

    // A window share: its own "Audio sources", the window share setting; no switches.
    let mut app = in_call();
    listed(&mut app);
    go_live(&mut app, SourceKind::Window);
    let mut local = Local::default();
    let menu = opened(&mut local, &app, MenuOrigin::ControlBar);
    let (label, _) = audio_sources(&menu).expect("the window's submenu");
    assert_eq!(label, "Audio sources: Shared window");
    assert!(submenu(&menu, AUDIO_SETTINGS).is_none());
}

#[test]
fn window_share_audio_menu_is_its_own_setting() {
    let mut app = in_call();
    listed(&mut app);
    go_live(&mut app, SourceKind::Window);
    let mut local = Local::default();
    let menu = opened(&mut local, &app, MenuOrigin::ControlBar);
    let (_, entries) = audio_sources(&menu).expect("the window's submenu");
    let mut expected = [
        "# Capture".to_owned(),
        "(o) Shared window audio".to_owned(),
        "( ) Entire system audio".to_owned(),
        "# Include apps".to_owned(),
    ];
    let shown = rows(entries);
    assert_eq!(shown[..4], expected[..], "{shown:?}");
    assert_eq!(
        shown.last().map(String::as_str),
        Some("Refresh audio sources")
    );

    // "Entire system audio" here is for window shares only.
    act(&mut local, &mut app, pick(entries, "Entire system audio"));
    assert_eq!(
        app.machine.voice.settings.video.window_audio_mode,
        WindowShareAudioMode::System
    );
    assert_eq!(
        app.machine.voice.settings.video.audio_source_mode,
        ScreenShareAudioSourceMode::System
    );
    let menu = model(&local, &app);
    let (label, entries) = audio_sources(&menu).expect("the window's submenu");
    assert_eq!(label, "Audio sources: Entire system");
    expected[1] = "( ) Shared window audio".to_owned();
    expected[2] = "(o) Entire system audio".to_owned();
    assert_eq!(rows(entries)[..4], expected[..]);

    // An app picked for window shares leaves the screen setting alone.
    let first_app = rows(entries)
        .into_iter()
        .find_map(|row| row.strip_prefix("[ ] ").map(str::to_owned))
        .expect("an app to include");
    act(&mut local, &mut app, pick(entries, &first_app));
    let video = &app.machine.voice.settings.video;
    assert_eq!(video.window_audio_mode, WindowShareAudioMode::Specific);
    assert_eq!(video.window_audio_include_sources.len(), 1);
    assert!(video.audio_include_sources.is_empty());
    assert_eq!(video.audio_source_mode, ScreenShareAudioSourceMode::System);

    // Back to the shared window.
    let menu = model(&local, &app);
    let (_, entries) = audio_sources(&menu).expect("the window's submenu");
    act(&mut local, &mut app, pick(entries, "Shared window audio"));
    assert_eq!(
        app.machine.voice.settings.video.window_audio_mode,
        WindowShareAudioMode::SharedWindow
    );

    // Without a sound server to list (Windows): the two radios only.
    capture(&mut app, CaptureEvent::AudioTargets(None));
    let menu = model(&local, &app);
    let (_, entries) = audio_sources(&menu).expect("shown on Windows too");
    assert_eq!(
        rows(entries),
        [
            "# Capture",
            "(o) Shared window audio",
            "( ) Entire system audio"
        ]
    );
}

#[test]
fn audio_sources_hidden_without_pipewire() {
    let mut app = in_call();
    let mut local = Local::default();
    // Not answered yet: shown, empty, as the original while it loads.
    assert_eq!(app.voice.streams.audio_targets, AudioTargets::NotAsked);
    let menu = opened(&mut local, &app, MenuOrigin::ControlBar);
    let (_, entries) = audio_sources(&menu).expect("shown while not answered");
    assert_eq!(
        rows(entries),
        [
            "# Capture",
            "(o) Entire system audio",
            "( ) None",
            "Refresh audio sources"
        ]
    );

    // The backend has no PipeWire: both submenus go.
    capture(&mut app, CaptureEvent::AudioTargets(None));
    assert_eq!(app.voice.streams.audio_targets, AudioTargets::Unavailable);
    let menu = model(&local, &app);
    assert!(audio_sources(&menu).is_none(), "{:?}", menu.labels());
    assert!(submenu(&menu, AUDIO_SETTINGS).is_none());
}

#[test]
fn summary_in_the_submenu_label() {
    let mut app = in_call();
    listed(&mut app);
    let mut local = Local::default();
    let label = |local: &Local, app: &App| {
        audio_sources(&model(local, app))
            .expect("the submenu")
            .0
            .to_owned()
    };
    opened(&mut local, &app, MenuOrigin::ControlBar);
    assert_eq!(label(&local, &app), "Audio sources: Entire system");

    let set = |app: &mut App, change| user(app, UserAction::SetVoiceSetting(change));
    set(
        &mut app,
        VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::None),
    );
    assert_eq!(label(&local, &app), "Audio sources: No audio");

    set(
        &mut app,
        VoiceSettingChange::AudioSourceMode(ScreenShareAudioSourceMode::Specific),
    );
    set(
        &mut app,
        VoiceSettingChange::AudioIncludeSources(vec![app_source("Firefox")]),
    );
    assert_eq!(label(&local, &app), "Audio sources: Firefox");

    set(
        &mut app,
        VoiceSettingChange::AudioIncludeSources(vec![app_source("Firefox"), app_source("mpv")]),
    );
    assert_eq!(label(&local, &app), "Audio sources: 2 apps");
}

#[test]
fn include_and_exclude_groups_follow_the_mode() {
    let mut app = in_call();
    listed(&mut app);
    let mut local = Local::default();
    let menu = opened(&mut local, &app, MenuOrigin::ControlBar);
    let (_, entries) = audio_sources(&menu).expect("the submenu");

    // System mode: both groups; the sink is not offered without "Device selection".
    assert_eq!(
        rows(entries),
        [
            "# Capture",
            "(o) Entire system audio",
            "( ) None",
            "# Include apps",
            "[ ] Firefox",
            "[ ] mpv",
            "# Exclude from system",
            "[ ] Firefox",
            "[ ] mpv",
            "Refresh audio sources",
        ]
    );
    assert_eq!(
        (
            CAPTURE,
            ENTIRE_SYSTEM_AUDIO,
            NO_AUDIO,
            INCLUDE_APPS,
            EXCLUDE_FROM_SYSTEM,
            REFRESH_AUDIO_SOURCES
        ),
        (
            "Capture",
            "Entire system audio",
            "None",
            "Include apps",
            "Exclude from system",
            "Refresh audio sources"
        )
    );

    // Excluding mpv changes only the exclude list, and leaves the menu open.
    let exclude_mpv = entries
        .iter()
        .rev()
        .find_map(|entry| match entry {
            Entry::Toggle {
                label, on_toggle, ..
            } if label == "mpv" => Some(on_toggle.clone()),
            _ => None,
        })
        .expect("the exclude row of mpv");
    let actions = told(&mut local, &app, exclude_mpv);
    assert_eq!(
        debug(&actions),
        debug(&[UserAction::SetVoiceSetting(
            VoiceSettingChange::AudioExcludeSources(vec![app_source("mpv")])
        )])
    );
    for action in actions {
        user(&mut app, action);
    }
    assert!(local.screenshare.menu.is_some());

    // Including Firefox switches to "specific": no exclude group, Firefox checked.
    let actions = told(&mut local, &app, pick(entries, "Firefox"));
    assert_eq!(
        debug(&actions),
        debug(&[
            UserAction::SetVoiceSetting(VoiceSettingChange::AudioSourceMode(
                ScreenShareAudioSourceMode::Specific
            )),
            UserAction::SetVoiceSetting(VoiceSettingChange::AudioIncludeSources(vec![app_source(
                "Firefox"
            )])),
        ])
    );
    for action in actions {
        user(&mut app, action);
    }
    let menu = model(&local, &app);
    let (label, entries) = audio_sources(&menu).expect("the submenu");
    assert_eq!(label, "Audio sources: Firefox");
    assert_eq!(
        rows(entries),
        [
            "# Capture",
            "( ) Entire system audio",
            "( ) None",
            "# Include apps",
            "[x] Firefox",
            "[ ] mpv",
            "Refresh audio sources",
        ]
    );

    // "None" and "Entire system audio" set the mode and empty the include list.
    act(&mut local, &mut app, pick(entries, NO_AUDIO));
    assert_eq!(
        app.machine.voice.settings.video.audio_source_mode,
        ScreenShareAudioSourceMode::None
    );
    assert!(
        app.machine
            .voice
            .settings
            .video
            .audio_include_sources
            .is_empty()
    );
    let menu = model(&local, &app);
    let (_, entries) = audio_sources(&menu).expect("the submenu");
    assert!(rows(entries).contains(&"(o) None".to_owned()));
    act(&mut local, &mut app, pick(entries, ENTIRE_SYSTEM_AUDIO));
    assert_eq!(
        app.machine.voice.settings.video.audio_source_mode,
        ScreenShareAudioSourceMode::System
    );

    // A chosen source that stopped playing stays, so it can be unchecked.
    capture(
        &mut app,
        CaptureEvent::AudioTargets(Some(nodes()[..1].to_vec())),
    );
    let menu = model(&local, &app);
    let (_, entries) = audio_sources(&menu).expect("the submenu");
    assert!(rows(entries).contains(&"[x] mpv".to_owned()));
}

#[test]
fn refresh_keeps_the_menu_open_and_asks_the_store() {
    let mut app = in_call();
    let mut local = Local::default();

    // Opening the menu asks for the sources.
    let actions = told(
        &mut local,
        &app,
        screenshare::Message::OpenMenu {
            origin: MenuOrigin::ControlBar,
            anchor: Point::ORIGIN,
        },
    );
    assert_eq!(debug(&actions), ["RefreshAudioSources"]);
    for action in actions {
        let effects = app.apply(CoreEvent::User(action));
        assert!(
            effects
                .iter()
                .any(|effect| format!("{effect:?}").contains("ListAudioTargets")),
            "{effects:?}"
        );
    }
    assert_eq!(app.voice.streams.audio_targets, AudioTargets::Loading);
    listed(&mut app);

    // "Refresh audio sources" asks again and leaves the menu open.
    let menu = model(&local, &app);
    let (_, entries) = audio_sources(&menu).expect("the submenu");
    let refresh = pick(entries, REFRESH_AUDIO_SOURCES);
    let actions = told(&mut local, &app, refresh);
    assert_eq!(debug(&actions), ["RefreshAudioSources"]);
    assert!(local.screenshare.menu.is_some());
    let effects = app.apply(CoreEvent::User(UserAction::RefreshAudioSources));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Capture(flaxative_core::voice::CaptureCommand::ListAudioTargets)
        )),
        "{effects:?}"
    );
}

#[test]
fn audio_settings_checkboxes_in_order_with_defaults() {
    let mut app = in_call();
    listed(&mut app);
    let mut local = Local::default();
    let menu = opened(&mut local, &app, MenuOrigin::ControlBar);
    let labels = menu.labels();
    let sources = labels
        .iter()
        .position(|label| label.starts_with("Audio sources: "))
        .expect("the sources submenu");
    let settings = labels
        .iter()
        .position(|label| label == AUDIO_SETTINGS)
        .expect("the settings submenu");
    assert!(sources < settings, "{labels:?}");
    let (_, entries) = submenu(&menu, AUDIO_SETTINGS).expect("the settings submenu");
    assert_eq!(
        rows(entries),
        [
            "[x] Only speakers",
            "[x] Only default speakers",
            "[x] Ignore input media",
            "[ ] Ignore virtual",
            "[x] Ignore hardware devices",
            "[ ] Granular selection",
            "[ ] Device selection",
        ]
    );
    assert_eq!(AUDIO_SETTINGS, "Audio settings");

    // A checkbox writes its switch and leaves the menu open.
    let actions = told(&mut local, &app, pick(entries, "Granular selection"));
    assert_eq!(
        debug(&actions),
        debug(&[UserAction::SetVoiceSetting(
            VoiceSettingChange::LinuxAudioCapture(LinuxAudioCaptureChange::GranularSelect(true))
        )])
    );
    assert!(local.screenshare.menu.is_some());
    for action in actions {
        user(&mut app, action);
    }
    assert!(
        app.machine
            .voice
            .settings
            .video
            .linux_capture
            .granular_select
    );

    // Granular selection offers more per application.
    let menu = model(&local, &app);
    let (_, entries) = audio_sources(&menu).expect("the submenu");
    assert!(
        rows(entries).contains(&"[ ] Firefox (4242)".to_owned()),
        "{:?}",
        rows(entries)
    );
}

#[test]
fn ignore_devices_and_device_select_toggle_each_other_in_the_menu() {
    let mut app = in_call();
    listed(&mut app);
    let mut local = Local::default();
    let settings = |local: &Local, app: &App| {
        rows(
            submenu(&model(local, app), AUDIO_SETTINGS)
                .expect("the settings submenu")
                .1,
        )
    };
    opened(&mut local, &app, MenuOrigin::ControlBar);

    // "Device selection" on turns "Ignore hardware devices" off, and offers the sinks
    // ("Ignore input media" goes, as in the original while devices are selectable).
    let menu = model(&local, &app);
    let entries = submenu(&menu, AUDIO_SETTINGS)
        .expect("the settings submenu")
        .1;
    act(&mut local, &mut app, pick(entries, "Device selection"));
    assert_eq!(
        settings(&local, &app),
        [
            "[x] Only speakers",
            "[x] Only default speakers",
            "[ ] Ignore virtual",
            "[ ] Ignore hardware devices",
            "[ ] Granular selection",
            "[x] Device selection",
        ]
    );
    let menu = model(&local, &app);
    let (_, sources) = audio_sources(&menu).expect("the submenu");
    assert!(
        rows(sources).contains(&"[ ] Speakers".to_owned()),
        "{:?}",
        rows(sources)
    );

    // "Ignore hardware devices" on turns "Device selection" off.
    let entries = submenu(&menu, AUDIO_SETTINGS)
        .expect("the settings submenu")
        .1;
    act(
        &mut local,
        &mut app,
        pick(entries, "Ignore hardware devices"),
    );
    assert_eq!(
        settings(&local, &app),
        [
            "[x] Only speakers",
            "[x] Only default speakers",
            "[x] Ignore input media",
            "[ ] Ignore virtual",
            "[x] Ignore hardware devices",
            "[ ] Granular selection",
            "[ ] Device selection",
        ]
    );
}
