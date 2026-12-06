//! The status-API payload (Voice plan, Task 11; facts §9): what companion apps are told
//! about the local user's voice connection, as the fork's `DesktopVoiceStatusBridge.ts`
//! builds it.
//!
//! The fixtures in `fixtures/status/` are `voice_status` frames with the member names, the
//! member order and the value types of the fork's `VoiceStatusPayload`
//! (`packages/desktop_ipc/src/DesktopBridgeTypes.ts`, documented with an example frame in
//! `fluxer_docs/src/content/docs/topics/local-status-api.md`), filled with the ids of
//! `fixtures/gateway/ready.json`.

use flaxative_core::selectors::voice_status;
use flaxative_core::selectors::voice_status::{DefaultAvatarBase, voice_status_with};
use flaxative_core::voice::LocalPublication;
use flaxative_core::voice::{
    AudioEvent, CaptureCapabilities, CaptureEvent, CaptureSourceInfo, CaptureSources,
    DisconnectReason, SourceChoice, SourceKind, TrackSource, VoiceEvent,
};
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, Effect, TimerId, UserAction};
use fluxer_proto::status::{VoiceStatusConnectionState, VoiceStatusPayload};
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const VOICE_SERVER_UPDATE: &str =
    include_str!("../../../fixtures/gateway/voice_server_update.json");
