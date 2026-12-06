//! One call for the whole client (multi-instance plan, Task 25; spec §8): the call's owner,
//! joining on another account (it leaves the call first, with the move's feedback), mute and
//! deafen reaching only the owner, the ring on any account, the rejoin intent's account, and
//! the overlay and status API following the owner.
//!
//! The accounts are the devserver's: `charles` on the first world (`127.0.0.1`, `a1`), `otto`
//! on the second (`localhost`, `a2`) and `dora`, a second login on the first world. The second
//! world's `READY` gets a voice channel "Den" with the id of the first world's "Hangout", so a
//! call on the wrong account shows. Every instance here is a local one: nothing in
//! `flaxative-core` sends anything.

use flaxative_core::machine::settings::MachineSettings;
use flaxative_core::notif_settings::Clock;
use flaxative_core::persist::{PersistOp, VoiceRejoin};
use flaxative_core::selectors::client_voice_status;
use flaxative_core::shell::{ShellAction, ShellCommand, TrayAction};
use flaxative_core::voice::{
    AudioCommand, Chime, DisconnectReason, VoiceCommand, VoiceConnection, VoiceEvent, ringing,
};
use flaxative_core::{
    AccountKey, AccountsStored, ApiResult, App, Client, ClientAction, ClientEvent, ClientLoad,
    CoreConfig, CoreEvent, Effect, LocalSettings, UserAction,
};
use fluxer_proto::status::VoiceStatusConnectionState;
use fluxer_proto::{
    Envelope, GatewayEvent, LoginResponse, Opcode, Snowflake, Timestamp, WellKnown,
};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

/// Effects as `Client::apply` returns them.
type Out = Vec<(Option<AccountKey>, Effect)>;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_CHARLES: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const LOGIN_DORA: &str = include_str!("../../../fixtures/rest/login_ok_demo2.json");
const READY_DORA: &str = include_str!("../../../fixtures/rest/ready_demo2.json");
const SECOND_WELL_KNOWN: &str = include_str!("../../../fixtures/worlds/second/well_known.json");
const LOGIN_OTTO: &str = include_str!("../../../fixtures/worlds/second/login_ok.json");
const SECOND_READY: &str = include_str!("../../../fixtures/worlds/second/ready.json");
const CALL_CREATE: &str = include_str!("../../../fixtures/gateway/voice_call_create.json");

/// The guild both worlds' fixtures use ("Forked" on the first, "Elsewhere" on the second).
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// "Hangout" on the first world, "Den" on the second (added here).
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const CHARLES: Snowflake = Snowflake(1_554_240_000_000_000_001);
const DORA: Snowflake = Snowflake(1_554_240_000_000_000_004);
/// Each account's DM.
const DM_CHARLES: Snowflake = Snowflake(1_554_246_065_299_914_752);
const DM_OTTO: Snowflake = Snowflake(1_554_296_065_299_914_752);
const DM_DORA: Snowflake = Snowflake(1_554_246_065_299_914_760);

const RESTART: &str = "2026-11-17T12:00:00.000Z";
const NEXT_START: &str = "2026-11-17T12:00:20.000Z";

/// The devserver's first world.
fn first() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

/// The devserver's second world.
fn second() -> Url {
    Url::parse("http://localhost:4568/").expect("instance URL")
}

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

fn machine_settings() -> MachineSettings {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = first();
    settings.split().0
}

/// The discovery document of `instance`: the fixture's endpoints moved there.
fn well_known(instance: &Url) -> WellKnown {
    let base = instance.as_str().trim_end_matches('/');
    let ws = base.replacen("http", "ws", 1);
    let text = if instance.host_str() == Some("localhost") {
        SECOND_WELL_KNOWN
            .replace("wss://elsewhere.example", &ws)
            .replace("https://elsewhere.example", base)
    } else {
        WELL_KNOWN
            .replace("wss://fluxer.forked.io", &ws)
            .replace("https://fluxer.forked.io", base)
    };
    serde_json::from_str(&text).expect("well_known fixture")
}

fn login(fixture: &str) -> LoginResponse {
    serde_json::from_str(fixture).expect("login fixture")
}

/// The data of a fixture frame.
fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch"))
}

/// The second world's `READY` with the voice channel "Den" under the id of "Hangout".
fn second_ready() -> Value {
    let mut ready = payload(SECOND_READY);
    let channels = ready["guilds"][0]["channels"]
        .as_array_mut()
        .expect("channels");
    channels.push(json!({
        "id": HANGOUT.0.to_string(),
        "guild_id": GUILD.0.to_string(),
        "name": "Den",
        "topic": null,
        "type": 2,
        "position": 2,
        "parent_id": null,
        "last_message_id": null,
        "last_pin_timestamp": null,
        "permission_overwrites": [],
        "nsfw": false,
        "rate_limit_per_user": 0,
        "bitrate": 64000,
        "user_limit": 0,
        "rtc_region": null,
    }));
    ready
}

/// Who signs in, where, and their `READY`.
#[derive(Clone, Copy)]
enum Who {
    Charles,
    Otto,
    Dora,
}

impl Who {
    fn instance(self) -> Url {
        match self {
            Who::Charles | Who::Dora => first(),
            Who::Otto => second(),
        }
    }

    fn login(self) -> &'static str {
        match self {
            Who::Charles => LOGIN_CHARLES,
            Who::Otto => LOGIN_OTTO,
            Who::Dora => LOGIN_DORA,
        }
    }

    fn ready(self) -> Value {
        match self {
            Who::Charles => payload(READY),
            Who::Otto => second_ready(),
            Who::Dora => payload(READY_DORA),
        }
    }

    /// Their DM, for calls.
    fn dm(self) -> Snowflake {
        match self {
            Who::Charles => DM_CHARLES,
            Who::Otto => DM_OTTO,
            Who::Dora => DM_DORA,
        }
    }

    /// The connection id the server gives their connection.
    fn connection(self) -> &'static str {
        match self {
            Who::Charles => "amber-kestrel",
            Who::Otto => "birch-wren",
            Who::Dora => "cedar-lark",
        }
    }
}

