//! Settings → Voice & video's video section and Advanced → Media (Screen share plan,
//! Task 28; spec §10 "Settings", §11): the screen share quality, frame rate and bitrate rows
//! under the instance's entitlement, the instance-limit notes, the codec dropdown with its
//! "Automatic ({codec})" entry, the opt-ins, the preview-behaviour switches and the encoder
//! controls dialog. The store is driven through `App::apply` with the fixtures; the widgets
//! run through iced's widget protocol with the software renderer.

use flaxative_core::voice::{
    CodecCap, CodecPreference, EncoderGpu, GpuKind, ScreenShareContentHint, ScreenShareEncoderMode,
    ScreenShareScalabilityMode, ScreenshareResolution, StreamingMode, VideoCodec, VoiceEvent,
    VoiceSettingChange,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, SettingsTab, UserAction};
use flaxative_ui::screens::settings::advanced_media::{self, AdvancedMediaModel};
use flaxative_ui::screens::settings::voice_video::screenshare::{self, ScreenShareModel};
use flaxative_ui::screens::settings::{self, Message, Outcome, Panel, State};
use iced::Point;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

mod common;
mod headless;
use common::{LOGIN_OK, READY, WELL_KNOWN, dispatch, user};
use headless::Harness;

const PARITY_LIST: &str = include_str!("../../../docs/parity/settings.toml");

// ---------------------------------------------------------------------------------------
// Helpers

/// The fixture's discovery document with `features` and `limits` changed.
fn well_known(features: Option<Value>, limits: Option<Value>) -> Value {
    let mut document: Value = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    if let Some(features) = features {
        document["features"] = features;
    }
    if let Some(limits) = limits {
        document["limits"] = limits;
    }
    document
}

/// Limits with one unfiltered rule: the higher quality and a ceiling of `ceiling` bit/s.
fn entitled_limits(ceiling: u64) -> Value {
    json!({
        "traitDefinitions": [],
        "rules": [{"id": "test", "limits": {
            "feature_higher_video_quality": 1,
            "max_screen_share_bitrate": ceiling,
        }}],
    })
}

/// Logged in on an instance that discovered `document`, the settings open on `tab`.
fn app_with(document: Value, tab: SettingsTab) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_value(document).expect("discovery document"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    user(&mut app, UserAction::OpenSettings(Some(tab)));
    app
}

/// The fixture's instance: self-hosted without premium, no limits (720p30).
fn self_hosted(tab: SettingsTab) -> App {
    app_with(well_known(None, None), tab)
}

/// An instance with premium where this user lacks the entitlement.
fn premium_unentitled(tab: SettingsTab) -> App {
    app_with(well_known(Some(json!({"self_hosted": false})), None), tab)
}

/// An instance whose limits give the higher quality, with a 12 Mbit/s ceiling.
fn entitled(tab: SettingsTab) -> App {
    app_with(well_known(None, Some(entitled_limits(12_000_000))), tab)
}

/// What this build encodes, as `flaxative-voice` reports it once.
fn codecs(app: &mut App, encode: &[(VideoCodec, bool)]) {
    app.apply(CoreEvent::Voice(VoiceEvent::CodecCapabilities {
        encode: encode
            .iter()
            .map(|(codec, hardware)| CodecCap {
                codec: *codec,
                hardware: *hardware,
            })
            .collect(),
        decode: vec![VideoCodec::Vp8, VideoCodec::Vp9],
    }));
}

/// Runs a settings message through `update` and the store; returns how many actions it
/// gave.
fn act(app: &mut App, message: Message) -> usize {
    let actions = match settings::update(message, app) {
        Outcome::Action(action) => vec![action],
        Outcome::Actions(actions) => actions,
        Outcome::None => Vec::new(),
        other => panic!("nothing on this page asks for {other:?}"),
    };
    let count = actions.len();
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    count
}

fn video_page(app: &App) -> ScreenShareModel {
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::ScreenShare(model) => Some(*model),
            _ => None,
        })
        .expect("the video section is built")
}

fn media_page(app: &App) -> AdvancedMediaModel {
    settings::model(app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::AdvancedMedia(model) => Some(*model),
            _ => None,
        })
        .expect("the media section is built")
}

