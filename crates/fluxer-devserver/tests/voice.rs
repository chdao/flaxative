//! The `voice` scenario (`fixtures/scenarios/voice.toml`) driven by the real client crates:
//! op 4 over the gateway, the scripted steps, and the soundboard, entrance-sound and call
//! endpoints. Nothing here leaves the loopback interface.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fluxer_api::{ApiClient, ApiError, SoundUpload};
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, VoiceScriptError, VoiceStep};
use fluxer_gateway::{
    Compression, Connection, ConnectionEvent, FrameDirection, FrameTap, GatewayMachine,
};
use fluxer_proto::gateway::voice::{
    GatewayError, GatewayErrorCode, VoiceServerUpdate, VoiceState, VoiceStateUpdateParams,
};
use fluxer_proto::gateway::{ClientProperties, ReadyPayload};
use fluxer_proto::{
    ChannelType, Envelope, GatewayEvent, LoginRequest, LoginResponse, Opcode, Snowflake,
    UpdateSoundboardSoundRequest,
};
use secrecy::{ExposeSecret, SecretString};
use url::Url;
use uuid::Uuid;

/// The "Forked" guild of `fixtures/gateway/voice_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Its text channel `#general`.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Its voice channels.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const GAMING: Snowflake = Snowflake(1_554_245_927_860_961_282);
/// The second guild, created 300 ms after READY (`fixtures/gateway/guild_create.json`).
const SECOND_GUILD: Snowflake = Snowflake(1_554_245_914_976_059_393);
/// The DM with ada.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// The signed-in user and the members the scenario talks about.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_005);
const HEDY: Snowflake = Snowflake(1_554_240_000_000_000_006);
/// Sounds of the scenario.
const AIRHORN: Snowflake = Snowflake(1_554_260_000_000_000_101);
const FANFARE: Snowflake = Snowflake(1_554_260_000_000_000_102);
/// The soundboard scenario's sound with an animated emoji (#1525).
const PARTY: Snowflake = Snowflake(1_554_260_000_000_000_104);
const TADA: Snowflake = Snowflake(1_554_261_000_000_000_201);
/// Generous: nothing here waits for more than one step of the timeline.
const STEP: Duration = Duration::from_secs(15);

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn clip(name: &str) -> Vec<u8> {
    std::fs::read(fixtures().join("media").join(name)).unwrap()
}

