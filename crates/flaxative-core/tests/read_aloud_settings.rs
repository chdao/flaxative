//! Read aloud's settings (plan Task 10): synced `enable_tts_command` (49) and `tts_rate` (50),
//! the `[read_aloud]` table, the narrator voices and the speech locale.

use flaxative_core::read_aloud::locale::{english_accent, resolve_voice, speech_locale};
use flaxative_core::read_aloud::settings::{TTS_RATES, snap_rate};
use flaxative_core::read_aloud::voices::{Accent, NarratorVoice};
use flaxative_core::settings::accessibility;
use flaxative_core::settings::local::{Narration, ReadAloudLocal};
use flaxative_core::settings::queue::{PrefsChange, PrefsMember};
use flaxative_core::voice::StoredValue;
use flaxative_core::{App, CoreConfig};
use fluxer_proto::models::settings::UserSettings;
use fluxer_proto::prefs::{SyncedPreferences, wire};
use serde_json::json;
use url::Url;

#[test]
fn rate_snaps() {
    for (rate, expected) in [
        (0.3, 0.1),
        (0.31, 0.5),
        (0.29, 0.1),
        (0.75, 0.5),
        (0.76, 1.0),
        (1.25, 1.0),
        (1.3, 1.5),
        (7.0, 2.0),
        (-3.0, 0.1),
        (f64::NAN, 1.0),
        (f64::INFINITY, 1.0),
    ] {
        assert!(
            (snap_rate(rate) - expected).abs() < f64::EPSILON,
            "{rate} → {}",
            snap_rate(rate)
        );
    }
    for preset in TTS_RATES {
        assert!((snap_rate(preset) - preset).abs() < f64::EPSILON);
    }
}

#[test]
fn values_snap_the_synced_rate_and_read_49() {
    let mut prefs = SyncedPreferences::default();
    PrefsChange::TtsRate(0.4).apply_to(&mut prefs);
    PrefsChange::EnableTtsCommand(false).apply_to(&mut prefs);
    let values = accessibility::values(Some(&prefs.accessibility));
    assert!((values.tts_rate - 0.5).abs() < f64::EPSILON);
    assert!(!values.enable_tts_command);
    let defaults = accessibility::values(None);
    assert!(defaults.enable_tts_command);
    assert!((defaults.tts_rate - 1.0).abs() < f64::EPSILON);
}

/// The members (number, bytes) of the snapshot's accessibility block.
fn members(prefs: &SyncedPreferences) -> Vec<(u32, Vec<u8>)> {
    let raw = prefs.to_bytes();
    let block = wire::fields(&raw)
        .unwrap()
        .into_iter()
        .find(|field| field.number == 1)
        .map(|field| match field.value {
            wire::WireValue::Len(payload) => payload.to_vec(),
            _ => Vec::new(),
        })
        .unwrap_or_default();
    wire::fields(&block)
        .unwrap()
        .into_iter()
        .map(|field| (field.number, field.bytes.to_vec()))
        .collect()
}

#[test]
fn prefs_change_writes_only_the_member() {
    let mut prefs = SyncedPreferences::default();
    PrefsChange::FontSize(18.0).apply_to(&mut prefs);
    PrefsChange::EnableTtsCommand(true).apply_to(&mut prefs);
    let prefs = SyncedPreferences::from_bytes(prefs.to_bytes()).unwrap();
    let before = members(&prefs);
    let mut after_prefs = prefs.clone();
    let change = PrefsChange::TtsRate(1.5);
    assert_eq!(change.member(), PrefsMember::TtsRate);
    change.apply_to(&mut after_prefs);
    let after = members(&after_prefs);
    let changed: Vec<u32> = after
        .iter()
        .filter(|member| !before.contains(member))
        .map(|(number, _)| *number)
        .collect();
    assert_eq!(changed, vec![50]);
    assert!(
        before.iter().all(|member| after.contains(member)),
        "nothing else moved"
    );
    assert_eq!(
        PrefsChange::EnableTtsCommand(false).member(),
        PrefsMember::EnableTtsCommand
    );
}

#[test]
fn local_table_defaults_write_nothing() {
    assert!(ReadAloudLocal::default().stored().is_empty());
    let current = ReadAloudLocal {
        narration: Narration::CurrentChannel,
        ..ReadAloudLocal::default()
    };
    assert_eq!(
        current.stored(),
        vec![("narration", StoredValue::Text("current_channel".to_owned()))]
    );
    let mut read = ReadAloudLocal::default();
    read.apply_stored(current.stored());
    assert_eq!(read, current);
    let all = ReadAloudLocal {
        natural_voice: false,
        narrator_voice: Some(NarratorVoice::BmGeorge),
        narration: Narration::EveryChannel,
    };
    let mut back = ReadAloudLocal::default();
    back.apply_stored(all.stored());
    assert_eq!(back, all);
    assert_eq!(ReadAloudLocal::TABLE, "read_aloud");
}

#[test]
fn unknown_voice_id_reads_none() {
    let mut table = ReadAloudLocal::default();
    table.apply_stored([("narrator_voice", StoredValue::Text("zz_nobody".to_owned()))]);
    assert_eq!(table.narrator_voice, None);
    // Wrong types and unknown modes are ignored.
    let mut table = ReadAloudLocal::default();
    table.apply_stored([
        ("natural_voice", StoredValue::Int(0)),
        ("narration", StoredValue::Text("sometimes".to_owned())),
    ]);
    assert_eq!(table, ReadAloudLocal::default());
}

#[test]
fn voices_are_the_twelve_of_kc() {
    let ids: Vec<&str> = NarratorVoice::ALL.iter().map(|v| v.id()).collect();
    assert_eq!(
        ids,
        [
            "af_heart",
            "af_bella",
            "af_nicole",
            "af_sarah",
            "af_kore",
            "am_michael",
            "am_fenrir",
            "am_puck",
            "bf_emma",
            "bf_isabella",
            "bm_george",
            "bm_fable"
        ]
    );
    for voice in NarratorVoice::ALL {
        assert_eq!(NarratorVoice::parse(voice.id()), Some(voice));
    }
    assert_eq!(
        NarratorVoice::AfHeart.label(),
        "Heart · English (United States)"
    );
    assert_eq!(
        NarratorVoice::BfEmma.label(),
        "Emma · English (United Kingdom)"
    );
}

#[test]
fn resolve_voice_cases() {
    assert_eq!(resolve_voice("en-GB", None), Some(NarratorVoice::BfEmma));
    assert_eq!(resolve_voice("en-US", None), Some(NarratorVoice::AfHeart));
    assert_eq!(
        resolve_voice("en-GB", Some(NarratorVoice::AfHeart)),
        Some(NarratorVoice::AfHeart)
    );
    assert_eq!(resolve_voice("fr", Some(NarratorVoice::AfHeart)), None);
    assert_eq!(resolve_voice("EN_us", None), Some(NarratorVoice::AfHeart));
    assert_eq!(english_accent("en"), Some(Accent::Us));
    assert_eq!(english_accent("en-AU"), Some(Accent::Us));
    assert_eq!(english_accent("en_GB"), Some(Accent::Uk));
    assert_eq!(english_accent("english"), None);
}

#[test]
fn speech_locale_defaults() {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").unwrap(),
    ));
    assert_eq!(speech_locale(&app.session), "en-US");
    app.session.user_settings = Some(UserSettings::from(json!({ "locale": "" })));
    assert_eq!(speech_locale(&app.session), "en-US");
    app.session.user_settings = Some(UserSettings::from(json!({ "locale": "fr" })));
    assert_eq!(speech_locale(&app.session), "fr");
}
