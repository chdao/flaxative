//! The `screenshare` scenario (`fixtures/scenarios/screenshare.toml`) driven by the real client
//! crates: op 4 viewer keys validated like the gateway does, `self_stream` without STREAM, the
//! stream preview endpoints and the scripted steps of a stream's life. Nothing here leaves the
//! loopback interface.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use fluxer_api::{ApiClient, ApiError};
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, VoiceScriptError};
use fluxer_gateway::{
    Compression, Connection, ConnectionEvent, FrameDirection, FrameTap, GatewayMachine,
};
use fluxer_proto::gateway::voice::{
    GatewayError, GatewayErrorCode, VoiceState, VoiceStateUpdateParams,
};
use fluxer_proto::gateway::{ClientProperties, ReadyPayload};
use fluxer_proto::{
    Envelope, GatewayEvent, LoginRequest, LoginResponse, Opcode, Permissions, Snowflake, StreamKey,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

/// The "Forked" guild of `fixtures/gateway/screenshare_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its voice channels: Hangout allows STREAM, Gaming denies it to `@everyone`.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const GAMING: Snowflake = Snowflake(1_554_245_927_860_961_282);
/// The signed-in user and the members the scenario talks about.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_005);
const HEDY: Snowflake = Snowflake(1_554_240_000_000_000_006);
/// Ada's stream in Hangout.
const ADA_KEY: &str = "1554245914976059392:1554245927860961280:amber-kestrel";
/// One of linus's connections, in Gaming.
const LINUS_KEY: &str = "1554245914976059392:1554245927860961282:calm-lynx";
/// The DM with ada; DM calls take `dm:<channel>:<connection>` keys.
const DM_WITH_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// Generous: nothing here waits for more than one answer.
const STEP: Duration = Duration::from_secs(15);

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn preview_fixture() -> Vec<u8> {
    std::fs::read(fixtures().join("media/stream_preview.jpg")).unwrap()
}

fn spawn() -> DevServer {
    DevServer::spawn(&fixtures(), "screenshare")
}

/// Logs in as the demo user; returns the signed-in client and its token.
async fn demo_session(server: &DevServer) -> (ApiClient, String) {
    let anonymous = ApiClient::new(server.instance_url.clone(), Uuid::nil());
    let response = anonymous
        .login(&LoginRequest {
            login: DEMO_LOGIN.to_owned(),
            password: DEMO_PASSWORD.to_owned(),
        })
        .await
        .unwrap();
    let LoginResponse::Ok(session) = response else {
        panic!("the demo login asked for MFA");
    };
    let api = anonymous.with_token(SecretString::from(session.token.clone()));
    (api, session.token)
}

/// The gateway errors a session received, in order.
type Errors = Arc<Mutex<Vec<GatewayError>>>;

/// A gateway session that has received its `READY`, and the gateway errors it gets.
async fn ready_session(server: &DevServer, token: &str) -> (Connection, ReadyPayload, Errors) {
    let well_known = ApiClient::new(server.instance_url.clone(), Uuid::nil())
        .discover()
        .await
        .unwrap();
    let errors: Errors = Arc::default();
    let seen = Arc::clone(&errors);
    let tap: FrameTap = Arc::new(move |direction, frame: &Envelope| {
        if direction == FrameDirection::Received
            && frame.op == Opcode::GatewayError
            && let Some(error) = frame.d.clone().and_then(|d| serde_json::from_value(d).ok())
        {
            seen.lock().unwrap().push(error);
        }
    });
    let machine = GatewayMachine::new(SecretString::from(token), ClientProperties::default())
        .with_seed(17)
        .with_compression(Compression::None);
    let mut connection = Connection::connect_with_tap(
        Url::parse(&well_known.endpoints.gateway).unwrap(),
        machine,
        Some(tap),
    )
    .await
    .unwrap();
    let ready = next_matching(&mut connection, |event| match event {
        GatewayEvent::Ready(ready) => Some(*ready),
        _ => None,
    })
    .await;
    (connection, ready, errors)
}

/// The next dispatch `pick` accepts; the rest of the timeline is skipped.
async fn next_matching<T>(
    connection: &mut Connection,
    mut pick: impl FnMut(GatewayEvent) -> Option<T>,
) -> T {
    loop {
        let event = tokio::time::timeout(STEP, connection.next())
            .await
            .expect("no gateway event in time")
            .expect("the connection stopped");
        if let ConnectionEvent::Dispatch(_, event) = event
            && let Some(found) = pick(event)
        {
            return found;
        }
    }
}

/// The next `VOICE_STATE_UPDATE` about `user`.
async fn next_state_of(connection: &mut Connection, user: Snowflake) -> VoiceState {
    next_matching(connection, |event| match event {
        GatewayEvent::VoiceStateUpdate(state) if state.user_id == user => Some(*state),
        _ => None,
    })
    .await
}

/// An op 4 written by hand, so that `viewer_stream_keys` can be absent, `null` or wrong.
fn op4(d: Value) -> Envelope {
    Envelope::new(Opcode::VoiceStateUpdate, Some(d))
}

/// Joins `channel` with `self_stream` and `keys`; returns the state the server announced.
async fn join_with(
    connection: &mut Connection,
    channel: Snowflake,
    self_stream: bool,
    keys: &[&str],
) -> VoiceState {
    let mut params = VoiceStateUpdateParams::join(Some(GUILD), channel, false, false);
    params.self_stream = self_stream;
    params.viewer_stream_keys = keys.iter().map(|key| (*key).to_owned()).collect();
    connection.send(params.into_envelope());
    next_state_of(connection, ME).await
}

fn key_in(channel: Snowflake, connection_id: &str) -> StreamKey {
    StreamKey::new(Some(GUILD), Some(channel), connection_id)
}

fn states_of(ready: &ReadyPayload, user: Snowflake) -> Vec<&VoiceState> {
    ready
        .guilds
        .iter()
        .flat_map(|guild| &guild.voice_states)
        .filter(|state| state.user_id == user)
        .collect()
}

fn keys(state: &VoiceState) -> Vec<&str> {
    state
        .viewer_stream_keys
        .iter()
        .flatten()
        .map(String::as_str)
        .collect()
}

fn codes(errors: &Errors) -> Vec<GatewayErrorCode> {
    errors
        .lock()
        .unwrap()
        .iter()
        .map(|error| error.code.clone())
        .collect()
}

fn status_and_code(error: ApiError) -> (u16, Option<String>) {
    match error {
        ApiError::Http { status, code, .. } => (status, code),
        other => panic!("expected an HTTP error, got {other:?}"),
    }
}

#[tokio::test]
async fn screenshare_scenario_starts_with_ada_streaming_to_two_viewers() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let (_connection, ready, _errors) = ready_session(&server, &token).await;

    let ada = states_of(&ready, ADA);
    assert_eq!(ada.len(), 1);
    assert!(ada[0].self_stream);
    assert_eq!(ada[0].channel_id, Some(HANGOUT));
    assert_eq!(keys(ada[0]), [ADA_KEY]);
    for viewer in [GRACE, HEDY] {
        let state = states_of(&ready, viewer);
        assert_eq!(keys(state[0]), [ADA_KEY], "{viewer} watches ada");
        assert!(!state[0].self_stream);
    }
    assert!(states_of(&ready, ME).is_empty());
    assert_eq!(states_of(&ready, LINUS).len(), 2);

    // Gaming denies STREAM to `@everyone`.
    let guild = ready.guilds.iter().find(|guild| guild.id == GUILD).unwrap();
    let gaming = guild
        .channels
        .iter()
        .find(|channel| channel.id == GAMING)
        .unwrap();
    assert!(
        gaming
            .permission_overwrites
            .iter()
            .any(|overwrite| overwrite.id == GUILD && overwrite.deny.contains(Permissions::STREAM))
    );

    let streams = server.voice_script().streams();
    assert_eq!(streams.len(), 1);
    let stream = &streams[0];
    assert_eq!(stream.user_id, ADA);
    assert_eq!(stream.key.to_string(), ADA_KEY);
    assert_eq!(stream.identity(), "user_1554240000000000002_amber-kestrel");
    assert_eq!(stream.viewers, 2);
}