fn spawn() -> DevServer {
    DevServer::spawn(&fixtures(), "voice")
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

async fn connect_with_tap(server: &DevServer, token: &str, tap: Option<FrameTap>) -> Connection {
    let well_known = ApiClient::new(server.instance_url.clone(), Uuid::nil())
        .discover()
        .await
        .unwrap();
    let machine = GatewayMachine::new(SecretString::from(token), ClientProperties::default())
        .with_seed(13)
        .with_compression(Compression::None);
    Connection::connect_with_tap(
        Url::parse(&well_known.endpoints.gateway).unwrap(),
        machine,
        tap,
    )
    .await
    .unwrap()
}

/// A gateway session that has received its `READY`.
async fn ready_session(server: &DevServer, token: &str) -> (Connection, ReadyPayload) {
    let mut connection = connect_with_tap(server, token, None).await;
    let ready = next_matching(&mut connection, |event| match event {
        GatewayEvent::Ready(ready) => Some(*ready),
        _ => None,
    })
    .await;
    (connection, ready)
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

/// Joins `channel` over the gateway and returns the connection id the server handed out.
async fn join(connection: &mut Connection, guild: Option<Snowflake>, channel: Snowflake) -> String {
    connection.send(VoiceStateUpdateParams::join(guild, channel, false, false).into_envelope());
    next_state_of(connection, ME).await.connection_id
}

fn voice_states_of(ready: &ReadyPayload, user: Snowflake) -> Vec<&VoiceState> {
    ready
        .guilds
        .iter()
        .flat_map(|guild| &guild.voice_states)
        .filter(|state| state.user_id == user)
        .collect()
}

#[tokio::test]
async fn voice_scenario_starts_with_four_members_in_two_voice_channels() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let (_connection, ready) = ready_session(&server, &token).await;

    let guild = ready.guilds.iter().find(|guild| guild.id == GUILD).unwrap();
    let voice_channels: Vec<Snowflake> = guild
        .channels
        .iter()
        .filter(|channel| channel.r#type == ChannelType::GuildVoice)
        .map(|channel| channel.id)
        .collect();
    assert_eq!(voice_channels, [HANGOUT, GAMING]);

    assert_eq!(guild.voice_states.len(), 5);
    assert!(voice_states_of(&ready, ME).is_empty());
    let ada = voice_states_of(&ready, ADA);
    assert_eq!(ada.len(), 1);
    assert!(!ada[0].self_mute && !ada[0].self_deaf);
    assert_eq!(ada[0].channel_id, Some(HANGOUT));
    assert!(ada[0].member.is_some());
    // One muted, one deafened ...
    let grace = voice_states_of(&ready, GRACE);
    assert!(grace[0].self_mute && !grace[0].self_deaf);
    let hedy = voice_states_of(&ready, HEDY);
    assert!(hedy[0].self_mute && hedy[0].self_deaf);
    // ... and one on two devices.
    let linus = voice_states_of(&ready, LINUS);
    assert_eq!(linus.len(), 2);
    assert_ne!(linus[0].connection_id, linus[1].connection_id);
    assert!(linus.iter().all(|state| state.channel_id == Some(GAMING)));
    assert!(linus.iter().any(|state| state.is_mobile));
}

#[tokio::test]
async fn op4_join_is_answered_with_state_and_server_update() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let (mut connection, _ready) = ready_session(&server, &token).await;

    connection
        .send(VoiceStateUpdateParams::join(Some(GUILD), HANGOUT, true, false).into_envelope());

    // The state first, then the server to connect to; both are voice dispatches, so nothing
    // else of the timeline is taken for them.
    let mut voice = Vec::new();
    while voice.len() < 2 {
        let event = next_matching(&mut connection, |event| match event {
            GatewayEvent::VoiceStateUpdate(ref state) if state.user_id == ME => Some(event),
            GatewayEvent::VoiceServerUpdate(_) => Some(event),
            _ => None,
        })
        .await;
        voice.push(event);
    }
    let GatewayEvent::VoiceStateUpdate(state) = &voice[0] else {
        panic!("expected VOICE_STATE_UPDATE first, got {:?}", voice[0]);
    };
    assert_eq!(state.guild_id, Some(GUILD));
    assert_eq!(state.channel_id, Some(HANGOUT));
    assert!(state.self_mute && !state.self_deaf);
    assert!(!state.connection_id.is_empty());
    assert_eq!(state.version, Some(0));
    assert_eq!(
        state.member.as_ref().map(|member| member.user.id()),
        Some(ME),
        "a guild voice state carries the member"
    );
    let GatewayEvent::VoiceServerUpdate(VoiceServerUpdate::Sfu {
        token,
        endpoint,
        connection_id,
        guild_id,
        channel_id,
        e2ee_key,
    }) = &voice[1]
    else {
        panic!("expected an SFU VOICE_SERVER_UPDATE, got {:?}", voice[1]);
    };
    assert_eq!(endpoint, "fake://room");
    assert_eq!(token.expose_secret(), "dev");
    assert_eq!(connection_id, &state.connection_id);
    assert_eq!(*guild_id, Some(GUILD));
    assert_eq!(*channel_id, Some(HANGOUT));
    assert!(e2ee_key.is_none());

    // Unmuting on the same connection only updates the state.
    let mut unmute = VoiceStateUpdateParams::join(Some(GUILD), HANGOUT, false, false);
    unmute.connection_id = Some(state.connection_id.clone());
    connection.send(unmute.into_envelope());
    let updated = next_state_of(&mut connection, ME).await;
    assert_eq!(updated.connection_id, state.connection_id);
    assert!(!updated.self_mute);
    assert_eq!(updated.version, Some(1));

    // Moving to the other channel keeps the connection and hands out a server again. As on
    // the gateway (`guild_voice_connection_move.erl`), the connection is first announced
    // without a channel, then the server update comes, then the state in the new channel
    // (issue #1540).
    let mut moved = VoiceStateUpdateParams::join(Some(GUILD), GAMING, false, false);
    moved.connection_id = Some(state.connection_id.clone());
    connection.send(moved.into_envelope());
    let mut voice = Vec::new();
    while voice.len() < 3 {
        let event = next_matching(&mut connection, |event| match event {
            GatewayEvent::VoiceStateUpdate(ref state) if state.user_id == ME => Some(event),
            GatewayEvent::VoiceServerUpdate(_) => Some(event),
            _ => None,
        })
        .await;
        voice.push(event);
    }
    let GatewayEvent::VoiceStateUpdate(left) = &voice[0] else {
        panic!(
            "expected the state leaving Hangout first, got {:?}",
            voice[0]
        );
    };
    assert_eq!(left.connection_id, state.connection_id);
    assert_eq!(left.channel_id, None);
    let GatewayEvent::VoiceServerUpdate(VoiceServerUpdate::Sfu {
        channel_id,
        connection_id,
        ..
    }) = &voice[1]
    else {
        panic!("expected an SFU VOICE_SERVER_UPDATE, got {:?}", voice[1]);
    };
    assert_eq!(*channel_id, Some(GAMING));
    assert_eq!(connection_id, &state.connection_id);
    let GatewayEvent::VoiceStateUpdate(arrived) = &voice[2] else {
        panic!("expected the state in Gaming last, got {:?}", voice[2]);
    };
    assert_eq!(arrived.connection_id, state.connection_id);
    assert_eq!(arrived.channel_id, Some(GAMING));
}

#[tokio::test]
async fn op4_for_something_that_is_not_a_voice_channel_is_a_gateway_error() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let errors: Arc<Mutex<Vec<GatewayError>>> = Arc::default();
    let seen = Arc::clone(&errors);
    let tap: FrameTap = Arc::new(move |direction, frame: &Envelope| {
        if direction == FrameDirection::Received
            && frame.op == Opcode::GatewayError
            && let Some(error) = frame.d.clone().and_then(|d| serde_json::from_value(d).ok())
        {
            seen.lock().unwrap().push(error);
        }
    });
    let mut connection = connect_with_tap(&server, &token, Some(tap)).await;
    // Frames queued before READY are dropped by the connection.
    next_matching(&mut connection, |event| match event {
        GatewayEvent::Ready(_) => Some(()),
        _ => None,
    })
    .await;

    connection
        .send(VoiceStateUpdateParams::join(Some(GUILD), GENERAL, false, false).into_envelope());
    connection.send(
        VoiceStateUpdateParams::join(Some(GUILD), Snowflake(42), false, false).into_envelope(),
    );
    let mut stale = VoiceStateUpdateParams::join(Some(GUILD), HANGOUT, false, false);
    stale.connection_id = Some("never-issued".to_owned());
    connection.send(stale.into_envelope());
    // Answered in order, so a real join after them proves the three errors have arrived.
    let _ = join(&mut connection, Some(GUILD), HANGOUT).await;

    let codes: Vec<GatewayErrorCode> = errors
        .lock()
        .unwrap()
        .iter()
        .map(|error| error.code.clone())
        .collect();
    assert_eq!(
        codes,
        [
            GatewayErrorCode::VoiceInvalidChannelType,
            GatewayErrorCode::VoiceChannelNotFound,
            GatewayErrorCode::VoiceConnectionNotFound,
        ]
    );
}

#[tokio::test]
async fn op4_leave_removes_state() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let (mut connection, _ready) = ready_session(&server, &token).await;
    let connection_id = join(&mut connection, Some(GUILD), HANGOUT).await;

    // A second session sees the state in its READY and the leave as it happens.
    let (mut observer, ready) = ready_session(&server, &token).await;
    let mine = voice_states_of(&ready, ME);
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].connection_id, connection_id);

    connection.send(
        VoiceStateUpdateParams::leave(Some(GUILD), Some(connection_id.clone())).into_envelope(),
    );
    for session in [&mut connection, &mut observer] {
        let left = next_state_of(session, ME).await;
        assert_eq!(left.channel_id, None);
        assert_eq!(left.connection_id, connection_id);
        assert_eq!(left.guild_id, Some(GUILD));
    }
    let (_third, ready) = ready_session(&server, &token).await;
    assert!(voice_states_of(&ready, ME).is_empty());
    // The members that were there still are.
    assert_eq!(voice_states_of(&ready, LINUS).len(), 2);
}

