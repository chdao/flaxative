//! The `overlay` scenario (`fixtures/scenarios/overlay.toml`; Overlay plan, Task 12): what the
//! in-game overlay's acceptance run needs from a server. Hangout with 13 made-up members (a
//! long name, a right-to-left name, a name with an emoji; two muted, one deafened, one
//! server-muted, one streaming, one on camera), an empty second voice channel, a DM for a call,
//! and the named steps the acceptance test drives through the fake room: speaking, a member
//! beyond the tenth row speaking, a join and a leave, six changes at once, the media connection
//! dropping and returning. Events come through the real gateway client; nothing here leaves
//! the loopback interface.

use std::path::PathBuf;
use std::time::Duration;

use fluxer_api::ApiClient;
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, VoiceScriptError, VoiceStep};
use fluxer_gateway::{Compression, Connection, ConnectionEvent, GatewayMachine};
use fluxer_proto::gateway::voice::{VoiceState, VoiceStateUpdateParams};
use fluxer_proto::gateway::{ClientProperties, ReadyPayload};
use fluxer_proto::{ChannelType, GatewayEvent, LoginRequest, LoginResponse, Snowflake};
use secrecy::SecretString;
use tokio::sync::broadcast;
use url::Url;
use uuid::Uuid;

/// The "Forked" guild of `fixtures/gateway/overlay_ready.json`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// Hangout, the crowded channel, and Gaming, the empty one.
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const GAMING: Snowflake = Snowflake(1_554_245_927_860_961_282);
/// The DM with ada, for a call.
const DM_WITH_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// The signed-in user and the members the steps name.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_005);
const HEDY: Snowflake = Snowflake(1_554_240_000_000_000_006);
const MARLOWE: Snowflake = Snowflake(1_554_240_000_000_001_006);
const ZEPHYR: Snowflake = Snowflake(1_554_240_000_000_001_010);
/// The six members of `six-leave` and `six-return`.
const SIX: [Snowflake; 6] = [
    Snowflake(1_554_240_000_000_001_001),
    Snowflake(1_554_240_000_000_001_002),
    Snowflake(1_554_240_000_000_001_003),
    Snowflake(1_554_240_000_000_001_007),
    Snowflake(1_554_240_000_000_001_008),
    Snowflake(1_554_240_000_000_001_009),
];
/// Grace's stream in Hangout.
const GRACE_KEY: &str = "1554245914976059392:1554245927860961280:brisk-heron";
/// The rows the overlay shows before "+N more" (Overlay spec §8.1).
const OVERLAY_ROWS: usize = 10;
/// Generous: nothing here waits for more than one answer.
const STEP: Duration = Duration::from_secs(15);

/// Every named step, in file order.
const NAMES: [&str; 11] = [
    "ada-speaks",
    "ada-stops",
    "zephyr-speaks",
    "zephyr-stops",
    "linus-joins",
    "linus-leaves",
    "six-leave",
    "six-return",
    "connection-drops",
    "connection-returns",
    "ada-calls",
];

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn spawn() -> DevServer {
    DevServer::spawn(&fixtures(), "overlay")
}

