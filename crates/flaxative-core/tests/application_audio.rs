//! The rules of "the stream button picks the game's window" and "an application share sends
//! that application's sound" as pure functions: which window quick share takes among a
//! game's several, what a share's stream audio is per kind of source, and the window share
//! setting, stored apart from the screen share's.

use std::collections::BTreeMap;

use flaxative_core::voice::stream::audio_sources::{
    AudioReason, AudioSummary, AudioTarget, SharedApplication, application_audio, pick_system,
    pick_window_shared, pick_window_system, screen_audio, toggle_include, toggle_window_include,
    window_audio_summary,
};
use flaxative_core::voice::stream::{GameWindow, game_window};
use flaxative_core::voice::{
    AppMatch, AudioMode, AudioSourceMatch, CaptureSourceInfo, ScreenShareAudioSourceMode,
    SourceKind, VideoSettings, VoiceSettingChange, VoiceSettings, WindowHints,
    WindowShareAudioMode,
};

const GAME: [u32; 3] = [100, 101, 102];

fn window(id: &str, pid: u32, hints: WindowHints) -> CaptureSourceInfo {
    CaptureSourceInfo {
        id: id.to_owned(),
        kind: SourceKind::Window,
        title: id.to_owned(),
        app_name: None,
        pid: Some(pid),
        hints,
    }
}

fn sized(w: u32, h: u32) -> WindowHints {
    WindowHints {
        size: Some((w, h)),
        ..WindowHints::default()
    }
}

fn picked(outcome: GameWindow<'_>) -> Option<&str> {
    match outcome {
        GameWindow::One(info) => Some(info.id.as_str()),
        _ => None,
    }
}

// ---- which window -------------------------------------------------------------------------

#[test]
fn one_window_of_the_game_is_taken_whatever_its_state() {
    let sources = [
        window("other", 7, sized(3840, 2160)),
        window(
            "game",
            GAME[1],
            WindowHints {
                minimized: true,
                ..WindowHints::default()
            },
        ),
    ];
    assert_eq!(picked(game_window(&sources, &GAME)), Some("game"));
    assert_eq!(game_window(&sources, &[9]), GameWindow::None);
    assert_eq!(game_window(&[], &GAME), GameWindow::None);
}

#[test]
fn a_launcher_window_loses_to_the_larger_game_window() {
    // Same process tree: the launcher (small) and the game (large), in either order.
    let launcher = window("launcher", GAME[0], sized(800, 450));
    let game = window("game", GAME[2], sized(2560, 1440));
    assert_eq!(
        picked(game_window(&[launcher.clone(), game.clone()], &GAME)),
        Some("game")
    );
    assert_eq!(picked(game_window(&[game, launcher], &GAME)), Some("game"));
}

#[test]
fn the_fullscreen_window_wins_over_a_larger_one() {
    let sources = [
        window("big", GAME[0], sized(3000, 2000)),
        window(
            "full",
            GAME[1],
            WindowHints {
                fullscreen: true,
                ..sized(1920, 1080)
            },
        ),
    ];
    assert_eq!(picked(game_window(&sources, &GAME)), Some("full"));
    // Two fullscreen windows: the larger.
    let sources = [
        window(
            "a",
            GAME[0],
            WindowHints {
                fullscreen: true,
                ..sized(1920, 1080)
            },
        ),
        window(
            "b",
            GAME[1],
            WindowHints {
                fullscreen: true,
                ..sized(2560, 1440)
            },
        ),
    ];
    assert_eq!(picked(game_window(&sources, &GAME)), Some("b"));
}

#[test]
fn minimized_windows_drop_out_unless_all_are() {
    let sources = [
        window(
            "big-but-minimized",
            GAME[0],
            WindowHints {
                minimized: true,
                ..sized(3840, 2160)
            },
        ),
        window("shown", GAME[1], sized(640, 480)),
    ];
    assert_eq!(picked(game_window(&sources, &GAME)), Some("shown"));
    let all_minimized = [
        window(
            "a",
            GAME[0],
            WindowHints {
                minimized: true,
                ..sized(800, 600)
            },
        ),
        window(
            "b",
            GAME[1],
            WindowHints {
                minimized: true,
                ..sized(1920, 1080)
            },
        ),
    ];
    assert_eq!(picked(game_window(&all_minimized, &GAME)), Some("b"));
}

#[test]
fn unknown_sizes_or_a_tie_open_the_picker() {
    let unknown = [
        window("a", GAME[0], WindowHints::default()),
        window("b", GAME[1], sized(1920, 1080)),
    ];
    assert_eq!(game_window(&unknown, &GAME), GameWindow::Ambiguous);
    let tie = [
        window("a", GAME[0], sized(1920, 1080)),
        window("b", GAME[1], sized(1080, 1920)),
    ];
    assert_eq!(game_window(&tie, &GAME), GameWindow::Ambiguous);
}

