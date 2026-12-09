//! Member cosmetics calls against `wiremock` (Member cosmetics plan, Task 17): method, path and
//! body of each route as spec §5.4 and the fork's `CosmeticsController.ts` give them, answered
//! with the fixtures of `fixtures/cosmetics`.
//!
//! Every server here is a local `MockServer`; nothing is sent to a real instance.

use std::sync::{Arc, Mutex};

use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::Snowflake;
use fluxer_proto::models::{
    CosmeticsCatalogue, EverywhereAccepted, GuildMember, Nameplate, NameplateBlocklist,
    NameplateCreate, NameplateRename, Patch, ResetCosmetics, SetCosmetics,
};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const CATALOGUE: &str = include_str!("../../../fixtures/cosmetics/catalogue.json");
const GUILD_NAMEPLATES: &str = include_str!("../../../fixtures/cosmetics/guild_nameplates.json");
const MEMBER: &str = include_str!("../../../fixtures/cosmetics/member_with_cosmetics.json");
const EVERYWHERE: &str = include_str!("../../../fixtures/cosmetics/everywhere_accepted.json");
const BLOCKLIST: &str = include_str!("../../../fixtures/cosmetics/blocklist.json");

const TOKEN: &str = "flx_FIXTUREfixtureFIXTUREfixtureFIXTURE0";
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
const USER: Snowflake = Snowflake(1_533_771_692_336_222_210);
const PLATE: Snowflake = Snowflake(1_560_000_000_000_000_301);
const INSTANCE_PLATE: Snowflake = Snowflake(1_560_000_000_000_000_101);
const FONT: Snowflake = Snowflake(1_560_000_000_000_000_201);
const NAMEPLATES_PATH: &str = "/api/v1/guilds/1533494601170563073/nameplates";
const NAMEPLATE_PATH: &str = "/api/v1/guilds/1533494601170563073/nameplates/1560000000000000301";
const MY_COSMETICS_PATH: &str = "/api/v1/guilds/1533494601170563073/members/@me/cosmetics";
const MEMBER_COSMETICS_PATH: &str =
    "/api/v1/guilds/1533494601170563073/members/1533771692336222210/cosmetics";
const BLOCKLIST_PATH: &str = "/api/v1/guilds/1533494601170563073/nameplate-blocklist";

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

fn first_plate() -> Nameplate {
    let list: Vec<Nameplate> = serde_json::from_str(GUILD_NAMEPLATES).expect("fixture");
    list.into_iter().next().expect("one banner")
}

#[tokio::test]
async fn catalogue_is_fetched() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/cosmetics/catalogue"))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, CATALOGUE))
        .expect(1)
        .mount(&server)
        .await;

    let catalogue = client(&server)
        .cosmetics_catalogue()
        .await
        .expect("catalogue");
    let expected: CosmeticsCatalogue = serde_json::from_str(CATALOGUE).expect("fixture");
    assert_eq!(catalogue, expected);
    assert!(!catalogue.nameplates.is_empty());
}

#[tokio::test]
async fn guild_nameplates_are_listed() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(NAMEPLATES_PATH))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, GUILD_NAMEPLATES))
        .expect(1)
        .mount(&server)
        .await;

    let plates = client(&server)
        .guild_nameplates(GUILD)
        .await
        .expect("guild banners");
    let expected: Vec<Nameplate> = serde_json::from_str(GUILD_NAMEPLATES).expect("fixture");
    assert_eq!(plates, expected);
}

