//! The real client crates (`fluxer-api`, `fluxer-gateway`) against an in-process `DevServer`
//! playing `fixtures/scenarios/basic.toml`. Nothing here leaves the loopback interface.

use std::path::PathBuf;
use std::time::Duration;

use fluxer_api::{ApiClient, ApiError};
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, MFA_CODE, MFA_LOGIN};
use fluxer_gateway::{Compression, Connection, ConnectionEvent, GatewayMachine, GatewayState};
use fluxer_proto::gateway::ClientProperties;
use fluxer_proto::{
    GatewayEvent, LoginRequest, LoginResponse, MessagesQuery, MfaTotpRequest, SendMessageRequest,
    Snowflake,
};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;

/// `#general` of the first guild in `fixtures/gateway/ready.json`.
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// Generous: the whole `basic` timeline takes about 3.5 s.
const STEP: Duration = Duration::from_secs(15);

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn spawn() -> DevServer {
    DevServer::spawn(&fixtures(), "basic")
}

fn anonymous(server: &DevServer) -> ApiClient {
    ApiClient::new(server.instance_url.clone(), Uuid::nil())
}

fn credentials(login: &str, password: &str) -> LoginRequest {
    LoginRequest {
        login: login.to_owned(),
        password: password.to_owned(),
    }
}

/// Logs in as the demo user; returns the signed-in client and its token.
async fn demo_session(server: &DevServer) -> (ApiClient, String) {
    let anonymous = anonymous(server);
    let response = anonymous
        .login(&credentials(DEMO_LOGIN, DEMO_PASSWORD))
        .await
        .unwrap();
    let LoginResponse::Ok(session) = response else {
        panic!("the demo login asked for MFA");
    };
    let api = anonymous.with_token(SecretString::from(session.token.clone()));
    (api, session.token)
}

async fn gateway_url(server: &DevServer) -> Url {
    let well_known = anonymous(server).discover().await.unwrap();
    Url::parse(&well_known.endpoints.gateway).unwrap()
}

async fn connect(server: &DevServer, token: &str, compression: Compression) -> Connection {
    let machine = GatewayMachine::new(SecretString::from(token), ClientProperties::default())
        .with_seed(13)
        .with_compression(compression);
    Connection::connect(gateway_url(server).await, machine)
        .await
        .unwrap()
}

/// The next dispatch, skipping state changes.
async fn next_dispatch(connection: &mut Connection) -> (u64, GatewayEvent) {
    loop {
        let event = tokio::time::timeout(STEP, connection.next())
            .await
            .expect("no gateway event in time")
            .expect("the connection stopped");
        if let ConnectionEvent::Dispatch(seq, event) = event {
            return (seq, event);
        }
    }
}

fn name(event: &GatewayEvent) -> &str {
    match event {
        GatewayEvent::Ready(_) => "READY",
        GatewayEvent::GuildCreate(_) => "GUILD_CREATE",
        GatewayEvent::TypingStart { .. } => "TYPING_START",
        GatewayEvent::MessageCreate(_) => "MESSAGE_CREATE",
        GatewayEvent::PresenceUpdate(_) => "PRESENCE_UPDATE",
        GatewayEvent::Unknown { name, .. } => name,
        _ => "OTHER",
    }
}

#[tokio::test]
async fn client_can_login_and_receive_ready_from_devserver() {
    let server = spawn();

    // Discovery points at the devserver itself.
    let well_known = anonymous(&server).discover().await.unwrap();
    let gateway = Url::parse(&well_known.endpoints.gateway).unwrap();
    assert_eq!(gateway.scheme(), "ws");
    assert_eq!(gateway.port(), server.instance_url.port());
    assert_eq!(gateway.path(), "/gateway");
    assert!(
        well_known
            .endpoints
            .api
            .starts_with(server.instance_url.as_str().trim_end_matches('/')),
        "{}",
        well_known.endpoints.api
    );

    let (api, token) = demo_session(&server).await;
    let me = api.me().await.unwrap();

    let mut connection = connect(&server, &token, Compression::ZstdStream).await;
    let (seq, event) = next_dispatch(&mut connection).await;
    assert_eq!(seq, 1);
    let GatewayEvent::Ready(ready) = event else {
        panic!("expected READY, got {event:?}");
    };
    // One coherent identity over REST and the gateway.
    assert_eq!(ready.user.id, me.id);
    assert_eq!(ready.guilds.len(), 2);
    assert!(
        ready
            .guilds
            .iter()
            .any(|guild| guild.channels.iter().any(|channel| channel.id == GENERAL))
    );
    connection.close().await;
}