#[tokio::test]
async fn op4_with_valid_keys_updates_state() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let (mut connection, _ready, errors) = ready_session(&server, &token).await;

    // A viewer not yet connected sends the keys in its join.
    let joined = join_with(&mut connection, HANGOUT, false, &[ADA_KEY]).await;
    assert_eq!(keys(&joined), [ADA_KEY]);
    let mine = key_in(HANGOUT, &joined.connection_id).to_string();

    // The sharer adds its own key.
    connection.send(op4(json!({
        "guild_id": GUILD,
        "channel_id": HANGOUT,
        "connection_id": joined.connection_id,
        "self_stream": true,
        "viewer_stream_keys": [ADA_KEY, mine],
    })));
    let sharing = next_state_of(&mut connection, ME).await;
    assert!(sharing.self_stream);
    assert_eq!(keys(&sharing), [ADA_KEY, mine.as_str()]);

    // Absent keeps the list ...
    connection.send(op4(json!({
        "guild_id": GUILD,
        "channel_id": HANGOUT,
        "connection_id": joined.connection_id,
        "self_mute": true,
        "self_stream": true,
    })));
    let kept = next_state_of(&mut connection, ME).await;
    assert!(kept.self_mute);
    assert_eq!(keys(&kept), [ADA_KEY, mine.as_str()]);

    // ... `null` clears it.
    connection.send(op4(json!({
        "guild_id": GUILD,
        "channel_id": HANGOUT,
        "connection_id": joined.connection_id,
        "viewer_stream_keys": null,
    })));
    let cleared = next_state_of(&mut connection, ME).await;
    assert_eq!(keys(&cleared), Vec::<&str>::new());
    assert!(!cleared.self_stream);

    // Every session sees the key list, and so does a READY.
    let (_second, ready, _) = ready_session(&server, &token).await;
    assert_eq!(states_of(&ready, ME)[0].connection_id, joined.connection_id);
    assert!(codes(&errors).is_empty());
}