/// A client from storage with `machine` and nothing else: the login screen on the first world.
fn empty_client(machine: MachineSettings) -> Client {
    let load = ClientLoad {
        machine,
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    Client::from_load(CoreConfig::new(first()), load).0
}

/// Signs the next account in as `who` (the one being added, or the login screen's), without
/// its `READY`; returns its key.
fn sign_in(client: &mut Client, who: Who) -> AccountKey {
    if client.adding().is_none() {
        client.apply(ClientEvent::Client(ClientAction::StartAdding {
            instance: Some(who.instance()),
        }));
    }
    let account = client.adding().expect("an account is being added").key;
    for event in [
        CoreEvent::User(UserAction::SetInstance(who.instance())),
        CoreEvent::User(UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known(&who.instance()))),
        CoreEvent::Api(ApiResult::Login(login(who.login()))),
    ] {
        client.apply(ClientEvent::Account(account, event));
    }
    account
}

fn ready(client: &mut Client, account: AccountKey, who: Who) -> Out {
    client.apply(ClientEvent::Account(account, gateway("READY", who.ready())))
}

/// A client with these accounts signed in, in order (`a1`, `a2`, …), each after its
/// `READY`; the last one is in front.
fn client_of(people: &[Who]) -> Client {
    let mut client = empty_client(machine_settings());
    for (n, who) in people.iter().enumerate() {
        let account = sign_in(&mut client, *who);
        ready(&mut client, account, *who);
        assert_eq!(account, key(u32::try_from(n).expect("few") + 1));
    }
    client
}

fn app(client: &Client, account: AccountKey) -> &App {
    &client.account(account).expect("the account").app
}

fn connection(client: &Client, account: AccountKey) -> &VoiceConnection {
    &app(client, account).voice.connection
}

fn user(client: &mut Client, account: AccountKey, action: UserAction) -> Out {
    client.apply(ClientEvent::Account(account, CoreEvent::User(action)))
}

fn machine(client: &mut Client, action: UserAction) -> Out {
    client.apply(ClientEvent::Machine(CoreEvent::User(action)))
}

fn join(client: &mut Client, account: AccountKey) -> Out {
    user(
        client,
        account,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    )
}

/// The server's answer to the op 4 of `account` (`who`): its voice server, for the channel
/// it is heading for.
fn server_answers(client: &mut Client, account: AccountKey, who: Who) -> Out {
    let VoiceConnection::AwaitingServer {
        guild_id,
        channel_id,
        ..
    } = connection(client, account).clone()
    else {
        return Vec::new();
    };
    let d = json!({
        "token": "fixture.livekit.jwt",
        "endpoint": "wss://fluxer.example/livekit",
        "guild_id": guild_id.map(|id| id.0.to_string()),
        "channel_id": channel_id.0.to_string(),
        "connection_id": who.connection(),
    });
    client.apply(ClientEvent::Account(
        account,
        gateway("VOICE_SERVER_UPDATE", d),
    ))
}

fn room(client: &mut Client, account: AccountKey, event: VoiceEvent) -> Out {
    client.apply(ClientEvent::Account(account, CoreEvent::Voice(event)))
}

/// `account` (`who`) in "Hangout" (or "Den"), in the room.
fn in_call(client: &mut Client, account: AccountKey, who: Who) {
    join(client, account);
    server_answers(client, account, who);
    room(client, account, VoiceEvent::Connected);
    assert!(
        matches!(
            connection(client, account),
            VoiceConnection::Connected { .. }
        ),
        "{:?}",
        connection(client, account)
    );
    assert_eq!(client.machine().voice.owner, Some(account));
}

/// The op 4s of `effects`, each with its account.
fn op4s(effects: &Out) -> Vec<(Option<AccountKey>, Value)> {
    effects
        .iter()
        .filter_map(|(owner, effect)| match effect {
            Effect::SendGateway(Envelope {
                op: Opcode::VoiceStateUpdate,
                d,
                ..
            }) => Some((*owner, d.clone().expect("op 4 has a payload"))),
            _ => None,
        })
        .collect()
}

fn chimes(effects: &Out) -> Vec<Chime> {
    effects
        .iter()
        .filter_map(|(_, effect)| match effect {
            Effect::Audio(AudioCommand::PlayChime(chime)) => Some(*chime),
            _ => None,
        })
        .collect()
}

/// The accounts whose connection is not idle (nor failed).
fn in_voice(client: &Client) -> Vec<AccountKey> {
    client
        .accounts()
        .iter()
        .filter(|account| account.app.voice.in_voice())
        .map(|account| account.key)
        .collect()
}

#[test]
fn join_on_b_leaves_a_first_then_joins_b() {
    let mut client = client_of(&[Who::Charles, Who::Otto]);
    let (a, b) = (key(1), key(2));
    in_call(&mut client, a, Who::Charles);
    assert_eq!(client.front(), Some(b));

    let effects = join(&mut client, b);

    // A's op 4 with no channel, then B's join: never two calls.
    let sent = op4s(&effects);
    assert_eq!(sent.len(), 2, "{effects:?}");
    assert_eq!(sent[0].0, Some(a));
    assert_eq!(sent[0].1["channel_id"], Value::Null);
    assert_eq!(sent[0].1["connection_id"], json!("amber-kestrel"));
    assert_eq!(sent[1].0, Some(b));
    assert_eq!(sent[1].1["channel_id"], json!(HANGOUT.0.to_string()));
    assert_eq!(sent[1].1["guild_id"], json!(GUILD.0.to_string()));
    assert_eq!(*connection(&client, a), VoiceConnection::Idle);
    assert!(matches!(
        connection(&client, b),
        VoiceConnection::AwaitingServer { moving: None, .. }
    ));
    assert_eq!(client.machine().voice.owner, None);
    assert_eq!(in_voice(&client), vec![b]);
    // A's room goes; the feedback is a move's: the move chime, no disconnect chime.
    assert!(
        effects.iter().any(|(owner, effect)| *owner == Some(a)
            && matches!(effect, Effect::Voice(VoiceCommand::Disconnect))),
        "{effects:?}"
    );
    assert_eq!(chimes(&effects), vec![Chime::UserMove], "{effects:?}");

    // B's room is joined without the self-join chime; B owns the call.
    let mut effects = server_answers(&mut client, b, Who::Otto);
    effects.extend(room(&mut client, b, VoiceEvent::Connected));
    assert!(!chimes(&effects).contains(&Chime::UserJoin), "{effects:?}");
    assert_eq!(client.machine().voice.owner, Some(b));
    assert_eq!(in_voice(&client), vec![b]);
}