#[tokio::test]
async fn scenario_events_arrive_in_order() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let mut connection = connect(&server, &token, Compression::ZstdStream).await;

    let mut names = Vec::new();
    let mut seqs = Vec::new();
    let mut guilds = 0;
    let mut channels = 0;
    loop {
        let (seq, event) = next_dispatch(&mut connection).await;
        names.push(name(&event).to_owned());
        seqs.push(seq);
        match &event {
            GatewayEvent::Ready(ready) => {
                guilds += ready.guilds.iter().filter(|g| !g.unavailable).count();
                channels += ready.guilds.iter().map(|g| g.channels.len()).sum::<usize>();
            }
            GatewayEvent::GuildCreate(guild) => {
                guilds += 1;
                channels += guild.channels.len();
            }
            GatewayEvent::PresenceUpdate(_) => break,
            _ => {}
        }
    }
    assert_eq!(
        names,
        [
            "READY",
            "GUILD_CREATE",
            "TYPING_START",
            "TYPING_START",
            "TYPING_START",
            "MESSAGE_CREATE",
            "PRESENCE_UPDATE",
        ]
    );
    assert_eq!(seqs, (1..=7).collect::<Vec<u64>>());
    // `basic`: 2 guilds, 6 channels once the second guild has become available.
    assert_eq!(guilds, 2);
    assert_eq!(channels, 6);
    assert!(matches!(connection.state(), GatewayState::Ready { .. }));
}

#[tokio::test]
async fn gateway_speaks_plain_json_when_compression_is_off() {
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let mut connection = connect(&server, &token, Compression::None).await;
    let (_, event) = next_dispatch(&mut connection).await;
    assert!(matches!(event, GatewayEvent::Ready(_)), "{event:?}");
    let (_, event) = next_dispatch(&mut connection).await;
    assert!(matches!(event, GatewayEvent::GuildCreate(_)), "{event:?}");
}

#[tokio::test]
async fn gateway_rejects_an_unknown_token_with_4004() {
    let server = spawn();
    let mut connection = connect(&server, "flx_not_the_demo_token", Compression::None).await;
    loop {
        let event = tokio::time::timeout(STEP, connection.next())
            .await
            .expect("no gateway event in time")
            .expect("the connection stopped without reporting AuthFailed");
        match event {
            ConnectionEvent::State(GatewayState::AuthFailed) => break,
            ConnectionEvent::Dispatch(_, event) => panic!("unexpected dispatch {event:?}"),
            ConnectionEvent::Error(error) => panic!("unexpected gateway error {error:?}"),
            ConnectionEvent::State(_) => {}
        }
    }
}

#[tokio::test]
async fn mfa_login_completes_with_totp_000000() {
    let server = spawn();
    let anonymous = anonymous(&server);
    let response = anonymous
        .login(&credentials(MFA_LOGIN, DEMO_PASSWORD))
        .await
        .unwrap();
    let LoginResponse::Mfa { ticket, totp, .. } = response else {
        panic!("the mfa login did not ask for MFA");
    };
    assert!(totp);

    let wrong = anonymous
        .login_totp(&MfaTotpRequest {
            code: "123456".to_owned(),
            ticket: ticket.clone(),
        })
        .await;
    assert!(
        matches!(wrong, Err(ApiError::Http { status: 400, .. })),
        "{wrong:?}"
    );

    let session = anonymous
        .login_totp(&MfaTotpRequest {
            code: MFA_CODE.to_owned(),
            ticket,
        })
        .await
        .unwrap();
    let api = anonymous.with_token(SecretString::from(session.token));
    assert_eq!(api.me().await.unwrap().id, session.user_id);
}