fn labels<T>(choices: &[settings::Choice<T>]) -> Vec<&str> {
    choices.iter().map(|choice| choice.label.as_str()).collect()
}

fn enabled<T: Copy>(choices: &[settings::Choice<T>]) -> Vec<T> {
    choices
        .iter()
        .filter(|choice| !choice.disabled)
        .map(|choice| choice.value)
        .collect()
}

fn screenshare(message: screenshare::Message) -> Message {
    Message::ScreenShare(message)
}

fn media(message: advanced_media::Message) -> Message {
    Message::AdvancedMedia(message)
}

// ---------------------------------------------------------------------------------------
// Voice & video → Video

#[test]
fn quality_options_follow_entitlement() {
    // Self-hosted without premium and without the entitlement: 480p and 720p at up to
    // 30 FPS, the instance's note, no bitrate, no premium card.
    let mut app = self_hosted(SettingsTab::VoiceVideo);
    let page = video_page(&app);
    assert_eq!(labels(&page.resolutions), ["480p", "720p"]);
    assert_eq!(page.resolution, ScreenshareResolution::Medium);
    assert_eq!(labels(&page.frame_rates), ["15 FPS", "30 FPS"]);
    assert_eq!(page.frame_rate, 30);
    assert_eq!(page.bitrates, None, "the bitrate is for the entitled only");
    assert!(!page.premium_card);
    assert_eq!(
        page.notes,
        [
            "This instance currently allows screen sharing up to 720p at 30 FPS.",
            "Set by the Screen share preset. Picking a value here switches to Custom.",
        ]
    );
    // Picking 480p switches to Custom with it; the effective frame rate stays.
    assert!(
        act(
            &mut app,
            screenshare(screenshare::Message::Resolution(
                ScreenshareResolution::Low480p
            ))
        ) > 0
    );
    let video = &app.machine.voice.settings.video;
    assert_eq!(video.streaming_mode, StreamingMode::Custom);
    assert_eq!(video.screenshare_resolution, ScreenshareResolution::Low480p);
    let page = video_page(&app);
    assert_eq!(page.resolution, ScreenshareResolution::Low480p);
    assert_eq!(
        page.notes,
        ["This instance currently allows screen sharing up to 720p at 30 FPS."]
    );
    // 60 FPS is not offered and does nothing when asked for.
    assert_eq!(
        act(&mut app, screenshare(screenshare::Message::FrameRate(60))),
        0
    );
    assert!(act(&mut app, screenshare(screenshare::Message::FrameRate(15))) > 0);
    assert_eq!(video_page(&app).frame_rate, 15);

    // An instance with premium: the premium resolutions are listed, disabled, with the
    // premium card and the frame-rate note.
    let app = premium_unentitled(SettingsTab::VoiceVideo);
    let page = video_page(&app);
    assert_eq!(
        labels(&page.resolutions),
        ["480p", "720p", "1080p", "1440p", "Source"]
    );
    assert_eq!(
        enabled(&page.resolutions),
        [
            ScreenshareResolution::Low480p,
            ScreenshareResolution::Medium
        ]
    );
    assert_eq!(labels(&page.frame_rates), ["15 FPS", "30 FPS"]);
    assert!(page.premium_card);
    assert_eq!(page.notes[0], "Frame rates above 30 FPS require Plutonium");
    let mut app = app;
    assert_eq!(
        act(
            &mut app,
            screenshare(screenshare::Message::Resolution(
                ScreenshareResolution::High
            ))
        ),
        0,
        "a disabled option writes nothing"
    );
    // "Get Plutonium" opens the Plutonium tab.
    act(&mut app, screenshare(screenshare::Message::GetPremium));
    assert_eq!(app.ui.settings, Some(SettingsTab::Plutonium));

    // With the entitlement: every resolution, 60 FPS, the bitrate under the ceiling.
    let mut app = entitled(SettingsTab::VoiceVideo);
    let page = video_page(&app);
    assert_eq!(enabled(&page.resolutions).len(), 5);
    assert_eq!(
        page.resolution,
        ScreenshareResolution::High,
        "Screen share: 1080p"
    );
    assert_eq!(labels(&page.frame_rates), ["15 FPS", "30 FPS", "60 FPS"]);
    assert!(!page.premium_card);
    let bitrates = page.bitrates.expect("the bitrate row");
    assert_eq!(
        labels(&bitrates),
        [
            "Automatic",
            "2 Mbps",
            "4 Mbps",
            "6 Mbps",
            "8 Mbps",
            "10 Mbps",
            "12 Mbps"
        ]
    );
    assert_eq!(page.bitrate, None);
    act(
        &mut app,
        screenshare(screenshare::Message::Bitrate(Some(8_000_000))),
    );
    assert_eq!(
        app.machine.voice.settings.video.screen_share_bitrate,
        Some(8_000_000)
    );
    assert_eq!(video_page(&app).bitrate, Some(8_000_000));
    act(&mut app, screenshare(screenshare::Message::Bitrate(None)));
    assert_eq!(app.machine.voice.settings.video.screen_share_bitrate, None);

    // A saved quality above what the account can send says what is used instead.
    let document = well_known(Some(json!({"self_hosted": false})), None);
    let mut downgraded = app_with(document, SettingsTab::VoiceVideo);
    for change in [
        VoiceSettingChange::StreamingMode(StreamingMode::Custom),
        VoiceSettingChange::ScreenshareResolution(ScreenshareResolution::Ultra),
        VoiceSettingChange::VideoFrameRate(60),
    ] {
        user(&mut downgraded, UserAction::SetVoiceSetting(change));
    }
    let page = video_page(&downgraded);
    assert_eq!(
        page.notes.last().map(|note| note.text.as_str()),
        Some("Your saved 1440p at 60 FPS needs Plutonium, so shares use 720p at 30 FPS.")
    );

    // "Open advanced media settings" goes to the Advanced tab.
    act(
        &mut app,
        screenshare(screenshare::Message::OpenAdvancedMedia),
    );
    assert_eq!(app.ui.settings, Some(SettingsTab::AdvancedSettings));

    // The page draws, with and without the entitlement.
    let mut harness = Harness::new();
    for (app, name) in [
        (
            self_hosted(SettingsTab::VoiceVideo),
            "settings_screenshare_free",
        ),
        (
            entitled(SettingsTab::VoiceVideo),
            "settings_screenshare_entitled",
        ),
    ] {
        let frame = harness.frame(settings::view(&app));
        harness.draw(&frame, Point::ORIGIN, name);
    }
}