#[tokio::test]
async fn op4_with_foreign_key_is_rejected_whole() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let (mut connection, _ready, errors) = ready_session(&server, &token).await;
    let joined = join_with(&mut connection, HANGOUT, false, &[]).await;
    let update = |keys: Value| {
        op4(json!({
            "guild_id": GUILD,
            "channel_id": HANGOUT,
            "connection_id": joined.connection_id,
            "self_mute": true,
            "viewer_stream_keys": keys,
        }))
    };

    // One good key does not save the op 4: a key of another channel fails all of it ...
    connection.send(update(json!([ADA_KEY, LINUS_KEY])));
    // ... a connection that does not exist ...
    connection.send(update(json!([
        ADA_KEY,
        "1554245914976059392:1554245927860961280:nobody-here"
    ])));
    // ... a key of another guild, a DM key, an orphan key, garbage ...
    connection.send(update(json!(["42:1554245927860961280:amber-kestrel"])));
    connection.send(update(json!(["dm:1554245927860961280:amber-kestrel"])));
    connection.send(update(json!(["stream:amber-kestrel"])));
    connection.send(update(json!(["not a key"])));
    connection.send(update(json!([7])));
    // ... and anything but a list.
    connection.send(update(json!(ADA_KEY)));
    // A fresh join with a bad key creates no connection either.
    connection.send(op4(json!({
        "guild_id": GUILD,
        "channel_id": HANGOUT,
        "viewer_stream_keys": [LINUS_KEY],
    })));

    // Answered in order: the state after the valid op 4 is the next one about this user, so
    // none of the rejected ones changed anything.
    connection.send(update(json!([ADA_KEY])));
    let state = next_state_of(&mut connection, ME).await;
    assert_eq!(state.connection_id, joined.connection_id);
    assert!(state.self_mute);
    assert_eq!(keys(&state), [ADA_KEY]);
    assert_eq!(
        codes(&errors),
        [
            GatewayErrorCode::VoiceInvalidState,
            GatewayErrorCode::VoiceConnectionNotFound,
            GatewayErrorCode::VoiceInvalidState,
            GatewayErrorCode::VoiceInvalidState,
            GatewayErrorCode::VoiceInvalidState,
            GatewayErrorCode::VoiceInvalidState,
            GatewayErrorCode::VoiceInvalidState,
            GatewayErrorCode::VoiceInvalidState,
            GatewayErrorCode::VoiceInvalidState,
        ]
    );
    let (_second, ready, _) = ready_session(&server, &token).await;
    assert_eq!(states_of(&ready, ME).len(), 1);
}

