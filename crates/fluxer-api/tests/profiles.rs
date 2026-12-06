//! Profiles, notes, pinned DMs and saved media against `wiremock` (Daily use spec §3.2,
//! §3.9, §3.10).

use fluxer_api::ApiClient;
use fluxer_proto::models::{SaveMemeRequest, UserNote};
use fluxer_proto::{FavoriteMeme, Snowflake, UserProfileQuery};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, method, path, query_param, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PROFILE: &str = include_str!("../../../fixtures/rest/user_profile.json");
const NOTE: &str = include_str!("../../../fixtures/rest/user_note.json");
const NOTES: &str = include_str!("../../../fixtures/rest/user_notes.json");
const MEMES: &str = include_str!("../../../fixtures/rest/memes.json");
const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const DM: Snowflake = Snowflake(1_533_494_601_355_112_451);
const CHANNEL: Snowflake = Snowflake(1_533_494_601_355_112_451);
const MESSAGE: Snowflake = Snowflake(1_569_823_346_768_498_692);

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn json_response(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.to_owned(), "application/json")
}

/// The full profile asks for mutual friends and mutual guilds; both flags travel as
/// `"true"`, and an unset guild is not sent.
#[tokio::test]
async fn profile_query_sends_mutual_flags() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/1554240000000000002/profile"))
        .and(query_param("with_mutual_friends", "true"))
        .and(query_param("with_mutual_guilds", "true"))
        .and(query_param_is_missing("guild_id"))
        .respond_with(json_response(PROFILE))
        .expect(1)
        .mount(&server)
        .await;
    let profile = client(&server)
        .user_profile(
            ADA,
            &UserProfileQuery {
                guild_id: None,
                with_mutual_friends: true,
                with_mutual_guilds: true,
            },
        )
        .await
        .expect("the profile");
    assert_eq!(profile.user.id, ADA);
}

#[tokio::test]
async fn note_get_put_and_list() {
    let server = MockServer::start().await;
    let one = "/api/v1/users/@me/notes/1554240000000000002";
    Mock::given(method("GET"))
        .and(path(one))
        .respond_with(json_response(NOTE))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/users/@me/notes"))
        .respond_with(json_response(NOTES))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path(one))
        .and(body_json(json!({"note": "Owes me a coffee."})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path(one))
        .and(body_json(json!({"note": null})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let api = client(&server);

    let note = api.user_note(ADA).await.expect("the note");
    assert_eq!(note.note.as_deref(), Some("Met at the Forked meetup."));
    let notes = api.user_notes().await.expect("every note");
    assert_eq!(notes.len(), 2);
    assert_eq!(
        notes.get(&ADA).map(String::as_str),
        Some("Met at the Forked meetup.")
    );
    api.put_note(
        ADA,
        &UserNote {
            note: Some("Owes me a coffee.".to_owned()),
        },
    )
    .await
    .expect("written");
    api.put_note(ADA, &UserNote { note: None })
        .await
        .expect("cleared");
}

#[tokio::test]
async fn pin_unpin_dm() {
    let server = MockServer::start().await;
    let route = format!("/api/v1/users/@me/channels/{DM}/pin");
    Mock::given(method("PUT"))
        .and(path(route.as_str()))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(route.as_str()))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let api = client(&server);
    api.pin_dm(DM).await.expect("pinned");
    api.unpin_dm(DM).await.expect("unpinned");
}

/// "Add to saved media" sends the attachment id or the embed index, never both
/// (`MemeSchemas.ts:23-28`); unfavouriting deletes the saved item.
#[tokio::test]
async fn save_meme_body_attachment_or_embed() {
    let memes: Value = serde_json::from_str(MEMES).expect("fixture");
    let saved = memes[0].to_string();
    let meme: FavoriteMeme = serde_json::from_value(memes[0].clone()).expect("fixture");

    let server = MockServer::start().await;
    let route = format!("/api/v1/channels/{CHANNEL}/messages/{MESSAGE}/memes");
    Mock::given(method("POST"))
        .and(path(route.as_str()))
        .and(body_json(json!({
            "name": "cat wave",
            "alt_text": "A cat waving",
            "tags": ["cat", "wave"],
            "attachment_id": "1300000000000000010",
        })))
        .respond_with(ResponseTemplate::new(201).set_body_raw(saved.clone(), "application/json"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(route.as_str()))
        .and(body_json(json!({"name": "link preview", "embed_index": 0})))
        .respond_with(ResponseTemplate::new(201).set_body_raw(saved, "application/json"))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(format!("/api/v1/users/@me/memes/{}", meme.id)))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let api = client(&server);

    let created = api
        .save_meme_from_message(
            CHANNEL,
            MESSAGE,
            &SaveMemeRequest {
                name: "cat wave".to_owned(),
                alt_text: Some("A cat waving".to_owned()),
                tags: vec!["cat".to_owned(), "wave".to_owned()],
                attachment_id: Some(Snowflake(1_300_000_000_000_000_010)),
                embed_index: None,
            },
        )
        .await
        .expect("saved attachment");
    assert_eq!(created.id, meme.id);
    api.save_meme_from_message(
        CHANNEL,
        MESSAGE,
        &SaveMemeRequest {
            name: "link preview".to_owned(),
            embed_index: Some(0),
            ..SaveMemeRequest::default()
        },
    )
    .await
    .expect("saved embed");
    api.delete_meme(meme.id).await.expect("unfavourited");
}
