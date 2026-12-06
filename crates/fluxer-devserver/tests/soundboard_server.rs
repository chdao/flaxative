//! `[voice] soundboard` (#1407): the server with the soundboard and saying so (the default,
//! the fixtures' instance), serving it without saying so (the fork server today), saying it
//! has none, and an upstream server, which has none and answers its routes as unknown ones.

use std::path::PathBuf;

use fluxer_api::{ApiClient, ApiError};
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer};
use fluxer_proto::{LoginRequest, LoginResponse, Snowflake};
use secrecy::SecretString;
use uuid::Uuid;

const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
const AIRHORN: Snowflake = Snowflake(1_554_260_000_000_000_101);

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

async fn signed_in(server: &DevServer) -> ApiClient {
    let anonymous = ApiClient::new(server.instance_url.clone(), Uuid::nil());
    let LoginResponse::Ok(session) = anonymous
        .login(&LoginRequest {
            login: DEMO_LOGIN.to_owned(),
            password: DEMO_PASSWORD.to_owned(),
        })
        .await
        .expect("login")
    else {
        panic!("the demo login asked for MFA");
    };
    anonymous.with_token(SecretString::from(session.token))
}

fn is_unknown_route<T: std::fmt::Debug>(answer: &Result<T, ApiError>) -> bool {
    matches!(
        answer,
        Err(ApiError::Http { status: 404, code: Some(code), .. }) if code == "NOT_FOUND"
    )
}

/// What each scenario says in discovery and whether its routes answer.
#[tokio::test]
async fn each_kind_of_server_answers_as_it_should() {
    for (scenario, advertised, served) in [
        // The default: the fork server today.
        ("voice", None, true),
        ("soundboard_advertised", Some(true), true),
        ("soundboard_unadvertised", None, true),
        ("soundboard_advertised_off", Some(false), false),
        ("soundboard_missing", None, false),
    ] {
        let server = DevServer::spawn(&fixtures(), scenario);
        let api = signed_in(&server).await;
        let discovery = api.discover().await.expect("discovery");
        assert_eq!(discovery.soundboard(), advertised, "{scenario}");

        let defaults = api.soundboard_default_sounds().await;
        let guild = api.guild_soundboard_sounds(FORKED).await;
        let send = api
            .send_soundboard_sound(HANGOUT, AIRHORN, Some(FORKED))
            .await;
        if served {
            assert!(defaults.is_ok(), "{scenario}: {defaults:?}");
            assert!(guild.is_ok(), "{scenario}: {guild:?}");
        } else {
            assert!(is_unknown_route(&defaults), "{scenario}: {defaults:?}");
            assert!(is_unknown_route(&guild), "{scenario}: {guild:?}");
            assert!(is_unknown_route(&send), "{scenario}: {send:?}");
            // Entrance sounds are upstream Fluxer's, not the soundboard's.
            assert!(api.entrance_sounds().await.is_ok(), "{scenario}");
        }
    }
}

/// `[voice] default_sounds_failures`: the first lists answer 502 with no body, as the edge
/// proxy while the API restarts; then the list.
#[tokio::test]
async fn the_flaky_server_answers_502_first() {
    let server = DevServer::spawn(&fixtures(), "soundboard_flaky");
    let api = signed_in(&server).await;
    for _ in 0..3 {
        let answer = api.soundboard_default_sounds().await;
        assert!(
            matches!(answer, Err(ApiError::Http { status: 502, .. })),
            "{answer:?}"
        );
    }
    assert!(api.soundboard_default_sounds().await.is_ok());
}