#[tokio::test]
async fn op4_move_checks_keys_against_the_target_channel() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let (mut connection, _ready, errors) = ready_session(&server, &token).await;
    let joined = join_with(&mut connection, HANGOUT, false, &[ADA_KEY]).await;
    let move_to_gaming = |keys: Option<Value>| {
        let mut d = json!({
            "guild_id": GUILD,
            "channel_id": GAMING,
            "connection_id": joined.connection_id,
        });
        if let Some(keys) = keys {
            d["viewer_stream_keys"] = keys;
        }
        op4(d)
    };

    // A move that still carries a key of Hangout is refused whole, as the gateway checks the
    // keys against the target channel before it branches on the move ...
    connection.send(move_to_gaming(Some(json!([ADA_KEY]))));
    // ... and so is one with a key of nobody.
    connection.send(move_to_gaming(Some(json!([
        "1554245914976059392:1554245927860961282:nobody-here"
    ]))));
    // Left out, the keys stay unchecked (the gateway reads them as the connection's own): the
    // move goes through and starts with no keys.
    connection.send(move_to_gaming(None));
    // The gateway takes the connection out of Hangout first (#1540).
    let left = next_state_of(&mut connection, ME).await;
    assert_eq!(left.channel_id, None);
    let moved = next_state_of(&mut connection, ME).await;
    assert_eq!(moved.channel_id, Some(GAMING));
    assert_eq!(moved.connection_id, joined.connection_id);
    assert_eq!(keys(&moved), Vec::<&str>::new());
    assert_eq!(
        codes(&errors),
        [
            GatewayErrorCode::VoiceInvalidState,
            GatewayErrorCode::VoiceConnectionNotFound,
        ]
    );

    // Keys valid in the target channel pass, and the move still drops them.
    connection.send(op4(json!({
        "guild_id": GUILD,
        "channel_id": HANGOUT,
        "connection_id": joined.connection_id,
        "viewer_stream_keys": [ADA_KEY],
    })));
    let left = next_state_of(&mut connection, ME).await;
    assert_eq!(left.channel_id, None);
    let back = next_state_of(&mut connection, ME).await;
    assert_eq!(back.channel_id, Some(HANGOUT));
    assert_eq!(keys(&back), Vec::<&str>::new());
    assert_eq!(codes(&errors).len(), 2);
}

#[tokio::test]
async fn dm_op4_without_keys_keeps_them() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let (mut connection, _ready, errors) = ready_session(&server, &token).await;
    let mut params = VoiceStateUpdateParams::join(None, DM_WITH_ADA, false, false);
    params.self_stream = true;
    connection.send(params.into_envelope());
    let joined = next_state_of(&mut connection, ME).await;
    assert_eq!(joined.channel_id, Some(DM_WITH_ADA));
    let mine = format!("dm:{DM_WITH_ADA}:{}", joined.connection_id);

    connection.send(op4(json!({
        "channel_id": DM_WITH_ADA,
        "connection_id": joined.connection_id,
        "self_stream": true,
        "viewer_stream_keys": [mine],
    })));
    let watching = next_state_of(&mut connection, ME).await;
    assert_eq!(keys(&watching), [mine.as_str()]);

    // Left out, the DM keeps the list (`apply_existing_update` of the gateway) ...
    connection.send(op4(json!({
        "channel_id": DM_WITH_ADA,
        "connection_id": joined.connection_id,
        "self_mute": true,
        "self_stream": true,
    })));
    let kept = next_state_of(&mut connection, ME).await;
    assert!(kept.self_mute);
    assert_eq!(keys(&kept), [mine.as_str()]);

    // ... and `null` clears it.
    connection.send(op4(json!({
        "channel_id": DM_WITH_ADA,
        "connection_id": joined.connection_id,
        "viewer_stream_keys": null,
    })));
    let cleared = next_state_of(&mut connection, ME).await;
    assert_eq!(keys(&cleared), Vec::<&str>::new());
    assert!(codes(&errors).is_empty());
}

