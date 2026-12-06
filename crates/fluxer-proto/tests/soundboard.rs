//! Soundboard, entrance-sound and call REST models and their dispatches, against the fixtures
//! in `fixtures/rest` and `fixtures/gateway` (Voice plan, Task 2).

use std::path::PathBuf;

use fluxer_proto::gateway::{Envelope, GatewayEvent, Opcode, ProtoError};
use fluxer_proto::models::{
    CallEligibility, CallRingRequest, CreateSoundboardSoundRequest, EntranceSound,
    EntranceSoundLibrary, EntranceSoundPlay, EntranceSoundPlayRequest, EntranceSoundSelection,
    RtcRegion, SendSoundboardSoundRequest, SoundboardSound, SoundboardSoundDelete,
    SoundboardSoundList, UpdateSoundboardSoundRequest, VoiceChannelEffectSend,
};
use fluxer_proto::{Snowflake, Timestamp};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const GUILD: &str = "1554245914976059392";
const VOICE_CHANNEL: &str = "1554245927860961280";
const SOUND: &str = "1554260000000000101";
const SOUND_URL: &str = "https://media.fluxer.test/soundboard-sounds/1554245914976059392/9f2c4e6a8b0d1f3a5c7e9b1d3f5a7c9e.mp3";

fn fixture_value(dir: &str, name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(dir)
        .join(format!("{name}.json"));
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {name}: {e}"))
}

fn rest<T: DeserializeOwned>(name: &str) -> T {
    serde_json::from_value(fixture_value("rest", name))
        .unwrap_or_else(|e| panic!("{name} does not fit its model: {e}"))
}