#[tokio::test]
async fn create_guild_nameplate_posts_name_and_image() {
    let server = MockServer::start().await;
    let plate = first_plate();
    let image = "data:image/png;base64,iVBORw0KGgo=";
    Mock::given(method("POST"))
        .and(path(NAMEPLATES_PATH))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"name": "Harbour lights", "image": image})))
        .respond_with(json_body(
            200,
            &serde_json::to_string(&plate).expect("banner"),
        ))
        .expect(1)
        .mount(&server)
        .await;

    // The image is user data: the exchange is not shown to the observer.
    let observed = Arc::new(Mutex::new(0_usize));
    let seen = Arc::clone(&observed);
    let api = client(&server).with_observer(Arc::new(move |_| {
        *seen.lock().expect("observer lock") += 1;
    }));
    let created = api
        .create_guild_nameplate(
            GUILD,
            &NameplateCreate {
                name: "Harbour lights".to_owned(),
                image: image.to_owned(),
            },
        )
        .await
        .expect("create");
    assert_eq!(created, plate);
    assert_eq!(*observed.lock().expect("observer lock"), 0);
}

#[tokio::test]
async fn rename_guild_nameplate_patches_the_name() {
    let server = MockServer::start().await;
    let mut plate = first_plate();
    plate.name = "Harbour at night".to_owned();
    Mock::given(method("PATCH"))
        .and(path(NAMEPLATE_PATH))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"name": "Harbour at night"})))
        .respond_with(json_body(
            200,
            &serde_json::to_string(&plate).expect("banner"),
        ))
        .expect(1)
        .mount(&server)
        .await;

    let renamed = client(&server)
        .rename_guild_nameplate(
            GUILD,
            PLATE,
            &NameplateRename {
                name: "Harbour at night".to_owned(),
            },
        )
        .await
        .expect("rename");
    assert_eq!(renamed, plate);
}

#[tokio::test]
async fn delete_guild_nameplate_expects_204() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(NAMEPLATE_PATH))
        .and(header("authorization", TOKEN))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .delete_guild_nameplate(GUILD, PLATE)
        .await
        .expect("delete");
}

#[tokio::test]
async fn set_member_cosmetics_puts_the_patch() {
    let server = MockServer::start().await;
    // `Set` sends the id as a string, `Clear` sends null.
    Mock::given(method("PUT"))
        .and(path(MY_COSMETICS_PATH))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({
            "nameplate_id": "1560000000000000101",
            "name_font_id": null
        })))
        .respond_with(json_body(200, MEMBER))
        .expect(1)
        .mount(&server)
        .await;

    let member = client(&server)
        .set_member_cosmetics(
            GUILD,
            &SetCosmetics {
                nameplate_id: Patch::Set(INSTANCE_PLATE),
                name_font_id: Patch::Clear,
                personal_nameplate_id: Patch::Keep,
                flag: fluxer_proto::models::Patch::Keep,
                preset: fluxer_proto::models::Patch::Keep,
            },
        )
        .await
        .expect("set");
    let expected: GuildMember = serde_json::from_str(MEMBER).expect("fixture");
    assert_eq!(member, expected);
    assert!(member.cosmetics.is_some());
}

#[tokio::test]
async fn set_member_cosmetics_leaves_kept_fields_out() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path(MY_COSMETICS_PATH))
        .and(body_json(json!({"name_font_id": "1560000000000000201"})))
        .respond_with(json_body(200, MEMBER))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .set_member_cosmetics(
            GUILD,
            &SetCosmetics {
                nameplate_id: Patch::Keep,
                name_font_id: Patch::Set(FONT),
                personal_nameplate_id: Patch::Keep,
                flag: fluxer_proto::models::Patch::Keep,
                preset: fluxer_proto::models::Patch::Keep,
            },
        )
        .await
        .expect("set");
}

#[tokio::test]
async fn everywhere_expects_202() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/users/@me/cosmetics/everywhere"))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"nameplate_id": null})))
        .respond_with(json_body(202, EVERYWHERE))
        .expect(1)
        .mount(&server)
        .await;

    let accepted = client(&server)
        .set_cosmetics_everywhere(&SetCosmetics {
            nameplate_id: Patch::Clear,
            name_font_id: Patch::Keep,
            personal_nameplate_id: Patch::Keep,
            flag: fluxer_proto::models::Patch::Keep,
            preset: fluxer_proto::models::Patch::Keep,
        })
        .await
        .expect("accepted");
    assert_eq!(
        accepted,
        EverywhereAccepted {
            guild_count: 4,
            skipped_count: 1,
            hidden_count: 0,
        }
    );
}