const STATUS_CONNECTED: &str = include_str!("../../../fixtures/status/voice_status_connected.json");
const STATUS_DISCONNECTED: &str =
    include_str!("../../../fixtures/status/voice_status_disconnected.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
// Not in any fixture.
const GRACE: Snowflake = Snowflake(1_554_249_000_000_000_011);

/// The connection id of the `VOICE_SERVER_UPDATE` fixture.
const MINE: &str = "amber-kestrel";

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn dispatch(app: &mut App, t: &str, d: Value) -> Vec<Effect> {
    let event = GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch");
    assert!(
        !matches!(event, GatewayEvent::Unknown { .. }),
        "{t} is not a typed dispatch"
    );
    app.apply(CoreEvent::Gateway(event))
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn ready_app() -> App {
    let mut app = new_app();
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charlie@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    dispatch(&mut app, "READY", payload(READY));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

/// `d` of a `VOICE_STATE_UPDATE` for a connection in "Hangout", with `extra` on top.
fn state(app: &mut App, user: Snowflake, connection: &str, extra: Value) {
    let mut d = json!({
        "guild_id": FORKED.0.to_string(),
        "channel_id": HANGOUT.0.to_string(),
        "user_id": user.0.to_string(),
        "connection_id": connection,
    });
    if let (Some(d), Some(extra)) = (d.as_object_mut(), extra.as_object()) {
        d.extend(extra.clone());
    }
    dispatch(app, "VOICE_STATE_UPDATE", d);
}

/// Sends the join of "Hangout" and returns the timer of the wait for the server.
fn join(app: &mut App) -> TimerId {
    let effects = user(
        app,
        UserAction::JoinVoice {
            guild_id: Some(FORKED),
            channel_id: HANGOUT,
        },
    );
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Schedule { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the join has a timeout")
}

/// Charlie in "Hangout" as connection [`MINE`], nobody else there.
fn connected_app() -> App {
    let mut app = ready_app();
    join(&mut app);
    state(&mut app, CHARLIE, MINE, json!({}));
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        payload(VOICE_SERVER_UPDATE),
    );
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    app
}

fn status(app: &App) -> VoiceStatusPayload {
    voice_status(app).expect("a status while logged in")
}

/// `data` of a `voice_status` fixture frame.
fn fixture_data(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("status fixture");
    assert_eq!(frame["type"], "voice_status");
    frame["data"].clone()
}

/// The member names of a JSON object, in the order they are written.
fn keys(text: &str, object_start: &str) -> Vec<String> {
    let start = text.find(object_start).expect("the object") + object_start.len();
    let mut depth = 0_i32;
    let mut keys = Vec::new();
    let mut rest = text[start..].chars().peekable();
    let mut in_string = false;
    let mut current = String::new();
    while let Some(c) = rest.next() {
        if in_string {
            if c == '\\' {
                rest.next();
            } else if c == '"' {
                in_string = false;
                // A string followed by a colon at the top level is a member name.
                while rest.peek().is_some_and(|c| c.is_whitespace()) {
                    rest.next();
                }
                if depth == 0 && rest.peek() == Some(&':') {
                    keys.push(std::mem::take(&mut current));
                }
                current.clear();
            } else {
                current.push(c);
            }
            continue;
        }
        match c {
            '"' => in_string = true,
            '{' | '[' => depth += 1,
            '}' | ']' => {
                depth -= 1;
                if depth < 0 {
                    break;
                }
            }
            _ => {}
        }
    }
    keys
}

#[test]
fn status_payload_disconnected_shape() {
    // Before login there is nothing to say (the fork publishes `null` until its renderer
    // has state).
    let mut app = new_app();
    assert_eq!(voice_status(&app), None);

    let mut app_ready = ready_app();
    let payload = status(&app_ready);
    assert_eq!(
        payload,
        VoiceStatusPayload {
            connection_state: VoiceStatusConnectionState::Disconnected,
            connected: false,
            self_user_id: Some(CHARLIE.0.to_string()),
            presence_status: Some("online".to_owned()),
            self_mute: false,
            self_deaf: false,
            self_video: false,
            self_stream: false,
            channel: None,
            game: None,
        }
    );
    assert_eq!(
        serde_json::to_value(&payload).expect("json"),
        fixture_data(STATUS_DISCONNECTED)
    );

    // The switches are reported outside a voice channel too.
    user(&mut app_ready, UserAction::ToggleSelfDeaf);
    let payload = status(&app_ready);
    assert!(payload.self_mute && payload.self_deaf);
    assert_eq!(payload.channel, None);

    // And after logging out there is nothing again.
    user(&mut app_ready, UserAction::Logout);
    app_ready.apply(CoreEvent::Api(ApiResult::LoggedOut));
    assert_eq!(voice_status(&app_ready), None);

    // Still nothing for an app that only knows its settings.
    user(&mut app, UserAction::ToggleSelfMute);
    assert_eq!(voice_status(&app), None);
}

#[test]
fn status_payload_follows_the_connection() {
    use VoiceStatusConnectionState::{Connected, Connecting, Disconnected, Reconnecting};
    let mut app = ready_app();

    // Op 4 sent: connecting, and the channel is already named.
    join(&mut app);
    let payload = status(&app);
    assert_eq!(payload.connection_state, Connecting);
    assert!(!payload.connected);
    let channel = payload.channel.expect("the channel being joined");
    assert_eq!(channel.channel_id, HANGOUT.0.to_string());
    assert_eq!(channel.channel_name.as_deref(), Some("Hangout"));
    assert_eq!(channel.guild_id, Some(FORKED.0.to_string()));
    assert_eq!(channel.guild_name.as_deref(), Some("Forked"));
    assert!(channel.participants.is_empty());

    state(&mut app, CHARLIE, MINE, json!({}));
    dispatch(&mut app, "VOICE_SERVER_UPDATE", payload_of_server_update());
    assert_eq!(status(&app).connection_state, Connecting);

    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    let payload = status(&app);
    assert_eq!(payload.connection_state, Connected);
    assert!(payload.connected);
    assert_eq!(payload.channel.expect("channel").participants.len(), 1);

    app.apply(CoreEvent::Voice(VoiceEvent::Reconnecting));
    let payload = status(&app);
    assert_eq!(payload.connection_state, Reconnecting);
    assert!(!payload.connected);
    assert!(payload.channel.is_some());

    app.apply(CoreEvent::Voice(VoiceEvent::Reconnected));
    assert_eq!(status(&app).connection_state, Connected);

    // The room is lost for good: failed reads as disconnected, without a channel.
    app.apply(CoreEvent::Voice(VoiceEvent::Disconnected {
        reason: DisconnectReason::ConnectionLost,
    }));
    let payload = status(&app);
    assert_eq!(payload.connection_state, Disconnected);
    assert_eq!(payload.channel, None);
}

fn payload_of_server_update() -> Value {
    payload(VOICE_SERVER_UPDATE)
}

#[test]
fn status_payload_while_a_join_times_out() {
    let mut app = ready_app();
    let timer = join(&mut app);
    app.apply(CoreEvent::Timer(timer));
    let payload = status(&app);
    assert_eq!(
        payload.connection_state,
        VoiceStatusConnectionState::Disconnected
    );
    assert_eq!(payload.channel, None);
}

#[test]
fn status_payload_merges_devices_and_sorts() {
    let mut app = connected_app();
    // Charlie's phone is in the channel too, sharing its screen, muted.
    state(
        &mut app,
        CHARLIE,
        "brisk-heron",
        json!({"self_stream": true, "self_mute": true, "self_deaf": true}),
    );
    // Ada from two devices: one with the camera on, one muted by a moderator.
    state(&mut app, ADA, "quiet-otter", json!({"self_video": true}));
    state(
        &mut app,
        ADA,
        "calm-wren",
        json!({"self_mute": true, "mute": true}),
    );
    // The bot, not allowed to speak.
    state(&mut app, RELAY, "dusty-finch", json!({"suppress": true}));
    // Someone the client has never seen.
    state(&mut app, GRACE, "eager-lark", json!({"deaf": true}));

    let channel = status(&app).channel.expect("channel");
    let order: Vec<&str> = channel
        .participants
        .iter()
        .map(|participant| participant.display_name.as_str())
        .collect();
    // Self first, then by display name (an unknown user's is their id), one entry a user.
    assert_eq!(order, ["Charlie", "1554249000000000011", "ada", "relay"]);

    let [me, grace, ada, relay] = channel.participants.as_slice() else {
        panic!("four participants");
    };
    // Mute and deafen of the local user are this client's own, whatever the phone says;
    // what any device does is OR-ed in.
    assert!(me.is_self);
    assert!(!me.self_mute && !me.self_deaf);
    assert!(me.streaming && !me.camera_on);
    assert_eq!(me.username, "charlie");

    assert!(!ada.is_self);
    assert_eq!(ada.user_id, ADA.0.to_string());
    assert!(ada.camera_on, "the camera of the other device counts");
    assert!(!ada.streaming);

    // Not allowed to speak shows as muted.
    assert!(relay.self_mute && !relay.server_mute);

    assert_eq!(grace.username, "");
    assert_eq!(grace.avatar_url, None);
    assert!(grace.server_deaf && !grace.self_deaf);

    // The local switches show on the local user at once, before the server echoes them.
    user(&mut app, UserAction::ToggleSelfMute);
    let payload = status(&app);
    assert!(payload.self_mute);
    let channel = payload.channel.expect("channel");
    assert!(channel.participants[0].self_mute);
}

#[test]
fn status_payload_sorts_names_without_case_then_by_id() {
    let mut app = connected_app();
    for (id, name) in [(31_u64, "bob"), (32, "Zed"), (33, "alice"), (30, "bob")] {
        dispatch(
            &mut app,
            "VOICE_STATE_UPDATE",
            json!({
                "guild_id": FORKED.0.to_string(),
                "channel_id": HANGOUT.0.to_string(),
                "user_id": id.to_string(),
                "connection_id": format!("device-{id}"),
                "member": {
                    "user": {"id": id.to_string(), "username": name, "discriminator": "0000"},
                    "roles": [],
                    "joined_at": "2026-01-01T00:00:00.000Z",
                },
            }),
        );
    }

    let channel = status(&app).channel.expect("channel");
    let order: Vec<(&str, &str)> = channel
        .participants
        .iter()
        .map(|participant| {
            (
                participant.display_name.as_str(),
                participant.user_id.as_str(),
            )
        })
        .collect();
    assert_eq!(
        order,
        [
            ("Charlie", "1554240000000000001"),
            ("alice", "33"),
            ("bob", "30"),
            ("bob", "31"),
            ("Zed", "32"),
        ]
    );
}

#[test]
fn status_payload_of_a_dm_call_has_no_guild() {
    let mut app = ready_app();
    user(&mut app, UserAction::AcceptCall(DM));
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        json!({
            "channel_id": DM.0.to_string(),
            "user_id": CHARLIE.0.to_string(),
            "connection_id": MINE,
        }),
    );
    dispatch(
        &mut app,
        "VOICE_STATE_UPDATE",
        json!({
            "channel_id": DM.0.to_string(),
            "user_id": ADA.0.to_string(),
            "connection_id": "quiet-otter",
        }),
    );
    dispatch(
        &mut app,
        "VOICE_SERVER_UPDATE",
        json!({
            "token": "livekit-token",
            "endpoint": "wss://fluxer.example/livekit",
            "channel_id": DM.0.to_string(),
            "connection_id": MINE,
        }),
    );
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));

    let payload = status(&app);
    assert!(payload.connected);
    let channel = payload.channel.expect("channel");
    assert_eq!(channel.guild_id, None);
    assert_eq!(channel.guild_name, None);
    assert_eq!(channel.channel_id, DM.0.to_string());
    assert_eq!(channel.channel_name, None);
    let names: Vec<&str> = channel
        .participants
        .iter()
        .map(|participant| participant.display_name.as_str())
        .collect();
    // No guild, so no nickname: Ada's own display name.
    assert_eq!(names, ["Charlie", "Ada L."]);
}