// ---------------------------------------------------------------------------------------
// Advanced → Media

/// #1163: on a machine with a hardware encoder, a codec that would be encoded in software
/// says so; picking it stays possible.
#[test]
fn codec_combobox_says_which_codecs_are_software() {
    let mut app = self_hosted(SettingsTab::AdvancedSettings);
    act(&mut app, media(advanced_media::Message::HevcOptIn(true)));
    // An RTX 30: NVENC encodes H.264 and H.265, not AV1.
    codecs(
        &mut app,
        &[
            (VideoCodec::Av1, false),
            (VideoCodec::H265, true),
            (VideoCodec::H264, true),
            (VideoCodec::Vp9, false),
            (VideoCodec::Vp8, false),
        ],
    );
    let page = media_page(&app);
    assert_eq!(
        labels(&page.codecs),
        [
            "Automatic (H.265 (HEVC))",
            "AV1 (software encoder)",
            "H.265 (HEVC)",
            "H.264",
            "VP9 (software encoder)",
            "VP8 (software encoder)",
        ]
    );
    act(
        &mut app,
        media(advanced_media::Message::Codec(CodecPreference::Av1)),
    );
    assert_eq!(
        app.machine
            .voice
            .settings
            .video
            .preferred_screen_share_codec,
        CodecPreference::Av1
    );
    // AV1 in NVENC: hardware, unless temporal layers are asked for.
    codecs(
        &mut app,
        &[(VideoCodec::Av1, true), (VideoCodec::H264, true)],
    );
    assert_eq!(media_page(&app).codecs[1].label, "AV1");
    act(
        &mut app,
        media(advanced_media::Message::ScalabilityMode(
            ScreenShareScalabilityMode::Temporal,
        )),
    );
    assert_eq!(media_page(&app).codecs[1].label, "AV1 (software encoder)");
}