#[test]
fn join_from_no_call_keeps_the_join_chime() {
    // Without another account's call there is nothing to leave: today's join.
    let mut client = client_of(&[Who::Charles, Who::Otto]);
    let b = key(2);
    let effects = join(&mut client, b);
    assert_eq!(op4s(&effects).len(), 1, "{effects:?}");
    let mut effects = server_answers(&mut client, b, Who::Otto);
    effects.extend(room(&mut client, b, VoiceEvent::Connected));
    assert!(chimes(&effects).contains(&Chime::UserJoin), "{effects:?}");
}

#[test]
fn join_on_b_while_a_connects_ends_with_one_call_on_b() {
    // A is joining the room (the server answered); B joins.
    let mut client = client_of(&[Who::Charles, Who::Otto]);
    let (a, b) = (key(1), key(2));
    join(&mut client, a);
    server_answers(&mut client, a, Who::Charles);
    assert!(matches!(
        connection(&client, a),
        VoiceConnection::Connecting { .. }
    ));
    let effects = join(&mut client, b);
    let sent = op4s(&effects);
    assert_eq!(sent.len(), 2, "{effects:?}");
    assert_eq!(
        (sent[0].0, &sent[0].1["channel_id"]),
        (Some(a), &Value::Null)
    );
    assert_eq!(sent[1].0, Some(b));
    // A's room, still connecting, answers late: A stays out.
    let effects = room(&mut client, a, VoiceEvent::Connected);
    assert!(op4s(&effects).is_empty(), "{effects:?}");
    assert_eq!(*connection(&client, a), VoiceConnection::Idle);
    server_answers(&mut client, b, Who::Otto);
    room(&mut client, b, VoiceEvent::Connected);
    assert_eq!(client.machine().voice.owner, Some(b));
    assert_eq!(in_voice(&client), vec![b]);

    // A is still waiting for the server (no connection id yet); B joins.
    let mut client = client_of(&[Who::Charles, Who::Otto]);
    join(&mut client, a);
    let effects = join(&mut client, b);
    let sent = op4s(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].0, Some(b));
    assert_eq!(*connection(&client, a), VoiceConnection::Idle);
    // The server's late answer to A's op 4 is not taken.
    let late = json!({
        "token": "fixture.livekit.jwt",
        "endpoint": "wss://fluxer.example/livekit",
        "guild_id": GUILD.0.to_string(),
        "channel_id": HANGOUT.0.to_string(),
        "connection_id": "amber-kestrel",
    });
    let effects = client.apply(ClientEvent::Account(
        a,
        gateway("VOICE_SERVER_UPDATE", late),
    ));
    assert!(
        !effects
            .iter()
            .any(|(_, effect)| matches!(effect, Effect::Voice(VoiceCommand::Connect { .. }))),
        "{effects:?}"
    );
    assert_eq!(in_voice(&client), vec![b]);
    server_answers(&mut client, b, Who::Otto);
    room(&mut client, b, VoiceEvent::Connected);
    assert_eq!(client.machine().voice.owner, Some(b));
}

#[test]
fn accepting_a_call_on_b_leaves_a_first() {
    let mut client = client_of(&[Who::Charles, Who::Otto]);
    let (a, b) = (key(1), key(2));
    in_call(&mut client, a, Who::Charles);
    let effects = user(&mut client, b, UserAction::AcceptCall(DM_OTTO));
    let sent = op4s(&effects);
    assert_eq!(sent.len(), 2, "{effects:?}");
    assert_eq!(
        (sent[0].0, &sent[0].1["channel_id"]),
        (Some(a), &Value::Null)
    );
    assert_eq!(sent[1].0, Some(b));
    assert_eq!(sent[1].1["channel_id"], json!(DM_OTTO.0.to_string()));
    assert_eq!(in_voice(&client), vec![b]);
}

/// One step of [`never_two_owners`].
#[derive(Clone, Copy, Debug)]
enum Step {
    Join,
    Leave,
    Accept,
    /// The room is lost.
    Disconnect,
    /// The server answers the op 4.
    ServerAnswers,
    /// The room is joined.
    RoomConnected,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        Just(Step::Join),
        Just(Step::Leave),
        Just(Step::Accept),
        Just(Step::Disconnect),
        Just(Step::ServerAnswers),
        Just(Step::RoomConnected),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn never_two_owners(steps in prop::collection::vec((0usize..3, step()), 1..40)) {
        let people = [Who::Charles, Who::Otto, Who::Dora];
        let mut client = client_of(&people);
        for (n, step) in steps {
            let (account, who) = (key(u32::try_from(n).expect("few") + 1), people[n]);
            match step {
                Step::Join => {
                    join(&mut client, account);
                }
                Step::Leave => {
                    user(&mut client, account, UserAction::LeaveVoice);
                }
                Step::Accept => {
                    user(&mut client, account, UserAction::AcceptCall(who.dm()));
                }
                Step::Disconnect => {
                    room(&mut client, account, VoiceEvent::Disconnected {
                        reason: DisconnectReason::ConnectionLost,
                    });
                }
                Step::ServerAnswers => {
                    server_answers(&mut client, account, who);
                }
                Step::RoomConnected => {
                    room(&mut client, account, VoiceEvent::Connected);
                }
            }
            let owner = client.machine().voice.owner;
            let busy = in_voice(&client);
            prop_assert!(busy.len() <= 1, "two accounts in voice: {busy:?}");
            if let Some(owner) = owner {
                prop_assert_eq!(busy.clone(), vec![owner]);
                let owning = matches!(
                    connection(&client, owner),
                    VoiceConnection::Connected { .. } | VoiceConnection::Reconnecting { .. }
                );
                prop_assert!(owning, "the owner is not in a room");
            }
        }
    }
}