#[test]
fn status_payload_json_matches_fork_fixture() {
    let mut app = connected_app();
    state(
        &mut app,
        CHARLIE,
        "brisk-heron",
        json!({"self_stream": true}),
    );
    state(&mut app, ADA, "quiet-otter", json!({"self_video": true}));
    state(
        &mut app,
        ADA,
        "calm-wren",
        json!({"self_mute": true, "mute": true}),
    );
    state(&mut app, GRACE, "eager-lark", json!({"self_deaf": true}));
    // Ada has an avatar (an animated one: the status carries the static variant).
    dispatch(
        &mut app,
        "PRESENCE_UPDATE",
        json!({
            "user": {
                "id": ADA.0.to_string(),
                "username": "ada",
                "discriminator": "0000",
                "global_name": "Ada L.",
                "avatar": "a_abc123",
            },
            "status": "idle",
            "guild_id": FORKED.0.to_string(),
        }),
    );

    let payload = status(&app);
    let text = serde_json::to_string(&payload).expect("json");
    let value: Value = serde_json::from_str(&text).expect("json value");
    assert_eq!(value, fixture_data(STATUS_CONNECTED));

    // Companion apps written for the Electron client read this text: the members come in
    // the fork's order as well.
    assert_eq!(
        keys(&text, "{"),
        keys(STATUS_CONNECTED, "\"data\": {"),
        "members of the status"
    );
    assert_eq!(
        keys(&text, "\"channel\":{"),
        keys(STATUS_CONNECTED, "\"channel\": {"),
        "members of the channel"
    );
    assert_eq!(
        keys(&text, "\"participants\":[{"),
        keys(STATUS_CONNECTED, "\"participants\": [\n        {"),
        "members of a participant"
    );
    assert_eq!(keys(&text, "\"participants\":[{").len(), 12);

    // And what the fixture holds reads back as the payload.
    let back: VoiceStatusPayload =
        serde_json::from_value(fixture_data(STATUS_CONNECTED)).expect("typed fixture");
    assert_eq!(back, payload);
}