#[tokio::test]
async fn closing_the_gateway_session_leaves_voice() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let (mut observer, _ready) = ready_session(&server, &token).await;
    let (mut connection, _ready) = ready_session(&server, &token).await;
    let connection_id = join(&mut connection, Some(GUILD), GAMING).await;
    assert_eq!(
        next_state_of(&mut observer, ME).await.channel_id,
        Some(GAMING)
    );

    connection.close().await;
    let left = next_state_of(&mut observer, ME).await;
    assert_eq!(left.channel_id, None);
    assert_eq!(left.connection_id, connection_id);
}

#[tokio::test]
async fn scripted_effect_send_is_dispatched() {
    let server = spawn();
    let (api, token) = demo_session(&server).await;
    let (mut connection, _ready) = ready_session(&server, &token).await;
    let script = server.voice_script();

    script.trigger("airhorn").unwrap();
    let effect = next_matching(&mut connection, |event| match event {
        GatewayEvent::VoiceChannelEffectSend(effect) => Some(effect),
        _ => None,
    })
    .await;
    assert_eq!(effect.user_id, ADA);
    // No channel in the step: the one ada is in.
    assert_eq!(effect.channel_id, HANGOUT);
    assert_eq!(effect.guild_id, Some(GUILD));
    assert_eq!(effect.sound_id, AIRHORN);
    assert_eq!(effect.source_guild_id, Some(GUILD));
    assert_eq!(effect.sound_volume, Some(0.8));
    assert_eq!(effect.emoji_name.as_deref(), Some("📯"));
    assert_eq!(effect.duration_ms, Some(150));
    assert_eq!(effect.content_type.as_deref(), Some("audio/wav"));
    // The clip is served by the devserver itself.
    let url = effect.url.expect("an effect has the sound's URL");
    assert!(url.starts_with(server.instance_url.as_str()), "{url}");
    assert_eq!(api.fetch_media(&url).await.unwrap(), clip("blip.wav"));

    assert_eq!(
        script.trigger("no-such-step"),
        Err(VoiceScriptError::UnknownStep("no-such-step".to_owned()))
    );
    assert_eq!(
        script.run(&VoiceStep::EffectSend {
            user_id: RELAY,
            channel_id: None,
            sound_id: AIRHORN,
        }),
        Err(VoiceScriptError::NotInVoice(RELAY))
    );
    assert_eq!(
        script.run(&VoiceStep::EffectSend {
            user_id: ADA,
            channel_id: None,
            sound_id: Snowflake(9),
        }),
        Err(VoiceScriptError::UnknownSound(Snowflake(9)))
    );
}

#[tokio::test]
async fn scripted_steps_change_voice_states_and_reach_subscribers() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let (mut connection, _ready) = ready_session(&server, &token).await;
    let script = server.voice_script();
    let mut steps = script.subscribe();
    assert!(script.names().contains(&"relay-joins".to_owned()));

    // join, with the connection id the scenario gives it
    script.trigger("relay-joins").unwrap();
    let joined = next_state_of(&mut connection, RELAY).await;
    assert_eq!(joined.channel_id, Some(HANGOUT));
    assert_eq!(joined.connection_id, "quiet-otter");
    assert_eq!(
        joined.member.as_ref().map(|member| member.user.id()),
        Some(RELAY)
    );

    // entrance_sound, in the channel the user is in
    script.trigger("relay-entrance").unwrap();
    let entrance = next_matching(&mut connection, |event| match event {
        GatewayEvent::EntranceSoundPlay(play) => Some(play),
        _ => None,
    })
    .await;
    assert_eq!(entrance.user_id, RELAY);
    assert_eq!(entrance.channel_id, HANGOUT);
    assert_eq!(entrance.guild_id, Some(GUILD));
    assert_eq!(entrance.sound_id, TADA);
    assert!(entrance.url.starts_with(server.instance_url.as_str()));

    // mute
    script
        .run(&VoiceStep::Mute {
            user_id: RELAY,
            connection_id: None,
            self_mute: true,
            self_deaf: true,
        })
        .unwrap();
    let muted = next_state_of(&mut connection, RELAY).await;
    assert!(muted.self_mute && muted.self_deaf);
    assert_eq!(muted.version, Some(1));

    // speak: nothing on the gateway (speaking travels over the media connection), only to
    // the subscribers, with the connection resolved
    script
        .run(&VoiceStep::Speak {
            user_id: RELAY,
            connection_id: None,
            speaking: true,
        })
        .unwrap();

    // leave
    script.trigger("relay-leaves").unwrap();
    let left = next_state_of(&mut connection, RELAY).await;
    assert_eq!(left.channel_id, None);
    assert_eq!(left.connection_id, "quiet-otter");

    // one of two devices leaves; the other stays
    script.trigger("linus-phone-leaves").unwrap();
    let left = next_state_of(&mut connection, LINUS).await;
    assert_eq!(left.channel_id, None);
    assert_eq!(left.connection_id, "dusty-wren");
    let (_second, ready) = ready_session(&server, &token).await;
    let linus = voice_states_of(&ready, LINUS);
    assert_eq!(linus.len(), 1);
    assert_eq!(linus[0].connection_id, "calm-lynx");

    // The timed steps of the scenario (ada and grace) may have started meanwhile.
    let mut played = Vec::new();
    while let Ok(step) = steps.try_recv() {
        if matches!(step.user_id(), Some(RELAY | LINUS)) {
            played.push(step);
        }
    }
    let quiet_otter = Some("quiet-otter".to_owned());
    assert_eq!(
        played,
        [
            VoiceStep::Join {
                user_id: RELAY,
                channel_id: HANGOUT,
                connection_id: quiet_otter.clone(),
                self_mute: false,
                self_deaf: false,
            },
            VoiceStep::EntranceSound {
                user_id: RELAY,
                channel_id: Some(HANGOUT),
                sound_id: TADA,
            },
            VoiceStep::Mute {
                user_id: RELAY,
                connection_id: quiet_otter.clone(),
                self_mute: true,
                self_deaf: true,
            },
            VoiceStep::Speak {
                user_id: RELAY,
                connection_id: quiet_otter.clone(),
                speaking: true,
            },
            VoiceStep::Leave {
                user_id: RELAY,
                connection_id: quiet_otter,
            },
            VoiceStep::Leave {
                user_id: LINUS,
                connection_id: Some("dusty-wren".to_owned()),
            },
        ]
    );

    assert_eq!(
        script.run(&VoiceStep::Speak {
            user_id: RELAY,
            connection_id: None,
            speaking: true,
        }),
        Err(VoiceScriptError::NotInVoice(RELAY))
    );
    assert_eq!(
        script.run(&VoiceStep::Join {
            user_id: RELAY,
            channel_id: GENERAL,
            connection_id: None,
            self_mute: false,
            self_deaf: false,
        }),
        Err(VoiceScriptError::NotAVoiceChannel(GENERAL))
    );
}