#[test]
fn mute_reaches_only_the_owner() {
    let mut client = client_of(&[Who::Charles, Who::Otto]);
    let (a, b) = (key(1), key(2));
    in_call(&mut client, a, Who::Charles);
    assert_eq!(client.front(), Some(b));

    let effects = machine(&mut client, UserAction::ToggleSelfMute);
    let sent = op4s(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].0, Some(a));
    assert_eq!(sent[0].1["self_mute"], json!(true));
    let mic: Vec<_> = effects
        .iter()
        .filter(|(_, effect)| matches!(effect, Effect::Voice(VoiceCommand::SetMicrophoneMuted(_))))
        .collect();
    // The microphone track is the machine's voice runtime's (the owner's room).
    assert_eq!(mic.len(), 1, "{effects:?}");
    assert_ne!(mic[0].0, Some(b));
    assert!(
        effects.iter().all(|(owner, _)| *owner != Some(b)),
        "{effects:?}"
    );

    // Deafen: the same, only A.
    let effects = machine(&mut client, UserAction::ToggleSelfDeaf);
    let sent = op4s(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].0, Some(a));
    assert_eq!(sent[0].1["self_deaf"], json!(true));
    assert!(
        effects.iter().all(|(owner, _)| *owner != Some(b)),
        "{effects:?}"
    );
}

#[test]
fn undeafen_through_another_account_gives_the_microphone_back() {
    // Review of PR #1343: deafening remembers to unmute on the machine, not on the account
    // that was in front.
    let mut client = client_of(&[Who::Charles, Who::Otto]);
    let (a, b) = (key(1), key(2));
    client.apply(ClientEvent::Client(ClientAction::BringToFront(a)));
    machine(&mut client, UserAction::ToggleSelfDeaf);
    assert!(client.machine().voice.local.self_mute);
    client.apply(ClientEvent::Client(ClientAction::BringToFront(b)));
    machine(&mut client, UserAction::ToggleSelfDeaf);
    assert!(!client.machine().voice.local.self_deaf);
    assert!(!client.machine().voice.local.self_mute);
}

#[test]
fn mute_during_owner_change_reaches_only_the_new_owner() {
    let mut client = client_of(&[Who::Charles, Who::Otto]);
    let (a, b) = (key(1), key(2));
    in_call(&mut client, a, Who::Charles);
    join(&mut client, b);
    assert_eq!(client.machine().voice.owner, None);

    // Mute while B's join waits for the server: nothing reaches A, whose call is over.
    let effects = machine(&mut client, UserAction::ToggleSelfMute);
    assert!(
        effects.iter().all(|(owner, _)| *owner != Some(a)),
        "{effects:?}"
    );
    assert!(op4s(&effects).is_empty(), "{effects:?}");

    // B's connection tells the server as soon as it has one.
    let effects = server_answers(&mut client, b, Who::Otto);
    let sent = op4s(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].0, Some(b));
    assert_eq!(sent[0].1["self_mute"], json!(true));
    assert_eq!(sent[0].1["connection_id"], json!("birch-wren"));
    let effects = room(&mut client, b, VoiceEvent::Connected);
    assert!(
        effects.iter().all(|(owner, _)| *owner != Some(a)),
        "{effects:?}"
    );
    assert!(
        effects.iter().any(|(owner, effect)| *owner == Some(b)
            && matches!(
                effect,
                Effect::Voice(VoiceCommand::SetMicrophoneMuted(true))
            )),
        "{effects:?}"
    );

    // Unmute once B owns the call: only B.
    let effects = machine(&mut client, UserAction::ToggleSelfMute);
    let sent = op4s(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    assert_eq!(sent[0].0, Some(b));
    assert_eq!(sent[0].1["self_mute"], json!(false));
    assert!(
        effects.iter().all(|(owner, _)| *owner != Some(a)),
        "{effects:?}"
    );
}

/// `CALL_CREATE` of `dm`, ringing `whom`, started by someone else.
fn call_create(dm: Snowflake, whom: Snowflake) -> CoreEvent {
    let mut d = payload(CALL_CREATE);
    d["channel_id"] = json!(dm.0.to_string());
    d["ringing"] = json!([whom.0.to_string()]);
    d["voice_states"] = json!([]);
    gateway("CALL_CREATE", d)
}

#[test]
fn incoming_call_rings_on_any_account_with_label() {
    // One account: it rings, with no label.
    let mut client = client_of(&[Who::Charles]);
    let a = key(1);
    let effects = client.apply(ClientEvent::Account(a, call_create(DM_CHARLES, CHARLES)));
    assert!(
        chimes(&effects).contains(&Chime::IncomingCall),
        "{effects:?}"
    );
    let call = ringing(&client.view()).expect("a call rings");
    assert_eq!(
        (call.account, call.channel_id, call.label),
        (a, DM_CHARLES, None)
    );

    // Two: the account behind rings too, named.
    let mut client = client_of(&[Who::Charles, Who::Otto]);
    let b = key(2);
    assert_eq!(client.front(), Some(b));
    let effects = client.apply(ClientEvent::Account(a, call_create(DM_CHARLES, CHARLES)));
    assert!(
        effects.iter().any(|(owner, effect)| *owner == Some(a)
            && matches!(
                effect,
                Effect::Audio(AudioCommand::PlayChime(Chime::IncomingCall))
            )),
        "{effects:?}"
    );
    let call = ringing(&client.view()).expect("a call rings");
    assert_eq!(call.account, a);
    assert_eq!(call.channel_id, DM_CHARLES);
    assert_eq!(call.label.as_deref(), Some("127.0.0.1:4567"));

    // Not over another account's call, as not over its own; it is still offered.
    let mut client = client_of(&[Who::Charles, Who::Otto]);
    in_call(&mut client, b, Who::Otto);
    let effects = client.apply(ClientEvent::Account(a, call_create(DM_CHARLES, CHARLES)));
    assert!(
        !chimes(&effects).contains(&Chime::IncomingCall),
        "{effects:?}"
    );
    assert_eq!(ringing(&client.view()).map(|call| call.account), Some(a));
}

