//! The voice settings a released profile holds only when the user chose them (the entries
//! `VoiceSettings::stored` writes only for `Some`, or for a list that is not empty) survive
//! the upgrade to the per-account layout and every save and load of the machine's half
//! after it. The Q8 rehearsal on a copy of a real profile reported `noise_suppression`,
//! `stereo_microphone` and `stream_output_device` missing from both new files; these tests
//! show the upgrade and the per-account layout keep them, and that the one way to lose
//! exactly those keys is a `settings.toml` that is gone (rehearsal step 4), whose machine
//! half is rebuilt from the defaults.

use std::fs;
use std::path::Path;

use flaxative_core::client::AccountKey;
use flaxative_core::machine::settings::AccountsStored;
use flaxative_core::voice::{DeviceId, NoiseSuppressionBackend, VoiceSettings};
use flaxative_platform::accounts::{load_client, save_machine};
use flaxative_platform::upgrade::{UpgradeOutcome, upgrade_if_needed};
use flaxative_platform::{Paths, settings};

const SETTINGS: &str = include_str!("../../../fixtures/upgrade/one_account/settings.toml");

/// The fixture's `[voice.settings]` with every entry `stored()` writes only when it is set.
fn optional_voice_entries(stereo: bool) -> String {
    format!(
        "noise_suppression = \"deep_filter\"\n\
         stereo_microphone = {stereo}\n\
         stream_output_device = \"pipewire:test-device\"\n\
         ptt_key = \"F13\"\n\
         screen_share_bitrate = 4000000\n\
         screen_share_encoder_gpu = \"gpu-0\"\n\
         screen_share_audio_include_sources = \"application.name=Game\"\n\
         screen_share_audio_exclude_sources = \"application.name=Chat\"\n\
         window_share_audio_include_sources = \"application.name=Player\"\n\
         screen_share_audio_device_id = \"pipewire:capture\"\n"
    )
}

fn old_layout_install(root: &Path, stereo: bool) -> Paths {
    let paths = Paths::under(root);
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    let text = SETTINGS.replacen(
        "[voice.settings]\n",
        &format!("[voice.settings]\n{}", optional_voice_entries(stereo)),
        1,
    );
    assert_ne!(text, SETTINGS, "the fixture has a [voice.settings] table");
    fs::write(settings::file(&paths), text).expect("settings.toml");
    paths
}

fn assert_optional_voice_settings(voice: &VoiceSettings, stereo: bool, context: &str) {
    assert_eq!(
        voice.noise_suppression,
        Some(NoiseSuppressionBackend::DeepFilter),
        "noise_suppression {context}"
    );
    assert_eq!(
        voice.stereo_microphone,
        Some(stereo),
        "stereo_microphone {context}"
    );
    assert_eq!(
        voice.stream_output_device,
        Some(DeviceId("pipewire:test-device".to_owned())),
        "stream_output_device {context}"
    );
    assert_eq!(voice.ptt_key.as_deref(), Some("F13"), "ptt_key {context}");
    let video = &voice.video;
    assert_eq!(
        video.screen_share_bitrate,
        Some(4_000_000),
        "bitrate {context}"
    );
    assert_eq!(video.encoder_gpu.as_deref(), Some("gpu-0"), "gpu {context}");
    assert_eq!(
        video.audio_include_sources.len(),
        1,
        "include sources {context}"
    );
    assert_eq!(
        video.audio_exclude_sources.len(),
        1,
        "exclude sources {context}"
    );
    assert_eq!(
        video.window_audio_include_sources.len(),
        1,
        "window sources {context}"
    );
    assert_eq!(
        video.device_audio_input.as_deref(),
        Some("pipewire:capture"),
        "device audio input {context}"
    );
}

fn assert_file_has_optional_entries(paths: &Paths, stereo: bool) {
    let text = fs::read_to_string(settings::file(paths)).expect("settings.toml");
    let file: toml::Table = text.parse().expect("TOML");
    let voice = file["voice"]["settings"]
        .as_table()
        .expect("[voice.settings]");
    assert_eq!(voice["noise_suppression"].as_str(), Some("deep_filter"));
    assert_eq!(voice["stereo_microphone"].as_bool(), Some(stereo));
    assert_eq!(
        voice["stream_output_device"].as_str(),
        Some("pipewire:test-device")
    );
    for name in [
        "ptt_key",
        "screen_share_bitrate",
        "screen_share_encoder_gpu",
        "screen_share_audio_include_sources",
        "screen_share_audio_exclude_sources",
        "window_share_audio_include_sources",
        "screen_share_audio_device_id",
    ] {
        assert!(voice.contains_key(name), "{name} in the new settings.toml");
    }
}

#[test]
fn the_released_load_reads_the_optional_voice_settings() {
    for stereo in [false, true] {
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = old_layout_install(dir.path(), stereo);
        let loaded = settings::load(&paths);
        assert_optional_voice_settings(&loaded.voice_settings, stereo, "in the old layout");
    }
}

#[test]
fn upgrade_keeps_the_optional_voice_settings() {
    for stereo in [false, true] {
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = old_layout_install(dir.path(), stereo);
        assert!(matches!(
            upgrade_if_needed(&paths),
            UpgradeOutcome::Upgraded { .. }
        ));
        assert_file_has_optional_entries(&paths, stereo);
        let client = load_client(&paths).expect("the per-account layout");
        assert_optional_voice_settings(&client.machine.voice_settings, stereo, "after the upgrade");
        // A second start reads (and may write back) the same.
        let again = load_client(&paths).expect("the per-account layout");
        assert_eq!(again.machine, client.machine);
        assert_file_has_optional_entries(&paths, stereo);
    }
}

