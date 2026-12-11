//! Guild channel administration against `wiremock`: the settings screen's `PATCH
//! /channels/{id}`, the one-element `PATCH /guilds/{id}/channels` a drag sends, and the
//! announcement follower count (Server administration spec §3.6–3.8).
//!
//! Routes as `api/channel/controllers/ChannelController.ts` (`PATCH /channels/:channel_id`,
//! 200 with the channel), `api/guild/controllers/GuildChannelController.ts` (`PATCH
//! /guilds/:guild_id/channels`, 204) and `ChannelFollowController.ts` (`GET
//! /channels/:channel_id/follower-stats`) serve them; bodies are the fixtures of
//! `fluxer-proto`, shaped like `S/channel/ChannelRequestSchemas.ts`.

use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::models::{ChannelPosition, ChannelUpdateRequest, FollowerStats};
use fluxer_proto::{ChannelType, Snowflake, errors};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const UPDATE_TEXT: &str = include_str!("../../../fixtures/rest/channel_update_text.json");
const UPDATE_VOICE: &str = include_str!("../../../fixtures/rest/channel_update_voice.json");
const UPDATE_OVERWRITES: &str =
    include_str!("../../../fixtures/rest/channel_update_overwrites.json");
const POSITIONS: &str = include_str!("../../../fixtures/rest/channel_positions.json");
const FOLLOWER_STATS: &str = include_str!("../../../fixtures/rest/follower_stats.json");
const CHANNEL_TEXT: &str = include_str!("../../../fixtures/rest/channel_text.json");
const CHANNEL_VOICE: &str = include_str!("../../../fixtures/rest/channel_voice.json");
const NO_PERMISSION: &str = include_str!("../../../fixtures/errors/missing_permissions.json");
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
/// `#general` of `channel_text.json`.
const GENERAL: Snowflake = Snowflake(1_533_494_601_355_112_451);
/// The voice channel of `channel_voice.json`.
const LOUNGE: Snowflake = Snowflake(1_533_494_601_422_221_316);

fn client(server: &MockServer) -> ApiClient {
    ApiClient::new(
        Url::parse(&server.uri()).expect("mock server URL"),
        Uuid::nil(),
    )
    .with_token(SecretString::from(TOKEN))
}

fn json_body(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.to_owned(), "application/json")
}

fn fixture(text: &str) -> Value {
    serde_json::from_str(text).expect("fixture is JSON")
}

/// The request carries no body at all.
fn no_body(request: &Request) -> bool {
    request.body.is_empty()
}

/// A text channel's Overview: only the set fields travel, and the channel answered is read.
#[tokio::test]
async fn update_channel_patch_body_and_answer() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/channels/1533494601355112451"))
        .and(body_json(fixture(UPDATE_TEXT)))
        .respond_with(json_body(CHANNEL_TEXT))
        .expect(1)
        .mount(&server)
        .await;

    let req: ChannelUpdateRequest = serde_json::from_str(UPDATE_TEXT).expect("fixture parses");
    assert_eq!(req.r#type, Some(ChannelType::GuildAnnouncement));
    let channel = client(&server)
        .update_channel(GENERAL, &req)
        .await
        .expect("updated");
    assert_eq!(channel.id, GENERAL);
}

/// A voice channel's Overview: `rtc_region: null` ("Automatic") travels as `null`.
#[tokio::test]
async fn update_voice_channel_rtc_region_null() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/channels/1533494601422221316"))
        .and(body_json(fixture(UPDATE_VOICE)))
        .respond_with(json_body(CHANNEL_VOICE))
        .expect(1)
        .mount(&server)
        .await;

    let req: ChannelUpdateRequest = serde_json::from_str(UPDATE_VOICE).expect("fixture parses");
    assert_eq!(req.rtc_region, Some(None));
    let channel = client(&server)
        .update_channel(LOUNGE, &req)
        .await
        .expect("updated");
    assert_eq!(channel.id, LOUNGE);
}

/// The overrides PATCH carries the whole array, permissions as decimal strings.
#[tokio::test]
async fn update_channel_overwrites_whole_array() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/channels/1533494601355112451"))
        .and(body_json(fixture(UPDATE_OVERWRITES)))
        .respond_with(json_body(CHANNEL_TEXT))
        .expect(1)
        .mount(&server)
        .await;

    let req: ChannelUpdateRequest =
        serde_json::from_str(UPDATE_OVERWRITES).expect("fixture parses");
    assert_eq!(req.permission_overwrites.as_ref().map(Vec::len), Some(3));
    client(&server)
        .update_channel(GENERAL, &req)
        .await
        .expect("updated");
}

/// A drag sends one element, exactly as the original builds it; the answer is 204.
#[tokio::test]
async fn update_channel_positions_one_element_204() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/guilds/1533494601170563073/channels"))
        .and(body_json(fixture(POSITIONS)))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    let moved = ChannelPosition::moved(
        Snowflake(1_554_245_923_565_993_984),
        Some(Snowflake(1_554_245_919_271_026_688)),
        Some(Snowflake(1_554_245_923_565_993_985)),
        2,
    );
    let from_fixture: Vec<ChannelPosition> =
        serde_json::from_str(POSITIONS).expect("fixture parses");
    assert_eq!(from_fixture, vec![moved]);
    client(&server)
        .update_channel_positions(GUILD, &[moved])
        .await
        .expect("moved");
}

