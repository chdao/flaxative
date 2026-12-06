//! `GET /users/{id}/profile` and `POST /users/@me/channels` of the devserver, through
//! `fluxer-api`, shaped as the fork's server answers them.

use std::path::PathBuf;

use fluxer_api::{ApiClient, ApiError};
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer};
use fluxer_proto::{LoginRequest, LoginResponse, Snowflake, UserProfileQuery};
use secrecy::SecretString;
use uuid::Uuid;

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const RELAY: Snowflake = Snowflake(1_554_240_000_000_000_003);
const DM_WITH_ADA: Snowflake = Snowflake(1_554_246_065_299_914_752);

fn spawn() -> DevServer {
    DevServer::spawn(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures"),
        "basic",
    )
}

async fn session(server: &DevServer) -> ApiClient {
    let anonymous = ApiClient::new(server.instance_url.clone(), Uuid::nil());
    let LoginResponse::Ok(session) = anonymous
        .login(&LoginRequest {
            login: DEMO_LOGIN.to_owned(),
            password: DEMO_PASSWORD.to_owned(),
        })
        .await
        .expect("login")
    else {
        panic!("MFA");
    };
    anonymous.with_token(SecretString::from(session.token))
}

fn in_guild() -> UserProfileQuery {
    UserProfileQuery {
        guild_id: Some(GUILD),
        with_mutual_friends: true,
        with_mutual_guilds: true,
    }
}

#[tokio::test]
async fn a_profile_in_a_guild_has_the_member_and_its_overrides() {
    let server = spawn();
    let api = session(&server).await;
    let profile = api.user_profile(ADA, &in_guild()).await.expect("ada");
    let member = profile.guild_member.expect("the member");
    assert_eq!(member.user.id(), ADA);
    let overrides = profile.guild_member_profile.expect("the member profile");
    assert_eq!(overrides.banner.as_deref(), Some("4f1e8a2d6c3b7095"));
    assert!(profile.mutual_guilds.is_some());
    assert!(profile.mutual_friends.is_some());

    let plain = api
        .user_profile(ADA, &UserProfileQuery::default())
        .await
        .expect("ada without a guild");
    assert!(plain.guild_member.is_none());
    assert!(plain.guild_member_profile.is_none());
    assert!(plain.mutual_guilds.is_none());
}

#[tokio::test]
async fn the_three_kinds_of_banner_are_served() {
    let server = spawn();
    let api = session(&server).await;
    // The signed-in user: an animated banner, no mutuals on one's own profile.
    let me = api
        .user_profile(CHARLIE, &in_guild())
        .await
        .expect("charlie");
    assert!(
        me.user_profile
            .banner
            .as_deref()
            .is_some_and(|hash| hash.starts_with("a_"))
    );
    assert!(me.mutual_guilds.is_none());
    assert_eq!(me.hidden_profile_badge_count, Some(0));
    // A member without overrides: the member profile is there, all null.
    let relay = api.user_profile(RELAY, &in_guild()).await.expect("relay");
    assert!(relay.user_profile.banner.is_none());
    assert!(relay.user_profile.banner_color.is_some());
    assert_eq!(
        relay.guild_member_profile,
        Some(fluxer_proto::GuildMemberProfile::default())
    );
    assert_eq!(relay.hidden_profile_badge_count, None);

    // And the pictures behind the banners.
    let http = |path: String| {
        let url = server
            .instance_url
            .join(&format!("media/{path}"))
            .expect("url");
        async move { api_bytes(url).await }
    };
    assert!(
        http(format!(
            "banners/{CHARLIE}/a_3c8e1f7d2b9a4650.webp?size=600&animated=true"
        ))
        .await
            > 0
    );
    assert!(
        http(format!(
            "guilds/{GUILD}/users/{ADA}/banners/4f1e8a2d6c3b7095.webp?size=600"
        ))
        .await
            > 0
    );
}

async fn api_bytes(url: url::Url) -> usize {
    let api = ApiClient::new(url.clone(), Uuid::nil());
    api.fetch_media(url.as_str()).await.expect("media").len()
}

#[tokio::test]
async fn an_unknown_user_has_no_profile() {
    let server = spawn();
    let api = session(&server).await;
    let error = api
        .user_profile(Snowflake(42), &UserProfileQuery::default())
        .await
        .expect_err("unknown");
    assert!(
        matches!(error, ApiError::Http { status: 404, .. }),
        "{error:?}"
    );
}

#[tokio::test]
async fn opening_a_dm_gives_the_existing_one_or_a_new_one() {
    let server = spawn();
    let api = session(&server).await;
    assert_eq!(api.create_dm(ADA).await.expect("ada").id, DM_WITH_ADA);
    let created = api.create_dm(RELAY).await.expect("relay");
    assert_eq!(created.recipients[0].id, RELAY);
    assert_eq!(api.create_dm(RELAY).await.expect("again").id, created.id);
}