#[test]
fn the_machine_half_keeps_the_optional_voice_settings_across_save_and_load() {
    for stereo in [false, true] {
        // The settings as the released build loads them, split, and the machine half saved
        // in the new layout as every later start does.
        let source = tempfile::tempdir().expect("temp dir");
        let loaded = settings::load(&old_layout_install(source.path(), stereo));
        let (machine, local) = loaded.split();
        let dir = tempfile::tempdir().expect("temp dir");
        let paths = Paths::under(dir.path());
        let identity = flaxative_platform::accounts::AccountIdentity {
            record: flaxative_core::machine::settings::AccountRecord {
                key: AccountKey::FIRST,
                instance: local.instance_url.clone(),
                user_id: None,
                username: None,
                avatar: None,
                collapsed: false,
            },
            released_token: false,
        };
        flaxative_platform::accounts::save_account_local(&paths, &identity, &local)
            .expect("account.toml");
        let accounts = AccountsStored {
            accounts: vec![identity.record.clone()],
            front: Some(AccountKey::FIRST),
            next_key: 2,
            last_instance: None,
        };
        save_machine(&paths, &machine, &accounts).expect("settings.toml");
        assert_file_has_optional_entries(&paths, stereo);
        let client = load_client(&paths).expect("the per-account layout");
        assert_optional_voice_settings(&client.machine.voice_settings, stereo, "after a save");
        let mut expected = machine.clone();
        expected.utc_offset_minutes = client.machine.utc_offset_minutes;
        assert_eq!(client.machine, expected);
    }
}

/// Every leaf key of a TOML file, as dotted paths.
fn leaf_keys(path: &Path) -> std::collections::BTreeSet<String> {
    fn walk(prefix: &str, value: &toml::Value, out: &mut std::collections::BTreeSet<String>) {
        match value {
            toml::Value::Table(table) => {
                for (name, value) in table {
                    let path = if prefix.is_empty() {
                        name.clone()
                    } else {
                        format!("{prefix}.{name}")
                    };
                    walk(&path, value, out);
                }
            }
            _ => {
                out.insert(prefix.to_owned());
            }
        }
    }
    let table: toml::Table = fs::read_to_string(path)
        .expect("the file")
        .parse()
        .expect("TOML");
    let mut out = std::collections::BTreeSet::new();
    walk("", &toml::Value::Table(table), &mut out);
    out
}

/// The backup's keys that are in neither new file.
fn missing_keys(paths: &Paths) -> Vec<String> {
    let backup = leaf_keys(&flaxative_platform::upgrade::backup_file(paths));
    let machine = leaf_keys(&settings::file(paths));
    let account = leaf_keys(
        &flaxative_platform::accounts::account_config_dir(paths, AccountKey::FIRST)
            .join("account.toml"),
    );
    backup
        .into_iter()
        .filter(|key| !machine.contains(key) && !account.contains(key))
        .collect()
}

/// Intended, and the signature the first Q8 rehearsal reported: once `settings.toml` is gone
/// (the rehearsal's step 4 deletes it), the account folders are read again and the machine's
/// half is rebuilt from the defaults, since nothing holds it any more. A key-by-key
/// comparison of that file with the backup then finds only the entries the defaults do not
/// write (the voice settings written only when chosen, `[rejoin_voice]`) "lost"; every other
/// key is there, with its default value. Right after the upgrade nothing is missing but the
/// instance URL, which the account list holds now.
#[test]
fn a_lost_settings_file_rebuilds_the_machine_half_from_the_defaults() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = old_layout_install(dir.path(), false);
    assert!(matches!(
        upgrade_if_needed(&paths),
        UpgradeOutcome::Upgraded { .. }
    ));
    assert_eq!(missing_keys(&paths), vec!["instance_url".to_owned()]);

    let before = load_client(&paths).expect("the per-account layout");
    let account_file = flaxative_platform::accounts::account_config_dir(&paths, AccountKey::FIRST)
        .join("account.toml");
    let account_text = fs::read(&account_file).expect("account.toml");
    fs::remove_file(settings::file(&paths)).expect("delete settings.toml");
    let after = load_client(&paths).expect("the folders' layout");
    assert_eq!(*after.machine.voice_settings, VoiceSettings::default());
    assert_ne!(
        after.machine.installation_id,
        before.machine.installation_id
    );
    assert_eq!(
        fs::read(&account_file).expect("account.toml"),
        account_text,
        "the account's half is kept"
    );
    let mut missing = missing_keys(&paths);
    missing.retain(|key| !key.starts_with("rejoin_voice."));
    assert_eq!(
        missing,
        [
            "instance_url",
            "voice.settings.noise_suppression",
            "voice.settings.ptt_key",
            "voice.settings.screen_share_audio_device_id",
            "voice.settings.screen_share_audio_exclude_sources",
            "voice.settings.screen_share_audio_include_sources",
            "voice.settings.screen_share_bitrate",
            "voice.settings.screen_share_encoder_gpu",
            "voice.settings.stereo_microphone",
            "voice.settings.stream_output_device",
            "voice.settings.window_share_audio_include_sources",
        ]
    );
}
