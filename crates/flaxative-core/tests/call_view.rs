//! The call view's stored choices (#934, #935): the corner of the picture-in-picture card
//! and the layout ("Grid view"), how they reach the settings file and come back, and how
//! watching a stream changes the layout as the original's does.

use flaxative_core::voice::call_view::{PIP_EDGE, PipBounds};
use flaxative_core::voice::{
    CallLayout, PipCorner, StoredValue, VideoSettings, VoiceSettingChange, VoiceSettings,
};
use flaxative_core::{
    App, CoreConfig, CoreEvent, Effect, LocalSettings, MachineSettings, PersistOp, PersistResult,
    UserAction,
};
use fluxer_proto::Snowflake;
use fluxer_proto::stream::StreamKey;
use url::Url;
use uuid::Uuid;

fn loaded_app(settings: LocalSettings) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    app
}

fn settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned())
}

fn saved(effects: &[Effect]) -> Option<&MachineSettings> {
    effects.iter().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.as_ref()),
        _ => None,
    })
}

fn stream() -> StreamKey {
    StreamKey::new(
        Some(Snowflake(1_554_245_914_976_059_392)),
        Some(Snowflake(1_554_245_927_860_961_280)),
        "amber-kestrel",
    )
}

#[test]
fn defaults_are_today_s_layout_and_the_bottom_right_corner() {
    let video = VideoSettings::default();
    assert_eq!(video.pip_corner, PipCorner::BottomRight);
    assert_eq!(video.call_layout, CallLayout::Focus);
    // The original's spelling of each corner.
    let names: Vec<&str> = PipCorner::ALL
        .iter()
        .map(|corner| corner.as_str())
        .collect();
    assert_eq!(
        names,
        ["top-left", "top-right", "bottom-right", "bottom-left"]
    );
    assert_eq!(CallLayout::parse("grid"), Some(CallLayout::Grid));
}

#[test]
fn corner_and_layout_round_trip_through_the_settings_file() {
    let mut app = loaded_app(settings());
    for change in [
        VoiceSettingChange::PipCorner(PipCorner::TopLeft),
        VoiceSettingChange::CallLayout(CallLayout::Grid),
    ] {
        app.apply(CoreEvent::User(UserAction::SetVoiceSetting(change)));
    }
    let settings = app.machine.voice.settings.clone();
    let stored = settings.stored();
    assert!(stored.contains(&("pip_corner", StoredValue::Text("top-left".to_owned()))));
    assert!(stored.contains(&("call_layout", StoredValue::Text("grid".to_owned()))));
    let loaded = VoiceSettings::from_stored(stored.iter().map(|(n, v)| (*n, v.clone())));
    assert_eq!(loaded.video.pip_corner, PipCorner::TopLeft);
    assert_eq!(loaded.video.call_layout, CallLayout::Grid);
    assert_eq!(loaded, settings);
}

#[test]
fn unreadable_corner_or_layout_loads_the_default() {
    for (corner, layout) in [
        (
            StoredValue::Text("middle".to_owned()),
            StoredValue::Text("mosaic".to_owned()),
        ),
        (StoredValue::Int(3), StoredValue::Bool(true)),
        (
            StoredValue::Text(String::new()),
            StoredValue::Text("Grid".to_owned()),
        ),
    ] {
        let loaded = VoiceSettings::from_stored([
            ("pip_corner", corner),
            ("call_layout", layout),
            ("output_volume", StoredValue::Int(80)),
        ]);
        assert_eq!(loaded.video.pip_corner, PipCorner::BottomRight);
        assert_eq!(loaded.video.call_layout, CallLayout::Focus);
        // The rest of the file still loads.
        assert_eq!(loaded.output_volume, 80);
    }
    // A file from before them.
    let old = VoiceSettings::from_stored([("output_volume", StoredValue::Int(80))]);
    assert_eq!(old.video.pip_corner, PipCorner::BottomRight);
    assert_eq!(old.video.call_layout, CallLayout::Focus);
}

