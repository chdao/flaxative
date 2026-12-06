//! The `camera` scenario (`fixtures/scenarios/camera.toml`) driven by the real client crates:
//! `self_video` echoed or stripped as the gateway does (`voice_utils.erl:45-49`), the camera
//! user limit (`VOICE_CAMERA_USER_LIMIT`, `guild_voice_connection_util.erl:106-126`), the
//! channel user limit while a camera is on (`guild_voice_permissions.erl:188-192`) and the
//! scripted steps that turn members' cameras on and off. No camera is involved anywhere: the
//! devserver only moves flags. Nothing here leaves the loopback interface.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fluxer_api::ApiClient;
use fluxer_devserver::{
    DEMO_LOGIN, DEMO_PASSWORD, DevServer, LiveCamera, VoiceScriptError, VoiceStep,
};
use fluxer_gateway::{
    Compression, Connection, ConnectionEvent, FrameDirection, FrameTap, GatewayMachine,
};
use fluxer_proto::gateway::voice::{
    GatewayError, GatewayErrorCode, VoiceState, VoiceStateUpdateParams,
};
use fluxer_proto::gateway::{ClientProperties, ReadyPayload};
use fluxer_proto::{
    ChannelType, Envelope, GatewayEvent, LoginRequest, LoginResponse, Opcode, Permissions,
    Snowflake,
};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;

/// The "Forked" guild of `fixtures/gateway/camera_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its voice channels: Hangout allows STREAM, Gaming denies it to `@everyone`.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const GAMING: Snowflake = Snowflake(1_554_245_927_860_961_282);
/// The DM with ada.
const DM_WITH_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// The signed-in user and the members the scenario talks about.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_005);
const HEDY: Snowflake = Snowflake(1_554_240_000_000_000_006);
/// Grace's stream in Hangout.
const GRACE_KEY: &str = "1554245914976059392:1554245927860961280:brisk-heron";
/// `VOICE_CHANNEL_CAMERA_USER_LIMIT` (`LimitConstants.ts:17`).
const CAMERA_USER_LIMIT: usize = 25;
/// Generous: nothing here waits for more than one answer.
const STEP: Duration = Duration::from_secs(15);

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn spawn() -> DevServer {
    DevServer::spawn(&fixtures(), "camera")
}