#[tokio::test]
async fn reset_member_cosmetics_sends_the_chosen_parts() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(MEMBER_COSMETICS_PATH))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({"nameplate": true})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .reset_member_cosmetics(
            GUILD,
            USER,
            &ResetCosmetics {
                nameplate: true,
                name_font: false,
                personal_nameplate: false,
                flag: false,
            },
        )
        .await
        .expect("reset");
}

#[tokio::test]
async fn reset_member_cosmetics_both_parts() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path(MEMBER_COSMETICS_PATH))
        .and(body_json(json!({"nameplate": true, "name_font": true})))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;

    client(&server)
        .reset_member_cosmetics(
            GUILD,
            USER,
            &ResetCosmetics {
                nameplate: true,
                name_font: true,
                personal_nameplate: false,
                flag: false,
            },
        )
        .await
        .expect("reset");
}

/// The server reads an empty body as "remove both": a reset that removes nothing must fail
/// before anything is sent.
#[tokio::test]
async fn empty_reset_is_never_sent() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .respond_with(ResponseTemplate::new(204))
        .expect(0)
        .mount(&server)
        .await;

    let error = client(&server)
        .reset_member_cosmetics(
            GUILD,
            USER,
            &ResetCosmetics {
                nameplate: false,
                name_font: false,
                personal_nameplate: false,
                flag: false,
            },
        )
        .await
        .expect_err("nothing to remove");
    assert!(matches!(error, ApiError::Transport(_)), "{error:?}");
}

#[tokio::test]
async fn nameplate_blocklist_is_fetched() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(BLOCKLIST_PATH))
        .and(header("authorization", TOKEN))
        .respond_with(json_body(200, BLOCKLIST))
        .expect(1)
        .mount(&server)
        .await;

    let list = client(&server)
        .nameplate_blocklist(GUILD)
        .await
        .expect("blocklist");
    let expected: NameplateBlocklist = serde_json::from_str(BLOCKLIST).expect("fixture");
    assert_eq!(list, expected);
}

#[tokio::test]
async fn set_nameplate_blocklist_puts_the_whole_list() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path(BLOCKLIST_PATH))
        .and(header("authorization", TOKEN))
        .and(body_json(json!({
            "nameplate_ids": ["1560000000000000101", "1560000000000000302"]
        })))
        .respond_with(json_body(200, BLOCKLIST))
        .expect(1)
        .mount(&server)
        .await;

    let list = NameplateBlocklist {
        nameplate_ids: vec![INSTANCE_PLATE, Snowflake(1_560_000_000_000_000_302)],
    };
    let saved = client(&server)
        .set_nameplate_blocklist(GUILD, &list)
        .await
        .expect("saved");
    assert_eq!(saved, list);
}

#[tokio::test]
async fn blocked_error_maps_to_code() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path(MY_COSMETICS_PATH))
        .respond_with(json_body(
            403,
            r#"{"code":"NAMEPLATE_BLOCKED_IN_GUILD","message":"This banner is blocked in this community"}"#,
        ))
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server)
        .set_member_cosmetics(
            GUILD,
            &SetCosmetics {
                nameplate_id: Patch::Set(PLATE),
                name_font_id: Patch::Keep,
                personal_nameplate_id: Patch::Keep,
                flag: fluxer_proto::models::Patch::Keep,
                preset: fluxer_proto::models::Patch::Keep,
            },
        )
        .await
        .expect_err("blocked");
    assert!(
        matches!(
            &error,
            ApiError::Http { status: 403, code: Some(code), .. } if code == "NAMEPLATE_BLOCKED_IN_GUILD"
        ),
        "{error:?}"
    );
}

