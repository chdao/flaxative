//! The camera background's two settings (camera backgrounds plan, Task 6; spec §5.1, D6):
//! `background_image_id` and `background_blur_strength`, kept on the machine like "Mirror
//! camera", their defaults, the settings file round trip and their ranges.

use flaxative_core::voice::camera::backgrounds::{
    BackgroundEntry, BackgroundId, MediaKind, effective_background,
};
use flaxative_core::voice::settings::{BLUR_STRENGTH_DEFAULT, BLUR_STRENGTH_MAX, CameraBackground};
use flaxative_core::voice::{StoredValue, VoiceSettingChange, VoiceSettings};
use flaxative_core::{App, CoreConfig, CoreEvent, UserAction};
use url::Url;

const ID: &str = "0123456789abcdef";

fn id(text: &str) -> BackgroundId {
    BackgroundId(text.to_owned())
}

/// The value the settings file holds for `name`.
fn stored(settings: &VoiceSettings, name: &str) -> Option<StoredValue> {
    settings
        .stored()
        .into_iter()
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value)
}

#[test]
fn defaults_are_none_and_50() {
    let settings = VoiceSettings::default();
    assert_eq!(settings.video.background, CameraBackground::None);
    assert_eq!(settings.video.background_blur_strength, 50);
    assert_eq!(BLUR_STRENGTH_DEFAULT, 50);
    assert_eq!(BLUR_STRENGTH_MAX, 100);
    assert_eq!(
        stored(&settings, "background_image_id"),
        Some(StoredValue::Text("none".to_owned()))
    );
    assert_eq!(
        stored(&settings, "background_blur_strength"),
        Some(StoredValue::Int(50))
    );
}

#[test]
fn stored_round_trip() {
    for background in [
        CameraBackground::None,
        CameraBackground::Blur,
        CameraBackground::Image(id(ID)),
    ] {
        for strength in [0, 37, 100] {
            let mut settings = VoiceSettings::default();
            settings.video.background = background.clone();
            settings.video.background_blur_strength = strength;
            let back = VoiceSettings::from_stored(settings.stored());
            assert_eq!(back, settings, "{background:?} {strength}");
            assert_eq!(back.video.background, background);
            assert_eq!(back.video.background_blur_strength, strength);
        }
    }
    let blur =
        VoiceSettings::from_stored([("background_image_id", StoredValue::Text("blur".to_owned()))]);
    assert_eq!(blur.video.background, CameraBackground::Blur);
    let custom =
        VoiceSettings::from_stored([("background_image_id", StoredValue::Text(ID.to_owned()))]);
    assert_eq!(custom.video.background, CameraBackground::Image(id(ID)));
}

#[test]
fn strength_is_clamped_on_load_and_on_change() {
    let loaded = VoiceSettings::from_stored([("background_blur_strength", StoredValue::Int(200))]);
    assert_eq!(loaded.video.background_blur_strength, 100);
    let negative = VoiceSettings::from_stored([("background_blur_strength", StoredValue::Int(-5))]);
    assert_eq!(negative.video.background_blur_strength, 0);
    let text = VoiceSettings::from_stored([(
        "background_blur_strength",
        StoredValue::Text("strong".to_owned()),
    )]);
    assert_eq!(text.video.background_blur_strength, 50);

    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SetVoiceSetting(
        VoiceSettingChange::BackgroundBlurStrength(200),
    )));
    assert_eq!(
        app.machine.voice.settings.video.background_blur_strength,
        100
    );
    app.apply(CoreEvent::User(UserAction::SetVoiceSetting(
        VoiceSettingChange::BackgroundBlurStrength(20),
    )));
    assert_eq!(
        app.machine.voice.settings.video.background_blur_strength,
        20
    );
    app.apply(CoreEvent::User(UserAction::SetVoiceSetting(
        VoiceSettingChange::CameraBackground(CameraBackground::Blur),
    )));
    assert_eq!(
        app.machine.voice.settings.video.background,
        CameraBackground::Blur
    );
    // Loaded settings are brought into range too.
    let mut wide = VoiceSettings::default();
    wide.video.background_blur_strength = 250;
    assert_eq!(wide.normalized().video.background_blur_strength, 100);

    // Nothing the file says about the background can be anything but the three kinds.
    for value in [
        StoredValue::Int(3),
        StoredValue::Bool(true),
        StoredValue::Text(String::new()),
    ] {
        let loaded = VoiceSettings::from_stored([("background_image_id", value.clone())]);
        assert_eq!(loaded.video.background, CameraBackground::None, "{value:?}");
    }
}

#[test]
fn an_unknown_stored_id_reads_as_none_and_stays_stored() {
    let settings =
        VoiceSettings::from_stored([("background_image_id", StoredValue::Text(ID.to_owned()))]);
    let known = [BackgroundEntry {
        id: id("fedcba9876543210"),
        created_at_ms: 1,
        kind: MediaKind::Static,
    }];
    assert_eq!(
        effective_background(&settings.video, &known),
        CameraBackground::None
    );
    assert_eq!(
        effective_background(&settings.video, &[]),
        CameraBackground::None
    );
    // Kept as it was: a gallery that holds it again (another account's list, a restore)
    // selects it again.
    assert_eq!(settings.video.background, CameraBackground::Image(id(ID)));
    assert_eq!(
        stored(&settings, "background_image_id"),
        Some(StoredValue::Text(ID.to_owned()))
    );
    let present = [BackgroundEntry {
        id: id(ID),
        created_at_ms: 2,
        kind: MediaKind::Video,
    }];
    assert_eq!(
        effective_background(&settings.video, &present),
        CameraBackground::Image(id(ID))
    );
    // "none" and "blur" need no entry.
    let mut blur = settings.clone();
    blur.video.background = CameraBackground::Blur;
    assert_eq!(
        effective_background(&blur.video, &[]),
        CameraBackground::Blur
    );
}