/// Moving to the top level and to the first place writes both ids as `null`.
#[tokio::test]
async fn update_channel_positions_null_parent_and_sibling() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/guilds/1533494601170563073/channels"))
        .and(body_json(json!([{
            "id": "1533494601355112451",
            "parent_id": null,
            "preceding_sibling_id": null,
            "lock_permissions": false,
            "position": 0
        }])))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .update_channel_positions(GUILD, &[ChannelPosition::moved(GENERAL, None, None, 0)])
        .await
        .expect("moved");
}

#[tokio::test]
async fn follower_stats_get() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/channels/1533494601355112451/follower-stats"))
        .and(no_body)
        .respond_with(json_body(FOLLOWER_STATS))
        .expect(1)
        .mount(&server)
        .await;

    let stats = client(&server)
        .follower_stats(GENERAL)
        .await
        .expect("stats");
    assert_eq!(
        stats,
        FollowerStats {
            channel_count: 3,
            guild_count: 2
        }
    );
    assert!(stats.has_followers());
}

/// A refusal keeps its code for the core to map.
#[tokio::test]
async fn update_channel_missing_permissions_typed() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/channels/1533494601355112451"))
        .respond_with(
            ResponseTemplate::new(403).set_body_raw(NO_PERMISSION.to_owned(), "application/json"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let err = client(&server)
        .update_channel(
            GENERAL,
            &ChannelUpdateRequest {
                name: Some("renamed".into()),
                ..ChannelUpdateRequest::default()
            },
        )
        .await
        .expect_err("refused");
    let ApiError::Http { status, code, .. } = err else {
        panic!("expected Http, got {err:?}");
    };
    assert_eq!(status, 403);
    assert_eq!(code.as_deref(), Some(errors::MISSING_PERMISSIONS));
}

const UPDATE_FORUM: &str = include_str!("../../../fixtures/rest/channel_update_forum.json");
const TAG_REQUEST: &str = include_str!("../../../fixtures/rest/forum_tag_request.json");
const CHANNEL_FORUM: &str = include_str!("../../../fixtures/rest/channel_forum.json");
/// The forum of `channel_forum.json`.
const IDEAS: Snowflake = Snowflake(1_569_950_000_000_000_001);
/// Its "Bug" tag.
const BUG_TAG: Snowflake = Snowflake(1_569_950_000_000_000_101);

/// A forum's Overview (`ForumOverviewTab.onSubmit`): the forum fields, the thread defaults and
/// the 18+ and content warning fields travel as the original names them, and read back.
#[tokio::test]
async fn update_forum_channel_patch_body() {
    let server = MockServer::start().await;
    Mock::given(method("PATCH"))
        .and(path("/api/v1/channels/1569950000000000001"))
        .and(body_json(fixture(UPDATE_FORUM)))
        .respond_with(json_body(CHANNEL_FORUM))
        .expect(1)
        .mount(&server)
        .await;

    let req: ChannelUpdateRequest = serde_json::from_str(UPDATE_FORUM).expect("fixture parses");
    assert_eq!(req.nsfw_override, Some(Some(true)));
    assert_eq!(req.flags, Some(16));
    let channel = client(&server)
        .update_channel(IDEAS, &req)
        .await
        .expect("updated");
    assert_eq!(channel.id, IDEAS);
    assert_eq!(channel.available_tags.len(), 3);
}

/// `null` clears: the default reaction, the 18+ setting (same as the category) and the
/// warning's text are written as `null`, not left out.
#[test]
fn forum_patch_writes_null_to_clear() {
    let req = ChannelUpdateRequest {
        default_reaction_emoji: Some(None),
        nsfw_override: Some(None),
        content_warning_text: Some(None),
        ..ChannelUpdateRequest::default()
    };
    assert_eq!(
        serde_json::to_value(&req).expect("serialises"),
        json!({
            "default_reaction_emoji": null,
            "nsfw_override": null,
            "content_warning_text": null,
        })
    );
}

/// The tag editor's three routes: create (POST), update (PUT) with every field, the emoji
/// fields `null` when unset, and delete (DELETE, no body); each answers with the forum.
#[tokio::test]
async fn forum_tag_routes() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/v1/channels/1569950000000000001/tags"))
        .and(body_json(fixture(TAG_REQUEST)))
        .respond_with(json_body(CHANNEL_FORUM))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .and(path(
            "/api/v1/channels/1569950000000000001/tags/1569950000000000101",
        ))
        .and(body_json(json!({
            "name": "Bugs",
            "moderated": false,
            "emoji_id": null,
            "emoji_name": null,
        })))
        .respond_with(json_body(CHANNEL_FORUM))
        .expect(1)
        .mount(&server)
        .await;
    Mock::given(method("DELETE"))
        .and(path(
            "/api/v1/channels/1569950000000000001/tags/1569950000000000101",
        ))
        .and(no_body)
        .respond_with(json_body(CHANNEL_FORUM))
        .expect(1)
        .mount(&server)
        .await;

    let api = client(&server);
    let tag: fluxer_proto::models::ForumTagRequest =
        serde_json::from_str(TAG_REQUEST).expect("fixture parses");
    let created = api.create_forum_tag(IDEAS, &tag).await.expect("created");
    assert_eq!(created.id, IDEAS);
    let renamed = fluxer_proto::models::ForumTagRequest {
        name: "Bugs".to_owned(),
        ..fluxer_proto::models::ForumTagRequest::default()
    };
    api.update_forum_tag(IDEAS, BUG_TAG, &renamed)
        .await
        .expect("updated");
    api.delete_forum_tag(IDEAS, BUG_TAG).await.expect("deleted");
}