/// The rejoin intent the machine's settings hold.
fn intent(client: &Client) -> Option<VoiceRejoin> {
    client
        .machine()
        .settings
        .as_ref()
        .and_then(|settings| settings.rejoin_voice.as_deref().copied())
}

/// A start with `stored` in the settings, `people` signed in (`a1`, `a2`, …) before any
/// `READY`, the clock at [`NEXT_START`].
fn next_start(stored: VoiceRejoin, people: &[Who]) -> Client {
    let mut settings = machine_settings();
    settings.rejoin_voice = Some(Box::new(stored));
    let mut client = empty_client(settings);
    for who in people {
        sign_in(&mut client, *who);
    }
    client.set_clock(Clock::Fixed(at(NEXT_START)));
    client
}

/// The op 4 joins of `effects`, as (account, channel).
fn joins(effects: &Out) -> Vec<(Option<AccountKey>, Value)> {
    op4s(effects)
        .into_iter()
        .filter(|(_, d)| !d["channel_id"].is_null())
        .map(|(owner, d)| (owner, d["channel_id"].clone()))
        .collect()
}

#[test]
fn rejoin_records_and_uses_the_account() {
    // Dora (`a2`, a second login on the first world) is in Hangout; Charles (`a1`) is in
    // front and restarts from the tray.
    let mut client = client_of(&[Who::Charles, Who::Dora]);
    let (a, b) = (key(1), key(2));
    client.set_clock(Clock::Fixed(at(RESTART)));
    in_call(&mut client, b, Who::Dora);
    client.apply(ClientEvent::Client(ClientAction::BringToFront(a)));
    let effects = user(
        &mut client,
        a,
        UserAction::Shell(ShellAction::Tray(TrayAction::Restart)),
    );
    let restart = effects
        .iter()
        .position(|(_, effect)| matches!(effect, Effect::Shell(ShellCommand::Restart)))
        .expect("restarts");
    let saved = effects
        .iter()
        .position(|(_, effect)| {
            matches!(
                effect,
                Effect::Persist(PersistOp::SaveMachineSettings(settings))
                    if settings.rejoin_voice.is_some()
            )
        })
        .expect("the intent is saved");
    assert!(saved < restart, "{effects:?}");
    let written = intent(&client).expect("an intent");
    assert_eq!(written.account, Some(b));
    assert_eq!(written.user_id, DORA);
    assert_eq!(written.channel_id, HANGOUT);

    // The next start: Charles's `READY` first leaves it; Dora's joins, on her account.
    let mut client = next_start(written, &[Who::Charles, Who::Dora]);
    let effects = ready(&mut client, a, Who::Charles);
    assert!(joins(&effects).is_empty(), "{effects:?}");
    assert_eq!(intent(&client), Some(written));
    let effects = ready(&mut client, b, Who::Dora);
    assert_eq!(
        joins(&effects),
        vec![(Some(b), json!(HANGOUT.0.to_string()))],
        "{effects:?}"
    );
    assert_eq!(intent(&client), None);
    assert_eq!(*connection(&client, a), VoiceConnection::Idle);
}

#[test]
fn old_rejoin_without_account_uses_the_first() {
    let old = VoiceRejoin {
        user_id: CHARLES,
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
        self_mute: false,
        self_deaf: false,
        at_ms: u64::try_from(at(RESTART).unix_millis()).expect("after 1970"),
        account: None,
    };
    let mut client = next_start(old, &[Who::Charles, Who::Otto]);
    let (a, b) = (key(1), key(2));
    // `a2`'s `READY` first: not its intent, kept for the first account.
    let effects = ready(&mut client, b, Who::Otto);
    assert!(joins(&effects).is_empty(), "{effects:?}");
    assert_eq!(intent(&client), Some(old));
    let effects = ready(&mut client, a, Who::Charles);
    assert_eq!(
        joins(&effects),
        vec![(Some(a), json!(HANGOUT.0.to_string()))],
        "{effects:?}"
    );
    assert_eq!(intent(&client), None);
}

#[test]
fn overlay_and_status_follow_the_owner_not_the_front() {
    let mut client = client_of(&[Who::Charles, Who::Otto]);
    let (a, b) = (key(1), key(2));
    in_call(&mut client, a, Who::Charles);
    assert_eq!(client.front(), Some(b));

    let view = client.view();
    assert_eq!(view.call_app().map(|(key, _)| key), Some(a));
    let status = client_voice_status(&view).expect("a status");
    assert!(status.connected);
    assert_eq!(
        status.connection_state,
        VoiceStatusConnectionState::Connected
    );
    assert_eq!(status.self_user_id.as_deref(), Some("1554240000000000001"));
    let channel = status.channel.as_ref().expect("in a channel");
    assert_eq!(channel.channel_id, HANGOUT.0.to_string());
    // The front account has no call to report.
    let front = flaxative_core::selectors::voice_status(app(&client, b)).expect("logged in");
    assert!(!front.connected);
    // The overlay draws the owner's call.
    let input = flaxative_core::overlay::client_input(&view).expect("an input");
    assert_eq!(input.status.as_ref(), Some(&status));

    // Without a call: the front account's.
    drop(view);
    user(&mut client, a, UserAction::LeaveVoice);
    assert_eq!(client.view().call_app().map(|(key, _)| key), Some(b));
}