#[test]
fn codec_combobox_disables_unsupported_and_marks_opt_in() {
    let mut app = self_hosted(SettingsTab::AdvancedSettings);
    // Before `flaxative-voice` said what it encodes: "Automatic" alone is choosable.
    let page = media_page(&app);
    // AV1 is allowed by default (#1535); H.265 needs its opt-in.
    assert!(page.av1 && !page.hevc_opt_in);
    assert_eq!(
        labels(&page.codecs),
        [
            "Automatic",
            "AV1",
            "H.265 (requires opt-in)",
            "H.264",
            "VP9",
            "VP8",
        ]
    );
    assert_eq!(enabled(&page.codecs), [CodecPreference::Auto]);

    // A build with VP8, VP9 and AV1 in software: H.264 and H.265 stay disabled; automatic
    // is VP9: "Automatic" uses AV1 only where it is encoded in hardware (#1535).
    codecs(
        &mut app,
        &[
            (VideoCodec::Vp8, false),
            (VideoCodec::Vp9, false),
            (VideoCodec::Av1, false),
        ],
    );
    let page = media_page(&app);
    assert_eq!(page.codecs[0].label, "Automatic (VP9)");
    assert_eq!(
        enabled(&page.codecs),
        [
            CodecPreference::Auto,
            CodecPreference::Av1,
            CodecPreference::Vp9,
            CodecPreference::Vp8,
        ]
    );
    assert_eq!(page.codec, CodecPreference::Auto);
    // An unsupported codec cannot be picked.
    assert_eq!(
        act(
            &mut app,
            media(advanced_media::Message::Codec(CodecPreference::H264))
        ),
        0
    );
    assert_eq!(
        app.machine
            .voice
            .settings
            .video
            .preferred_screen_share_codec,
        CodecPreference::Auto
    );
    act(
        &mut app,
        media(advanced_media::Message::Codec(CodecPreference::Vp8)),
    );
    assert_eq!(
        app.machine
            .voice
            .settings
            .video
            .preferred_screen_share_codec,
        CodecPreference::Vp8
    );
    assert_eq!(media_page(&app).codec, CodecPreference::Vp8);

    // AV1's switch turns it off: the codec says so, and on again.
    act(&mut app, media(advanced_media::Message::Av1(false)));
    let page = media_page(&app);
    assert!(!page.av1);
    assert!(!app.machine.voice.settings.video.screen_share_av1);
    assert_eq!(page.codecs[1].label, "AV1 (turned off in settings)");
    act(&mut app, media(advanced_media::Message::Av1(true)));
    assert!(app.machine.voice.settings.video.screen_share_av1);
    // The H.265 opt-in: its switch, and the label loses "(requires opt-in)".
    act(&mut app, media(advanced_media::Message::HevcOptIn(true)));
    let page = media_page(&app);
    assert!(page.av1 && page.hevc_opt_in);
    assert!(app.machine.voice.settings.video.screen_share_hevc_opt_in);
    assert_eq!(page.codecs[1].label, "AV1");
    assert_eq!(page.codecs[2].label, "H.265 (HEVC)");
    assert_eq!(
        page.codecs[0].label, "Automatic (VP9)",
        "software AV1 is not automatic (#1535)"
    );
    // With an AV1 hardware encoder it is.
    codecs(
        &mut app,
        &[
            (VideoCodec::Vp8, false),
            (VideoCodec::Vp9, false),
            (VideoCodec::Av1, true),
        ],
    );
    assert_eq!(media_page(&app).codecs[0].label, "Automatic (AV1)");
    codecs(
        &mut app,
        &[
            (VideoCodec::Vp8, false),
            (VideoCodec::Vp9, false),
            (VideoCodec::Av1, false),
        ],
    );

    let mut harness = Harness::new();
    let mut frame = harness.frame(settings::view(&app));
    // #1535: AV1's note says when it is used; the compatibility warning is H.265's alone.
    let texts: Vec<String> = harness
        .placed(&mut frame)
        .into_iter()
        .map(|(text, _)| text)
        .collect();
    let count = |wanted: &str| texts.iter().filter(|text| *text == wanted).count();
    assert_eq!(count(advanced_media::AV1_DESCRIPTION), 1, "{texts:?}");
    assert_eq!(count(advanced_media::OPT_IN_DESCRIPTION), 1, "{texts:?}");
    let frame = harness.frame(settings::view(&app));
    harness.draw(&frame, Point::ORIGIN, "settings_advanced_media");
}

