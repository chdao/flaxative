//! Personal name banners with two accounts on one instance (#1522, item 1): the image cache is
//! the machine's, so a forget of one account's store must not take a picture another
//! account's store still shows. `Client::apply` drops from each `Effect::ForgetMedia` the URLs
//! another account still lists among its worn personal banners (or its own list), and keeps
//! the forget once no account shows them.
//!
//! Every instance here is a local one (the devserver's address, `127.0.0.1:4567`);
//! `flaxative-core` sends nothing itself, and no effect of these tests is carried out.

use std::collections::BTreeSet;

use flaxative_core::media_urls::{nameplate_animated, nameplate_still};
use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::cosmetics::{BANNER_REQUEST_SIZE, BANNER_REQUEST_SIZE_1X};
use flaxative_core::{
    AccountKey, AccountsStored, ApiResult, Auth, Client, ClientAction, ClientEvent, ClientLoad,
    CoreConfig, CoreEvent, Effect, GatewayState, LocalSettings, UserAction,
};
use fluxer_proto::models::{AssetHash, NameplateRef};
use fluxer_proto::{GatewayEvent, LoginResponse, Snowflake, Timestamp, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const LOGIN_DORA: &str = include_str!("../../../fixtures/rest/login_ok_demo2.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const MEMBER_WITH_PERSONAL: &str =
    include_str!("../../../fixtures/cosmetics/personal/member_with_personal.json");

/// The `READY` guild ("Forked"), in both accounts' `READY`.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const DORA: Snowflake = Snowflake(1_554_240_000_000_000_004);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// Ada's own banner and its picture.
const PERSONAL: Snowflake = Snowflake(1_445_000_000_000_000_001);
const PERSONAL_ASSET: &str = "a_5d41402a";
/// A community banner.
const PLATE: Snowflake = Snowflake(1_560_000_000_000_000_101);

const CAPABLE: &[&str] = &[
    "presence_activities",
    "member_cosmetics",
    "personal_nameplates",
];
/// The client's clock: 2026-11-28T12:00:00Z.
const T0: i64 = 1_795_867_200_000;

type Out = Vec<(Option<AccountKey>, Effect)>;

fn instance() -> Url {
    Url::parse("http://127.0.0.1:4567/").expect("instance URL")
}

fn well_known() -> WellKnown {
    let text = WELL_KNOWN
        .replace("wss://fluxer.forked.io", "ws://127.0.0.1:4567")
        .replace("https://fluxer.forked.io", "http://127.0.0.1:4567");
    let mut document: Value = serde_json::from_str(&text).expect("well_known fixture");
    document["features"]["member_cosmetics"] = json!(true);
    document["features"]["personal_nameplates"] = json!(true);
    serde_json::from_value(document).expect("well_known document")
}

fn dispatch(name: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(name, d).expect("well-formed dispatch"))
}

/// The `READY` of `user`'s connection `session`.
fn ready(session: &str, user: Option<Snowflake>) -> Value {
    let mut d = serde_json::from_str::<Value>(READY).expect("ready fixture")["d"].clone();
    d["session_id"] = json!(session);
    d["gateway_features"] = json!(CAPABLE);
    d["guilds"][0]["properties"]["nameplate_flags"] = json!(0);
    if let Some(user) = user {
        d["user"]["id"] = json!(user.0.to_string());
    }
    d
}

fn empty_client() -> Client {
    let mut settings = LocalSettings::new(Uuid::from_u128(7), String::new());
    settings.instance_url = instance();
    let load = ClientLoad {
        machine: settings.split().0,
        stored: AccountsStored::default(),
        accounts: Vec::new(),
    };
    let mut client = Client::from_load(CoreConfig::new(instance()), load).0;
    client.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(T0).expect("timestamp"),
    ));
    client
}

/// Signs `account` in with `fixture` and brings its connection live.
fn sign_in(client: &mut Client, account: AccountKey, fixture: &str, user: Option<Snowflake>) {
    let login: LoginResponse = serde_json::from_str(fixture).expect("login fixture");
    for event in [
        CoreEvent::User(UserAction::SetInstance(instance())),
        CoreEvent::User(UserAction::SubmitLogin {
            login: "someone@example.com".to_owned(),
            password: SecretString::from("correct horse"),
        }),
        CoreEvent::Api(ApiResult::Discover(well_known())),
        CoreEvent::Api(ApiResult::Login(login)),
        CoreEvent::GatewayState(GatewayState::Ready {
            session_id: format!("s{account}"),
        }),
        dispatch("READY", ready(&format!("s{account}"), user)),
    ] {
        client.apply(ClientEvent::Account(account, event));
    }
    let app = &client.account(account).expect("an account").app;
    assert!(app.personal_nameplates_live(), "{account} has the feature");
}