/// Logs in as the demo user; returns its token.
async fn demo_token(server: &DevServer) -> String {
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
    session.token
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
        .with_seed(23)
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

/// Joins `channel` of the guild (or the DM when `guild` is `None`) as a new connection.
async fn join(
    connection: &mut Connection,
    guild: Option<Snowflake>,
    channel: Snowflake,
    self_video: bool,
) -> VoiceState {
    let mut params = VoiceStateUpdateParams::join(guild, channel, false, false);
    params.self_video = self_video;
    connection.send(params.into_envelope());
    next_state_of(connection, ME).await
}

/// Op 4 for the existing connection `joined`, in `channel`, with `self_video` and
/// `self_mute`.
fn update(joined: &VoiceState, channel: Snowflake, self_video: bool, self_mute: bool) -> Envelope {
    Envelope::new(
        Opcode::VoiceStateUpdate,
        Some(json!({
            "guild_id": joined.guild_id,
            "channel_id": channel,
            "connection_id": joined.connection_id,
            "self_mute": self_mute,
            "self_video": self_video,
        })),
    )
}

fn states_of(ready: &ReadyPayload, user: Snowflake) -> Vec<&VoiceState> {
    ready
        .guilds
        .iter()
        .flat_map(|guild| &guild.voice_states)
        .filter(|state| state.user_id == user)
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

/// The users with a camera on in `channel`, the signed-in user's connections included.
fn camera_users(cameras: &[LiveCamera], channel: Snowflake) -> Vec<Snowflake> {
    let mut users: Vec<Snowflake> = cameras
        .iter()
        .filter(|camera| camera.channel_id == channel)
        .map(|camera| camera.user_id)
        .collect();
    users.sort_unstable();
    users.dedup();
    users
}

#[tokio::test]
async fn scenario_parses_with_proto_types() {
    // Every fixture of the scenario is checked against the proto types when it loads.
    let server = DevServer::try_spawn(&fixtures(), "camera");
    assert!(server.is_ok(), "{:?}", server.err());
    let server = server.unwrap();
    let token = demo_token(&server).await;
    let (_connection, ready, errors) = ready_session(&server, &token).await;
    assert_eq!(ready.user.id, ME);

    // Hangout: ada on camera, grace streaming and on camera (her own key in her list), hedy
    // neither; the signed-in user is in no channel.
    let ada = states_of(&ready, ADA);
    assert_eq!(ada.len(), 1);
    assert!(ada[0].self_video && !ada[0].self_stream);
    assert_eq!(ada[0].channel_id, Some(HANGOUT));
    let grace = states_of(&ready, GRACE);
    assert!(grace[0].self_video && grace[0].self_stream);
    assert_eq!(
        grace[0].viewer_stream_keys.as_deref(),
        Some(&[GRACE_KEY.to_owned()][..])
    );
    let hedy = states_of(&ready, HEDY);
    assert!(!hedy[0].self_video && !hedy[0].self_stream);
    assert_eq!(hedy[0].channel_id, Some(HANGOUT));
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

    // The DM with ada, for a call.
    let dm = ready
        .private_channels
        .iter()
        .find(|channel| channel.id == DM_WITH_ADA)
        .expect("the DM with ada");
    assert_eq!(dm.r#type, ChannelType::Dm);

    // What the fake room publishes: ada's and grace's cameras, grace's stream.
    let script = server.voice_script();
    let cameras = script.cameras();
    assert_eq!(camera_users(&cameras, HANGOUT), [ADA, GRACE]);
    let ada_camera = cameras.iter().find(|camera| camera.user_id == ADA).unwrap();
    assert_eq!(ada_camera.guild_id, Some(GUILD));
    assert_eq!(ada_camera.connection_id, "amber-kestrel");
    assert_eq!(
        ada_camera.identity(),
        "user_1554240000000000002_amber-kestrel"
    );
    let streams = script.streams();
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].user_id, GRACE);
    for name in [
        "ada-camera-off",
        "ada-camera-on",
        "hedy-camera-on",
        "linus-camera-on",
        "fill-hangout-cameras",
        "crowd-hangout",
        "clear-hangout",
        "hangout-loses-stream",
        "ada-calls",
    ] {
        assert!(script.names().iter().any(|known| known == name), "{name}");
    }
    assert!(codes(&errors).is_empty());
}

#[tokio::test]
async fn self_video_echoed_with_stream_permission_and_stripped_without() {
    let server = spawn();
    let token = demo_token(&server).await;
    let (mut connection, _ready, errors) = ready_session(&server, &token).await;

    // Hangout allows STREAM: the camera is echoed, and the fake room publishes it.
    let joined = join(&mut connection, Some(GUILD), HANGOUT, true).await;
    assert!(joined.self_video);
    assert!(
        server
            .voice_script()
            .cameras()
            .iter()
            .any(|camera| camera.user_id == ME && camera.connection_id == joined.connection_id)
    );

    // Turning it off is echoed too.
    connection.send(update(&joined, HANGOUT, false, false));
    let off = next_state_of(&mut connection, ME).await;
    assert!(!off.self_video);
    assert!(
        !server
            .voice_script()
            .cameras()
            .iter()
            .any(|camera| camera.user_id == ME)
    );

    // Gaming denies STREAM: a move there with the camera on is accepted, without it.
    connection.send(update(&joined, GAMING, true, false));
    // The gateway takes the connection out of Hangout first (#1540).
    let left = next_state_of(&mut connection, ME).await;
    assert_eq!(left.channel_id, None);
    let moved = next_state_of(&mut connection, ME).await;
    assert_eq!(moved.channel_id, Some(GAMING));
    assert!(!moved.self_video, "stripped without STREAM");
    // And an update in Gaming asking for it again is stripped again.
    connection.send(update(&joined, GAMING, true, true));
    let again = next_state_of(&mut connection, ME).await;
    assert!(again.self_mute);
    assert!(!again.self_video);

    // A DM call needs no permission.
    let in_dm = join(&mut connection, None, DM_WITH_ADA, true).await;
    assert_eq!(in_dm.channel_id, Some(DM_WITH_ADA));
    assert!(in_dm.self_video);
    assert!(codes(&errors).is_empty(), "{:?}", codes(&errors));
}

#[tokio::test]
async fn twenty_sixth_camera_is_refused_with_the_error() {
    let server = spawn();
    let token = demo_token(&server).await;
    let (mut connection, _ready, errors) = ready_session(&server, &token).await;
    let joined = join(&mut connection, Some(GUILD), HANGOUT, false).await;
    let script = server.voice_script();

    // 25 other users with their camera on.
    script.trigger("fill-hangout-cameras").unwrap();
    let in_hangout = camera_users(&script.cameras(), HANGOUT);
    assert_eq!(in_hangout.len(), CAMERA_USER_LIMIT);
    assert!(in_hangout.contains(&ADA) && in_hangout.contains(&GRACE));
    assert!(!in_hangout.contains(&ME));

    // The 26th camera is refused with the error, and the whole op 4 with it: the mute it
    // carried does not happen either.
    connection.send(update(&joined, HANGOUT, true, true));
    connection.send(update(&joined, HANGOUT, false, false));
    let state = next_state_of(&mut connection, ME).await;
    assert!(!state.self_mute && !state.self_video);
    assert_eq!(codes(&errors), [GatewayErrorCode::VoiceCameraUserLimit]);
    // A second connection cannot even enter: with cameras on, Hangout holds at most 25 other
    // users, and the gateway checks that limit first (`check_voice_permissions_and_limits`).
    let mut fresh = VoiceStateUpdateParams::join(Some(GUILD), HANGOUT, false, false);
    fresh.self_video = true;
    connection.send(fresh.into_envelope());
    connection.send(update(&joined, HANGOUT, false, true));
    let state = next_state_of(&mut connection, ME).await;
    assert!(state.self_mute);
    assert_eq!(
        codes(&errors),
        [
            GatewayErrorCode::VoiceCameraUserLimit,
            GatewayErrorCode::VoiceChannelFull
        ]
    );
    assert!(!script.cameras().iter().any(|camera| camera.user_id == ME));

    // A scripted member cannot go past the limit either.
    assert_eq!(
        script.trigger("hedy-camera-on"),
        Err(VoiceScriptError::CameraUserLimit(HANGOUT))
    );

    // Another channel is not affected by Hangout's cameras: a second connection in the DM.
    let mut dm = VoiceStateUpdateParams::join(None, DM_WITH_ADA, false, false);
    dm.self_video = true;
    connection.send(dm.into_envelope());
    let in_dm = next_matching(&mut connection, |event| match event {
        GatewayEvent::VoiceStateUpdate(state)
            if state.user_id == ME && state.channel_id == Some(DM_WITH_ADA) =>
        {
            Some(*state)
        }
        _ => None,
    })
    .await;
    assert!(in_dm.self_video);

    // Clearing the fillers frees the slots.
    script.trigger("clear-hangout").unwrap();
    assert_eq!(camera_users(&script.cameras(), HANGOUT), [ADA, GRACE]);
    connection.send(update(&joined, HANGOUT, true, false));
    let on = next_matching(&mut connection, |event| match event {
        GatewayEvent::VoiceStateUpdate(state)
            if state.connection_id == joined.connection_id && state.self_video =>
        {
            Some(*state)
        }
        _ => None,
    })
    .await;
    assert_eq!(on.channel_id, Some(HANGOUT));
}

#[tokio::test]
async fn own_second_device_is_not_counted_twice() {
    let server = spawn();
    let token = demo_token(&server).await;
    let (mut desktop, _ready, desktop_errors) = ready_session(&server, &token).await;
    let (mut laptop, _ready, laptop_errors) = ready_session(&server, &token).await;
    let script = server.voice_script();

    // The signed-in user in Hangout on two devices, the camera on on one of them ...
    let first = join(&mut desktop, Some(GUILD), HANGOUT, true).await;
    assert!(first.self_video);
    laptop.send(VoiceStateUpdateParams::join(Some(GUILD), HANGOUT, false, false).into_envelope());
    let second = next_matching(&mut laptop, |event| match event {
        GatewayEvent::VoiceStateUpdate(state)
            if state.user_id == ME && state.connection_id != first.connection_id =>
        {
            Some(*state)
        }
        _ => None,
    })
    .await;
    assert!(!second.self_video);
    // ... and 24 others with theirs on: 25 users.
    script
        .run(&VoiceStep::FillCameras {
            channel_id: HANGOUT,
            count: CAMERA_USER_LIMIT - 1,
            camera: true,
        })
        .unwrap();
    assert_eq!(
        camera_users(&script.cameras(), HANGOUT).len(),
        CAMERA_USER_LIMIT
    );

    // The same user's second device turning its camera on is still 25 users.
    laptop.send(update(&second, HANGOUT, true, false));
    let second = next_matching(&mut laptop, |event| match event {
        GatewayEvent::VoiceStateUpdate(state)
            if state.connection_id == second.connection_id && state.self_video =>
        {
            Some(*state)
        }
        _ => None,
    })
    .await;
    assert_ne!(second.connection_id, first.connection_id);
    assert!(second.self_video);
    let mine: Vec<LiveCamera> = script
        .cameras()
        .into_iter()
        .filter(|camera| camera.user_id == ME)
        .collect();
    assert_eq!(mine.len(), 2);
    assert!(codes(&desktop_errors).is_empty());
    assert!(codes(&laptop_errors).is_empty());

    // Someone else is the 26th.
    assert_eq!(
        script.trigger("hedy-camera-on"),
        Err(VoiceScriptError::CameraUserLimit(HANGOUT))
    );
}

#[tokio::test]
async fn user_limit_is_25_while_a_camera_is_on() {
    let server = spawn();
    let token = demo_token(&server).await;
    let (mut connection, _ready, errors) = ready_session(&server, &token).await;
    let script = server.voice_script();

    // Hangout has no user limit of its own; 25 other users are in it, ada and grace with
    // their camera on: the effective limit is 25, and it is full.
    script
        .run(&VoiceStep::FillCameras {
            channel_id: HANGOUT,
            count: CAMERA_USER_LIMIT,
            camera: false,
        })
        .unwrap();
    let mut probe = VoiceStateUpdateParams::join(Some(GUILD), HANGOUT, false, false);
    connection.send(probe.clone().into_envelope());
    let elsewhere = join(&mut connection, Some(GUILD), GAMING, false).await;
    assert_eq!(elsewhere.channel_id, Some(GAMING));
    assert_eq!(codes(&errors), [GatewayErrorCode::VoiceChannelFull]);
    // A move into it is refused too.
    connection.send(update(&elsewhere, HANGOUT, false, false));
    connection.send(update(&elsewhere, GAMING, false, true));
    let stayed = next_state_of(&mut connection, ME).await;
    assert_eq!(stayed.channel_id, Some(GAMING));
    assert_eq!(
        codes(&errors),
        [
            GatewayErrorCode::VoiceChannelFull,
            GatewayErrorCode::VoiceChannelFull
        ]
    );

    // Without a camera on, the channel has no limit.
    script.trigger("ada-camera-off").unwrap();
    script
        .run(&VoiceStep::StopCamera {
            user_id: GRACE,
            connection_id: None,
        })
        .unwrap();
    assert!(camera_users(&script.cameras(), HANGOUT).is_empty());
    probe.self_mute = true;
    connection.send(probe.into_envelope());
    let joined = next_matching(&mut connection, |event| match event {
        GatewayEvent::VoiceStateUpdate(state)
            if state.user_id == ME && state.channel_id == Some(HANGOUT) =>
        {
            Some(*state)
        }
        _ => None,
    })
    .await;
    assert!(joined.self_mute);
    assert_eq!(codes(&errors).len(), 2);

    // Pushed above 25 participants (the client disables its camera button there).
    script.trigger("crowd-hangout").unwrap();
    let ready = ready_session(&server, &token).await.1;
    let mut users: Vec<Snowflake> = ready
        .guilds
        .iter()
        .flat_map(|guild| &guild.voice_states)
        .filter(|state| state.channel_id == Some(HANGOUT))
        .map(|state| state.user_id)
        .collect();
    users.sort_unstable();
    users.dedup();
    assert!(users.len() > CAMERA_USER_LIMIT, "{} users", users.len());
}

#[tokio::test]
async fn steps_publish_and_unpublish_remote_cameras() {
    let server = spawn();
    let token = demo_token(&server).await;
    let (mut connection, _ready, _errors) = ready_session(&server, &token).await;
    let script = server.voice_script();
    let mut played = script.subscribe();

    // ada turns her camera off: her state says so, and the fake room drops her camera.
    script.trigger("ada-camera-off").unwrap();
    let ada = next_state_of(&mut connection, ADA).await;
    assert!(!ada.self_video);
    assert_eq!(camera_users(&script.cameras(), HANGOUT), [GRACE]);
    assert_eq!(
        played.recv().await.unwrap(),
        VoiceStep::StopCamera {
            user_id: ADA,
            connection_id: Some("amber-kestrel".to_owned()),
        }
    );

    // ... and on again.
    script.trigger("ada-camera-on").unwrap();
    assert!(next_state_of(&mut connection, ADA).await.self_video);
    assert_eq!(camera_users(&script.cameras(), HANGOUT), [ADA, GRACE]);
    assert_eq!(
        played.recv().await.unwrap(),
        VoiceStep::StartCamera {
            user_id: ADA,
            connection_id: Some("amber-kestrel".to_owned()),
        }
    );

    // hedy joins them.
    script.trigger("hedy-camera-on").unwrap();
    assert!(next_state_of(&mut connection, HEDY).await.self_video);
    assert_eq!(camera_users(&script.cameras(), HANGOUT), [ADA, GRACE, HEDY]);

    // linus may not: Gaming has no STREAM.
    assert_eq!(
        script.trigger("linus-camera-on"),
        Err(VoiceScriptError::NoStreamPermission(GAMING))
    );
    assert!(camera_users(&script.cameras(), GAMING).is_empty());

    // A user who is not in voice has no camera to turn on.
    assert_eq!(
        script.run(&VoiceStep::StartCamera {
            user_id: ME,
            connection_id: None,
        }),
        Err(VoiceScriptError::NotInVoice(ME))
    );

    // The fillers come and go with their steps.
    script.trigger("fill-hangout-cameras").unwrap();
    assert_eq!(
        camera_users(&script.cameras(), HANGOUT).len(),
        CAMERA_USER_LIMIT
    );
    script.trigger("clear-hangout").unwrap();
    assert_eq!(camera_users(&script.cameras(), HANGOUT), [ADA, GRACE, HEDY]);

    // The signed-in user's camera in Hangout, then Hangout loses STREAM: the gateway clears
    // every camera there, the signed-in user's too (as a permission change does).
    let joined = join(&mut connection, Some(GUILD), HANGOUT, true).await;
    assert!(joined.self_video);
    script.trigger("hangout-loses-stream").unwrap();
    let cleared = next_state_of(&mut connection, ME).await;
    assert!(!cleared.self_video);
    assert!(camera_users(&script.cameras(), HANGOUT).is_empty());
    assert!(script.streams().is_empty());
}