#[test]
fn encoder_modal_round_trips_settings() {
    let mut app = self_hosted(SettingsTab::AdvancedSettings);
    let mut state = State::default();
    assert!(!state.encoder_controls);
    let open = media(advanced_media::Message::OpenEncoderControls);
    settings::apply_local(&mut state, &open);
    assert_eq!(act(&mut app, open), 0, "opening the dialog is the window's");
    assert!(state.encoder_controls);
    // The dialog draws over the page.
    let mut harness = Harness::new();
    let frame = harness.frame(settings::view_with(&app, &state));
    harness.draw(&frame, Point::ORIGIN, "settings_encoder_controls");

    // The defaults, as the original's.
    let encoder = media_page(&app).encoder;
    assert_eq!(encoder.encoder_mode, ScreenShareEncoderMode::Auto);
    assert_eq!(encoder.scalability_mode, ScreenShareScalabilityMode::Auto);
    assert_eq!(encoder.content_hint, ScreenShareContentHint::Text);
    assert_eq!(
        labels(&encoder.encoder_modes),
        [
            "Automatic",
            advanced_media::PREFER_HARDWARE,
            "Prefer software"
        ]
    );
    // Windows (#888): "Prefer hardware" is the experimental encoder, found on demand, so the
    // description never says none was found.
    let (plain, no_hardware) = if cfg!(windows) {
        assert_eq!(
            advanced_media::PREFER_HARDWARE,
            "Prefer hardware (experimental)"
        );
        (
            advanced_media::ENCODER_PATH_WINDOWS,
            advanced_media::ENCODER_PATH_WINDOWS,
        )
    } else {
        (
            advanced_media::ENCODER_PATH_DESCRIPTION,
            advanced_media::ENCODER_PATH_NO_HARDWARE,
        )
    };
    assert_eq!(
        labels(&encoder.scalability_modes),
        ["Automatic", "Single layer", "Temporal layers"]
    );
    assert_eq!(
        labels(&encoder.content_hints),
        ["Automatic", "Motion", "Detail", "Text"]
    );
    // Nothing reported yet: the plain description.
    assert_eq!(encoder.encoder_path_description, plain);
    // A build without a hardware encoder says that "Prefer hardware" works like
    // "Automatic".
    codecs(
        &mut app,
        &[(VideoCodec::Vp9, false), (VideoCodec::Vp8, false)],
    );
    assert_eq!(
        media_page(&app).encoder.encoder_path_description,
        no_hardware
    );

    for message in [
        advanced_media::Message::EncoderMode(ScreenShareEncoderMode::Software),
        advanced_media::Message::ScalabilityMode(ScreenShareScalabilityMode::SingleLayer),
        advanced_media::Message::ContentHint(ScreenShareContentHint::Detail),
    ] {
        assert_eq!(act(&mut app, media(message)), 1);
    }
    let video = &app.machine.voice.settings.video;
    assert_eq!(video.encoder_mode, ScreenShareEncoderMode::Software);
    assert_eq!(
        video.scalability_mode,
        ScreenShareScalabilityMode::SingleLayer
    );
    assert_eq!(video.content_hint, ScreenShareContentHint::Detail);

    // Closed and opened again, the dialog shows what was set.
    let close = media(advanced_media::Message::CloseEncoderControls);
    settings::apply_local(&mut state, &close);
    assert!(!state.encoder_controls);
    settings::apply_local(
        &mut state,
        &media(advanced_media::Message::OpenEncoderControls),
    );
    let encoder = media_page(&app).encoder;
    assert_eq!(encoder.encoder_mode, ScreenShareEncoderMode::Software);
    assert_eq!(
        encoder.scalability_mode,
        ScreenShareScalabilityMode::SingleLayer
    );
    assert_eq!(encoder.content_hint, ScreenShareContentHint::Detail);
    // Leaving the settings, or the tab, closes it.
    settings::apply_local(&mut state, &Message::SelectTab(SettingsTab::VoiceVideo));
    assert!(!state.encoder_controls);
    settings::apply_local(
        &mut state,
        &media(advanced_media::Message::OpenEncoderControls),
    );
    settings::apply_local(&mut state, &Message::Close);
    assert!(!state.encoder_controls);
}