#[test]
fn screens_and_windows_without_a_process_are_never_the_games() {
    let mut screen = window("screen", GAME[0], sized(3840, 2160));
    screen.kind = SourceKind::Screen;
    let mut no_pid = window("no-pid", 0, sized(3840, 2160));
    no_pid.pid = None;
    let sources = [screen, no_pid, window("game", GAME[2], sized(10, 10))];
    assert_eq!(picked(game_window(&sources, &GAME)), Some("game"));
}

// ---- which sound ----------------------------------------------------------------------------

fn pattern(pairs: &[(&str, &str)]) -> AudioSourceMatch {
    AudioSourceMatch::from_props(pairs.iter().copied())
}

fn props(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

/// The settings' own handling of these changes (`VideoSettings::apply` is the store's),
/// for the ones the menu sends here.
fn apply(video: &mut VideoSettings, change: VoiceSettingChange) {
    match change {
        VoiceSettingChange::AudioSourceMode(mode) => video.audio_source_mode = mode,
        VoiceSettingChange::AudioIncludeSources(list) => video.audio_include_sources = list,
        VoiceSettingChange::AudioExcludeSources(list) => video.audio_exclude_sources = list,
        VoiceSettingChange::WindowAudioMode(mode) => video.window_audio_mode = mode,
        VoiceSettingChange::WindowAudioIncludeSources(list) => {
            video.window_audio_include_sources = list;
        }
        VoiceSettingChange::ShareAppAudio(on) => video.share_app_audio = on,
        VoiceSettingChange::ShareDesktopAudio(on) => video.share_desktop_audio = on,
        other => panic!("not a change of these tests: {other:?}"),
    }
}

fn with(changes: impl IntoIterator<Item = VoiceSettingChange>) -> VideoSettings {
    let mut video = VideoSettings::default();
    for change in changes {
        apply(&mut video, change);
    }
    video
}

#[test]
fn a_window_whose_process_is_known_sends_that_process_tree() {
    let video = VideoSettings::default();
    let audio = application_audio(&video, &SharedApplication::Window(4242));
    let rule = audio.rule.expect("sound");
    assert_eq!(
        rule.mode,
        AudioMode::Applications(vec![AppMatch::Pid(4242)])
    );
    assert_eq!(audio.target, AudioTarget::SharedApplication);
    assert_eq!(audio.reason, AudioReason::SharedWindow);
    // The Linux switches and the exclude list still apply.
    let video = with([VoiceSettingChange::AudioExcludeSources(vec![pattern(&[(
        "application.name",
        "Discord",
    )])])]);
    let rule = application_audio(&video, &SharedApplication::Window(4242))
        .rule
        .unwrap();
    assert_eq!(
        rule.exclude,
        vec![props(&[("application.name", "Discord")])]
    );
}

#[test]
fn a_game_sends_its_processes_then_its_name() {
    let video = VideoSettings::default();
    let audio = application_audio(
        &video,
        &SharedApplication::Game {
            pids: GAME.to_vec(),
            exe: Some("game.exe".to_owned()),
        },
    );
    let mut expected: Vec<AppMatch> = GAME.iter().map(|pid| AppMatch::Pid(*pid)).collect();
    expected.push(AppMatch::Binary("game.exe".to_owned()));
    assert_eq!(audio.rule.unwrap().mode, AudioMode::Applications(expected));
    assert_eq!(audio.reason, AudioReason::QuickShareGame);
}

#[test]
fn an_unknown_application_or_a_failed_one_sends_the_entire_system() {
    let video = VideoSettings::default();
    for (app, reason) in [
        (
            SharedApplication::Unknown { failed: false },
            AudioReason::ApplicationUnknown,
        ),
        (
            SharedApplication::Unknown { failed: true },
            AudioReason::ApplicationSoundFailed,
        ),
        (
            SharedApplication::Game {
                pids: vec![],
                exe: None,
            },
            AudioReason::ApplicationUnknown,
        ),
        (
            SharedApplication::Window(0),
            AudioReason::ApplicationUnknown,
        ),
    ] {
        let audio = application_audio(&video, &app);
        assert_eq!(audio.rule.unwrap().mode, AudioMode::System, "{app:?}");
        assert_eq!(audio.target, AudioTarget::EntireSystem);
        assert_eq!(audio.reason, reason, "{app:?}");
    }
}

#[test]
fn a_screen_keeps_the_screen_settings() {
    let video = VideoSettings::default();
    let audio = screen_audio(&video);
    assert_eq!(audio.rule.unwrap().mode, AudioMode::System);
    assert_eq!(audio.target, AudioTarget::EntireSystem);
    assert_eq!(audio.reason, AudioReason::ScreenShare);
    let off = screen_audio(&with([VoiceSettingChange::ShareDesktopAudio(false)]));
    assert_eq!((off.rule, off.target), (None, AudioTarget::None));
}

#[test]
fn the_app_audio_switch_turns_an_application_share_silent() {
    let video = with([VoiceSettingChange::ShareAppAudio(false)]);
    let audio = application_audio(&video, &SharedApplication::Window(1));
    assert_eq!(audio.rule, None);
    assert_eq!(audio.reason, AudioReason::SoundOff);
}

#[test]
fn window_choices_are_remembered_apart_from_screen_choices() {
    let mpv = pattern(&[("application.name", "mpv")]);
    // "Entire system audio" for window shares: screens are untouched.
    let video = with(pick_window_system());
    assert_eq!(video.window_audio_mode, WindowShareAudioMode::System);
    assert_eq!(video.audio_source_mode, ScreenShareAudioSourceMode::System);
    let audio = application_audio(&video, &SharedApplication::Window(5));
    assert_eq!(audio.rule.unwrap().mode, AudioMode::System);
    assert_eq!(audio.reason, AudioReason::WindowSetting);

    // An app picked for window shares does not reach screen shares, and the other way.
    let video = with(toggle_window_include(&VideoSettings::default(), &mpv));
    assert_eq!(video.window_audio_mode, WindowShareAudioMode::Specific);
    assert_eq!(
        application_audio(&video, &SharedApplication::Window(5))
            .rule
            .unwrap()
            .mode,
        AudioMode::Applications(vec![AppMatch::Props(props(&[("application.name", "mpv")]))])
    );
    assert_eq!(screen_audio(&video).rule.unwrap().mode, AudioMode::System);
    assert_eq!(
        window_audio_summary(&video),
        AudioSummary::Source("mpv".to_owned())
    );

    let screen_side = with(toggle_include(&VideoSettings::default(), &mpv));
    assert_eq!(
        application_audio(&screen_side, &SharedApplication::Window(5))
            .rule
            .unwrap()
            .mode,
        AudioMode::Applications(vec![AppMatch::Pid(5)]),
        "a screen choice leaves window shares on the shared window"
    );
    // And "Entire system" for screens leaves the window choice alone.
    let both = with(
        toggle_window_include(&VideoSettings::default(), &mpv)
            .into_iter()
            .chain(pick_system()),
    );
    assert_eq!(both.window_audio_mode, WindowShareAudioMode::Specific);

    // Unchecking the last app goes back to the shared window; so does its radio.
    let back = with(
        toggle_window_include(&VideoSettings::default(), &mpv)
            .into_iter()
            .chain(toggle_window_include(&video, &mpv)),
    );
    assert_eq!(back.window_audio_mode, WindowShareAudioMode::SharedWindow);
    assert!(back.window_audio_include_sources.is_empty());
    let back = with(pick_window_system().into_iter().chain(pick_window_shared()));
    assert_eq!(back.window_audio_mode, WindowShareAudioMode::SharedWindow);
    assert_eq!(window_audio_summary(&back), AudioSummary::SharedWindow);
    assert_eq!(window_audio_summary(&back).label(), "Shared window");
}

#[test]
fn the_window_setting_is_stored_and_read_back() {
    let mpv = pattern(&[("application.name", "mpv")]);
    let settings = VoiceSettings {
        video: with(toggle_window_include(&VideoSettings::default(), &mpv)),
        ..VoiceSettings::default()
    };
    let stored = settings.stored();
    assert!(
        stored
            .iter()
            .any(|(key, _)| *key == "window_share_audio_source_mode")
    );
    assert!(
        stored
            .iter()
            .any(|(key, _)| *key == "window_share_audio_include_sources")
    );
    let back = VoiceSettings::from_stored(stored);
    assert_eq!(back.video.window_audio_mode, WindowShareAudioMode::Specific);
    assert_eq!(back.video.window_audio_include_sources, vec![mpv]);
    // The default is the shared window; an unknown stored value is ignored.
    let default = VoiceSettings::default();
    assert_eq!(
        default.video.window_audio_mode,
        WindowShareAudioMode::SharedWindow
    );
    let odd = VoiceSettings::from_stored([(
        "window_share_audio_source_mode",
        flaxative_core::voice::StoredValue::Text("sideways".to_owned()),
    )]);
    assert_eq!(
        odd.video.window_audio_mode,
        WindowShareAudioMode::SharedWindow
    );
}
