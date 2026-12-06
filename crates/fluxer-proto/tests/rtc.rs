//! The codec-negotiation data messages (`fluxer_proto::rtc`) against the fixtures in
//! `fixtures/rtc` (Voice plan, Task 2; facts §6).

use std::path::PathBuf;

use fluxer_proto::rtc::{
    CODEC_NEGOTIATION_TOPIC, CodecAdvert, CodecKind, CodecMessage, CodecName, MAX_MESSAGE_BYTES,
    MAX_MIGRATION_MESSAGE_BYTES, MIGRATION_TOPIC, MigrationMessage, NegotiationReason, RtcError,
    SelectProtocol, SessionUpdate,
};
use serde_json::{Value, json};

const RTC_ID: &str = "rtc_0b0e7c1e-6f0a-4d1c-9b57-2f5f3c1a8e42";

fn fixture_text(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/rtc")
        .join(format!("{name}.json"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn fixture_value(name: &str) -> Value {
    serde_json::from_str(&fixture_text(name)).unwrap_or_else(|e| panic!("parse {name}: {e}"))
}

fn video(name: CodecName, payload_type: u8, priority: u16, can: bool) -> CodecAdvert {
    CodecAdvert {
        name,
        kind: CodecKind::Video,
        payload_type,
        rtx_payload_type: Some(payload_type + 1),
        priority,
        encode: can,
        decode: can,
    }
}

const OPUS: CodecAdvert = CodecAdvert {
    name: CodecName::Opus,
    kind: CodecKind::Audio,
    payload_type: 120,
    rtx_payload_type: None,
    priority: 1000,
    encode: true,
    decode: true,
};

fn parse_value(value: &Value) -> Result<CodecMessage, RtcError> {
    CodecMessage::parse(value.to_string().as_bytes())
}

/// A valid op 1 message to break one member at a time.
fn valid_select() -> Value {
    fixture_value("select_protocol_electron")
}

#[test]
fn topic_is_the_forks() {
    assert_eq!(CODEC_NEGOTIATION_TOPIC, "fluxer.rtc.codec-negotiation.v1");
    assert_eq!(MAX_MESSAGE_BYTES, 16 * 1024);
}

#[test]
fn voice_only_advert_matches_fork_table() {
    let advert = SelectProtocol::voice_only(RTC_ID.to_owned());
    assert_eq!(
        advert,
        SelectProtocol {
            codecs: vec![
                OPUS,
                video(CodecName::Av1, 101, 5000, false),
                video(CodecName::H265, 105, 4000, false),
                video(CodecName::H264, 103, 3000, false),
                video(CodecName::Vp9, 109, 2000, false),
                video(CodecName::Vp8, 107, 1000, false),
            ],
            rtc_connection_id: Some(RTC_ID.to_owned()),
            experiments: Vec::new(),
        }
    );

    // On the wire it is exactly what `publishSelectProtocol` of the fork sends, with opus
    // carrying no `rtx_payload_type` member.
    let bytes = advert.encode();
    assert!(bytes.len() <= MAX_MESSAGE_BYTES);
    let wire: Value = serde_json::from_slice(&bytes).expect("encode writes JSON");
    assert_eq!(wire, fixture_value("select_protocol_voice_only"));

    // And it reads back as itself.
    assert_eq!(
        CodecMessage::parse(&bytes).expect("own advert parses"),
        CodecMessage::SelectProtocol(advert)
    );
}

#[test]
fn electron_advert_parses() {
    let message = CodecMessage::parse(fixture_text("select_protocol_electron").as_bytes())
        .expect("electron advert");
    assert_eq!(
        message,
        CodecMessage::SelectProtocol(SelectProtocol {
            codecs: vec![
                OPUS,
                video(CodecName::Av1, 101, 5000, true),
                video(CodecName::H265, 105, 4000, false),
                video(CodecName::H264, 103, 3000, true),
                video(CodecName::Vp9, 109, 2000, true),
                video(CodecName::Vp8, 107, 1000, true),
            ],
            rtc_connection_id: Some("rtc_7d3f6a52-18c4-4b0e-a1d9-5e2c8f904b17".to_owned()),
            experiments: Vec::new(),
        })
    );

    // `rtc_connection_id: null` is valid; members a newer client adds are ignored.
    let mut future = valid_select();
    future["d"]["rtc_connection_id"] = Value::Null;
    future["d"]["experiments"] = json!(["fast-start"]);
    future["d"]["from_the_future"] = json!({"x": 1});
    future["d"]["codecs"][0]["channels"] = json!(2);
    let CodecMessage::SelectProtocol(select) = parse_value(&future).expect("future advert") else {
        panic!("not a SELECT_PROTOCOL");
    };
    assert_eq!(select.rtc_connection_id, None);
    assert_eq!(select.experiments, vec!["fast-start".to_owned()]);
}

#[test]
fn oversized_or_invalid_codec_message_rejected() {
    assert!(matches!(CodecMessage::parse(b""), Err(RtcError::Empty)));

    // 16 KiB is the limit, inclusive: padding (legal JSON whitespace) up to it parses, one
    // byte more does not.
    let mut padded = valid_select().to_string().into_bytes();
    padded.resize(MAX_MESSAGE_BYTES, b' ');
    assert!(matches!(
        CodecMessage::parse(&padded),
        Ok(CodecMessage::SelectProtocol(_))
    ));
    padded.push(b' ');
    assert!(matches!(
        CodecMessage::parse(&padded),
        Err(RtcError::TooLarge { len }) if len == MAX_MESSAGE_BYTES + 1
    ));

    for garbage in [&b"not json"[..], b"{", b"\xff\xfe{}", b"[1,2"] {
        assert!(
            matches!(CodecMessage::parse(garbage), Err(RtcError::Json(_))),
            "{garbage:?}"
        );
    }
    for not_a_message in [json!(null), json!(1), json!([]), json!("op"), json!({})] {
        assert!(
            matches!(parse_value(&not_a_message), Err(RtcError::Invalid(_))),
            "{not_a_message}"
        );
    }
    for bad_op in [json!("1"), json!(null), json!(1.5), json!(-1), json!([1])] {
        let message = json!({"op": bad_op, "d": {}});
        assert!(
            matches!(parse_value(&message), Err(RtcError::Invalid(_))),
            "{message}"
        );
    }

    // Each case breaks one rule of the fork's validators (`isSelectProtocolMessage`,
    // `isCodecAdvertisement`): the whole message is dropped.
    let long_id = "x".repeat(257);
    let too_many_codecs: Vec<Value> = (0..17)
        .map(|_| valid_select()["d"]["codecs"][0].clone())
        .collect();
    let too_many_experiments: Vec<Value> = (0..17).map(|i| json!(format!("e{i}"))).collect();
    let cases: Vec<(&str, &str, Value)> = vec![
        ("d", "/d", json!(null)),
        ("d", "/d", json!([])),
        ("protocol", "/d/protocol", json!("mesh")),
        ("protocol", "/d/protocol", json!(null)),
        ("data", "/d/data", json!(null)),
        ("mode", "/d/data/mode", json!("p2p")),
        ("codecs", "/d/codecs", json!([])),
        ("codecs", "/d/codecs", json!(too_many_codecs)),
        ("codecs", "/d/codecs", json!({"name": "opus"})),
        ("codec", "/d/codecs/0", json!("opus")),
        ("name", "/d/codecs/1/name", json!("AV2")),
        ("name", "/d/codecs/1/name", json!("av1")),
        ("name", "/d/codecs/0/name", json!(7)),
        ("type", "/d/codecs/0/type", json!("data")),
        // The type has to match the name.
        ("type", "/d/codecs/0/type", json!("video")),
        ("type", "/d/codecs/1/type", json!("audio")),
        ("payload_type", "/d/codecs/0/payload_type", json!(256)),
        ("payload_type", "/d/codecs/0/payload_type", json!(-1)),
        ("payload_type", "/d/codecs/0/payload_type", json!(96.5)),
        ("payload_type", "/d/codecs/0/payload_type", json!("120")),
        ("payload_type", "/d/codecs/0/payload_type", json!(null)),
        (
            "rtx_payload_type",
            "/d/codecs/1/rtx_payload_type",
            json!(256),
        ),
        (
            "rtx_payload_type",
            "/d/codecs/1/rtx_payload_type",
            json!(null),
        ),
        ("priority", "/d/codecs/1/priority", json!(65_536)),
        ("priority", "/d/codecs/1/priority", json!("high")),
        ("encode", "/d/codecs/1/encode", json!("yes")),
        ("encode", "/d/codecs/1/encode", json!(null)),
        ("decode", "/d/codecs/1/decode", json!(1)),
        ("rtc_connection_id", "/d/rtc_connection_id", json!("")),
        ("rtc_connection_id", "/d/rtc_connection_id", json!(long_id)),
        ("rtc_connection_id", "/d/rtc_connection_id", json!(42)),
        ("experiments", "/d/experiments", json!(null)),
        ("experiments", "/d/experiments", json!(too_many_experiments)),
        ("experiments", "/d/experiments", json!([""])),
        ("experiments", "/d/experiments", json!(["x".repeat(129)])),
        ("experiments", "/d/experiments", json!([1])),
    ];
    for (what, pointer, replacement) in cases {
        let mut message = valid_select();
        *message
            .pointer_mut(pointer)
            .expect("pointer into the fixture") = replacement.clone();
        assert!(
            matches!(parse_value(&message), Err(RtcError::Invalid(_))),
            "{what}: {pointer} = {replacement} must be rejected"
        );
    }

    // Members the fork requires to be present.
    for (object, key) in [
        ("/d", "codecs"),
        ("/d", "rtc_connection_id"),
        ("/d", "experiments"),
        ("/d", "data"),
        ("/d/codecs/0", "payload_type"),
        ("/d/codecs/0", "priority"),
        ("/d/codecs/0", "type"),
    ] {
        let mut message = valid_select();
        message
            .pointer_mut(object)
            .and_then(Value::as_object_mut)
            .expect("object in the fixture")
            .remove(key);
        assert!(
            matches!(parse_value(&message), Err(RtcError::Invalid(_))),
            "{object} without {key} must be rejected"
        );
    }

    // The limits themselves are legal.
    let mut at_limits = valid_select();
    at_limits["d"]["rtc_connection_id"] = json!("x".repeat(256));
    at_limits["d"]["codecs"][0]["payload_type"] = json!(255);
    at_limits["d"]["codecs"][0]["priority"] = json!(65_535);
    at_limits["d"]["codecs"][1]["payload_type"] = json!(0);
    at_limits["d"]["experiments"] = json!(["x".repeat(128)]);
    assert!(matches!(
        parse_value(&at_limits),
        Ok(CodecMessage::SelectProtocol(_))
    ));
}

#[test]
fn session_update_parses_and_unknown_op_is_tolerated() {
    let message =
        CodecMessage::parse(fixture_text("session_update").as_bytes()).expect("session update");
    let expected = SessionUpdate {
        video_codec: CodecName::H264,
        media_session_id: "media_4c1b9e0a-2d37-4f68-8a15-9b3e7d6c2f01".to_owned(),
        reason: NegotiationReason::ParticipantConnected,
        codecs: vec![
            OPUS,
            video(CodecName::H264, 103, 3000, true),
            // `decode` left out reads as "cannot", like `codec.decode !== true` in the fork.
            CodecAdvert {
                decode: false,
                ..video(CodecName::Vp8, 107, 1000, true)
            },
        ],
    };
    assert_eq!(message, CodecMessage::SessionUpdate(expected.clone()));
    assert_eq!(
        CodecMessage::parse(&expected.encode()).expect("own session update parses"),
        CodecMessage::SessionUpdate(expected)
    );

    for reason in [
        "connected",
        "data",
        "participant-connected",
        "participant-disconnected",
        "reconnected",
        "manual",
    ] {
        let mut update = fixture_value("session_update");
        update["d"]["reason"] = json!(reason);
        assert!(
            matches!(parse_value(&update), Ok(CodecMessage::SessionUpdate(_))),
            "{reason}"
        );
    }
    for (pointer, replacement) in [
        ("/d/video_codec", json!("opus")),
        ("/d/video_codec", json!("h264")),
        ("/d/media_session_id", json!("")),
        ("/d/media_session_id", json!("m".repeat(257))),
        ("/d/media_session_id", json!(null)),
        ("/d/reason", json!("because")),
        ("/d/codecs", json!([])),
    ] {
        let mut update = fixture_value("session_update");
        *update
            .pointer_mut(pointer)
            .expect("pointer into the fixture") = replacement.clone();
        assert!(
            matches!(parse_value(&update), Err(RtcError::Invalid(_))),
            "{pointer} = {replacement} must be rejected"
        );
    }

    // An op this client does not know is not an error: a newer client may speak more of the
    // protocol on the same topic. Its `d` is not looked at.
    for unknown in [
        json!({"op": 2, "d": {"anything": [1, 2, 3]}}),
        json!({"op": 99}),
        json!({"op": 0, "d": null}),
    ] {
        assert_eq!(
            parse_value(&unknown).expect("unknown op"),
            CodecMessage::Unknown,
            "{unknown}"
        );
    }
}

#[test]
fn capability_advert_flags_follow_arguments() {
    // A native client that encodes VP8 and VP9 and decodes VP8, VP9 and AV1 (no H264 decoder).
    let advert = SelectProtocol::with_capabilities(
        RTC_ID.to_owned(),
        &[CodecName::Vp9, CodecName::Vp8],
        &[CodecName::Av1, CodecName::Vp9, CodecName::Vp8],
    );
    assert_eq!(
        advert.codecs,
        vec![
            OPUS,
            CodecAdvert {
                encode: false,
                decode: true,
                ..video(CodecName::Av1, 101, 5000, false)
            },
            video(CodecName::H265, 105, 4000, false),
            video(CodecName::H264, 103, 3000, false),
            video(CodecName::Vp9, 109, 2000, true),
            video(CodecName::Vp8, 107, 1000, true),
        ]
    );
    assert_eq!(advert.rtc_connection_id.as_deref(), Some(RTC_ID));
    assert!(advert.experiments.is_empty());

    // `buildScreenShareCodecAdvertisements`: the order of the arguments does not matter, the
    // table order and values do; opus is always first and always both ways.
    let shuffled = SelectProtocol::with_capabilities(
        RTC_ID.to_owned(),
        &[CodecName::Vp8, CodecName::Vp9, CodecName::Vp8],
        &[CodecName::Vp8, CodecName::Av1, CodecName::Vp9],
    );
    assert_eq!(shuffled, advert);

    // Opus in the arguments changes nothing (it is not a video codec).
    let with_opus = SelectProtocol::with_capabilities(
        RTC_ID.to_owned(),
        &[CodecName::Opus, CodecName::Vp9, CodecName::Vp8],
        &[
            CodecName::Opus,
            CodecName::Av1,
            CodecName::Vp9,
            CodecName::Vp8,
        ],
    );
    assert_eq!(with_opus, advert);

    // It parses back as itself, and the decode set is exactly what was claimed.
    let CodecMessage::SelectProtocol(read) =
        CodecMessage::parse(&advert.encode()).expect("advert parses")
    else {
        panic!("not a SELECT_PROTOCOL");
    };
    assert_eq!(read, advert);
    let decodes: Vec<CodecName> = read
        .codecs
        .iter()
        .filter(|codec| codec.kind == CodecKind::Video && codec.decode)
        .map(|codec| codec.name)
        .collect();
    assert_eq!(decodes, [CodecName::Av1, CodecName::Vp9, CodecName::Vp8]);
    let encodes: Vec<CodecName> = read
        .codecs
        .iter()
        .filter(|codec| codec.kind == CodecKind::Video && codec.encode)
        .map(|codec| codec.name)
        .collect();
    assert_eq!(encodes, [CodecName::Vp9, CodecName::Vp8]);
}

#[test]
fn voice_only_unchanged() {
    let voice_only = SelectProtocol::voice_only(RTC_ID.to_owned());
    assert_eq!(
        SelectProtocol::with_capabilities(RTC_ID.to_owned(), &[], &[]),
        voice_only
    );
    let wire: Value = serde_json::from_slice(&voice_only.encode()).expect("json");
    assert_eq!(wire, fixture_value("select_protocol_voice_only"));
}

#[test]
fn session_update_shape() {
    let codecs = SelectProtocol::with_capabilities(
        RTC_ID.to_owned(),
        &[CodecName::Vp9, CodecName::Vp8],
        &[CodecName::Vp9, CodecName::Vp8],
    )
    .codecs;
    let update = SessionUpdate::new(
        CodecName::Vp9,
        "media_4c1b9e0a-2d37-4f68-8a15-9b3e7d6c2f01".to_owned(),
        NegotiationReason::ParticipantConnected,
        codecs.clone(),
    );
    assert_eq!(
        update,
        SessionUpdate {
            video_codec: CodecName::Vp9,
            media_session_id: "media_4c1b9e0a-2d37-4f68-8a15-9b3e7d6c2f01".to_owned(),
            reason: NegotiationReason::ParticipantConnected,
            codecs: codecs.clone(),
        }
    );
    // `publishSessionUpdate` of the fork: op 14 with exactly these four members.
    let wire: Value = serde_json::from_slice(&update.encode()).expect("json");
    assert_eq!(wire["op"], json!(14));
    let d = wire["d"].as_object().expect("d");
    assert_eq!(
        d.keys().map(String::as_str).collect::<Vec<_>>(),
        ["codecs", "media_session_id", "reason", "video_codec"]
    );
    assert_eq!(d["video_codec"], json!("VP9"));
    assert_eq!(d["reason"], json!("participant-connected"));
    assert_eq!(d["codecs"].as_array().expect("codecs").len(), 6);
    assert_eq!(
        CodecMessage::parse(&update.encode()).expect("parses"),
        CodecMessage::SessionUpdate(update)
    );
}

#[test]
fn migration_messages_parse_and_oversize_rejected() {
    assert_eq!(MIGRATION_TOPIC, "fluxer.rtc.screen-share-migration.v1");
    assert_eq!(MAX_MIGRATION_MESSAGE_BYTES, 4096);
    let parse = |value: &Value| MigrationMessage::parse(value.to_string().as_bytes());

    let candidate = json!({"op": 1, "d": {
        "migration_id": "mig_1", "generation": 3, "previous_track_sid": "TR_old",
        "candidate_track_sid": "TR_new", "codec": "vp9", "reason": "codec-change"
    }});
    assert_eq!(
        parse(&candidate).expect("candidate"),
        MigrationMessage::Candidate {
            migration_id: "mig_1".to_owned(),
            generation: 3,
            previous_track_sid: Some("TR_old".to_owned()),
            candidate_track_sid: "TR_new".to_owned(),
            codec: CodecName::Vp9,
            reason: "codec-change".to_owned(),
        }
    );
    let ready = json!({"op": 2, "d": {
        "migration_id": "mig_1", "generation": 3, "candidate_track_sid": "TR_new"
    }});
    assert_eq!(
        parse(&ready).expect("ready"),
        MigrationMessage::Ready {
            migration_id: "mig_1".to_owned(),
            generation: 3,
            candidate_track_sid: "TR_new".to_owned(),
        }
    );
    let commit = json!({"op": 3, "d": {
        "migration_id": "mig_1", "generation": 3, "previous_track_sid": null,
        "candidate_track_sid": "TR_new"
    }});
    assert_eq!(
        parse(&commit).expect("commit"),
        MigrationMessage::Commit {
            migration_id: "mig_1".to_owned(),
            generation: 3,
            previous_track_sid: None,
            candidate_track_sid: "TR_new".to_owned(),
        }
    );
    let abort = json!({"op": 4, "d": {
        "migration_id": "mig_1", "generation": 0, "candidate_track_sid": null,
        "reason": "timeout"
    }});
    assert_eq!(
        parse(&abort).expect("abort"),
        MigrationMessage::Abort {
            migration_id: "mig_1".to_owned(),
            generation: 0,
            candidate_track_sid: None,
            reason: "timeout".to_owned(),
        }
    );
    let brk = json!({"op": 5, "d": {
        "migration_id": "mig_2", "generation": 9_007_199_254_740_991_u64,
        "previous_track_sid": "TR_old", "codec": "av1", "reason": "break"
    }});
    assert_eq!(
        parse(&brk).expect("break"),
        MigrationMessage::Break {
            migration_id: "mig_2".to_owned(),
            generation: 9_007_199_254_740_991,
            previous_track_sid: Some("TR_old".to_owned()),
            codec: CodecName::Av1,
            reason: "break".to_owned(),
        }
    );
    // A JS number that is a whole number reads as one.
    let mut whole = ready.clone();
    whole["d"]["generation"] = json!(3.0);
    assert!(matches!(
        parse(&whole),
        Ok(MigrationMessage::Ready { generation: 3, .. })
    ));
    // An op outside 1–5 is not an error: ignored.
    assert_eq!(
        parse(&json!({"op": 6, "d": {}})).expect("unknown"),
        MigrationMessage::Unknown
    );
    assert_eq!(
        parse(&json!({"op": 77})).expect("unknown"),
        MigrationMessage::Unknown
    );

    // Size first: empty and over 4096 bytes are never parsed.
    assert!(matches!(MigrationMessage::parse(b""), Err(RtcError::Empty)));
    let mut big = candidate.clone();
    big["d"]["pad"] = json!("x".repeat(MAX_MIGRATION_MESSAGE_BYTES));
    assert!(matches!(
        MigrationMessage::parse(big.to_string().as_bytes()),
        Err(RtcError::TooLarge { .. })
    ));
    let oversize = vec![b' '; MAX_MIGRATION_MESSAGE_BYTES + 1];
    assert!(matches!(
        MigrationMessage::parse(&oversize),
        Err(RtcError::TooLarge { len }) if len == MAX_MIGRATION_MESSAGE_BYTES + 1
    ));
    assert!(matches!(
        MigrationMessage::parse(b"{nope"),
        Err(RtcError::Json(_))
    ));
    assert!(matches!(
        MigrationMessage::parse(&[0xff, 0xfe]),
        Err(RtcError::Json(_))
    ));
    assert!(matches!(
        MigrationMessage::parse(b"[1]"),
        Err(RtcError::Invalid(_))
    ));

    // The fork's limits: identifiers 1–256, track sids 1–256, reasons 1–512 code units,
    // generation a non-negative safe integer, codec one of the five lower-case names.
    for (message, pointer, replacement) in [
        (&candidate, "/d/migration_id", json!("")),
        (&candidate, "/d/migration_id", json!("m".repeat(257))),
        (&candidate, "/d/generation", json!(-1)),
        (&candidate, "/d/generation", json!(1.5)),
        (
            &candidate,
            "/d/generation",
            json!(9_007_199_254_740_992_u64),
        ),
        (&candidate, "/d/generation", json!("3")),
        (&candidate, "/d/previous_track_sid", json!("")),
        (&candidate, "/d/candidate_track_sid", json!(null)),
        (&candidate, "/d/candidate_track_sid", json!("t".repeat(257))),
        (&candidate, "/d/codec", json!("VP9")),
        (&candidate, "/d/codec", json!("opus")),
        (&candidate, "/d/reason", json!("r".repeat(513))),
        (&candidate, "/d/reason", json!("")),
        (&ready, "/d/candidate_track_sid", json!(7)),
        (&commit, "/d/candidate_track_sid", json!(null)),
        (&abort, "/d/reason", json!(null)),
        (&brk, "/d/codec", json!(null)),
        (&candidate, "/d", json!(null)),
    ] {
        let mut broken = message.clone();
        *broken.pointer_mut(pointer).expect("pointer") = replacement.clone();
        assert!(
            matches!(parse(&broken), Err(RtcError::Invalid(_))),
            "{pointer} = {replacement} must be rejected in {message}"
        );
    }
    // At the limits it still parses.
    let mut at_limits = candidate.clone();
    at_limits["d"]["migration_id"] = json!("m".repeat(256));
    at_limits["d"]["reason"] = json!("r".repeat(512));
    assert!(matches!(
        parse(&at_limits),
        Ok(MigrationMessage::Candidate { .. })
    ));
}