/// #857: "Encoding GPU" shows only on a machine with two GPUs or more that can encode:
/// "Automatic", then each by its name, kind and whether it drives the display. A pick is
/// stored by the GPU's id; a stored GPU that is gone shows "Automatic".
#[test]
fn encoding_gpu_row_offers_the_gpus_that_encode() {
    let mut app = self_hosted(SettingsTab::AdvancedSettings);
    codecs(
        &mut app,
        &[(VideoCodec::H264, true), (VideoCodec::Vp8, false)],
    );
    // No GPU reported (or one): no row.
    assert_eq!(media_page(&app).encoder.encoder_gpus, None);
    let gpu = |id: &str, name: &str, kind, display, encoder: Option<&str>| EncoderGpu {
        id: id.to_owned(),
        name: name.to_owned(),
        kind,
        display,
        encoder: encoder.map(str::to_owned),
    };
    let igpu = "1002:13c0@0000:13:00.0";
    let rtx = "10de:2b85@0000:01:00.0";
    app.apply(CoreEvent::Voice(VoiceEvent::EncoderGpus(vec![
        gpu(
            rtx,
            "NVIDIA GeForce RTX 5090",
            GpuKind::Discrete,
            true,
            Some("nvenc"),
        ),
        gpu(
            "8086:56a0@0000:03:00.0",
            "No encoder",
            GpuKind::Discrete,
            false,
            None,
        ),
    ])));
    assert_eq!(
        media_page(&app).encoder.encoder_gpus,
        None,
        "one GPU encodes"
    );
    app.apply(CoreEvent::Voice(VoiceEvent::EncoderGpus(vec![
        gpu(
            rtx,
            "NVIDIA GeForce RTX 5090",
            GpuKind::Discrete,
            true,
            Some("nvenc"),
        ),
        gpu(
            "8086:56a0@0000:03:00.0",
            "No encoder",
            GpuKind::Discrete,
            false,
            None,
        ),
        gpu(
            igpu,
            "AMD Radeon 610M",
            GpuKind::Integrated,
            false,
            Some("vaapi"),
        ),
    ])));
    let encoder = media_page(&app).encoder;
    let choices = encoder.encoder_gpus.expect("two GPUs encode");
    assert_eq!(
        labels(&choices),
        [
            "Automatic",
            "NVIDIA GeForce RTX 5090 (discrete, display)",
            "AMD Radeon 610M (integrated)"
        ]
    );
    assert_eq!(encoder.encoder_gpu, None);

    // Picking the iGPU stores its id, not its place in the list.
    let mut state = State::default();
    settings::apply_local(
        &mut state,
        &media(advanced_media::Message::OpenEncoderControls),
    );
    assert_eq!(
        act(
            &mut app,
            media(advanced_media::Message::EncoderGpu(Some(2)))
        ),
        1
    );
    assert_eq!(
        app.machine.voice.settings.video.encoder_gpu.as_deref(),
        Some(igpu)
    );
    assert_eq!(media_page(&app).encoder.encoder_gpu, Some(2));
    let mut harness = Harness::new();
    let frame = harness.frame(settings::view_with(&app, &state));
    harness.draw(&frame, Point::ORIGIN, "settings_encoder_controls_gpus");

    // A GPU without an encoder cannot be picked.
    assert_eq!(
        act(
            &mut app,
            media(advanced_media::Message::EncoderGpu(Some(1)))
        ),
        0
    );
    assert_eq!(
        app.machine.voice.settings.video.encoder_gpu.as_deref(),
        Some(igpu)
    );

    // The iGPU is gone (another machine, a driver missing): "Automatic" shows; the stored
    // choice stays for when it is back.
    app.apply(CoreEvent::Voice(VoiceEvent::EncoderGpus(vec![
        gpu(
            rtx,
            "NVIDIA GeForce RTX 5090",
            GpuKind::Discrete,
            true,
            Some("nvenc"),
        ),
        gpu(
            "10de:2d04@0000:02:00.0",
            "NVIDIA GeForce RTX 5060",
            GpuKind::Discrete,
            false,
            Some("nvenc"),
        ),
    ])));
    assert_eq!(media_page(&app).encoder.encoder_gpu, None);
    assert_eq!(
        app.machine.voice.settings.video.encoder_gpu.as_deref(),
        Some(igpu)
    );

    // Back to "Automatic".
    assert_eq!(
        act(&mut app, media(advanced_media::Message::EncoderGpu(None))),
        1
    );
    assert_eq!(app.machine.voice.settings.video.encoder_gpu, None);
}