// ---- speaking (#732) -------------------------------------------------------------------

/// A level well above the default threshold, and one well below it.
const LOUD: f32 = 0.05;

/// The LiveKit identity of a connection.
fn identity(user: Snowflake, connection: &str) -> String {
    format!("user_{}_{connection}", user.0)
}

/// A connection in "Hangout" that is in the room with this client and publishes a
/// microphone, its voice state announced first, as the server does.
fn enter_room(app: &mut App, user: Snowflake, connection: &str, extra: Value) {
    state(app, user, connection, extra);
    app.apply(CoreEvent::Voice(VoiceEvent::ParticipantJoined {
        identity: identity(user, connection),
    }));
    app.apply(CoreEvent::Voice(VoiceEvent::TrackPublished {
        identity: identity(user, connection),
        sid: format!("TR_mic_{connection}"),
        source: TrackSource::Microphone,
    }));
}

fn active_speakers(app: &mut App, who: &[(Snowflake, &str)]) {
    app.apply(CoreEvent::Voice(VoiceEvent::ActiveSpeakers(
        who.iter()
            .map(|(user, connection)| identity(*user, connection))
            .collect(),
    )));
}

/// Two loud reports of the processed microphone with the gate open: this client speaks.
fn local_speech(app: &mut App, gate_open: bool) {
    for _ in 0..2 {
        app.apply(CoreEvent::Audio(AudioEvent::LocalLevel {
            rms: LOUD,
            gate_open,
            gate: None,
        }));
    }
}

/// The payload's `speaking` of a user; panics when they are not in it.
fn speaking(app: &App, user: Snowflake) -> bool {
    status(app)
        .channel
        .expect("channel")
        .participants
        .iter()
        .find(|participant| participant.user_id == user.0.to_string())
        .unwrap_or_else(|| panic!("{user:?} is in the payload"))
        .speaking
}