#[tokio::test]
async fn self_stream_forced_false_without_permission() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let (mut connection, _ready, errors) = ready_session(&server, &token).await;

    let gaming = join_with(&mut connection, GAMING, true, &[]).await;
    assert_eq!(gaming.channel_id, Some(GAMING));
    assert!(!gaming.self_stream, "Gaming denies STREAM");

    connection.send(op4(json!({
        "guild_id": GUILD,
        "channel_id": GAMING,
        "connection_id": gaming.connection_id,
        "self_stream": true,
        "self_video": true,
    })));
    let again = next_state_of(&mut connection, ME).await;
    assert!(!again.self_stream && !again.self_video);

    let hangout = join_with(&mut connection, HANGOUT, true, &[]).await;
    assert_eq!(hangout.channel_id, Some(HANGOUT));
    assert!(hangout.self_stream, "Hangout allows STREAM");
    assert!(codes(&errors).is_empty());
}

#[tokio::test]
async fn preview_upload_url_put_then_get() {
    let server = spawn();
    let (api, token) = demo_session(&server).await;
    let (mut connection, _ready, _errors) = ready_session(&server, &token).await;

    // Ada's stream has the scenario's preview; one nobody uploaded has none.
    let ada = ADA_KEY.parse::<StreamKey>().unwrap();
    assert_eq!(
        api.stream_preview(&ada).await.unwrap().as_deref(),
        Some(&preview_fixture()[..])
    );
    let joined = join_with(&mut connection, HANGOUT, true, &[]).await;
    let mine = key_in(HANGOUT, &joined.connection_id);
    assert_eq!(api.stream_preview(&mine).await.unwrap(), None);

    let upload = api.stream_preview_upload_url(&mine, HANGOUT).await.unwrap();
    assert_eq!(upload.method, "PUT");
    assert_eq!(upload.content_type, "image/jpeg");
    assert_eq!(upload.max_bytes, 1_000_000);
    assert_eq!(upload.expires_in, 86_400);

    let mut first = preview_fixture();
    first.extend_from_slice(b"first");
    api.put_stream_preview(&upload, Bytes::from(first.clone()))
        .await
        .unwrap();
    assert_eq!(
        api.stream_preview(&mine).await.unwrap().as_deref(),
        Some(&first[..])
    );
    // The upload URL stays good until it expires; the latest preview wins.
    let mut second = preview_fixture();
    second.extend_from_slice(b"second");
    api.put_stream_preview(&upload, Bytes::from(second.clone()))
        .await
        .unwrap();
    assert_eq!(
        api.stream_preview(&mine).await.unwrap().as_deref(),
        Some(&second[..])
    );
    // The inline upload stores it too.
    api.post_stream_preview(&mine, HANGOUT, &first)
        .await
        .unwrap();
    assert_eq!(
        api.stream_preview(&mine).await.unwrap().as_deref(),
        Some(&first[..])
    );

    // Only the owner of the key, in the key's channel, with STREAM, may upload.
    let not_mine = api.stream_preview_upload_url(&ada, HANGOUT).await;
    assert_eq!(
        status_and_code(not_mine.unwrap_err()),
        (403, Some("ACCESS_DENIED".to_owned()))
    );
    let mismatch = api.stream_preview_upload_url(&mine, GAMING).await;
    assert_eq!(
        status_and_code(mismatch.unwrap_err()),
        (400, Some("STREAM_KEY_CHANNEL_MISMATCH".to_owned()))
    );
    let gaming = join_with(&mut connection, GAMING, false, &[]).await;
    let in_gaming = key_in(GAMING, &gaming.connection_id);
    let no_stream = api.stream_preview_upload_url(&in_gaming, GAMING).await;
    assert_eq!(
        status_and_code(no_stream.unwrap_err()),
        (403, Some("MISSING_PERMISSIONS".to_owned()))
    );
    let no_stream = api.post_stream_preview(&in_gaming, GAMING, &first).await;
    assert_eq!(
        status_and_code(no_stream.unwrap_err()),
        (403, Some("MISSING_PERMISSIONS".to_owned()))
    );
}