/// Charles (`a`) and Dora (`b`) on the same instance, both members of "Forked".
fn two_accounts() -> (Client, AccountKey, AccountKey) {
    let mut client = empty_client();
    let a = client.shown().key;
    sign_in(&mut client, a, LOGIN_OK, None);
    client.apply(ClientEvent::Client(ClientAction::StartAdding {
        instance: Some(instance()),
    }));
    let b = client.adding().expect("an account is being added").key;
    sign_in(&mut client, b, LOGIN_DORA, Some(DORA));
    assert_ne!(a, b);
    assert_eq!(client.accounts().len(), 2, "both listed");
    (client, a, b)
}

fn member(nameplate: Option<Value>) -> Value {
    let mut member: Value = serde_json::from_str(MEMBER_WITH_PERSONAL).expect("member fixture");
    member["guild_id"] = json!(GUILD.0.to_string());
    member["user"]["id"] = json!(ADA.0.to_string());
    member["cosmetics"]["nameplate"] = nameplate.unwrap_or(Value::Null);
    member
}

fn personal_ref() -> Value {
    json!({"id": PERSONAL.0.to_string(), "asset": PERSONAL_ASSET, "personal": true})
}

fn community_ref() -> Value {
    json!({"id": PLATE.0.to_string(), "asset": "5e6f7a8b"})
}

/// Ada's banner pictures, as a view of `account` asks for them.
fn ada_urls(client: &Client, account: AccountKey) -> BTreeSet<Url> {
    let app = &client.account(account).expect("an account").app;
    let Auth::LoggedIn { endpoints, .. } = &app.session.auth else {
        panic!("logged in");
    };
    let plate = NameplateRef {
        id: PERSONAL,
        asset: AssetHash::new(PERSONAL_ASSET).expect("hash"),
        personal: true,
    };
    [BANNER_REQUEST_SIZE, BANNER_REQUEST_SIZE_1X]
        .into_iter()
        .flat_map(|size| {
            [
                nameplate_still(endpoints, &plate, size),
                nameplate_animated(endpoints, &plate, size),
            ]
        })
        .flatten()
        .collect()
}

fn forgotten(out: &Out) -> BTreeSet<Url> {
    out.iter()
        .filter_map(|(_, effect)| match effect {
            Effect::ForgetMedia(urls) => Some(urls.0.iter().cloned()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn update(client: &mut Client, account: AccountKey, nameplate: Option<Value>) -> Out {
    client.apply(ClientEvent::Account(
        account,
        dispatch("GUILD_MEMBER_UPDATE", member(nameplate)),
    ))
}

/// #1522 item 1: account `a`'s store stops showing Ada's own banner (the community fell back
/// to its banner) while `b`'s still shows it: the shared cache keeps it; once `b` stops
/// showing it too, it is forgotten.
#[test]
fn a_picture_another_account_shows_is_not_forgotten() {
    let (mut client, a, b) = two_accounts();
    let urls = ada_urls(&client, a);
    assert_eq!(urls, ada_urls(&client, b), "one instance: the same URLs");
    assert_eq!(urls.len(), 4);
    for account in [a, b] {
        let out = update(&mut client, account, Some(personal_ref()));
        assert!(forgotten(&out).is_empty());
    }

    // `a` sees the fallback: `b` still shows the picture.
    let out = update(&mut client, a, Some(community_ref()));
    assert_eq!(forgotten(&out), BTreeSet::new(), "b still shows it");
    assert!(
        !out.iter()
            .any(|(_, effect)| matches!(effect, Effect::ForgetMedia(_))),
        "no empty forget: {out:?}"
    );

    // `b` stops showing it too: now it goes.
    let out = update(&mut client, b, None);
    assert_eq!(forgotten(&out), urls);
}

/// The other account's own list counts as showing (its "Your banner" card draws it).
#[test]
fn a_picture_on_another_accounts_card_is_not_forgotten() {
    let (mut client, a, b) = two_accounts();
    update(&mut client, a, Some(personal_ref()));
    // `b`'s own list holds the same picture (the same banner id and hash).
    client.apply(ClientEvent::Account(
        b,
        CoreEvent::User(UserAction::LoadPersonalNameplates),
    ));
    let list = serde_json::from_value(json!({
        "nameplates": [{
            "id": PERSONAL.0.to_string(), "asset": PERSONAL_ASSET, "animated": true,
            "slot": 0, "worn_in_count": 1
        }],
        "limits": {"max_personal_nameplates": 1, "upload_max_bytes": 4_194_304}
    }))
    .expect("list");
    client.apply(ClientEvent::Account(
        b,
        CoreEvent::Api(ApiResult::PersonalNameplates(list)),
    ));
    let out = update(&mut client, a, None);
    assert_eq!(forgotten(&out), BTreeSet::new(), "b's card shows it");
}