#[tokio::test]
async fn wrong_credentials_and_missing_tokens_are_rejected() {
    let server = spawn();
    let anonymous = anonymous(&server);
    let wrong = anonymous.login(&credentials(DEMO_LOGIN, "nope")).await;
    assert!(
        matches!(wrong, Err(ApiError::Http { status: 400, .. })),
        "{wrong:?}"
    );
    assert!(matches!(anonymous.me().await, Err(ApiError::Unauthorized)));
    let stranger = anonymous.with_token(SecretString::from("flx_not_the_demo_token"));
    let query = MessagesQuery {
        limit: 50,
        before: None,
        after: None,
        around: None,
    };
    assert!(matches!(
        stranger.messages(GENERAL, &query).await,
        Err(ApiError::Unauthorized)
    ));
}

/// `long_history` (#97): `#general` pages back through 6,000 messages, 100 at a time, each
/// page older than the last and none repeated.
#[tokio::test]
async fn long_history_paginates_through_6000_messages() {
    let server = DevServer::spawn(&fixtures(), "long_history");
    let (api, _token) = demo_session(&server).await;
    let mut count = 0;
    let mut before = None;
    loop {
        let query = MessagesQuery {
            limit: 100,
            before,
            after: None,
            around: None,
        };
        let page = api.messages(GENERAL, &query).await.unwrap();
        if page.is_empty() {
            break;
        }
        assert!(page.windows(2).all(|pair| pair[0].id > pair[1].id));
        assert!(before.is_none_or(|before| page[0].id < before));
        before = page.last().map(|message| message.id);
        count += page.len();
    }
    assert_eq!(count, 6000);
}

#[tokio::test]
async fn general_history_paginates_through_120_messages() {
    let server = spawn();
    let (api, _token) = demo_session(&server).await;

    let mut all = Vec::new();
    let mut before = None;
    loop {
        let query = MessagesQuery {
            limit: 50,
            before,
            after: None,
            around: None,
        };
        let page = api.messages(GENERAL, &query).await.unwrap();
        if page.is_empty() {
            break;
        }
        assert!(page.len() <= 50);
        // Newest first, as the server sends them.
        assert!(page.windows(2).all(|pair| pair[0].id > pair[1].id));
        assert!(page.iter().all(|message| message.channel_id == GENERAL));
        before = page.last().map(|message| message.id);
        all.extend(page);
    }
    assert_eq!(all.len(), 120);
    assert!(all.windows(2).all(|pair| pair[0].id > pair[1].id));
    assert!(
        all.windows(2)
            .all(|pair| pair[0].timestamp >= pair[1].timestamp)
    );

    // `after` returns the messages right after the cursor, still newest first.
    let oldest = all[119].id;
    let query = MessagesQuery {
        limit: 10,
        before: None,
        after: Some(oldest),
        around: None,
    };
    let page = api.messages(GENERAL, &query).await.unwrap();
    let ids: Vec<Snowflake> = page.iter().map(|message| message.id).collect();
    let expected: Vec<Snowflake> = all[109..119].iter().map(|message| message.id).collect();
    assert_eq!(ids, expected);

    // `around` is centred on the cursor.
    let query = MessagesQuery {
        limit: 11,
        before: None,
        after: None,
        around: Some(all[60].id),
    };
    let page = api.messages(GENERAL, &query).await.unwrap();
    let ids: Vec<Snowflake> = page.iter().map(|message| message.id).collect();
    let expected: Vec<Snowflake> = all[55..=65].iter().map(|message| message.id).collect();
    assert_eq!(ids, expected);

    // A channel without history is empty; a channel that does not exist is a 404.
    let staff = Snowflake(1_554_245_927_860_961_281);
    let query = MessagesQuery {
        limit: 50,
        before: None,
        after: None,
        around: None,
    };
    assert!(api.messages(staff, &query).await.unwrap().is_empty());
    let missing = api.messages(Snowflake(42), &query).await;
    assert!(
        matches!(missing, Err(ApiError::Http { status: 404, .. })),
        "{missing:?}"
    );
}