#[test]
fn per_user_volume_is_per_account() {
    // The same id on two accounts is two people (and here even one instance's two users).
    let mut client = client_of(&[Who::Charles, Who::Otto]);
    let (a, b) = (key(1), key(2));
    let someone = Snowflake(1_554_240_000_000_000_002);
    user(
        &mut client,
        a,
        UserAction::SetUserVolume {
            user_id: someone,
            percent: 40,
        },
    );
    assert_eq!(app(&client, a).voice.volumes.volume(someone), 40);
    assert_eq!(app(&client, b).voice.volumes.volume(someone), 100);
    user(
        &mut client,
        b,
        UserAction::SetLocalMute {
            user_id: someone,
            muted: true,
        },
    );
    assert!(app(&client, b).voice.volumes.is_locally_muted(someone));
    assert!(!app(&client, a).voice.volumes.is_locally_muted(someone));
}

/// Whether `account`'s connection is in its room.
fn connected(client: &Client, account: AccountKey) -> bool {
    matches!(
        connection(client, account),
        VoiceConnection::Connected { .. }
    )
}

/// A's call is as it was: no op 4, no chime, A still in its room and the call's owner.
fn a_call_untouched(client: &Client, a: AccountKey, effects: &Out) {
    assert!(op4s(effects).is_empty(), "{effects:?}");
    assert!(chimes(effects).is_empty(), "{effects:?}");
    assert!(connected(client, a), "{:?}", connection(client, a));
    assert_eq!(client.machine().voice.owner, Some(a));
    assert_eq!(in_voice(client), vec![a]);
}

#[test]
fn an_action_on_b_that_does_not_join_keeps_the_call_on_a() {
    // Otto's "Den" (the id of "Hangout") holds one and has someone in it.
    let mut client = empty_client(machine_settings());
    let a = sign_in(&mut client, Who::Charles);
    ready(&mut client, a, Who::Charles);
    let b = sign_in(&mut client, Who::Otto);
    let mut full = second_ready();
    let channels = full["guilds"][0]["channels"]
        .as_array_mut()
        .expect("channels");
    channels.last_mut().expect("Den")["user_limit"] = json!(1);
    client.apply(ClientEvent::Account(b, gateway("READY", full)));
    let someone = json!({
        "guild_id": GUILD.0.to_string(),
        "channel_id": HANGOUT.0.to_string(),
        "user_id": "1554299999999999999",
        "connection_id": "someone-else",
        "mute": false,
        "deaf": false,
        "self_mute": false,
        "self_deaf": false,
        "self_video": false,
        "self_stream": false,
    });
    client.apply(ClientEvent::Account(
        b,
        gateway("VOICE_STATE_UPDATE", someone),
    ));
    in_call(&mut client, a, Who::Charles);

    // A full channel: the modal, and the call on A stays.
    let effects = join(&mut client, b);
    a_call_untouched(&client, a, &effects);
    assert_eq!(
        flaxative_core::voice::voice_refusal(app(&client, b)).map(|modal| modal.kind),
        Some(flaxative_core::voice::RefusalKind::Full)
    );
    client.apply(ClientEvent::Account(
        b,
        CoreEvent::User(UserAction::DismissVoiceError),
    ));

    // "Retry" with nothing failed, and a stream that cannot be watched: nothing to join.
    let effects = user(&mut client, b, UserAction::RetryVoice);
    a_call_untouched(&client, a, &effects);
    let nobody = fluxer_proto::stream::StreamKey::new(Some(GUILD), Some(HANGOUT), "nobody");
    let effects = user(&mut client, b, UserAction::WatchStream(nobody.clone()));
    a_call_untouched(&client, a, &effects);
    let effects = user(&mut client, b, UserAction::AddStream(nobody));
    a_call_untouched(&client, a, &effects);
}

