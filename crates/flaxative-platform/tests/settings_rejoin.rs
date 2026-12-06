//! The `[rejoin_voice]` table of `settings.toml` (#784): the voice channel the next start
//! joins again after the updater's restart, in a temporary directory.

use std::fs;

use flaxative_core::client::AccountKey;
use flaxative_core::persist::VoiceRejoin;
use flaxative_platform::{Paths, settings};
use fluxer_proto::Snowflake;

const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);

fn write(paths: &Paths, text: &str) {
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    fs::write(settings::file(paths), text).expect("write");
}

#[test]
fn rejoin_voice_round_trip() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    let fresh = settings::load(&paths);
    assert_eq!(fresh.rejoin_voice, None, "a fresh profile has none");
    let text = fs::read_to_string(settings::file(&paths)).expect("read");
    assert!(!text.contains("rejoin_voice"), "nothing written: {text}");

    for rejoin in [
        VoiceRejoin {
            user_id: CHARLIE,
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
            self_mute: true,
            self_deaf: false,
            at_ms: 1_794_916_800_000,
            account: None,
        },
        VoiceRejoin {
            user_id: CHARLIE,
            guild_id: None,
            channel_id: DM,
            self_mute: true,
            self_deaf: true,
            at_ms: 1_794_916_800_123,
            account: None,
        },
    ] {
        let mut local = settings::load(&paths);
        local.rejoin_voice = Some(Box::new(rejoin));
        settings::save(&paths, &local).expect("save");
        let text = fs::read_to_string(settings::file(&paths)).expect("read");
        assert!(text.contains("[rejoin_voice]"), "{text}");
        let loaded = settings::load(&paths);
        assert_eq!(loaded.rejoin_voice.as_deref(), Some(&rejoin), "{text}");
        // The rest of the file is what it was.
        assert_eq!(loaded.installation_id, local.installation_id);
        assert_eq!(loaded.status_api.token, local.status_api.token);
    }

    // Consumed: written back without it.
    let mut local = settings::load(&paths);
    local.rejoin_voice = None;
    settings::save(&paths, &local).expect("save");
    let text = fs::read_to_string(settings::file(&paths)).expect("read");
    assert!(!text.contains("rejoin_voice"), "{text}");
    assert_eq!(settings::load(&paths).rejoin_voice, None);
}

/// The account whose call it was is kept (multi-instance plan, Task 25); one that cannot be
/// read is none, and the rest of the intent stays.
#[test]
fn rejoin_voice_keeps_the_account() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    let rejoin = VoiceRejoin {
        user_id: CHARLIE,
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
        self_mute: false,
        self_deaf: false,
        at_ms: 1_794_916_800_000,
        account: AccountKey::from_stored(2),
    };
    let mut local = settings::load(&paths);
    local.rejoin_voice = Some(Box::new(rejoin));
    settings::save(&paths, &local).expect("save");
    let text = fs::read_to_string(settings::file(&paths)).expect("read");
    assert!(text.contains("account = 2"), "{text}");
    assert_eq!(
        settings::load(&paths).rejoin_voice.as_deref(),
        Some(&rejoin)
    );

    for bad in ["account = 0", "account = \"a2\"", "account = -1"] {
        write(
            &paths,
            &format!(
                "[rejoin_voice]\nuser_id = \"1554240000000000001\"\nguild_id = \"@me\"\nchannel_id = \"1554246065299914752\"\nself_mute = false\nself_deaf = false\nat_ms = 1\n{bad}\n"
            ),
        );
        let loaded = settings::load(&paths)
            .rejoin_voice
            .expect("still an intent");
        assert_eq!(loaded.account, None, "{bad}");
        assert_eq!(loaded.channel_id, DM, "{bad}");
    }
}

#[test]
fn a_rejoin_that_cannot_be_read_is_none() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    for bad in [
        // A value missing.
        "user_id = \"1554240000000000001\"\nguild_id = \"@me\"\nself_mute = false\nself_deaf = false\nat_ms = 1",
        // A value of the wrong type.
        "user_id = \"1554240000000000001\"\nguild_id = \"@me\"\nchannel_id = 5\nself_mute = false\nself_deaf = false\nat_ms = 1",
        "user_id = \"x\"\nguild_id = \"@me\"\nchannel_id = \"1\"\nself_mute = false\nself_deaf = false\nat_ms = 1",
        "user_id = \"1\"\nguild_id = \"1\"\nchannel_id = \"1\"\nself_mute = \"no\"\nself_deaf = false\nat_ms = 1",
        "user_id = \"1\"\nguild_id = \"1\"\nchannel_id = \"1\"\nself_mute = false\nself_deaf = false\nat_ms = -5",
    ] {
        write(
            &paths,
            &format!("sidebar_width = 300\n\n[rejoin_voice]\n{bad}\n"),
        );
        let loaded = settings::load(&paths);
        assert_eq!(loaded.rejoin_voice, None, "{bad}");
        assert_eq!(loaded.sidebar_width, 300, "the rest of the file stays");
        assert!(
            !settings::file(&paths).with_extension("toml.bad").exists(),
            "the file was not set aside"
        );
    }
    // Not a table at all.
    write(&paths, "sidebar_width = 300\nrejoin_voice = \"Hangout\"\n");
    let loaded = settings::load(&paths);
    assert_eq!(loaded.rejoin_voice, None);
    assert_eq!(loaded.sidebar_width, 300);
}