#[tokio::test]
async fn timeline_plays_the_timed_steps() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let mut steps = server.voice_script().subscribe();
    let (mut connection, _ready) = ready_session(&server, &token).await;

    // `grace-unmutes` (3000 ms) and `airhorn` (4200 ms) are the timed steps with a dispatch.
    let unmuted = next_state_of(&mut connection, GRACE).await;
    assert!(!unmuted.self_mute);
    let effect = next_matching(&mut connection, |event| match event {
        GatewayEvent::VoiceChannelEffectSend(effect) => Some(effect),
        _ => None,
    })
    .await;
    assert_eq!(effect.sound_id, AIRHORN);

    let first = tokio::time::timeout(STEP, steps.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        first,
        VoiceStep::Speak {
            user_id: ADA,
            connection_id: Some("amber-kestrel".to_owned()),
            speaking: true,
        }
    );
}

#[tokio::test]
async fn scripted_call_create_rings_and_op4_joins_the_call() {
    let server = spawn();
    let (api, token) = demo_session(&server).await;
    let (mut connection, _ready) = ready_session(&server, &token).await;

    server.voice_script().trigger("ada-calls").unwrap();
    let call = next_matching(&mut connection, |event| match event {
        GatewayEvent::CallCreate(call) => Some(call),
        _ => None,
    })
    .await;
    assert_eq!(call.channel_id, DM);
    assert_eq!(call.ringing, [ME]);
    assert_eq!(call.voice_states.len(), 1);
    assert_eq!(call.voice_states[0].user_id, ADA);

    // Answering: a DM voice state has no guild, and the call stops ringing.
    connection.send(VoiceStateUpdateParams::join(None, DM, false, false).into_envelope());
    let state = next_state_of(&mut connection, ME).await;
    assert_eq!(state.guild_id, None);
    assert_eq!(state.channel_id, Some(DM));
    let update = next_matching(&mut connection, |event| match event {
        GatewayEvent::CallUpdate(call) => Some(call),
        _ => None,
    })
    .await;
    assert!(update.ringing.is_empty());
    let mut users: Vec<Snowflake> = update.voice_states.iter().map(|s| s.user_id).collect();
    users.sort_unstable();
    assert_eq!(users, [ME, ADA]);

    // Ending it over REST deletes the call for everyone.
    api.end_call(DM).await.unwrap();
    let deleted = next_matching(&mut connection, |event| match event {
        GatewayEvent::CallDelete(call) => Some(call),
        _ => None,
    })
    .await;
    assert_eq!(deleted.channel_id, DM);
}

/// The caller of a scripted call is in it: her voice state in the DM reaches the recipients
/// before the `CALL_CREATE`, and the one she has in Hangout stays (#1080).
#[tokio::test]
async fn scripted_call_create_puts_the_caller_in_the_dm() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let (mut connection, ready) = ready_session(&server, &token).await;
    let in_hangout = |ready: &ReadyPayload| {
        voice_states_of(ready, ADA)
            .iter()
            .any(|state| state.channel_id == Some(HANGOUT))
    };
    assert!(in_hangout(&ready), "ada starts in Hangout");

    server.voice_script().trigger("ada-calls").unwrap();
    let state = next_state_of(&mut connection, ADA).await;
    assert_eq!(state.guild_id, None);
    assert_eq!(state.channel_id, Some(DM));
    let call = next_matching(&mut connection, |event| match event {
        GatewayEvent::CallCreate(call) => Some(call),
        _ => None,
    })
    .await;
    assert_eq!(call.channel_id, DM);
    assert_eq!(call.voice_states.len(), 1);
    assert_eq!(call.voice_states[0].user_id, ADA);
    assert_eq!(call.voice_states[0].channel_id, Some(DM));

    // A session that starts now sees her in Hangout still.
    let (_later, ready) = ready_session(&server, &token).await;
    assert!(in_hangout(&ready), "ada's Hangout connection stays");
}