/// The id of the call eligibility request among `effects`.
fn eligibility_request(effects: &Out) -> flaxative_core::EffectId {
    effects
        .iter()
        .find_map(|(_, effect)| match effect {
            Effect::Api {
                id,
                req: flaxative_core::ApiRequest::CallEligibility { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the call eligibility is asked")
}

fn eligibility(client: &mut Client, account: AccountKey, dm: Snowflake, ringable: bool) -> Out {
    client.apply(ClientEvent::Account(
        account,
        CoreEvent::Api(ApiResult::CallEligibility {
            channel_id: dm,
            eligibility: fluxer_proto::CallEligibility {
                ringable,
                silent: false,
            },
        }),
    ))
}

#[test]
fn starting_a_call_on_b_leaves_a_only_when_b_joins() {
    let mut client = client_of(&[Who::Charles, Who::Otto]);
    let (a, b) = (key(1), key(2));
    in_call(&mut client, a, Who::Charles);

    // Asking whether the call may ring is not a join.
    let effects = user(&mut client, b, UserAction::StartCall(DM_OTTO));
    eligibility_request(&effects);
    a_call_untouched(&client, a, &effects);
    // Not ringable: the call on A stays.
    let effects = eligibility(&mut client, b, DM_OTTO, false);
    a_call_untouched(&client, a, &effects);
    // The question fails: the call on A stays.
    let effects = user(&mut client, b, UserAction::StartCall(DM_OTTO));
    let id = eligibility_request(&effects);
    let effects = client.apply(ClientEvent::Account(
        b,
        CoreEvent::EffectFailed {
            id,
            error: flaxative_core::CoreError::Http {
                status: 500,
                code: None,
                message: "oops".to_owned(),
            },
        },
    ));
    a_call_untouched(&client, a, &effects);

    // Ringable: A leaves first, then B joins, with a move's feedback.
    user(&mut client, b, UserAction::StartCall(DM_OTTO));
    let effects = eligibility(&mut client, b, DM_OTTO, true);
    let sent = op4s(&effects);
    assert_eq!(sent.len(), 2, "{effects:?}");
    assert_eq!(
        (sent[0].0, &sent[0].1["channel_id"]),
        (Some(a), &Value::Null)
    );
    assert_eq!(sent[1].0, Some(b));
    assert_eq!(sent[1].1["channel_id"], json!(DM_OTTO.0.to_string()));
    assert_eq!(chimes(&effects), vec![Chime::UserMove], "{effects:?}");
    assert_eq!(in_voice(&client), vec![b]);
    let mut effects = server_answers(&mut client, b, Who::Otto);
    effects.extend(room(&mut client, b, VoiceEvent::Connected));
    assert!(!chimes(&effects).contains(&Chime::UserJoin), "{effects:?}");
    assert_eq!(client.machine().voice.owner, Some(b));
}

#[test]
fn rejoin_skips_while_another_account_is_in_voice() {
    // Dora's (`a2`) call is remembered; after the start Charles (`a1`) joins Hangout by hand
    // before Dora's `READY`.
    let written = VoiceRejoin {
        user_id: DORA,
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
        self_mute: true,
        self_deaf: false,
        at_ms: u64::try_from(at(RESTART).unix_millis()).expect("after 1970"),
        account: Some(key(2)),
    };
    let mut client = next_start(written, &[Who::Charles, Who::Dora]);
    let (a, b) = (key(1), key(2));
    ready(&mut client, a, Who::Charles);
    in_call(&mut client, a, Who::Charles);

    let effects = ready(&mut client, b, Who::Dora);
    assert!(op4s(&effects).is_empty(), "{effects:?}");
    assert!(chimes(&effects).is_empty(), "{effects:?}");
    assert!(connected(&client, a), "{:?}", connection(&client, a));
    assert_eq!(in_voice(&client), vec![a]);
    // Forgotten, as on a client of one account, and the switches are left alone.
    assert_eq!(intent(&client), None);
    assert!(!client.machine().voice.local.self_mute);
}

/// A tray row as the runtime sends it: a machine event.
fn tray(client: &mut Client, row: TrayAction) -> Out {
    client.apply(ClientEvent::Machine(CoreEvent::User(UserAction::Shell(
        ShellAction::Tray(row),
    ))))
}

/// A press of a global shortcut as the runtime sends it: a machine event.
fn shortcut(client: &mut Client, action: flaxative_core::shell::ShortcutAction) -> Out {
    client.apply(ClientEvent::Machine(CoreEvent::Shell(
        flaxative_core::shell::ShellEvent::Shortcut(flaxative_core::shell::ShortcutEvent {
            action,
            pressed: true,
        }),
    )))
}

/// Finding 3 of the branch review: the tray's "Disconnect" leaves the call of the account in
/// it, also while "Add an account" covers the window (one account) and while another
/// account is in front.
#[test]
fn tray_disconnect_leaves_the_call_whichever_account_is_shown() {
    // One account in voice, "Add an account" open.
    let mut client = client_of(&[Who::Charles]);
    in_call(&mut client, key(1), Who::Charles);
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: None,
    }));
    assert_ne!(client.shown().key, key(1));
    let effects = tray(&mut client, TrayAction::DisconnectVoice);
    assert!(in_voice(&client).is_empty(), "{effects:?}");
    let op4s = op4s(&effects);
    assert!(
        matches!(op4s.as_slice(), [(Some(owner), d)] if *owner == key(1) && d["channel_id"].is_null()),
        "the call's account says it left: {effects:?}"
    );
    // Two accounts, the second in front, the first in voice.
    let mut client = client_of(&[Who::Charles, Who::Dora]);
    in_call(&mut client, key(1), Who::Charles);
    assert_eq!(client.front(), Some(key(2)));
    let effects = tray(&mut client, TrayAction::DisconnectVoice);
    assert!(in_voice(&client).is_empty(), "{effects:?}");
}

/// Finding 3: the global "Disconnect" shortcut and the camera and stream ones act on the
/// call's account, not the one shown.
#[test]
fn global_voice_shortcuts_act_on_the_call() {
    use flaxative_core::shell::ShortcutAction;
    let mut client = client_of(&[Who::Charles, Who::Dora]);
    in_call(&mut client, key(1), Who::Charles);
    assert_eq!(client.front(), Some(key(2)));
    let camera = |effects: &Out| {
        effects
            .iter()
            .filter(|(_, effect)| matches!(effect, Effect::Camera(_)))
            .map(|(owner, _)| *owner)
            .collect::<Vec<_>>()
    };
    // The camera shortcut turns the call's camera on, the tray's "Turn off camera" off.
    let effects = shortcut(&mut client, ShortcutAction::VoiceToggleCamera);
    assert_eq!(camera(&effects), vec![Some(key(1))], "{effects:?}");
    let effects = tray(&mut client, TrayAction::TurnOffCamera);
    assert_eq!(camera(&effects), vec![Some(key(1))], "{effects:?}");
    // "Stream <game>" is not offered here (no game): nothing reaches the account shown.
    let effects = shortcut(&mut client, ShortcutAction::QuickShareGame);
    assert!(
        effects.iter().all(|(owner, _)| *owner != Some(key(2))),
        "{effects:?}"
    );
    let effects = shortcut(&mut client, ShortcutAction::Disconnect);
    assert!(in_voice(&client).is_empty(), "{effects:?}");
    // With "Add an account" open over the one account in voice.
    let mut client = client_of(&[Who::Charles]);
    in_call(&mut client, key(1), Who::Charles);
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: None,
    }));
    let effects = shortcut(&mut client, ShortcutAction::Disconnect);
    assert!(in_voice(&client).is_empty(), "{effects:?}");
}