#[tokio::test]
async fn writes_are_not_repeated_after_429() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/users/@me/cosmetics/everywhere"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "0")
                .set_body_raw(
                    r#"{"code":"RATE_LIMITED","message":"slow down","retry_after":0}"#,
                    "application/json",
                ),
        )
        .expect(1)
        .mount(&server)
        .await;

    let error = client(&server)
        .set_cosmetics_everywhere(&SetCosmetics {
            nameplate_id: Patch::Set(INSTANCE_PLATE),
            name_font_id: Patch::Keep,
            personal_nameplate_id: Patch::Keep,
            flag: fluxer_proto::models::Patch::Keep,
            preset: fluxer_proto::models::Patch::Keep,
        })
        .await
        .expect_err("rate limited");
    assert!(matches!(error, ApiError::RateLimited { .. }), "{error:?}");
}

/// A 429 on the save or on "Use in all communities" keeps the server's wait, from the
/// `Retry-After` header or, without one, from the body's `retry_after` (the client says how
/// long; 2026-11-27).
#[tokio::test]
async fn refused_writes_keep_the_wait_from_the_header_or_the_body() {
    let choice = SetCosmetics {
        nameplate_id: Patch::Set(INSTANCE_PLATE),
        name_font_id: Patch::Keep,
        personal_nameplate_id: Patch::Keep,
        flag: fluxer_proto::models::Patch::Keep,
        preset: fluxer_proto::models::Patch::Keep,
    };
    for (header_value, body, expected) in [
        (
            Some("40"),
            r#"{"code":"RATE_LIMITED","message":"slow down","retry_after":9}"#,
            std::time::Duration::from_secs(40),
        ),
        (
            None,
            r#"{"code":"RATE_LIMITED","message":"slow down","retry_after":357.5}"#,
            std::time::Duration::from_millis(357_500),
        ),
    ] {
        let server = MockServer::start().await;
        let mut response =
            ResponseTemplate::new(429).set_body_raw(body.to_owned(), "application/json");
        if let Some(value) = header_value {
            response = response.insert_header("retry-after", value);
        }
        for route in [
            "/api/v1/users/@me/cosmetics/everywhere".to_owned(),
            MY_COSMETICS_PATH.to_owned(),
        ] {
            Mock::given(method("PUT"))
                .and(path(route))
                .respond_with(response.clone())
                .expect(1)
                .mount(&server)
                .await;
        }
        let everywhere = client(&server)
            .set_cosmetics_everywhere(&choice)
            .await
            .expect_err("rate limited");
        let save = client(&server)
            .set_member_cosmetics(GUILD, &choice)
            .await
            .expect_err("rate limited");
        for error in [everywhere, save] {
            assert!(
                matches!(error, ApiError::RateLimited { retry_after } if retry_after == expected),
                "{error:?} (header {header_value:?})"
            );
        }
    }
}

/// An instance limit of 0 answers the save and "Use in all communities" with the server's
/// `MissingPermissionsError` (403 `MISSING_PERMISSIONS`); its message is kept.
#[tokio::test]
async fn a_limit_of_zero_is_missing_permissions_with_the_servers_message() {
    let server = MockServer::start().await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/users/@me/cosmetics/everywhere"))
        .respond_with(ResponseTemplate::new(403).set_body_raw(
            r#"{"code":"MISSING_PERMISSIONS","message":"You don't have the permissions required to perform this action."}"#,
            "application/json",
        ))
        .expect(1)
        .mount(&server)
        .await;
    let error = client(&server)
        .set_cosmetics_everywhere(&SetCosmetics {
            nameplate_id: Patch::Set(INSTANCE_PLATE),
            name_font_id: Patch::Keep,
            personal_nameplate_id: Patch::Keep,
            flag: fluxer_proto::models::Patch::Keep,
            preset: fluxer_proto::models::Patch::Keep,
        })
        .await
        .expect_err("refused");
    assert!(
        matches!(
            &error,
            ApiError::Http { status: 403, code: Some(code), message }
                if code == "MISSING_PERMISSIONS"
                    && message == "You don't have the permissions required to perform this action."
        ),
        "{error:?}"
    );
}