#[tokio::test]
async fn non_jpeg_preview_rejected() {
    let server = spawn();
    let (api, token) = demo_session(&server).await;
    let (mut connection, _ready, _errors) = ready_session(&server, &token).await;
    let joined = join_with(&mut connection, HANGOUT, true, &[]).await;
    let mine = key_in(HANGOUT, &joined.connection_id);
    let upload = api.stream_preview_upload_url(&mine, HANGOUT).await.unwrap();

    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    let put = api
        .put_stream_preview(&upload, Bytes::from(png.clone()))
        .await;
    assert_eq!(status_and_code(put.unwrap_err()).0, 400);
    let post = api.post_stream_preview(&mine, HANGOUT, &png).await;
    assert_eq!(
        status_and_code(post.unwrap_err()),
        (400, Some("PREVIEW_MUST_BE_JPEG".to_owned()))
    );

    // A JPEG over 1 000 000 bytes is too large, either way.
    let mut huge = preview_fixture();
    huge.resize(1_000_001, 0);
    let put = api
        .put_stream_preview(&upload, Bytes::from(huge.clone()))
        .await;
    assert_eq!(status_and_code(put.unwrap_err()).0, 400);
    let post = api.post_stream_preview(&mine, HANGOUT, &huge).await;
    assert_eq!(
        status_and_code(post.unwrap_err()),
        (400, Some("FILE_SIZE_TOO_LARGE".to_owned()))
    );
    // Exactly the limit is fine.
    huge.truncate(1_000_000);
    api.put_stream_preview(&upload, Bytes::from(huge.clone()))
        .await
        .unwrap();
    assert_eq!(
        api.stream_preview(&mine).await.unwrap().map(|b| b.len()),
        Some(1_000_000)
    );

    // An upload URL that was never issued is refused.
    let mut forged = upload.clone();
    forged.upload_url =
        SecretString::from(format!("{}stream-previews/forged", server.instance_url));
    let put = api
        .put_stream_preview(&forged, Bytes::from(preview_fixture()))
        .await;
    assert_eq!(status_and_code(put.unwrap_err()).0, 403);
}

#[tokio::test]
async fn stream_steps_change_the_streamer_and_viewers() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let (mut connection, _ready, _errors) = ready_session(&server, &token).await;
    let script = server.voice_script();
    for name in [
        "ada-stops-stream",
        "ada-starts-stream",
        "relay-joins",
        "relay-watches-ada",
        "relay-stops-watching",
        "linus-starts-stream",
        "hangout-loses-stream",
    ] {
        assert!(script.names().contains(&name.to_owned()), "{name}");
    }

    script.trigger("ada-stops-stream").unwrap();
    let stopped = next_state_of(&mut connection, ADA).await;
    assert!(!stopped.self_stream);
    assert_eq!(keys(&stopped), Vec::<&str>::new(), "the own key goes");
    assert!(script.streams().is_empty());

    script.trigger("ada-starts-stream").unwrap();
    let started = next_state_of(&mut connection, ADA).await;
    assert!(started.self_stream);
    assert_eq!(keys(&started), [ADA_KEY]);
    assert_eq!(script.streams().len(), 1);

    script.trigger("relay-joins").unwrap();
    let joined = next_state_of(&mut connection, RELAY).await;
    assert_eq!(keys(&joined), Vec::<&str>::new());
    script.trigger("relay-watches-ada").unwrap();
    let watching = next_state_of(&mut connection, RELAY).await;
    assert_eq!(keys(&watching), [ADA_KEY]);
    assert_eq!(script.streams()[0].viewers, 3);
    script.trigger("relay-stops-watching").unwrap();
    let left = next_state_of(&mut connection, RELAY).await;
    assert_eq!(keys(&left), Vec::<&str>::new());

    // Gaming has no STREAM.
    assert_eq!(
        script.trigger("linus-starts-stream"),
        Err(VoiceScriptError::NoStreamPermission(GAMING))
    );
}