/// The cameras the backend lists: a capture card and a webcam (neither the system default).
fn cameras() -> CoreEvent {
    use flaxative_core::voice::DeviceId;
    use flaxative_core::voice::camera::{CameraDeviceInfo, CameraEvent};
    CoreEvent::Camera(CameraEvent::Devices(vec![
        CameraDeviceInfo {
            id: DeviceId("card".to_owned()),
            name: "Capture card".to_owned(),
        },
        CameraDeviceInfo {
            id: DeviceId("webcam".to_owned()),
            name: "Webcam".to_owned(),
        },
    ]))
}

/// The devices the Devices tab and the capture's pairing list for the store `app`.
fn listed(app: &App) -> Vec<String> {
    flaxative_core::voice::stream::device::devices(app)
        .into_iter()
        .map(|device| device.id.0)
        .collect()
}

/// Finding 4 of the branch review: the camera list is the machine's. With one account,
/// opening "Add an account" shows a store that never took the list; it lists the cameras all
/// the same (the capture card stays paired with them).
#[test]
fn the_camera_list_stays_while_an_account_is_being_added() {
    let mut client = client_of(&[Who::Charles]);
    client.apply(ClientEvent::Machine(cameras()));
    assert_eq!(listed(&client.shown().app), vec!["card", "webcam"]);
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: None,
    }));
    assert_ne!(client.shown().key, key(1));
    assert_eq!(listed(&client.shown().app), vec!["card", "webcam"]);
    client.apply(ClientEvent::Client(ClientAction::CancelAdding));
    assert_eq!(listed(&client.shown().app), vec!["card", "webcam"]);
}

/// Finding 4: listed while another account is in the call (the camera's events run through
/// it), the cameras are the front account's too.
#[test]
fn the_camera_list_is_every_account_s() {
    let mut client = client_of(&[Who::Charles, Who::Dora]);
    in_call(&mut client, key(1), Who::Charles);
    client.apply(ClientEvent::Machine(cameras()));
    for account in [key(1), key(2)] {
        assert_eq!(
            listed(app(&client, account)),
            vec!["card", "webcam"],
            "{account}"
        );
    }
}

/// Review of #1455, note 5: "Log out" keeps the account listed, so the call it owned must
/// still end: the owner is cleared and no voice account is left, whether the logout comes
/// from the account in front (the user settings, the tray) or from the Accounts tab's row of
/// an account that is not in front; mute and deafen then reach no account.
#[test]
fn logging_out_of_the_call_owner_clears_it() {
    for from_the_tab in [false, true] {
        let mut client = client_of(&[Who::Charles, Who::Otto]);
        let (a, b) = (key(1), key(2));
        in_call(&mut client, a, Who::Charles);
        assert_eq!(client.voice_account(), Some(a));
        if from_the_tab {
            assert_eq!(client.front(), Some(b));
            client.apply(ClientEvent::Client(ClientAction::LogOut(a)));
        } else {
            client.apply(ClientEvent::Client(ClientAction::BringToFront(a)));
            client.apply(ClientEvent::Front(CoreEvent::User(UserAction::Logout)));
        }
        assert!(client.account(a).is_some(), "the account is kept");
        assert!(app(&client, a).session.user().is_none());
        assert_eq!(client.machine().voice.owner, None, "tab: {from_the_tab}");
        assert_eq!(client.voice_account(), None, "tab: {from_the_tab}");
        assert!(in_voice(&client).is_empty(), "tab: {from_the_tab}");
        let effects = machine(&mut client, UserAction::ToggleSelfMute);
        assert!(op4s(&effects).is_empty(), "{effects:?}");
        assert!(
            effects.iter().all(|(owner, _)| *owner != Some(a)),
            "nothing goes through the signed-out account: {effects:?}"
        );
    }
}

/// "Voice connection confirmation" (#1539) is each account's: only the account whose user
/// is in the channel on another device asks, and the call on the other account stays until
/// the answer joins.
#[test]
fn the_other_device_question_is_per_account() {
    use flaxative_core::voice::{VoiceConnectionChoice, connection_confirm};
    let mut client = client_of(&[Who::Charles, Who::Dora]);
    let (a, b) = (key(1), key(2));
    in_call(&mut client, a, Who::Charles);
    // Dora is in Hangout on her phone; both accounts see her connection.
    let phone = json!({
        "guild_id": GUILD.0.to_string(),
        "channel_id": HANGOUT.0.to_string(),
        "user_id": DORA.0.to_string(),
        "connection_id": "dora-phone",
        "session_id": "dora-phone-session",
    });
    for account in [a, b] {
        client.apply(ClientEvent::Account(
            account,
            gateway("VOICE_STATE_UPDATE", phone.clone()),
        ));
    }

    let effects = join(&mut client, b);
    assert!(op4s(&effects).is_empty(), "{effects:?}");
    assert!(
        connection_confirm(app(&client, b)).is_some(),
        "Dora's account asks"
    );
    assert!(
        connection_confirm(app(&client, a)).is_none(),
        "not Charles's"
    );
    assert_eq!(in_voice(&client), vec![a], "the call stays meanwhile");

    let effects = user(
        &mut client,
        b,
        UserAction::ConfirmVoiceConnection(VoiceConnectionChoice::SwitchDevice),
    );
    let sent = op4s(&effects);
    assert_eq!(sent.len(), 3, "{sent:?}");
    // Charles's call is left first, then Dora's phone is ended and her account joins.
    assert_eq!(sent[0].0, Some(a));
    assert_eq!(sent[0].1["connection_id"], json!("amber-kestrel"));
    assert_eq!(sent[1].0, Some(b));
    assert_eq!(sent[1].1["channel_id"], Value::Null);
    assert_eq!(sent[1].1["connection_id"], json!("dora-phone"));
    assert_eq!(sent[2].0, Some(b));
    assert_eq!(sent[2].1["channel_id"], json!(HANGOUT.0.to_string()));
    assert_eq!(in_voice(&client), vec![b]);
}
