//! What the client says about itself on every request, against `wiremock`.

use fluxer_api::ApiClient;
use fluxer_proto::{Snowflake, UserProfileQuery};
use secrecy::SecretString;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");
const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";

#[tokio::test]
async fn user_agent_names_flaxative() {
    let expected = concat!("Flaxative/", env!("CARGO_PKG_VERSION"));
    assert_eq!(fluxer_api::USER_AGENT, expected);

    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/1554240000000000002/profile"))
        .and(header("user-agent", expected))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(PROFILE.to_owned(), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;

    ApiClient::new(Url::parse(&server.uri()).expect("URL"), Uuid::nil())
        .with_token(SecretString::from(TOKEN))
        .user_profile(
            Snowflake(1_554_240_000_000_000_002),
            &UserProfileQuery::default(),
        )
        .await
        .expect("the request carries the user agent");
}