#[tokio::test]
async fn revoking_stream_permission_stops_every_stream_in_the_channel() {
    let server = spawn();
    let (api, token) = demo_session(&server).await;
    let (mut connection, _ready, _errors) = ready_session(&server, &token).await;
    let joined = join_with(&mut connection, HANGOUT, true, &[ADA_KEY]).await;
    assert!(joined.self_stream);

    server
        .voice_script()
        .trigger("hangout-loses-stream")
        .unwrap();
    let channel = next_matching(&mut connection, |event| match event {
        GatewayEvent::ChannelUpdate(channel) if channel.id == HANGOUT => Some(*channel),
        _ => None,
    })
    .await;
    assert!(
        channel
            .permission_overwrites
            .iter()
            .any(|overwrite| overwrite.id == GUILD && overwrite.deny.contains(Permissions::STREAM))
    );
    // Both sharers stop; the viewers keep their keys (the clients prune them).
    let mut stopped = Vec::new();
    while stopped.len() < 2 {
        let state = next_matching(&mut connection, |event| match event {
            GatewayEvent::VoiceStateUpdate(state) => Some(*state),
            _ => None,
        })
        .await;
        assert!(!state.self_stream);
        stopped.push(state.user_id);
    }
    stopped.sort();
    assert_eq!(stopped, [ME, ADA]);
    assert!(server.voice_script().streams().is_empty());

    // From now on the gateway forces it off, and previews are refused.
    connection.send(op4(json!({
        "guild_id": GUILD,
        "channel_id": HANGOUT,
        "connection_id": joined.connection_id,
        "self_stream": true,
    })));
    assert!(!next_state_of(&mut connection, ME).await.self_stream);
    let mine = key_in(HANGOUT, &joined.connection_id);
    let refused = api.stream_preview_upload_url(&mine, HANGOUT).await;
    assert_eq!(status_and_code(refused.unwrap_err()).0, 403);
}

/// `stream_sounds` (#1527): ada's stream stops and starts again by itself, so that the stream
/// sounds can be heard by joining Hangout; relay can join, stream and leave on request.
#[tokio::test]
async fn stream_sounds_scenario_toggles_ada_by_itself() {
    let server = DevServer::spawn(&fixtures(), "stream_sounds");
    let (_api, token) = demo_session(&server).await;
    let (mut connection, ready, _errors) = ready_session(&server, &token).await;
    assert!(states_of(&ready, ADA).iter().any(|state| state.self_stream));
    let script = server.voice_script();
    for name in [
        "ada-stops-stream",
        "ada-starts-stream",
        "relay-joins",
        "relay-starts-stream",
        "relay-leaves",
    ] {
        assert!(script.names().contains(&name.to_owned()), "{name}");
    }

    // The timeline: off at 6 s, on again at 9 s.
    let stopped =
        tokio::time::timeout(Duration::from_secs(20), next_state_of(&mut connection, ADA))
            .await
            .expect("ada stops by herself");
    assert!(!stopped.self_stream);
    let started =
        tokio::time::timeout(Duration::from_secs(20), next_state_of(&mut connection, ADA))
            .await
            .expect("ada starts again by herself");
    assert!(started.self_stream);

    script.trigger("relay-joins").unwrap();
    assert_eq!(
        next_state_of(&mut connection, RELAY).await.channel_id,
        Some(HANGOUT)
    );
    script.trigger("relay-starts-stream").unwrap();
    assert!(next_state_of(&mut connection, RELAY).await.self_stream);
    script.trigger("relay-leaves").unwrap();
    assert_eq!(next_state_of(&mut connection, RELAY).await.channel_id, None);
}