#[test]
fn status_payload_reports_the_active_speaker() {
    let mut app = connected_app();
    enter_room(&mut app, ADA, "quiet-otter", json!({}));
    enter_room(&mut app, RELAY, "dusty-finch", json!({}));
    assert!(!speaking(&app, ADA));

    active_speakers(&mut app, &[(ADA, "quiet-otter")]);
    assert!(speaking(&app, ADA), "LiveKit names ada an active speaker");
    assert!(!speaking(&app, RELAY));
    assert!(!speaking(&app, CHARLIE));
    // The payload says what the sidebar shows.
    assert_eq!(
        speaking(&app, ADA),
        flaxative_core::selectors::is_speaking(&app, ADA)
    );

    active_speakers(&mut app, &[]);
    assert!(!speaking(&app, ADA), "and stops when she does");

    // The level of her audio is enough too.
    for _ in 0..2 {
        app.apply(CoreEvent::Audio(AudioEvent::RemoteLevels(vec![(
            identity(ADA, "quiet-otter"),
            LOUD,
        )])));
    }
    assert!(speaking(&app, ADA), "the level detector hears ada");
}

#[test]
fn status_payload_muted_speaker_is_not_speaking() {
    let mut app = connected_app();
    enter_room(&mut app, ADA, "quiet-otter", json!({}));
    active_speakers(&mut app, &[(ADA, "quiet-otter")]);
    assert!(speaking(&app, ADA));
    // Muted by herself, by a moderator, or not allowed to speak: not speaking, though
    // LiveKit still names her.
    for flag in ["self_mute", "mute", "suppress"] {
        state(&mut app, ADA, "quiet-otter", json!({flag: true}));
        assert!(!speaking(&app, ADA), "{flag}");
        state(
            &mut app,
            ADA,
            "quiet-otter",
            json!({"self_mute": false, "mute": false, "suppress": false}),
        );
        assert!(speaking(&app, ADA), "{flag} lifted");
    }
}

#[test]
fn status_payload_ors_speaking_across_devices() {
    let mut app = connected_app();
    // Ada from two devices; one entry for her, whichever device speaks.
    enter_room(&mut app, ADA, "calm-wren", json!({}));
    enter_room(&mut app, ADA, "quiet-otter", json!({}));
    for device in ["calm-wren", "quiet-otter"] {
        active_speakers(&mut app, &[(ADA, device)]);
        let channel = status(&app).channel.expect("channel");
        let entries: Vec<_> = channel
            .participants
            .iter()
            .filter(|participant| participant.user_id == ADA.0.to_string())
            .collect();
        assert_eq!(entries.len(), 1, "one entry for ada");
        assert!(entries[0].speaking, "ada speaks on {device}");
    }
    // A muted device that LiveKit still names does not count; the other one does.
    state(&mut app, ADA, "calm-wren", json!({"self_mute": true}));
    active_speakers(&mut app, &[(ADA, "calm-wren")]);
    assert!(!speaking(&app, ADA), "only the muted device sounds");
    active_speakers(&mut app, &[(ADA, "calm-wren"), (ADA, "quiet-otter")]);
    assert!(speaking(&app, ADA), "the unmuted device speaks");
    active_speakers(&mut app, &[]);
    assert!(!speaking(&app, ADA));
}

#[test]
fn status_payload_reports_the_local_user_speaking() {
    let mut app = connected_app();
    assert!(!speaking(&app, CHARLIE));
    // This client's own microphone, behind the gate.
    local_speech(&mut app, true);
    assert!(
        speaking(&app, CHARLIE),
        "the local microphone carries speech"
    );
    assert!(status(&app).channel.expect("channel").participants[0].is_self);

    // Muted: not speaking, whatever the microphone picks up.
    user(&mut app, UserAction::ToggleSelfMute);
    assert!(!speaking(&app, CHARLIE), "self muted");
    user(&mut app, UserAction::ToggleSelfMute);
    local_speech(&mut app, true);
    assert!(speaking(&app, CHARLIE));

    // A closed gate is silence.
    for _ in 0..6 {
        app.apply(CoreEvent::Audio(AudioEvent::LocalLevel {
            rms: LOUD,
            gate_open: false,
            gate: None,
        }));
    }
    assert!(!speaking(&app, CHARLIE), "the gate is closed");

    // Charlie's phone in the same room speaks: Charlie speaks.
    enter_room(&mut app, CHARLIE, "brisk-heron", json!({}));
    active_speakers(&mut app, &[(CHARLIE, "brisk-heron")]);
    assert!(
        speaking(&app, CHARLIE),
        "the other device of the local user"
    );

    // Out of the room nobody speaks.
    user(&mut app, UserAction::LeaveVoice);
    assert_eq!(status(&app).channel, None);
}