#[test]
fn dropping_the_card_saves_its_corner() {
    let mut app = loaded_app(settings());
    // The card was dragged from bottom right to the top left of a 1280 × 720 window.
    let bounds = PipBounds::new((1280.0, 720.0), (320.0, 180.0), PIP_EDGE);
    let corner = bounds.snap(bounds.dragged(PipCorner::BottomRight, (-800.0, -400.0)));
    let effects = app.apply(CoreEvent::User(UserAction::SetVoiceSetting(
        VoiceSettingChange::PipCorner(corner),
    )));
    assert_eq!(
        app.machine.voice.settings.video.pip_corner,
        PipCorner::TopLeft
    );
    let written = saved(&effects).expect("the corner is written");
    assert_eq!(written.voice_settings.video.pip_corner, PipCorner::TopLeft);

    // The next start comes back with it.
    let restarted = loaded_app(LocalSettings::join(
        written.clone(),
        app.local.clone().expect("loaded"),
    ));
    assert_eq!(
        restarted.machine.voice.settings.video.pip_corner,
        PipCorner::TopLeft
    );
}

#[test]
fn grid_view_is_saved_and_watching_one_stream_goes_back_to_focus() {
    let mut app = loaded_app(settings());
    let effects = app.apply(CoreEvent::User(UserAction::SetVoiceSetting(
        VoiceSettingChange::CallLayout(CallLayout::Grid),
    )));
    assert_eq!(
        app.machine.voice.settings.video.call_layout,
        CallLayout::Grid
    );
    assert_eq!(
        saved(&effects).map(|s| s.voice_settings.video.call_layout),
        Some(CallLayout::Grid)
    );

    // "Add stream" keeps the grid, and writes nothing about it.
    let effects = app.apply(CoreEvent::User(UserAction::AddStream(stream())));
    assert_eq!(
        app.machine.voice.settings.video.call_layout,
        CallLayout::Grid
    );
    assert!(saved(&effects).is_none());

    // "Watch stream" pins the stream: focus, written for the next start.
    let effects = app.apply(CoreEvent::User(UserAction::WatchStream(stream())));
    assert_eq!(
        app.machine.voice.settings.video.call_layout,
        CallLayout::Focus
    );
    assert_eq!(
        saved(&effects).map(|s| s.voice_settings.video.call_layout),
        Some(CallLayout::Focus)
    );

    // Watching again in focus changes nothing, so nothing is written.
    let effects = app.apply(CoreEvent::User(UserAction::WatchStream(stream())));
    assert!(saved(&effects).is_none());
}

#[test]
fn show_non_video_participants_is_on_by_default_and_saved() {
    assert!(VideoSettings::default().show_non_video_participants);
    let mut app = loaded_app(settings());
    let effects = app.apply(CoreEvent::User(UserAction::SetVoiceSetting(
        VoiceSettingChange::ShowNonVideoParticipants(false),
    )));
    assert!(!app.machine.voice.settings.video.show_non_video_participants);
    let written = saved(&effects).expect("the switch is written");
    assert!(!written.voice_settings.video.show_non_video_participants);
    let stored = written.voice_settings.stored();
    assert!(stored.contains(&("show_non_video_participants", StoredValue::Bool(false))));
    // The next start comes back with it.
    let restarted = loaded_app(LocalSettings::join(
        written.clone(),
        app.local.clone().expect("loaded"),
    ));
    assert!(
        !restarted
            .machine
            .voice
            .settings
            .video
            .show_non_video_participants
    );

    // Unreadable or missing: on.
    for value in [StoredValue::Text("false".to_owned()), StoredValue::Int(0)] {
        let loaded = VoiceSettings::from_stored([
            ("show_non_video_participants", value),
            ("output_volume", StoredValue::Int(80)),
        ]);
        assert!(loaded.video.show_non_video_participants);
        assert_eq!(loaded.output_volume, 80);
    }
    let old = VoiceSettings::from_stored([("output_volume", StoredValue::Int(80))]);
    assert!(old.video.show_non_video_participants);
}
