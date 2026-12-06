//! Voice messages across accounts (review findings 1 and 11): with a real `Client` of two
//! signed-in accounts, one recorder app-wide, the call's hold on the machine, and the front
//! account's recording discarded when another account is shown (spec §5.6, §5.7, §6.1).

use flaxative_core::chat::voice_note::{
    NoteId, VoiceNote, VoiceNoteAction, VoiceNoteCommand, VoiceNoteEvent,
};
use flaxative_core::{
    AccountKey, AccountsStored, ApiResult, Client, ClientAction, ClientEvent, ClientLoad,
    CoreConfig, CoreEvent, Effect, LocalSettings, MachineSettings, UserAction,
};
use fluxer_proto::{GatewayEvent, LoginResponse, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

type Out = Vec<(Option<AccountKey>, Effect)>;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_CHARLES: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const SECOND_WELL_KNOWN: &str = include_str!("../../../fixtures/worlds/second/well_known.json");
const LOGIN_OTTO: &str = include_str!("../../../fixtures/worlds/second/login_ok.json");
const SECOND_READY: &str = include_str!("../../../fixtures/worlds/second/ready.json");

/// #general of the first world; the second world's "lobby" has the same id.
const CHANNEL: Snowflake = Snowflake(1_554_245_923_565_993_984);

fn first() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

fn second() -> Url {
    Url::parse("http://localhost:4568/").expect("instance URL")
}

fn key(n: u32) -> AccountKey {
    AccountKey::from_stored(n).expect("a key")
}

fn machine_settings() -> MachineSettings {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = first();
    settings.split().0
}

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

fn payload(fixture: &str) -> Value {
    let frame: Value = serde_json::from_str(fixture).expect("fixture frame");
    frame["d"].clone()
}

fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("well-formed dispatch"))
}

fn sign_in(client: &mut Client, account: AccountKey, instance: &Url, fixture: &str) {
    let login: LoginResponse = serde_json::from_str(fixture).expect("login fixture");
    for event in [
        CoreEvent::User(UserAction::SetInstance(instance.clone())),
        CoreEvent::User(UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known(instance))),
        CoreEvent::Api(ApiResult::Login(login.clone())),
    ] {
        client.apply(ClientEvent::Account(account, event));
    }
}

/// `charles` on the first world (`a1`) and `otto` on the second (`a2`), each after its
/// `READY` with its channel selected; `a1` in front.
fn two_accounts() -> Client {
    let load = ClientLoad {
        machine: machine_settings(),
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    let mut client = Client::from_load(CoreConfig::new(first()), load).0;
    let a = client.shown().key;
    sign_in(&mut client, a, &first(), LOGIN_CHARLES);
    client.apply(ClientEvent::Account(a, gateway("READY", payload(READY))));
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(second()),
    }));
    let b = client.adding().expect("adding").key;
    sign_in(&mut client, b, &second(), LOGIN_OTTO);
    client.apply(ClientEvent::Account(
        b,
        gateway("READY", payload(SECOND_READY)),
    ));
    assert_eq!((a, b), (key(1), key(2)));
    for account in [a, b] {
        client.apply(ClientEvent::Account(
            account,
            CoreEvent::User(UserAction::SelectChannel(CHANNEL)),
        ));
    }
    client.apply(ClientEvent::Client(ClientAction::BringToFront(a)));
    assert_eq!(client.front(), Some(a));
    client
}

fn voice(client: &mut Client, account: AccountKey, action: VoiceNoteAction) -> Out {
    client.apply(ClientEvent::Account(
        account,
        CoreEvent::User(UserAction::VoiceNote(action)),
    ))
}

fn opened(effects: &Out) -> Option<(AccountKey, NoteId)> {
    effects.iter().find_map(|(owner, effect)| match effect {
        Effect::VoiceNote(VoiceNoteCommand::Open { session, .. }) => Some(((*owner)?, *session)),
        _ => None,
    })
}

fn discarded(effects: &Out, account: AccountKey, session: NoteId) -> bool {
    effects.iter().any(|(owner, effect)| {
        *owner == Some(account)
            && matches!(effect, Effect::VoiceNote(VoiceNoteCommand::Discard { session: s }) if *s == session)
    })
}

/// `a1` records from the modal.
fn a1_records(client: &mut Client) -> NoteId {
    let effects = voice(
        client,
        key(1),
        VoiceNoteAction::OpenModal { channel: CHANNEL },
    );
    let (owner, session) = opened(&effects).expect("a1 records");
    assert_eq!(owner, key(1));
    client.apply(ClientEvent::Account(
        key(1),
        CoreEvent::VoiceNote(VoiceNoteEvent::Opened { session }),
    ));
    session
}

#[test]
fn one_recorder_across_accounts() {
    let mut client = two_accounts();
    a1_records(&mut client);
    assert!(client.machine().voice.voice_note_busy);
    assert!(
        client.machine().voice.recording_hold,
        "the hold is the machine's"
    );
    // a2 may not start one meanwhile.
    let effects = voice(
        &mut client,
        key(2),
        VoiceNoteAction::OpenModal { channel: CHANNEL },
    );
    assert_eq!(opened(&effects), None);
    // a1's Cancel frees the recorder: a2 records.
    voice(&mut client, key(1), VoiceNoteAction::CloseModal);
    assert!(!client.machine().voice.voice_note_busy);
    assert!(!client.machine().voice.recording_hold);
    let effects = voice(
        &mut client,
        key(2),
        VoiceNoteAction::OpenModal { channel: CHANNEL },
    );
    assert_eq!(opened(&effects).map(|(owner, _)| owner), Some(key(2)));
}

/// Finding 1: another account comes to the front: the recording of the one that leaves is
/// discarded, its hold and the one-recorder rule released.
#[test]
fn leaving_the_front_discards_the_recording() {
    let mut client = two_accounts();
    let session = a1_records(&mut client);
    let effects = client.apply(ClientEvent::Client(ClientAction::BringToFront(key(2))));
    assert!(discarded(&effects, key(1), session), "{effects:?}");
    let a1 = &client.account(key(1)).expect("a1").app;
    assert_eq!(a1.chat.voice_note.note, VoiceNote::Idle);
    assert!(!client.machine().voice.voice_note_busy);
    assert!(!client.machine().voice.recording_hold);
    // The add-account screen too.
    let mut client = two_accounts();
    let session = a1_records(&mut client);
    let effects = client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: None,
    }));
    assert!(discarded(&effects, key(1), session), "{effects:?}");
    assert!(!client.machine().voice.voice_note_busy);
}