// ---- avatarUrl (#115 item 3) -----------------------------------------------------------

/// Ada's member in "Forked", as `GUILD_MEMBER_UPDATE` sends it, with `extra` fields.
fn ada_member_update(app: &mut App, extra: Value) {
    let mut d = json!({
        "guild_id": FORKED.0.to_string(),
        "user": {"id": ADA.0.to_string(), "username": "ada", "discriminator": "0000", "avatar": "abc123"},
        "nick": "ada",
        "avatar": null,
        "roles": [],
        "joined_at": "2026-10-02T18:04:11.000Z",
        "mute": false,
        "deaf": false,
    });
    if let (Some(fields), Some(extra)) = (d.as_object_mut(), extra.as_object()) {
        fields.extend(extra.clone());
    }
    dispatch(app, "GUILD_MEMBER_UPDATE", d);
}

fn avatar_of(app: &App, user: Snowflake) -> Option<String> {
    status(app)
        .channel
        .expect("channel")
        .participants
        .into_iter()
        .find(|participant| participant.user_id == user.0.to_string())
        .expect("in the payload")
        .avatar_url
}

#[test]
fn status_payload_avatar_is_the_guild_member_avatar() {
    let mut app = connected_app();
    state(&mut app, ADA, "quiet-otter", json!({}));
    // Her own avatar while the guild has none for her.
    ada_member_update(&mut app, json!({}));
    assert_eq!(
        avatar_of(&app, ADA).as_deref(),
        Some("https://fluxer.forked.io/media/avatars/1554240000000000002/abc123.webp?size=160")
    );
    // Her avatar for the guild, when she set one (the static variant of an animated one).
    ada_member_update(&mut app, json!({"avatar": "a_def456"}));
    assert_eq!(
        avatar_of(&app, ADA).as_deref(),
        Some(
            "https://fluxer.forked.io/media/guilds/1554245914976059392/users/1554240000000000002/avatars/def456.webp?size=160"
        )
    );
    // Unset for the guild (`AVATAR_UNSET`): the default avatar, which has no URL here.
    ada_member_update(
        &mut app,
        json!({"avatar": "a_def456", "profile_flags": flaxative_core::selectors::profile::AVATAR_UNSET}),
    );
    assert_eq!(avatar_of(&app, ADA), None);
}

// ---- The local share and camera, default avatars (Desktop shell plan, Task 15; #734) ----

/// The video publication of the own share.
const MY_VIDEO: &str = "TR_my_video";

/// Starts sharing "Screen 1" with the in-app picker; the capture runs, nothing is published.
fn start_share(app: &mut App) {
    app.apply(CoreEvent::Capture(CaptureEvent::Sources(CaptureSources {
        sources: vec![CaptureSourceInfo {
            id: "screen-1".to_owned(),
            kind: SourceKind::Screen,
            title: "Screen 1".to_owned(),
            app_name: None,
            pid: None,
            hints: Default::default(),
        }],
        capabilities: CaptureCapabilities {
            in_app_picker: true,
            window_audio: true,
        },
    })));
    user(app, UserAction::OpenScreenSharePicker { switch: false });
    user(
        app,
        UserAction::StartScreenShare(SourceChoice::Source("screen-1".to_owned())),
    );
    app.apply(CoreEvent::Capture(CaptureEvent::Started {
        width: 1920,
        height: 1080,
    }));
}

/// The room confirmed the share's video; the gateway has not echoed `self_stream` yet. The
/// share is the app's first, so the store named it `ShareId(1)` (#923).
fn publish_share(app: &mut App) {
    app.apply(CoreEvent::Voice(VoiceEvent::LocalTrackPublished {
        sid: MY_VIDEO.to_owned(),
        source: TrackSource::ScreenShare,
        publication: LocalPublication::Share(flaxative_core::voice::ShareId(1)),
    }));
}

