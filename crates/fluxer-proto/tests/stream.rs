//! Stream keys, the viewer keys of voice states and op 4, and the preview upload URL
//! (Screen share plan, Task 7; spec §3.2, §3.6, §5).

use std::path::PathBuf;

use fluxer_proto::gateway::{Envelope, GatewayEvent, Opcode, VoiceState, VoiceStateUpdateParams};
use fluxer_proto::stream::{ParseStreamKeyError, StreamKey, StreamPreviewUploadUrl, StreamScope};
use fluxer_proto::{Snowflake, Timestamp};
use secrecy::ExposeSecret;
use serde_json::{Value, json};

const GUILD: &str = "1554245914976059392";
const VOICE_CHANNEL: &str = "1554245927860961280";
const DM_CHANNEL: &str = "1554250000000000001";

fn sf(id: &str) -> Snowflake {
    id.parse().expect("snowflake")
}

fn fixture_text(dir: &str, name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(dir)
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn gateway_fixture(name: &str) -> Value {
    serde_json::from_str(&fixture_text("gateway", &format!("{name}.json")))
        .unwrap_or_else(|e| panic!("parse {name}: {e}"))
}

#[test]
fn stream_key_forms_round_trip() {
    // `getStreamKey` of the fork: guild, DM, and no channel at all.
    let guild = StreamKey::new(Some(sf(GUILD)), Some(sf(VOICE_CHANNEL)), "amber-kestrel");
    assert_eq!(
        guild,
        StreamKey {
            scope: StreamScope::Guild(sf(GUILD)),
            channel_id: Some(sf(VOICE_CHANNEL)),
            connection_id: "amber-kestrel".to_owned(),
        }
    );
    assert_eq!(
        guild.to_string(),
        format!("{GUILD}:{VOICE_CHANNEL}:amber-kestrel")
    );

    let dm = StreamKey::new(None, Some(sf(DM_CHANNEL)), "quiet-otter".to_owned());
    assert_eq!(dm.scope, StreamScope::Dm);
    assert_eq!(dm.to_string(), format!("dm:{DM_CHANNEL}:quiet-otter"));

    let orphan = StreamKey::new(Some(sf(GUILD)), None, "quiet-otter");
    assert_eq!(orphan.scope, StreamScope::Orphan);
    assert_eq!(orphan.channel_id, None);
    assert_eq!(orphan.to_string(), "stream:quiet-otter");

    for key in [&guild, &dm, &orphan] {
        let text = key.to_string();
        assert_eq!(&text.parse::<StreamKey>().expect("parses"), key, "{text}");
        // Keys travel as strings in JSON (stream audio prefs, recordings).
        let wire = serde_json::to_value(key).expect("json");
        assert_eq!(wire, Value::String(text.clone()));
        assert_eq!(
            &serde_json::from_value::<StreamKey>(wire).expect("read back"),
            key
        );
    }

    // `@me` is the fork's alias for "no guild": it reads as a DM key and is written as one.
    let me: StreamKey = format!("@me:{DM_CHANNEL}:quiet-otter")
        .parse()
        .expect("@me key");
    assert_eq!(me, dm);

    // `parseStreamKey` rejects anything but 2 or 3 parts; the channel and guild must be
    // snowflakes and the connection id must be there.
    for bad in [
        "",
        "amber-kestrel",
        "stream:",
        "dm:quiet-otter",
        "a:b:c:d",
        "dm:not-a-channel:quiet-otter",
        "nope:1554245927860961280:quiet-otter",
        "1554245914976059392:1554245927860961280:",
        "1554245914976059392::amber-kestrel",
        "other:quiet-otter",
    ] {
        assert!(
            bad.parse::<StreamKey>().is_err(),
            "{bad:?} must not parse as a stream key"
        );
    }
    let error: ParseStreamKeyError = "a:b:c:d".parse::<StreamKey>().expect_err("four parts");
    assert!(error.to_string().contains("a:b:c:d"), "{error}");
}

#[test]
fn orphan_key_parses_but_is_flagged() {
    let orphan: StreamKey = "stream:quiet-otter".parse().expect("orphan key parses");
    assert_eq!(orphan.scope, StreamScope::Orphan);
    assert_eq!(orphan.channel_id, None);
    assert_eq!(orphan.connection_id, "quiet-otter");
    // The gateway and the API need three parts: an orphan key is never sent.
    assert!(orphan.is_orphan());
    assert!(!orphan.is_sendable());

    let guild: StreamKey = format!("{GUILD}:{VOICE_CHANNEL}:amber-kestrel")
        .parse()
        .expect("guild key");
    assert!(!guild.is_orphan() && guild.is_sendable());
    let dm: StreamKey = format!("dm:{DM_CHANNEL}:amber-kestrel")
        .parse()
        .expect("dm key");
    assert!(!dm.is_orphan() && dm.is_sendable());
    assert_eq!(guild.guild_id(), Some(sf(GUILD)));
    assert_eq!(dm.guild_id(), None);
    assert_eq!(orphan.guild_id(), None);
}

#[test]
fn viewer_keys_absent_vs_empty() {
    let base = json!({
        "guild_id": GUILD,
        "channel_id": VOICE_CHANNEL,
        "user_id": "1554240000000000003",
        "connection_id": "quiet-otter",
    });

    // Absent: the client does not know what the connection watches (it counts as a viewer
    // in codec selection, spec §3.4).
    let absent: VoiceState = serde_json::from_value(base.clone()).expect("absent");
    assert_eq!(absent.viewer_stream_keys, None);
    assert!(
        serde_json::to_value(&absent)
            .expect("json")
            .get("viewer_stream_keys")
            .is_none(),
        "an absent list is written back absent"
    );

    // Empty: it watches nothing.
    let mut with_empty = base.clone();
    with_empty["viewer_stream_keys"] = json!([]);
    let empty: VoiceState = serde_json::from_value(with_empty.clone()).expect("empty");
    assert_eq!(empty.viewer_stream_keys, Some(Vec::new()));
    assert_ne!(absent, empty);
    assert_eq!(
        serde_json::to_value(&empty).expect("json")["viewer_stream_keys"],
        json!([])
    );

    // `null` is read like an absent list.
    let mut with_null = base.clone();
    with_null["viewer_stream_keys"] = Value::Null;
    let null: VoiceState = serde_json::from_value(with_null).expect("null");
    assert_eq!(null.viewer_stream_keys, None);

    // The dispatch fixture of a sharer that watches itself.
    let frame: Envelope =
        serde_json::from_value(gateway_fixture("voice_stream_state_update")).expect("frame");
    let GatewayEvent::VoiceStateUpdate(state) =
        GatewayEvent::from_dispatch(frame.t.as_deref().expect("t"), frame.d.clone().expect("d"))
            .expect("dispatch")
    else {
        panic!("not a VOICE_STATE_UPDATE");
    };
    assert!(state.self_stream);
    let own_key = format!("{GUILD}:{VOICE_CHANNEL}:amber-kestrel");
    assert_eq!(state.viewer_stream_keys, Some(vec![own_key]));
    let wire = serde_json::to_value(&*state).expect("json");
    assert_eq!(
        wire["viewer_stream_keys"],
        frame.d.expect("d")["viewer_stream_keys"]
    );
    assert_eq!(
        serde_json::from_value::<VoiceState>(wire).expect("read back"),
        *state,
        "what the store keeps reads back the same"
    );
}

/// The four op 4 forms of a screen share: the sharer's first op 4 (`self_stream: true` after
/// the publication), its second (its own key added), a viewer of two streams, and a DM
/// viewer. Built from parameters, each must equal its fixture byte for byte.
#[test]
fn op4_sharer_and_viewer_fixtures_serialise_like_the_fork() {
    let own = StreamKey::new(Some(sf(GUILD)), Some(sf(VOICE_CHANNEL)), "amber-kestrel");
    let other = StreamKey::new(Some(sf(GUILD)), Some(sf(VOICE_CHANNEL)), "quiet-otter");
    let dm_other = StreamKey::new(None, Some(sf(DM_CHANNEL)), "quiet-otter");

    let live = VoiceStateUpdateParams {
        self_stream: true,
        connection_id: Some("amber-kestrel".to_owned()),
        ..VoiceStateUpdateParams::join(Some(sf(GUILD)), sf(VOICE_CHANNEL), false, false)
    };
    let own_key = VoiceStateUpdateParams {
        viewer_stream_keys: vec![own.to_string()],
        ..live.clone()
    };
    let viewer = VoiceStateUpdateParams {
        self_mute: true,
        viewer_stream_keys: vec![other.to_string(), own.to_string()],
        connection_id: Some("silver-heron".to_owned()),
        ..VoiceStateUpdateParams::join(Some(sf(GUILD)), sf(VOICE_CHANNEL), false, false)
    };
    let dm_viewer = VoiceStateUpdateParams {
        viewer_stream_keys: vec![dm_other.to_string()],
        connection_id: Some("silver-heron".to_owned()),
        ..VoiceStateUpdateParams::join(None, sf(DM_CHANNEL), false, false)
    };

    for (name, params) in [
        ("voice_stream_sharer_live", live),
        ("voice_stream_sharer_own_key", own_key),
        ("voice_stream_viewer_watch", viewer),
        ("voice_stream_viewer_dm", dm_viewer),
    ] {
        let expected = gateway_fixture(name);
        let frame = params.clone().into_envelope();
        assert_eq!(frame.op, Opcode::VoiceStateUpdate);
        assert_eq!(
            serde_json::to_value(&frame).expect("json"),
            expected,
            "{name}"
        );
        // The devserver reads them back.
        let read: VoiceStateUpdateParams =
            serde_json::from_value(expected["d"].clone()).expect("read back");
        assert_eq!(read, params, "{name}");
        // Every key sent parses and is not an orphan.
        for key in &read.viewer_stream_keys {
            let key: StreamKey = key.parse().expect("sent key parses");
            assert!(key.is_sendable(), "{name}: {key}");
        }
    }
}

#[test]
fn upload_url_debug_hides_url() {
    let text = fixture_text("rest", "stream_preview_upload_url.json");
    let upload: StreamPreviewUploadUrl = serde_json::from_str(&text).expect("upload url");
    let url = upload.upload_url.expose_secret().to_owned();
    assert!(url.starts_with("https://media.fixture.invalid/stream-previews/"));
    assert_eq!(upload.method, "PUT");
    assert_eq!(upload.content_type, "image/jpeg");
    assert_eq!(
        upload.expires_at,
        "2026-11-11T12:05:00.000Z"
            .parse::<Timestamp>()
            .expect("timestamp")
    );
    assert_eq!(upload.expires_in, 300);
    assert_eq!(upload.max_bytes, 1_000_000);

    let debug = format!("{upload:?}");
    assert!(!debug.contains(&url), "{debug}");
    assert!(!debug.contains("X-Amz-Signature"), "{debug}");
    assert!(!debug.contains("fixture-signature-not-real"), "{debug}");
    assert!(!debug.contains("media.fixture.invalid"), "{debug}");
    assert!(debug.contains("<redacted>"), "{debug}");
    assert!(
        debug.contains("image/jpeg") && debug.contains("1000000"),
        "{debug}"
    );

    // A response missing a required member is an error, not a panic, and the error text does
    // not carry the URL either.
    let mut partial: Value = serde_json::from_str(&text).expect("json");
    partial.as_object_mut().expect("object").remove("max_bytes");
    let error = serde_json::from_value::<StreamPreviewUploadUrl>(partial)
        .expect_err("max_bytes is required");
    assert!(!error.to_string().contains(&url), "{error}");
}