/// The gateway fixture as a dispatch: its `t` and `d` run through `GatewayEvent::from_dispatch`.
fn dispatch(name: &str) -> GatewayEvent {
    let frame: Envelope = serde_json::from_value(fixture_value("gateway", name))
        .unwrap_or_else(|e| panic!("parse {name}: {e}"));
    assert_eq!(frame.op, Opcode::Dispatch, "{name} is not a dispatch frame");
    let t = frame.t.expect("dispatch frame has t");
    GatewayEvent::from_dispatch(&t, frame.d.unwrap_or(Value::Null))
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn sf(id: &str) -> Snowflake {
    id.parse().expect("snowflake")
}

fn airhorn() -> SoundboardSound {
    SoundboardSound {
        sound_id: sf(SOUND),
        guild_id: Some(sf(GUILD)),
        name: "airhorn".to_owned(),
        volume: 0.8,
        emoji_id: None,
        emoji_name: Some("📯".to_owned()),
        user_id: Some(sf("1554240000000000002")),
        available: true,
        duration_ms: 1840,
        content_type: Some("audio/mpeg".to_owned()),
        url: Some(SOUND_URL.to_owned()),
    }
}

#[test]
fn sound_object_roundtrip() {
    let sound: SoundboardSound = rest("soundboard_sound");
    assert_eq!(sound, airhorn());
    // Every member of the fork's object is written back, the nullable ones as `null`.
    assert_eq!(
        serde_json::to_value(&sound).expect("json"),
        fixture_value("rest", "soundboard_sound")
    );

    // `GET /guilds/{id}/soundboard-sounds` wraps the list in `items`.
    let list: SoundboardSoundList = rest("soundboard_sounds");
    assert_eq!(list.items.len(), 2);
    assert_eq!(list.items[0], airhorn());
    assert_eq!(list.items[1].emoji_id, Some(sf("1554250000000000777")));
    assert_eq!(list.items[1].emoji_name, None);
    assert!(!list.items[1].available);

    // A default sound: a small integer id, no guild, no uploader, no file.
    let defaults: Vec<SoundboardSound> = rest("soundboard_default_sounds");
    assert_eq!(defaults.len(), 1);
    assert_eq!(defaults[0].sound_id, Snowflake(1));
    assert_eq!(defaults[0].guild_id, None);
    assert_eq!(defaults[0].user_id, None);
    assert_eq!(defaults[0].url, None);
    assert_eq!(defaults[0].content_type, None);

    // What an older or terser server leaves out takes the fork's defaults; it is not an error.
    let terse: SoundboardSound =
        serde_json::from_value(json!({"sound_id": "7", "name": "blip"})).expect("terse sound");
    assert_eq!(terse.guild_id, None);
    assert!((terse.volume - 1.0).abs() < f64::EPSILON);
    assert!(terse.available);
    assert_eq!(terse.duration_ms, 0);
    // JavaScript writes a whole volume as an integer.
    let whole: SoundboardSound =
        serde_json::from_value(json!({"sound_id": "7", "name": "blip", "volume": 1}))
            .expect("integer volume");
    assert!((whole.volume - 1.0).abs() < f64::EPSILON);

    // The wrong shape is an error, never a panic.
    for bad in [
        json!(null),
        json!([]),
        json!({"name": "no id"}),
        json!({"sound_id": "not a number", "name": "x"}),
        json!({"sound_id": "7", "name": "x", "volume": "loud"}),
        json!({"sound_id": "7", "name": "x", "duration_ms": -5}),
    ] {
        assert!(
            serde_json::from_value::<SoundboardSound>(bad.clone()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn soundboard_dispatches_are_typed() {
    assert_eq!(
        dispatch("guild_soundboard_sound_create"),
        GatewayEvent::GuildSoundboardSoundCreate(airhorn())
    );
    assert_eq!(
        dispatch("guild_soundboard_sound_update"),
        GatewayEvent::GuildSoundboardSoundUpdate(SoundboardSound {
            name: "air horn".to_owned(),
            ..airhorn()
        })
    );
    assert_eq!(
        dispatch("guild_soundboard_sound_delete"),
        GatewayEvent::GuildSoundboardSoundDelete(SoundboardSoundDelete {
            guild_id: sf(GUILD),
            sound_id: sf(SOUND),
        })
    );

    for name in [
        "GUILD_SOUNDBOARD_SOUND_CREATE",
        "GUILD_SOUNDBOARD_SOUND_UPDATE",
        "GUILD_SOUNDBOARD_SOUND_DELETE",
        "VOICE_CHANNEL_EFFECT_SEND",
        "ENTRANCE_SOUND_PLAY",
    ] {
        // A typed dispatch with a payload of the wrong shape is skipped, not fatal.
        for bad in [json!(null), json!("text"), json!({"unrelated": true})] {
            assert!(
                matches!(
                    GatewayEvent::from_dispatch(name, bad.clone()),
                    Err(ProtoError::Malformed { .. })
                ),
                "{name} with {bad}"
            );
        }
    }
}

#[test]
fn effect_send_fixture() {
    let GatewayEvent::VoiceChannelEffectSend(effect) = dispatch("voice_channel_effect_send") else {
        panic!("not a VOICE_CHANNEL_EFFECT_SEND");
    };
    assert_eq!(
        effect,
        VoiceChannelEffectSend {
            channel_id: sf(VOICE_CHANNEL),
            guild_id: Some(sf(GUILD)),
            user_id: sf("1554240000000000002"),
            sound_id: sf(SOUND),
            source_guild_id: Some(sf(GUILD)),
            sound_volume: Some(0.8),
            emoji_id: None,
            emoji_name: Some("📯".to_owned()),
            url: Some(SOUND_URL.to_owned()),
            duration_ms: Some(1840),
            content_type: Some("audio/mpeg".to_owned()),
        }
    );

    // A default sound: no source guild, no file, and the handler of the fork accepts every
    // optional member absent or null.
    let minimal = GatewayEvent::from_dispatch(
        "VOICE_CHANNEL_EFFECT_SEND",
        json!({
            "channel_id": VOICE_CHANNEL,
            "user_id": "1554240000000000002",
            "sound_id": "1",
            "source_guild_id": null,
            "url": null
        }),
    )
    .expect("minimal effect");
    let GatewayEvent::VoiceChannelEffectSend(minimal) = minimal else {
        panic!("not a VOICE_CHANNEL_EFFECT_SEND");
    };
    assert_eq!(minimal.sound_id, Snowflake(1));
    assert_eq!(minimal.guild_id, None);
    assert_eq!(minimal.source_guild_id, None);
    assert_eq!(minimal.sound_volume, None);
    assert_eq!(minimal.url, None);
    assert_eq!(minimal.duration_ms, None);
}

/// A guild sound with a custom emoji, as `SoundboardSendService.ts:toEffectSound` sends it:
/// the emoji by id alone (`emoji_name: null`), an integer volume.
#[test]
fn effect_send_custom_emoji_fixture() {
    let GatewayEvent::VoiceChannelEffectSend(effect) =
        dispatch("voice_channel_effect_send_custom_emoji")
    else {
        panic!("not a VOICE_CHANNEL_EFFECT_SEND");
    };
    assert_eq!(effect.channel_id, sf(VOICE_CHANNEL));
    assert_eq!(effect.user_id, sf("1554240000000000003"));
    assert_eq!(effect.sound_id, sf("1554260000000000102"));
    assert_eq!(effect.emoji_id, Some(sf("1554250000000000777")));
    assert_eq!(effect.emoji_name, None);
    assert_eq!(effect.sound_volume, Some(1.0));
    assert_eq!(effect.duration_ms, Some(300));
}

#[test]
fn entrance_sound_play_fixture() {
    assert_eq!(
        dispatch("entrance_sound_play"),
        GatewayEvent::EntranceSoundPlay(EntranceSoundPlay {
            user_id: sf("1554240000000000002"),
            channel_id: sf(VOICE_CHANNEL),
            guild_id: Some(sf(GUILD)),
            sound_id: sf("1554261000000000201"),
            hash: "5d41402abc4b2a76b9719d911017c592".to_owned(),
            url: "https://media.fluxer.test/entrance-sounds/1554240000000000002/5d41402abc4b2a76b9719d911017c592.mp3".to_owned(),
            duration_ms: 2400,
            content_type: "audio/mpeg".to_owned(),
        })
    );

    // In a DM call the server sends `guild_id: null`.
    let mut dm = fixture_value("gateway", "entrance_sound_play")["d"].clone();
    dm["guild_id"] = Value::Null;
    let GatewayEvent::EntranceSoundPlay(play) =
        GatewayEvent::from_dispatch("ENTRANCE_SOUND_PLAY", dm).expect("dm entrance sound")
    else {
        panic!("not an ENTRANCE_SOUND_PLAY");
    };
    assert_eq!(play.guild_id, None);
}

#[test]
fn entrance_library_regions_and_eligibility() {
    let library: EntranceSoundLibrary = rest("entrance_sounds");
    assert_eq!(
        library.sounds,
        vec![EntranceSound {
            id: sf("1554261000000000201"),
            name: "ta-da".to_owned(),
            hash: "5d41402abc4b2a76b9719d911017c592".to_owned(),
            extension: "mp3".to_owned(),
            content_type: "audio/mpeg".to_owned(),
            duration_ms: 2400,
            size_bytes: 38912,
            url: "https://media.fluxer.test/entrance-sounds/1554240000000000001/5d41402abc4b2a76b9719d911017c592.mp3".to_owned(),
            created_at: "2026-10-20T09:15:42.118Z".parse::<Timestamp>().expect("timestamp"),
        }]
    );
    assert_eq!(
        library.selections,
        vec![
            EntranceSoundSelection {
                scope_id: "global".to_owned(),
                sound_id: sf("1554261000000000201"),
            },
            EntranceSoundSelection {
                scope_id: format!("guild:{GUILD}"),
                sound_id: sf("1554261000000000201"),
            },
        ]
    );
    // A user who never uploaded one.
    let empty: EntranceSoundLibrary = serde_json::from_value(json!({})).expect("empty library");
    assert!(empty.sounds.is_empty() && empty.selections.is_empty());

    let regions: Vec<RtcRegion> = rest("rtc_regions");
    assert_eq!(
        regions[0],
        RtcRegion {
            id: "us-east".to_owned(),
            name: "US East".to_owned(),
            emoji: "🇺🇸".to_owned(),
        }
    );
    assert_eq!(regions.len(), 2);

    let eligibility: CallEligibility = rest("call_eligibility");
    assert_eq!(
        eligibility,
        CallEligibility {
            ringable: true,
            silent: false,
        }
    );
    // The app reads a body without `ringable` as not ringable.
    let terse: CallEligibility = serde_json::from_value(json!({})).expect("terse eligibility");
    assert!(!terse.ringable && !terse.silent);
}

#[test]
fn requests_serialize_as_the_server_expects() {
    assert_eq!(
        serde_json::to_value(CreateSoundboardSoundRequest {
            name: "airhorn".to_owned(),
            sound: "data:audio/mpeg;base64,SUQz".to_owned(),
            volume: None,
            emoji_id: None,
            emoji_name: None,
        })
        .expect("json"),
        json!({"name": "airhorn", "sound": "data:audio/mpeg;base64,SUQz"})
    );
    assert_eq!(
        serde_json::to_value(CreateSoundboardSoundRequest {
            name: "airhorn".to_owned(),
            sound: "SUQz".to_owned(),
            volume: Some(0.5),
            emoji_id: Some(Snowflake(77)),
            emoji_name: Some("📯".to_owned()),
        })
        .expect("json"),
        json!({"name": "airhorn", "sound": "SUQz", "volume": 0.5, "emoji_id": "77", "emoji_name": "📯"})
    );

    // PATCH: a member left out is not changed; `Some(None)` writes the `null` that clears it.
    assert_eq!(
        serde_json::to_value(UpdateSoundboardSoundRequest::default()).expect("json"),
        json!({})
    );
    let update = UpdateSoundboardSoundRequest {
        name: Some("air horn".to_owned()),
        volume: Some(0.25),
        emoji_id: Some(None),
        emoji_name: Some(Some("🎺".to_owned())),
    };
    let wire = serde_json::to_value(&update).expect("json");
    assert_eq!(
        wire,
        json!({"name": "air horn", "volume": 0.25, "emoji_id": null, "emoji_name": "🎺"})
    );
    // The devserver reads what the client writes.
    assert_eq!(
        serde_json::from_value::<UpdateSoundboardSoundRequest>(wire).expect("read back"),
        update
    );

    // `source_guild_id` is left out for default sounds, as the app does.
    assert_eq!(
        serde_json::to_value(SendSoundboardSoundRequest {
            sound_id: Snowflake(1),
            source_guild_id: None,
        })
        .expect("json"),
        json!({"sound_id": "1"})
    );
    assert_eq!(
        serde_json::to_value(SendSoundboardSoundRequest {
            sound_id: sf(SOUND),
            source_guild_id: Some(sf(GUILD)),
        })
        .expect("json"),
        json!({"sound_id": SOUND, "source_guild_id": GUILD})
    );

    assert_eq!(
        serde_json::to_value(EntranceSoundPlayRequest {
            sound_id: sf("1554261000000000201"),
        })
        .expect("json"),
        json!({"sound_id": "1554261000000000201"})
    );

    assert_eq!(
        serde_json::to_value(CallRingRequest { recipients: None }).expect("json"),
        json!({})
    );
    assert_eq!(
        serde_json::to_value(CallRingRequest {
            recipients: Some(vec![Snowflake(5), Snowflake(6)]),
        })
        .expect("json"),
        json!({"recipients": ["5", "6"]})
    );
}

// --- Entrance-sound library requests, scopes and limits (Text chat 55) ---

mod entrance_library {
    use std::time::Duration;

    use fluxer_proto::Snowflake;
    use fluxer_proto::limits::{FEATURE_VOICE_ENTRANCE_SOUNDS, default_limit};
    use fluxer_proto::models::soundboard::{
        ENTRANCE_SOUND_MAX_BYTES, ENTRANCE_SOUND_MAX_DURATION, ENTRANCE_SOUND_MAX_PER_USER,
        ENTRANCE_SOUND_MIN_DURATION, ENTRANCE_SOUND_NAME_MAX_CHARS, EntranceSoundRenameRequest,
        EntranceSoundScope, EntranceSoundSelectionRequest, EntranceSoundUploadRequest,
        SOUNDBOARD_SOUND_MAX_DURATION, SOUNDBOARD_SOUND_MIN_DURATION,
    };
    use serde_json::json;

    const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);

    /// `POST /users/@me/entrance-sounds` reads `{name, audio}` from the JSON body
    /// (`api/user/entrance_sound/EntranceSoundController.ts:72-96`); `audio` is bare base64
    /// (`readBlobAsBase64NoPrefix`), no `data:` prefix.
    #[test]
    fn entrance_upload_request_shape() {
        let request = EntranceSoundUploadRequest {
            name: "Door".to_owned(),
            audio: "SUQzBAAAAAAA".to_owned(),
        };
        assert_eq!(
            serde_json::to_value(&request).expect("serialize"),
            json!({"name": "Door", "audio": "SUQzBAAAAAAA"})
        );
        let back: EntranceSoundUploadRequest =
            serde_json::from_value(json!({"name": "Door", "audio": "SUQzBAAAAAAA"}))
                .expect("deserialize");
        assert_eq!(back, request);

        let rename = EntranceSoundRenameRequest {
            name: "Knock".to_owned(),
        };
        assert_eq!(
            serde_json::to_value(&rename).expect("serialize"),
            json!({"name": "Knock"})
        );
    }

    /// The server requires `sound_id`, `null` to clear (`EntranceSoundSchemas.ts`).
    #[test]
    fn selection_request_clear_serialises_null_sound_id() {
        let clear = EntranceSoundSelectionRequest {
            scope_id: "global".to_owned(),
            sound_id: None,
        };
        assert_eq!(
            serde_json::to_value(&clear).expect("serialize"),
            json!({"scope_id": "global", "sound_id": null})
        );
        let set = EntranceSoundSelectionRequest {
            scope_id: format!("guild:{GUILD}"),
            sound_id: Some(Snowflake(1_554_261_000_000_000_201)),
        };
        assert_eq!(
            serde_json::to_value(&set).expect("serialize"),
            json!({"scope_id": "guild:1554245914976059392", "sound_id": "1554261000000000201"})
        );
    }

    #[test]
    fn scope_ids_round_trip() {
        let cases = [
            (EntranceSoundScope::Global, "global"),
            (EntranceSoundScope::Guilds, "guilds"),
            (EntranceSoundScope::Dms, "dms"),
            (
                EntranceSoundScope::Guild(GUILD),
                "guild:1554245914976059392",
            ),
        ];
        for (scope, id) in cases {
            assert_eq!(scope.id(), id);
            assert_eq!(EntranceSoundScope::parse(id), Some(scope));
        }
    }

    #[test]
    fn scope_parse_rejects_unknown_and_empty_guild() {
        for id in [
            "",
            "guild:",
            "guild",
            "Global",
            "user",
            "guild:abc",
            "guild:-1",
            " global",
            "guild:99999999999999999999999",
        ] {
            assert_eq!(EntranceSoundScope::parse(id), None, "{id:?}");
        }
    }

    /// `getEntranceSoundFallbackScopes` (`EntranceSoundScopes.ts:65-74`).
    #[test]
    fn scope_fallbacks_match_the_original() {
        use EntranceSoundScope::{Dms, Global, Guild, Guilds};
        assert_eq!(Global.fallbacks(), vec![Global]);
        assert_eq!(Guilds.fallbacks(), vec![Guilds, Global]);
        assert_eq!(Dms.fallbacks(), vec![Dms, Global]);
        assert_eq!(Guild(GUILD).fallbacks(), vec![Guild(GUILD), Guilds, Global]);
    }

    #[test]
    fn for_voice_without_guild_is_dms() {
        assert_eq!(EntranceSoundScope::for_voice(None), EntranceSoundScope::Dms);
        assert_eq!(
            EntranceSoundScope::for_voice(Some(GUILD)),
            EntranceSoundScope::Guild(GUILD)
        );
    }

    /// `packages/constants/src/{EntranceSoundConstants,SoundboardConstants}.ts`.
    #[test]
    fn entrance_limits_match_the_server_constants() {
        assert_eq!(ENTRANCE_SOUND_MAX_PER_USER, 8);
        assert_eq!(ENTRANCE_SOUND_MAX_BYTES, 1024 * 1024);
        assert_eq!(ENTRANCE_SOUND_MAX_DURATION, Duration::from_millis(5200));
        assert_eq!(ENTRANCE_SOUND_MIN_DURATION, Duration::from_millis(100));
        assert_eq!(ENTRANCE_SOUND_NAME_MAX_CHARS, 32);
        assert_eq!(SOUNDBOARD_SOUND_MAX_DURATION, Duration::from_secs(30));
        assert_eq!(SOUNDBOARD_SOUND_MIN_DURATION, Duration::from_millis(100));
        assert_eq!(
            FEATURE_VOICE_ENTRANCE_SOUNDS,
            "feature_voice_entrance_sounds"
        );
        assert_eq!(default_limit(FEATURE_VOICE_ENTRANCE_SOUNDS), Some(0.0));
    }
}

/// `features.soundboard` of the discovery document (#1407): present, it says whether the
/// instance has the soundboard; absent or not a boolean, the document does not say (the
/// client then probes `GET /soundboard-default-sounds`).
#[test]
fn well_known_soundboard_is_read_only_when_it_is_a_boolean() {
    use fluxer_proto::WellKnown;
    let mut doc = fixture_value("rest", "well_known");
    for (value, expected) in [
        (Some(json!(true)), Some(true)),
        (Some(json!(false)), Some(false)),
        (Some(json!(null)), None),
        (Some(json!("true")), None),
        (Some(json!(1)), None),
        (None, None),
    ] {
        let features = doc["features"].as_object_mut().expect("features");
        match &value {
            Some(value) => {
                features.insert("soundboard".to_owned(), value.clone());
            }
            None => {
                features.remove("soundboard");
            }
        }
        let parsed: WellKnown = serde_json::from_value(doc.clone()).expect("discovery");
        assert_eq!(parsed.soundboard(), expected, "{value:?}");
    }
    // The fixtures' instance is the fork's, which has the soundboard.
    let fixture: WellKnown =
        serde_json::from_value(fixture_value("rest", "well_known")).expect("discovery");
    assert_eq!(fixture.soundboard(), Some(true));
}
