//! Expression endpoints against `wiremock`: GIFs, saved media ("memes"), guild emoji and
//! stickers (Text chat plan, Task 6). Answers are the REST fixtures, shaped like the server's.

use fluxer_api::ApiClient;
use fluxer_proto::models::SaveMemeRequest;
use fluxer_proto::{FavoriteMeme, Gif, GifFeatured, GuildEmoji, GuildSticker, Snowflake};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const GIFS_FEATURED: &str = include_str!("../../../fixtures/rest/gifs_featured.json");
const GIFS_SEARCH: &str = include_str!("../../../fixtures/rest/gifs_search.json");
const MEMES: &str = include_str!("../../../fixtures/rest/memes.json");
const GUILD_EMOJIS: &str = include_str!("../../../fixtures/rest/guild_emojis.json");
const GUILD_STICKERS: &str = include_str!("../../../fixtures/rest/guild_stickers.json");

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const CHANNEL: Snowflake = Snowflake(1_533_494_601_355_112_451);
const MESSAGE: Snowflake = Snowflake(1_569_823_346_768_498_692);
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn json_body(status: u16, body: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(body.to_owned(), "application/json")
}

#[tokio::test]
async fn gif_endpoints_send_locale() {
    let server = MockServer::start().await;
    // Every GIF call carries the UI locale, as the original's `localizedQuery` does
    // (`feat/expressions/commands/GifCommands.ts:51-57`).
    Mock::given(method("GET"))
        .and(path("/api/v1/gifs/featured"))
        .and(query_param("locale", "fr"))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, GIFS_FEATURED))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/gifs/trending"))
        .and(query_param("locale", "fr"))
        .respond_with(json_body(200, GIFS_SEARCH))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/gifs/search"))
        .and(query_param("q", "cat wave"))
        .and(query_param("locale", "fr"))
        .respond_with(json_body(200, GIFS_SEARCH))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/gifs/suggest"))
        .and(query_param("q", "ca"))
        .and(query_param("locale", "fr"))
        .respond_with(json_body(200, r#"["cat", "cats", "cat wave"]"#))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/gifs/register-share"))
        .and(body_json(
            json!({"id": "cat-wave", "q": "cat wave", "locale": "fr"}),
        ))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let featured = api.gifs_featured("fr").await.expect("featured");
    let expected: GifFeatured = serde_json::from_str(GIFS_FEATURED).expect("fixture");
    assert_eq!(featured, expected);

    let expected: Vec<Gif> = serde_json::from_str(GIFS_SEARCH).expect("fixture");
    assert_eq!(api.gifs_trending("fr").await.expect("trending"), expected);
    assert_eq!(
        api.gifs_search("cat wave", "fr").await.expect("search"),
        expected
    );
    assert_eq!(
        api.gifs_suggest("ca", "fr").await.expect("suggest"),
        ["cat", "cats", "cat wave"]
    );
    api.gif_register_share("cat-wave", "cat wave", "fr")
        .await
        .expect("register share");
}

#[tokio::test]
async fn memes_list_save_from_message_and_delete() {
    let server = MockServer::start().await;
    let memes: Value = serde_json::from_str(MEMES).expect("fixture");
    let first = memes[0].to_string();
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me/memes"))
        .respond_with(json_body(200, MEMES))
        .expect(1)
        .mount(&server)
        .await;
    // `CreateFavoriteMemeBodySchema` (`S/meme/MemeSchemas.ts`): unset fields are left out.
    Mock::given(method("POST"))
        .and(path(
            "/api/v1/channels/1533494601355112451/messages/1569823346768498692/memes",
        ))
        .and(body_json(json!({
            "name": "cat wave",
            "tags": ["cat", "wave"],
            "attachment_id": "1300000000000000010",
        })))
        .respond_with(json_body(201, &first))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path("/api/v1/users/@me/memes/1300000000000000002"))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let list = api.memes().await.expect("memes");
    let expected: Vec<FavoriteMeme> = serde_json::from_str(MEMES).expect("fixture");
    assert_eq!(list, expected);

    let saved = api
        .save_meme_from_message(
            CHANNEL,
            MESSAGE,
            &SaveMemeRequest {
                name: "cat wave".to_owned(),
                alt_text: None,
                tags: vec!["cat".to_owned(), "wave".to_owned()],
                attachment_id: Some(Snowflake(1_300_000_000_000_000_010)),
                embed_index: None,
            },
        )
        .await
        .expect("save meme");
    assert_eq!(saved, expected[0]);
    api.delete_meme(saved.id).await.expect("delete meme");
}

#[tokio::test]
async fn guild_emojis_and_stickers() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/guilds/1533494601170563073/emojis"))
        .respond_with(json_body(200, GUILD_EMOJIS))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/guilds/1533494601170563073/stickers"))
        .respond_with(json_body(200, GUILD_STICKERS))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let emojis = api.guild_emojis(GUILD).await.expect("emojis");
    let expected: Vec<GuildEmoji> = serde_json::from_str(GUILD_EMOJIS).expect("fixture");
    assert_eq!(emojis, expected);
    let stickers = api.guild_stickers(GUILD).await.expect("stickers");
    let expected: Vec<GuildSticker> = serde_json::from_str(GUILD_STICKERS).expect("fixture");
    assert_eq!(stickers, expected);
}