#[tokio::test]
async fn sent_message_echoes_the_nonce_and_is_dispatched() {
    let server = spawn();
    let (api, token) = demo_session(&server).await;
    let me = api.me().await.unwrap();
    let mut connection = connect(&server, &token, Compression::ZstdStream).await;
    let (_, event) = next_dispatch(&mut connection).await;
    assert!(matches!(event, GatewayEvent::Ready(_)), "{event:?}");

    api.typing(GENERAL).await.unwrap();
    let request = SendMessageRequest {
        content: "hello devserver".to_owned(),
        nonce: "nonce-13".to_owned(),
        ..SendMessageRequest::default()
    };
    let sent = api.send_message(GENERAL, &request).await.unwrap();
    assert_eq!(sent.nonce.as_deref(), Some("nonce-13"));
    assert_eq!(sent.content, "hello devserver");
    assert_eq!(sent.channel_id, GENERAL);
    assert_eq!(sent.author.id, me.id);

    // The gateway echoes it, among the scenario's own events.
    let echoed = loop {
        let (_, event) = next_dispatch(&mut connection).await;
        if let GatewayEvent::MessageCreate(message) = event
            && message.id == sent.id
        {
            break message;
        }
    };
    assert_eq!(echoed.nonce.as_deref(), Some("nonce-13"));
    assert_eq!(echoed.content, "hello devserver");

    // It is the newest message of the channel from now on, and can be acknowledged.
    let query = MessagesQuery {
        limit: 1,
        before: None,
        after: None,
        around: None,
    };
    let newest = api.messages(GENERAL, &query).await.unwrap();
    assert_eq!(newest.len(), 1);
    assert_eq!(newest[0].id, sent.id);
    api.ack(GENERAL, sent.id, &fluxer_proto::models::AckBody::default())
        .await
        .unwrap();
}

#[tokio::test]
async fn unknown_scenario_is_an_error_not_a_server() {
    let error = DevServer::try_spawn(&fixtures(), "no-such-scenario")
        .expect_err("a missing scenario must not start a server");
    assert!(error.to_string().contains("no-such-scenario"), "{error}");
}

/// The member list, as the real server serves it: `READY` holds only the signed-in user's
/// member and no guild presences; op 14 brings the rest, and a presence change of a member
/// resends the list.
#[tokio::test]
async fn members_arrive_only_after_the_member_list_subscription() {
    use fluxer_proto::gateway::{
        GuildSubscription, LazyRequest, MemberListItem, MemberListOp, MemberListRange,
    };

    const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
    let server = spawn();
    let (_api, token) = demo_session(&server).await;
    let mut connection = connect(&server, &token, Compression::ZstdStream).await;
    let (_, event) = next_dispatch(&mut connection).await;
    let GatewayEvent::Ready(ready) = event else {
        panic!("expected READY, got {event:?}");
    };
    for guild in &ready.guilds {
        assert!(guild.presences.is_empty(), "READY has no guild presences");
        assert!(
            guild
                .members
                .iter()
                .all(|member| member.user.id() == ready.user.id),
            "READY has no member but the user's own"
        );
    }
    assert_eq!(ready.guilds[0].members.len(), 1);

    let request = LazyRequest::guild(
        GUILD,
        GuildSubscription {
            active: Some(true),
            sync: Some(true),
            member_list_channels: Some([(GENERAL, vec![MemberListRange(0, 99)])].into()),
            ..GuildSubscription::default()
        },
    );
    connection.send(request.into_envelope());

    let mut lists = Vec::new();
    while lists.len() < 2 {
        let (_, event) = next_dispatch(&mut connection).await;
        if let GatewayEvent::GuildMemberListUpdate(update) = event {
            lists.push(update);
        }
    }
    let summary = |update: &fluxer_proto::gateway::GuildMemberListUpdate| -> Vec<String> {
        let [MemberListOp::Sync { items, .. }] = update.ops.as_slice() else {
            panic!("one SYNC: {update:?}");
        };
        items
            .iter()
            .map(|item| match item {
                MemberListItem::Group(group) => format!("{} {}", group.id, group.count),
                MemberListItem::Member(member) => format!(
                    "{} {:?}",
                    member.member.user.full().expect("a full user").username,
                    member.presence.as_ref().expect("a presence").status
                ),
                MemberListItem::Unreadable => "?".to_owned(),
            })
            .collect()
    };
    assert_eq!(lists[0].guild_id, GUILD);
    assert_eq!(lists[0].channel(), Some(GENERAL));
    assert_eq!(lists[0].member_count, 3);
    assert_eq!(
        summary(&lists[0]),
        [
            "1554245932155928576 1",
            "charlie Online",
            "online 1",
            "ada Idle",
            "offline 1",
            "relay Offline",
        ]
    );
    // The scenario's PRESENCE_UPDATE (ada goes do-not-disturb) resends the list.
    assert_eq!(summary(&lists[1])[3], "ada Dnd");
    connection.close().await;
}