#[tokio::test]
async fn soundboard_endpoints_serve_fixture_sounds() {
    let server = spawn();
    let (api, token) = demo_session(&server).await;
    let (mut connection, _ready) = ready_session(&server, &token).await;
    let base = server.instance_url.as_str();

    // Default sounds and the guild's soundboard, each clip downloadable.
    let defaults = api.soundboard_default_sounds().await.unwrap();
    assert_eq!(defaults.len(), 1);
    assert_eq!(defaults[0].name, "quack");
    assert_eq!(defaults[0].guild_id, None);
    let sounds = api.guild_soundboard_sounds(GUILD).await.unwrap();
    let ids: Vec<Snowflake> = sounds.iter().map(|sound| sound.sound_id).collect();
    assert_eq!(ids, [AIRHORN, FANFARE]);
    assert!(sounds.iter().all(|sound| sound.guild_id == Some(GUILD)));
    for (sound, file) in [
        (&defaults[0], "blip.wav"),
        (&sounds[0], "blip.wav"),
        (&sounds[1], "tada.wav"),
    ] {
        assert_eq!(sound.content_type.as_deref(), Some("audio/wav"));
        let url = sound.url.as_deref().expect("a served sound has a URL");
        assert!(url.starts_with(base), "{url}");
        let bytes = api.fetch_media(url).await.unwrap();
        assert!(bytes.starts_with(b"RIFF"));
        assert_eq!(bytes, clip(file), "{file}");
    }
    // The second guild ("guild_create.json", with an icon) has a soundboard of its own,
    // with ada as the creator of its sound.
    let second = api.guild_soundboard_sounds(SECOND_GUILD).await.unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].name, "rimshot");
    assert_eq!(second[0].user_id, Some(ADA));
    assert_eq!(second[0].emoji_name.as_deref(), Some("🥁"));
    let unknown = api.guild_soundboard_sounds(Snowflake(7)).await.unwrap_err();
    assert!(
        matches!(unknown, ApiError::Http { status: 404, .. }),
        "{unknown:?}"
    );
    let missing = api
        .fetch_media(&format!("{base}media/nothing.wav"))
        .await
        .unwrap_err();
    assert!(
        matches!(missing, ApiError::Http { status: 404, .. }),
        "{missing:?}"
    );

    // Managing the guild's sounds is echoed on the gateway.
    let created = api
        .create_soundboard_sound(
            GUILD,
            &SoundUpload {
                name: "drumroll",
                content_type: "audio/wav",
                audio: b"RIFF",
                volume: Some(0.5),
                emoji_id: None,
                emoji_name: Some("🥁"),
            },
        )
        .await
        .unwrap();
    assert_eq!(created.name, "drumroll");
    assert_eq!(created.user_id, Some(ME));
    let echoed = next_matching(&mut connection, |event| match event {
        GatewayEvent::GuildSoundboardSoundCreate(sound) => Some(sound),
        _ => None,
    })
    .await;
    assert_eq!(echoed, created);
    let renamed = api
        .update_soundboard_sound(
            GUILD,
            created.sound_id,
            &UpdateSoundboardSoundRequest {
                name: Some("drums".to_owned()),
                ..UpdateSoundboardSoundRequest::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(renamed.name, "drums");
    assert_eq!(renamed.emoji_name.as_deref(), Some("🥁"));
    api.delete_soundboard_sound(GUILD, created.sound_id)
        .await
        .unwrap();
    let deleted = next_matching(&mut connection, |event| match event {
        GatewayEvent::GuildSoundboardSoundDelete(deleted) => Some(deleted),
        _ => None,
    })
    .await;
    assert_eq!(deleted.sound_id, created.sound_id);
    assert_eq!(api.guild_soundboard_sounds(GUILD).await.unwrap().len(), 2);

    // Entrance sounds: the library, and playing one in a voice channel.
    let library = api.entrance_sounds().await.unwrap();
    assert_eq!(library.sounds.len(), 2);
    assert_eq!(library.sounds[0].id, TADA);
    assert_eq!(library.sounds[0].size_bytes, clip("tada.wav").len() as u64);
    assert_eq!(library.selections.len(), 3);
    assert_eq!(
        api.fetch_media(&library.sounds[0].url).await.unwrap(),
        clip("tada.wav")
    );
    api.post_entrance_sound(HANGOUT, TADA).await.unwrap();
    let play = next_matching(&mut connection, |event| match event {
        GatewayEvent::EntranceSoundPlay(play) => Some(play),
        _ => None,
    })
    .await;
    assert_eq!(play.user_id, ME);
    assert_eq!(play.channel_id, HANGOUT);
    assert_eq!(play.url, library.sounds[0].url);

    // Calls: eligibility, regions, ringing and hanging up in the DM.
    let eligibility = api.call_eligibility(DM).await.unwrap();
    assert!(eligibility.ringable);
    assert_eq!(api.rtc_regions(DM).await.unwrap().len(), 2);
    api.ring(DM, None).await.unwrap();
    let call = next_matching(&mut connection, |event| match event {
        GatewayEvent::CallCreate(call) => Some(call),
        _ => None,
    })
    .await;
    assert_eq!(call.channel_id, DM);
    assert_eq!(call.ringing, [ADA]);
    api.stop_ringing(DM, None).await.unwrap();
    let call = next_matching(&mut connection, |event| match event {
        GatewayEvent::CallUpdate(call) => Some(call),
        _ => None,
    })
    .await;
    assert!(call.ringing.is_empty());
    api.end_call(DM).await.unwrap();
    let ended = next_matching(&mut connection, |event| match event {
        GatewayEvent::CallDelete(call) => Some(call),
        _ => None,
    })
    .await;
    assert_eq!(ended.channel_id, DM);
    let not_a_dm = api.call_eligibility(HANGOUT).await.unwrap_err();
    assert!(
        matches!(not_a_dm, ApiError::Http { status: 404, .. }),
        "{not_a_dm:?}"
    );
}

#[tokio::test]
async fn voice_endpoints_need_the_token() {
    let server = spawn();
    let anonymous = ApiClient::new(server.instance_url.clone(), Uuid::nil());
    assert!(matches!(
        anonymous.soundboard_default_sounds().await,
        Err(ApiError::Unauthorized)
    ));
    assert!(matches!(
        anonymous
            .send_soundboard_sound(HANGOUT, AIRHORN, None)
            .await,
        Err(ApiError::Unauthorized)
    ));
    assert!(matches!(
        anonymous.entrance_sounds().await,
        Err(ApiError::Unauthorized)
    ));
    assert!(matches!(
        anonymous.end_call(DM).await,
        Err(ApiError::Unauthorized)
    ));
}

#[tokio::test]
async fn send_sound_rate_limit_returns_429_with_retry_after() {
    let server = spawn();
    let (api, token) = demo_session(&server).await;
    let (mut connection, _ready) = ready_session(&server, &token).await;

    // Like the real server: only from inside the voice channel, and only into a voice channel.
    let outside = api
        .send_soundboard_sound(HANGOUT, AIRHORN, Some(GUILD))
        .await
        .unwrap_err();
    assert!(
        matches!(&outside, ApiError::Http { status: 400, code: Some(code), .. } if code == "USER_NOT_IN_VOICE"),
        "{outside:?}"
    );
    let text = api
        .send_soundboard_sound(GENERAL, AIRHORN, Some(GUILD))
        .await
        .unwrap_err();
    assert!(
        matches!(text, ApiError::Http { status: 400, .. }),
        "{text:?}"
    );
    let _ = join(&mut connection, Some(GUILD), HANGOUT).await;
    let unknown = api
        .send_soundboard_sound(HANGOUT, Snowflake(9), Some(GUILD))
        .await
        .unwrap_err();
    assert!(
        matches!(&unknown, ApiError::Http { status: 404, code: Some(code), .. } if code == "UNKNOWN_SOUNDBOARD_SOUND"),
        "{unknown:?}"
    );

    // 10 sends per 10 s, each one coming back to the sender too. Refused requests above did
    // not count.
    for _ in 0..10 {
        api.send_soundboard_sound(HANGOUT, FANFARE, Some(GUILD))
            .await
            .unwrap();
        let effect = next_matching(&mut connection, |event| match event {
            GatewayEvent::VoiceChannelEffectSend(effect) if effect.user_id == ME => Some(effect),
            _ => None,
        })
        .await;
        assert_eq!(effect.sound_id, FANFARE);
        assert_eq!(effect.channel_id, HANGOUT);
    }
    let limited = api
        .send_soundboard_sound(HANGOUT, FANFARE, Some(GUILD))
        .await
        .unwrap_err();
    let ApiError::RateLimited { retry_after } = limited else {
        panic!("expected a rate limit, got {limited:?}");
    };
    assert!(
        retry_after > Duration::ZERO && retry_after <= Duration::from_secs(10),
        "{retry_after:?}"
    );
}

/// The second entrance sound of the scenario, selected for DMs.
const KNOCK: Snowflake = Snowflake(1_554_261_000_000_000_202);

/// A raw request with the session's token, for bodies the typed client cannot send: the
/// status and the JSON body (`Null` when there is none).
async fn raw(
    server: &DevServer,
    token: &str,
    method: reqwest::Method,
    path: &str,
    body: serde_json::Value,
) -> (u16, serde_json::Value) {
    let url = server.instance_url.join(path).unwrap();
    let response = reqwest::Client::new()
        .request(method, url)
        .header("Authorization", token)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    let json = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
    (status, json)
}

/// The `errors[0].code` of an `INVALID_FORM_BODY` answer.
fn form_error_code(body: &serde_json::Value) -> &str {
    assert_eq!(body["code"], "INVALID_FORM_BODY", "{body}");
    body["errors"][0]["code"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn entrance_upload_rename_delete_and_select() {
    use fluxer_proto::EntranceSoundScope;

    let server = spawn();
    let (api, _token) = demo_session(&server).await;

    // The instance turns entrance sounds on.
    let well_known = ApiClient::new(server.instance_url.clone(), Uuid::nil())
        .discover()
        .await
        .unwrap();
    let limits = serde_json::to_value(&well_known.limits).unwrap();
    assert_eq!(
        limits["rules"][0]["overrides"]["feature_voice_entrance_sounds"], 1,
        "{limits}"
    );

    // Upload: 201 with the sound, its clip served, and listed.
    let blip = clip("blip.wav");
    let uploaded = api.upload_entrance_sound("  boop  ", &blip).await.unwrap();
    assert_eq!(uploaded.name, "boop", "the name is trimmed");
    assert_eq!(uploaded.extension, "wav");
    assert_eq!(uploaded.content_type, "audio/wav");
    assert_eq!(uploaded.size_bytes, blip.len() as u64);
    assert_eq!(uploaded.hash.len(), 16, "{}", uploaded.hash);
    assert!(
        (140..=160).contains(&uploaded.duration_ms),
        "blip.wav is 150 ms: {}",
        uploaded.duration_ms
    );
    assert_eq!(api.fetch_media(&uploaded.url).await.unwrap(), blip);
    let library = api.entrance_sounds().await.unwrap();
    assert!(library.sounds.iter().any(|sound| sound == &uploaded));

    // Rename: the same sound under its new name.
    let renamed = api
        .rename_entrance_sound(uploaded.id, "beep")
        .await
        .unwrap();
    assert_eq!(renamed.id, uploaded.id);
    assert_eq!(renamed.name, "beep");
    assert_eq!(renamed.url, uploaded.url);
    let unknown = api
        .rename_entrance_sound(Snowflake(9), "beep")
        .await
        .unwrap_err();
    assert!(
        matches!(unknown, ApiError::Http { status: 400, .. }),
        "{unknown:?}"
    );

    // Select it for the guild, then clear that scope.
    let guild = EntranceSoundScope::Guild(GUILD);
    api.set_entrance_sound_selection(&guild, Some(uploaded.id))
        .await
        .unwrap();
    let selections = api.entrance_sounds().await.unwrap().selections;
    let for_guild: Vec<_> = selections
        .iter()
        .filter(|selection| selection.scope_id == guild.id())
        .collect();
    assert_eq!(
        for_guild.len(),
        1,
        "one selection per scope: {selections:?}"
    );
    assert_eq!(for_guild[0].sound_id, uploaded.id);
    api.set_entrance_sound_selection(&guild, None)
        .await
        .unwrap();
    let selections = api.entrance_sounds().await.unwrap().selections;
    assert!(
        selections
            .iter()
            .all(|selection| selection.scope_id != guild.id()),
        "{selections:?}"
    );
    let unknown = api
        .set_entrance_sound_selection(&EntranceSoundScope::Global, Some(Snowflake(9)))
        .await
        .unwrap_err();
    assert!(
        matches!(unknown, ApiError::Http { status: 400, .. }),
        "{unknown:?}"
    );

    // Delete: gone from the library; deleting it again is still 204, as the server's.
    api.delete_entrance_sound(uploaded.id).await.unwrap();
    let library = api.entrance_sounds().await.unwrap();
    assert!(library.sounds.iter().all(|sound| sound.id != uploaded.id));
    api.delete_entrance_sound(uploaded.id).await.unwrap();

    // What the service refuses, with its validation codes.
    let garbage = api
        .upload_entrance_sound("noise", b"not audio at all")
        .await
        .unwrap_err();
    assert!(
        matches!(&garbage, ApiError::Http { status: 400, code: Some(code), .. } if code == "ENTRANCE_SOUND_INVALID_FORMAT"),
        "{garbage:?}"
    );
    let mut huge = blip.clone();
    huge.resize(
        fluxer_proto::models::soundboard::ENTRANCE_SOUND_MAX_BYTES + 1,
        0,
    );
    let too_large = api.upload_entrance_sound("big", &huge).await.unwrap_err();
    assert!(
        matches!(&too_large, ApiError::Http { status: 400, code: Some(code), .. } if code == "ENTRANCE_SOUND_SIZE_EXCEEDS_LIMIT"),
        "{too_large:?}"
    );
    let long_name = api
        .upload_entrance_sound(&"x".repeat(33), &blip)
        .await
        .unwrap_err();
    assert!(
        matches!(long_name, ApiError::Http { status: 400, .. }),
        "{long_name:?}"
    );
}

#[tokio::test]
async fn entrance_quota_is_eight() {
    let server = spawn();
    let (api, _token) = demo_session(&server).await;
    let blip = clip("blip.wav");
    let already = api.entrance_sounds().await.unwrap().sounds.len();
    assert_eq!(already, 2, "the scenario's library");
    for n in already..fluxer_proto::models::soundboard::ENTRANCE_SOUND_MAX_PER_USER {
        api.upload_entrance_sound(&format!("sound {n}"), &blip)
            .await
            .unwrap();
    }
    let full = api
        .upload_entrance_sound("one more", &blip)
        .await
        .unwrap_err();
    match full {
        ApiError::Http {
            status,
            code,
            message,
        } => {
            assert_eq!(status, 400);
            assert_eq!(code.as_deref(), Some("ENTRANCE_SOUND_QUOTA_REACHED"));
            assert_eq!(
                message,
                "You've reached the limit of 8 saved entrance sounds."
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(api.entrance_sounds().await.unwrap().sounds.len(), 8);
}

#[tokio::test]
async fn entrance_delete_clears_selections() {
    let server = spawn();
    let (api, _token) = demo_session(&server).await;
    let library = api.entrance_sounds().await.unwrap();
    let ids: Vec<Snowflake> = library.sounds.iter().map(|sound| sound.id).collect();
    assert!(ids.contains(&TADA) && ids.contains(&KNOCK), "{ids:?}");
    let scopes_of = |sound: Snowflake, library: &fluxer_proto::EntranceSoundLibrary| {
        let mut scopes: Vec<String> = library
            .selections
            .iter()
            .filter(|selection| selection.sound_id == sound)
            .map(|selection| selection.scope_id.clone())
            .collect();
        scopes.sort();
        scopes
    };
    assert_eq!(
        scopes_of(TADA, &library),
        ["global", "guild:1554245914976059392"]
    );
    assert_eq!(scopes_of(KNOCK, &library), ["dms"]);

    api.delete_entrance_sound(TADA).await.unwrap();
    let library = api.entrance_sounds().await.unwrap();
    assert!(library.sounds.iter().all(|sound| sound.id != TADA));
    assert!(
        scopes_of(TADA, &library).is_empty(),
        "{:?}",
        library.selections
    );
    assert_eq!(
        scopes_of(KNOCK, &library),
        ["dms"],
        "the other sound keeps its own"
    );
}

#[tokio::test]
async fn selection_scope_is_validated() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let put = |scope: serde_json::Value, sound: serde_json::Value| {
        raw(
            &server,
            &token,
            reqwest::Method::PUT,
            "api/v1/users/@me/entrance-sound-selections",
            serde_json::json!({"scope_id": scope, "sound_id": sound}),
        )
    };
    // `EntranceSoundConstants.ts`: global, guilds, dms or guild:<1 to 20 digits>.
    for scope in [
        "global",
        "guilds",
        "dms",
        "guild:1554245914976059392",
        "guild:1",
    ] {
        let (status, body) = put(scope.into(), TADA.0.to_string().into()).await;
        assert_eq!(status, 204, "{scope}: {body}");
    }
    for scope in [
        "",
        "GLOBAL",
        "guild:",
        "guild:abc",
        "guild:123456789012345678901",
        "channel:1",
        " global",
    ] {
        let (status, body) = put(scope.into(), TADA.0.to_string().into()).await;
        assert_eq!(status, 400, "{scope:?}");
        assert_eq!(
            form_error_code(&body),
            "ENTRANCE_SOUND_INVALID_SCOPE",
            "{scope:?}"
        );
    }
    // Clearing goes through the same check.
    let (status, body) = put("nowhere".into(), serde_json::Value::Null).await;
    assert_eq!(status, 400);
    assert_eq!(form_error_code(&body), "ENTRANCE_SOUND_INVALID_SCOPE");
    // `sound_id` is required (null clears); a missing key is a form error.
    let (status, _) = raw(
        &server,
        &token,
        reqwest::Method::PUT,
        "api/v1/users/@me/entrance-sound-selections",
        serde_json::json!({"scope_id": "global"}),
    )
    .await;
    assert_eq!(status, 400);
    // An unknown sound in a valid scope.
    let (status, body) = put("dms".into(), "9".into()).await;
    assert_eq!(status, 400);
    assert_eq!(form_error_code(&body), "ENTRANCE_SOUND_NOT_FOUND");
}

/// `flaxative --devserver soundboard`: the people in Hangout play their sounds again and again
/// (`every_ms`), so a client that joins at any time sees their emoji; a custom emoji goes
/// out by id alone, as the server sends it.
#[tokio::test]
async fn soundboard_scenario_repeats_its_sounds() {
    let server = DevServer::spawn(&fixtures(), "soundboard");
    let (_api, token) = demo_session(&server).await;
    let (mut connection, _ready) = ready_session(&server, &token).await;
    let mut airhorns = 0;
    let mut fanfare = None;
    while airhorns < 2 || fanfare.is_none() {
        let effect = next_matching(&mut connection, |event| match event {
            GatewayEvent::VoiceChannelEffectSend(effect) => Some(effect),
            _ => None,
        })
        .await;
        assert_eq!(effect.channel_id, HANGOUT);
        match effect.user_id {
            ADA => {
                assert_eq!(effect.sound_id, AIRHORN);
                assert_eq!(effect.emoji_name.as_deref(), Some("📯"));
                airhorns += 1;
            }
            GRACE => fanfare = Some(effect),
            HEDY if effect.sound_id == PARTY => {}
            HEDY => assert_eq!(effect.emoji_name.as_deref(), Some("🦆")),
            other => panic!("an effect from {other:?}"),
        }
    }
    let fanfare = fanfare.expect("grace's fanfare");
    assert_eq!(fanfare.emoji_id, Some(Snowflake(1_554_250_000_000_000_777)));
    assert_eq!(fanfare.emoji_name, None);
}

/// The soundboard scenario's party (#1525): hedy plays a sound of Forked whose emoji is
/// animated (`partyhorn` of READY), served as an animated WebP with `animated=true` and as a
/// still one without.
#[tokio::test]
async fn soundboard_scenario_has_an_animated_emoji_sound() {
    const PARTYHORN: Snowflake = Snowflake(1_554_250_000_000_000_778);
    let server = DevServer::spawn(&fixtures(), "soundboard");
    let (api, token) = demo_session(&server).await;
    let (mut connection, _ready) = ready_session(&server, &token).await;
    // Forked's emoji, the party's among them, come after READY.
    let update = next_matching(&mut connection, |event| match event {
        GatewayEvent::GuildEmojisUpdate { guild_id, emojis } => Some((guild_id, emojis)),
        _ => None,
    })
    .await;
    assert_eq!(update.0, GUILD);
    assert!(
        update
            .1
            .iter()
            .any(|emoji| emoji.id == PARTYHORN && emoji.animated)
    );
    let sounds = api.guild_soundboard_sounds(GUILD).await.unwrap();
    let party = sounds
        .iter()
        .find(|sound| sound.sound_id == PARTY)
        .expect("the party");
    assert_eq!(party.emoji_id, Some(PARTYHORN));

    server.voice_script().trigger("hedy-party").unwrap();
    let effect = next_matching(&mut connection, |event| match event {
        GatewayEvent::VoiceChannelEffectSend(effect) if effect.user_id == HEDY => Some(effect),
        _ => None,
    })
    .await;
    assert_eq!(effect.sound_id, PARTY);
    assert_eq!(effect.emoji_id, Some(PARTYHORN));

    let media = api.discover().await.unwrap().endpoints.media;
    let http = reqwest::Client::new();
    let fetch = |query: &'static str| {
        let url = format!("{media}/emojis/{}.webp?size=48{query}", PARTYHORN.0);
        let http = http.clone();
        async move { http.get(url).send().await.unwrap().bytes().await.unwrap() }
    };
    let decoder = |bytes: bytes::Bytes| {
        image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(bytes.to_vec())).unwrap()
    };
    assert!(decoder(fetch("&animated=true").await).has_animation());
    assert!(!decoder(fetch("").await).has_animation());
}

/// `voice_devices` (#1539): the signed-in user is in Hangout on a phone and in Gaming on a
/// laptop and a tablet, on no session of this client's; an op 4 with no channel and one of
/// those connection ids ends it ("Switch to this device"), and joining then works as ever.
#[tokio::test]
async fn voice_devices_puts_the_user_on_other_devices_and_switch_ends_them() {
    let server = DevServer::spawn(&fixtures(), "voice_devices");
    let (_api, token) = demo_session(&server).await;
    let (mut connection, ready) = ready_session(&server, &token).await;
    let mut devices = voice_states_of(&ready, ME)
        .into_iter()
        .map(|state| (state.connection_id.clone(), state.channel_id))
        .collect::<Vec<_>>();
    while devices.len() < 3 {
        let state = next_state_of(&mut connection, ME).await;
        devices.push((state.connection_id, state.channel_id));
    }
    devices.sort();
    assert_eq!(
        devices,
        vec![
            ("charlie-laptop".to_owned(), Some(GAMING)),
            ("charlie-phone".to_owned(), Some(HANGOUT)),
            ("charlie-tablet".to_owned(), Some(GAMING)),
        ]
    );

    // "Switch to this device" in Hangout: the phone's connection ends, then the join.
    connection.send(
        VoiceStateUpdateParams::leave(Some(GUILD), Some("charlie-phone".to_owned()))
            .into_envelope(),
    );
    let left = next_state_of(&mut connection, ME).await;
    assert_eq!(left.connection_id, "charlie-phone");
    assert_eq!(left.channel_id, None);
    let mine = join(&mut connection, Some(GUILD), HANGOUT).await;
    assert!(!mine.starts_with("charlie-"), "a new connection: {mine}");

    // "Switch to this device" in Gaming, as a move (#1540): the laptop and the tablet end,
    // then the move answers in the gateway's order: this connection without a channel, then
    // in Gaming with the same id.
    for device in ["charlie-laptop", "charlie-tablet"] {
        connection.send(
            VoiceStateUpdateParams::leave(Some(GUILD), Some(device.to_owned())).into_envelope(),
        );
        let left = next_state_of(&mut connection, ME).await;
        assert_eq!(left.connection_id, device);
        assert_eq!(left.channel_id, None);
    }
    let mut moved = VoiceStateUpdateParams::join(Some(GUILD), GAMING, false, false);
    moved.connection_id = Some(mine.clone());
    connection.send(moved.into_envelope());
    let left = next_state_of(&mut connection, ME).await;
    assert_eq!(
        (left.connection_id.as_str(), left.channel_id),
        (mine.as_str(), None)
    );
    let arrived = next_state_of(&mut connection, ME).await;
    assert_eq!(
        (arrived.connection_id.as_str(), arrived.channel_id),
        (mine.as_str(), Some(GAMING))
    );

    // On request the phone comes back.
    server.voice_script().trigger("phone-returns").unwrap();
    let back = next_state_of(&mut connection, ME).await;
    assert_eq!(back.connection_id, "charlie-phone");
    assert_eq!(back.channel_id, Some(HANGOUT));
}