/// A gateway session of the demo user that has received its `READY`.
async fn ready_session(server: &DevServer) -> (Connection, ReadyPayload) {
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
    let gateway = Url::parse(&anonymous.discover().await.unwrap().endpoints.gateway).unwrap();
    let machine = GatewayMachine::new(
        SecretString::from(session.token),
        ClientProperties::default(),
    )
    .with_seed(11)
    .with_compression(Compression::None);
    let mut connection = Connection::connect(gateway, machine).await.unwrap();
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

/// The next step played, as subscribers get it.
async fn next_step(steps: &mut broadcast::Receiver<VoiceStep>) -> VoiceStep {
    tokio::time::timeout(STEP, steps.recv())
        .await
        .expect("no step played in time")
        .expect("the step channel closed")
}

/// The voice states of `channel` in `READY`.
fn states_in(ready: &ReadyPayload, channel: Snowflake) -> Vec<&VoiceState> {
    ready
        .guilds
        .iter()
        .filter(|guild| guild.id == GUILD)
        .flat_map(|guild| &guild.voice_states)
        .filter(|state| state.channel_id == Some(channel))
        .collect()
}

/// The name the client shows for a voice state: the member's nick, else the user's global
/// name, else the username.
fn shown_name(state: &VoiceState) -> String {
    let member = state
        .member
        .as_ref()
        .expect("a guild voice state has its member");
    let user = member.user.full().expect("the member's user is attached");
    member
        .nick
        .clone()
        .or_else(|| user.global_name.clone())
        .unwrap_or_else(|| user.username.clone())
}

fn is_right_to_left(name: &str) -> bool {
    // Hebrew, Arabic, Syriac, Thaana, N'Ko and their presentation forms.
    name.chars().any(|c| {
        matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
    })
}

fn has_emoji(name: &str) -> bool {
    name.chars()
        .any(|c| matches!(c, '\u{1F300}'..='\u{1FAFF}' | '\u{2600}'..='\u{27BF}'))
}

#[tokio::test]
async fn scenario_loads() {
    // Every fixture of the scenario is checked against the proto types when it loads.
    let server = DevServer::try_spawn(&fixtures(), "overlay");
    assert!(server.is_ok(), "{:?}", server.err());
    let server = server.unwrap();
    let (_connection, ready) = ready_session(&server).await;
    assert_eq!(ready.user.id, ME);

    let guild = ready.guilds.iter().find(|guild| guild.id == GUILD).unwrap();
    let voice: Vec<_> = guild
        .channels
        .iter()
        .filter(|channel| channel.r#type == ChannelType::GuildVoice)
        .map(|channel| (channel.id, channel.name.clone().unwrap_or_default()))
        .collect();
    assert_eq!(
        voice,
        [
            (HANGOUT, "Hangout".to_owned()),
            (GAMING, "Gaming".to_owned())
        ]
    );
    // The second voice channel is empty, and the signed-in user is in no channel.
    assert!(states_in(&ready, GAMING).is_empty());
    assert!(
        guild
            .voice_states
            .iter()
            .all(|state| state.user_id != ME && state.user_id != LINUS)
    );

    // The DM with ada, for a call.
    let dm = ready
        .private_channels
        .iter()
        .find(|channel| channel.id == DM_WITH_ADA)
        .expect("the DM with ada");
    assert_eq!(dm.r#type, ChannelType::Dm);
}

#[tokio::test]
async fn hangout_has_13_members_with_the_marks() {
    let server = spawn();
    let (_connection, ready) = ready_session(&server).await;
    let hangout = states_in(&ready, HANGOUT);
    let mut users: Vec<Snowflake> = hangout.iter().map(|state| state.user_id).collect();
    users.sort_unstable();
    users.dedup();
    assert_eq!(users.len(), 13, "one connection each");
    assert_eq!(hangout.len(), 13);
    // With the signed-in user that is more than the overlay's rows.
    assert!(users.len() + 1 > OVERLAY_ROWS + 1);

    // The marks: two muted, one deafened, one server-muted, one streaming, one on camera.
    let users_where = |test: fn(&VoiceState) -> bool| -> Vec<Snowflake> {
        hangout
            .iter()
            .filter(|state| test(state))
            .map(|state| state.user_id)
            .collect()
    };
    let muted = users_where(|s| s.self_mute && !s.self_deaf && !s.mute && !s.deaf);
    assert_eq!(muted.len(), 2, "two muted: {muted:?}");
    assert_eq!(users_where(|s| s.self_deaf), [HEDY]);
    assert_eq!(users_where(|s| s.mute), [MARLOWE]);
    assert!(users_where(|s| s.deaf).is_empty());
    assert_eq!(users_where(|s| s.self_stream), [GRACE]);
    assert_eq!(users_where(|s| s.self_video), [ADA]);
    let grace = hangout.iter().find(|s| s.user_id == GRACE).unwrap();
    assert_eq!(
        grace.viewer_stream_keys.as_deref(),
        Some(&[GRACE_KEY.to_owned()][..])
    );
    // A server mute shows on the member too, as the gateway sets both
    // (`guild_voice_member.erl:107-109`, `:144-161`).
    let marlowe = hangout.iter().find(|s| s.user_id == MARLOWE).unwrap();
    assert!(marlowe.member.as_ref().unwrap().mute);

    // The names: a long one, a right-to-left one, one with an emoji; nobody has an avatar.
    let names: Vec<String> = hangout.iter().map(|state| shown_name(state)).collect();
    assert!(
        names.iter().any(|name| name.chars().count() > 40),
        "{names:?}"
    );
    assert!(names.iter().any(|name| is_right_to_left(name)), "{names:?}");
    assert!(names.iter().any(|name| has_emoji(name)), "{names:?}");
    for state in &hangout {
        let member = state.member.as_ref().unwrap();
        assert_eq!(member.avatar, None);
        assert_eq!(member.user.full().unwrap().avatar, None);
    }

    // Zephyr, who speaks in `zephyr-speaks`, is beyond the tenth row: the local user first,
    // then by name (in any case-insensitive or case-sensitive order of Latin names).
    let zephyr = hangout.iter().find(|s| s.user_id == ZEPHYR).unwrap();
    let before = names
        .iter()
        .filter(|name| name.to_lowercase() < shown_name(zephyr).to_lowercase())
        .count();
    assert!(1 + before >= OVERLAY_ROWS, "{before} names before Zephyr");
}

#[tokio::test]
async fn scripted_steps_are_named() {
    let server = spawn();
    let script = server.voice_script();
    assert_eq!(script.names(), NAMES);

    let (mut connection, _ready) = ready_session(&server).await;
    let mut steps = script.subscribe();

    // A member starts and stops speaking: only subscribers see it.
    script.trigger("ada-speaks").unwrap();
    assert_eq!(
        next_step(&mut steps).await,
        VoiceStep::Speak {
            user_id: ADA,
            connection_id: Some("amber-kestrel".to_owned()),
            speaking: true
        }
    );
    script.trigger("ada-stops").unwrap();
    assert!(matches!(
        next_step(&mut steps).await,
        VoiceStep::Speak {
            user_id: ADA,
            speaking: false,
            ..
        }
    ));
    script.trigger("zephyr-speaks").unwrap();
    assert!(matches!(
        next_step(&mut steps).await,
        VoiceStep::Speak {
            user_id: ZEPHYR,
            speaking: true,
            ..
        }
    ));
    script.trigger("zephyr-stops").unwrap();
    assert!(matches!(
        next_step(&mut steps).await,
        VoiceStep::Speak {
            user_id: ZEPHYR,
            speaking: false,
            ..
        }
    ));

    // One joins, one leaves.
    script.trigger("linus-joins").unwrap();
    let joined = next_state_of(&mut connection, LINUS).await;
    assert_eq!(joined.channel_id, Some(HANGOUT));
    assert_eq!(
        joined.member.as_ref().map(|member| member.user.id()),
        Some(LINUS)
    );
    script.trigger("linus-leaves").unwrap();
    assert_eq!(next_state_of(&mut connection, LINUS).await.channel_id, None);
    assert!(matches!(
        next_step(&mut steps).await,
        VoiceStep::Join { .. }
    ));
    assert!(matches!(
        next_step(&mut steps).await,
        VoiceStep::Leave { .. }
    ));

    // Six change at once: six leaves, back to back, then six joins on the same connections.
    script.trigger("six-leave").unwrap();
    let mut left = Vec::new();
    for _ in 0..6 {
        let state = next_matching(&mut connection, |event| match event {
            GatewayEvent::VoiceStateUpdate(state) => Some(*state),
            _ => None,
        })
        .await;
        assert_eq!(state.channel_id, None);
        left.push(state.user_id);
        // Subscribers get each step, resolved, and not the group.
        let step = next_step(&mut steps).await;
        assert_eq!(step.user_id(), Some(state.user_id));
        assert!(matches!(
            step,
            VoiceStep::Leave {
                connection_id: Some(_),
                ..
            }
        ));
    }
    assert_eq!(left, SIX);
    script.trigger("six-return").unwrap();
    for user in SIX {
        let state = next_state_of(&mut connection, user).await;
        assert_eq!(state.channel_id, Some(HANGOUT));
        assert!(matches!(
            next_step(&mut steps).await,
            VoiceStep::Join { .. }
        ));
    }

    // The media connection drops and returns: only while the signed-in user is in voice.
    assert_eq!(
        script.trigger("connection-drops"),
        Err(VoiceScriptError::NotInVoice(ME))
    );
    connection
        .send(VoiceStateUpdateParams::join(Some(GUILD), HANGOUT, false, false).into_envelope());
    assert_eq!(
        next_state_of(&mut connection, ME).await.channel_id,
        Some(HANGOUT)
    );
    script.trigger("connection-drops").unwrap();
    assert_eq!(
        next_step(&mut steps).await,
        VoiceStep::MediaConnection { connected: false }
    );
    script.trigger("connection-returns").unwrap();
    assert_eq!(
        next_step(&mut steps).await,
        VoiceStep::MediaConnection { connected: true }
    );

    // A DM call: ada calls, ringing the signed-in user.
    script.trigger("ada-calls").unwrap();
    let call = next_matching(&mut connection, |event| match event {
        GatewayEvent::CallCreate(call) => Some(call),
        _ => None,
    })
    .await;
    assert_eq!(call.channel_id, DM_WITH_ADA);
    assert_eq!(call.ringing, [ME]);
    assert_eq!(call.voice_states.len(), 1);
    assert_eq!(call.voice_states[0].user_id, ADA);
}