#[test]
fn preview_switches_bind() {
    let mut app = self_hosted(SettingsTab::AdvancedSettings);
    let page = media_page(&app);
    assert!(page.pause_own_preview, "on by default, as the original");
    assert!(!page.disable_pip_popout);
    assert!(!page.hide_preview, "previews are uploaded by default");

    act(
        &mut app,
        media(advanced_media::Message::PauseOwnPreview(false)),
    );
    act(
        &mut app,
        media(advanced_media::Message::DisablePipPopout(true)),
    );
    // #240: "Hide my stream preview thumbnail" is the privacy switch that stops uploads.
    act(&mut app, media(advanced_media::Message::HidePreview(true)));
    let video = &app.machine.voice.settings.video;
    assert!(!video.pause_own_preview_on_unfocus);
    assert!(video.disable_pip_popout);
    assert!(app.machine.voice.settings.disable_stream_previews);
    let page = media_page(&app);
    assert!(!page.pause_own_preview);
    assert!(page.disable_pip_popout);
    assert!(page.hide_preview);

    act(
        &mut app,
        media(advanced_media::Message::PauseOwnPreview(true)),
    );
    act(
        &mut app,
        media(advanced_media::Message::DisablePipPopout(false)),
    );
    act(&mut app, media(advanced_media::Message::HidePreview(false)));
    let page = media_page(&app);
    assert!(page.pause_own_preview);
    assert!(!page.disable_pip_popout);
    assert!(!page.hide_preview);
    assert!(!app.machine.voice.settings.disable_stream_previews);
}

// ---------------------------------------------------------------------------------------
// Parity

/// The value of `key = "value"` in one `[[setting]]` block of the parity list.
fn field<'a>(block: &'a str, key: &str) -> Option<&'a str> {
    block.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim() == key).then(|| value.trim().trim_matches('"'))
    })
}

#[test]
fn parity_check_passes() {
    let blocks: Vec<&str> = PARITY_LIST.split("[[setting]]").skip(1).collect();
    let video: Vec<&str> = blocks
        .iter()
        .copied()
        .filter(|block| {
            field(block, "tab") == Some("voice_video") && field(block, "section") == Some("video")
        })
        .collect();
    for id in [
        "voice-video-screen-share-codec",
        "voice-video-screen-share-av1-opt-in",
        "voice-video-screen-share-hevc-opt-in",
        "voice-video-screen-share-preview-behavior",
        "voice-video-screen-share-encoder-controls",
        "section-voice_video-video",
    ] {
        let block = video
            .iter()
            .find(|block| field(block, "id") == Some(id))
            .unwrap_or_else(|| panic!("`{id}` is not in the parity list"));
        assert_eq!(field(block, "status"), Some("done"), "`{id}`");
        assert_eq!(field(block, "owner"), Some("3"), "`{id}`");
    }
    for block in &video {
        let id = field(block, "id").expect("an id");
        let status = field(block, "status").expect("a status");
        if field(block, "note").is_some_and(|note| note.starts_with("Partial")) {
            assert_eq!(status, "done", "`{id}`: a partial setting is built");
        }
    }
}