fn me_in(payload: &VoiceStatusPayload) -> &fluxer_proto::status::VoiceStatusParticipant {
    payload
        .channel
        .as_ref()
        .expect("channel")
        .participants
        .iter()
        .find(|participant| participant.is_self)
        .expect("the local user")
}

#[test]
fn self_stream_follows_local_share() {
    let mut app = connected_app();
    assert!(!status(&app).self_stream);

    // The capture runs, but the room has not published it: nobody sees a stream yet.
    start_share(&mut app);
    assert!(!status(&app).self_stream);

    // Published: the switch is on (`LocalVoiceState.getSelfStream`).
    publish_share(&mut app);
    assert!(status(&app).self_stream);
    // No camera in this client: `selfVideo` stays off.
    assert!(!status(&app).self_video);

    // Stopped: off at once.
    user(&mut app, UserAction::StopScreenShare);
    assert!(!status(&app).self_stream);
}

#[test]
fn local_camera_and_stream_before_echo() {
    let mut app = connected_app();
    start_share(&mut app);
    publish_share(&mut app);
    // The server's voice state for this connection still says `self_stream: false` and
    // `self_video: false`; the local share shows on the local user at once
    // (`resolveVoiceParticipantDisplayState`: `remoteStreaming || (isLocalConnection &&
    // localSelfStream)`).
    let payload = status(&app);
    let me = me_in(&payload);
    assert!(me.streaming);
    assert!(!me.camera_on);

    // Another device of the same user does not get this client's share.
    state(&mut app, CHARLIE, "phone", json!({}));
    let payload = status(&app);
    let channel = payload.channel.as_ref().expect("channel");
    assert_eq!(channel.participants.len(), 1, "one entry per user");
    assert!(channel.participants[0].streaming);

    // The camera comes from the echo (this client has no camera of its own).
    state(&mut app, CHARLIE, MINE, json!({"self_video": true}));
    assert!(me_in(&status(&app)).camera_on);

    // Stopping the share clears it before the server echoes the stop.
    user(&mut app, UserAction::StopScreenShare);
    let payload = status(&app);
    assert!(!payload.self_stream);
    assert!(!me_in(&payload).streaming);
}

#[test]
fn default_avatar_gets_local_url() {
    let base = DefaultAvatarBase::new(
        "127.0.0.1:21863".parse().expect("an address"),
        "tok en/1".to_owned(),
    );
    // The token never shows in `Debug`.
    assert!(!format!("{base:?}").contains("tok en"));
    assert_eq!(
        base.url(2),
        "http://127.0.0.1:21863/avatars/default/2.png?token=tok+en%2F1"
    );

    let mut app = connected_app();
    state(&mut app, ADA, "quiet-otter", json!({}));
    ada_member_update(
        &mut app,
        json!({"avatar": "a_def456", "profile_flags": flaxative_core::selectors::profile::AVATAR_UNSET}),
    );
    let avatar = |app: &App, base: Option<&DefaultAvatarBase>, user: Snowflake| {
        voice_status_with(app, base)
            .and_then(|payload| payload.channel)
            .and_then(|channel| {
                channel
                    .participants
                    .into_iter()
                    .find(|participant| participant.user_id == user.0.to_string())
            })
            .expect("in the payload")
            .avatar_url
    };
    // Ada's id modulo the six default avatars is 2.
    assert_eq!(
        avatar(&app, Some(&base), ADA).as_deref(),
        Some("http://127.0.0.1:21863/avatars/default/2.png?token=tok+en%2F1")
    );
    // Without a base (the API is not listening), no URL, as before.
    assert_eq!(avatar(&app, None, ADA), None);
    assert_eq!(voice_status_with(&app, None), voice_status(&app));

    // A user with no avatar at all: Relay, whose id modulo six is 3.
    state(&mut app, RELAY, "relay-conn", json!({}));
    assert_eq!(
        avatar(&app, Some(&base), RELAY).as_deref(),
        Some("http://127.0.0.1:21863/avatars/default/3.png?token=tok+en%2F1")
    );
    // A real avatar keeps its media URL.
    ada_member_update(&mut app, json!({}));
    assert_eq!(
        avatar(&app, Some(&base), ADA).as_deref(),
        Some("https://fluxer.forked.io/media/avatars/1554240000000000002/abc123.webp?size=160")
    );
}
