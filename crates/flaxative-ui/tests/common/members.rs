//! The devserver `serveradmin` scenario's member search (Server administration 28), built
//! from the same files the devserver answers `POST /guilds/{id}/members-search` from
//! (`crates/fluxer-devserver/src/moderation.rs` `search_members`): the READY's members of
//! "Forked" and `fixtures/serveradmin/members.json`'s, newest first (then by id), each with
//! its `supplemental` from that file, paged. Only the owner's view (MANAGE_GUILD: the invite
//! details shown).

use flaxative_core::admin::AdminAction;
use flaxative_core::admin::members::MembersPageAction;
use flaxative_core::{ApiRequest, ApiResult, App, CoreEvent, Effect, UserAction};
use fluxer_proto::Timestamp;
use fluxer_proto::models::MemberSearchResponse;
use serde_json::{Value, json};

const READY: &str = include_str!("../../../../fixtures/gateway/serveradmin_ready.json");
const MEMBERS: &str = include_str!("../../../../fixtures/serveradmin/members.json");

/// Every member of the scenario as the devserver lists them, newest first.
fn all() -> Vec<Value> {
    let ready: Value = serde_json::from_str(READY).expect("READY");
    let file: Value = serde_json::from_str(MEMBERS).expect("members.json");
    let guild = &ready["d"]["guilds"][0];
    let guild_id = guild["id"].as_str().expect("guild id").to_owned();
    let users: Vec<Value> = ready["d"]["users"]
        .as_array()
        .into_iter()
        .chain(file["users"].as_array())
        .flatten()
        .cloned()
        .collect();
    let mut found: Vec<(i64, u64, Value)> = guild["members"]
        .as_array()
        .into_iter()
        .chain(file["members"].as_array())
        .flatten()
        .map(|member| {
            let id = member["user"]["id"].as_str().expect("user id");
            let user = users
                .iter()
                .find(|user| user["id"] == id)
                .cloned()
                .unwrap_or(Value::Null);
            let joined = member["joined_at"]
                .as_str()
                .and_then(|raw| raw.parse::<Timestamp>().ok())
                .map_or(0, |at| at.unix_millis().div_euclid(1000));
            let supplemental = file["supplemental"].get(id).cloned().unwrap_or_else(
                || json!({"join_source_type": null, "source_invite_code": null, "inviter_id": null}),
            );
            (
                joined,
                id.parse().expect("snowflake"),
                json!({
                    "id": format!("{guild_id}:{id}"),
                    "guild_id": guild_id,
                    "user_id": id,
                    "username": user["username"],
                    "discriminator": user["discriminator"].as_str().unwrap_or("0000"),
                    "global_name": user["global_name"],
                    "nickname": member["nick"],
                    "role_ids": member["roles"],
                    "joined_at": joined,
                    "supplemental": supplemental,
                    "is_bot": user["bot"].as_bool() == Some(true),
                }),
            )
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).reverse());
    found.into_iter().map(|(_, _, member)| member).collect()
}

/// The answer to a search of `limit` members from `offset`, with no filter.
pub fn search_page(limit: usize, offset: usize) -> MemberSearchResponse {
    let all = all();
    let total = all.len();
    let page: Vec<Value> = all.into_iter().skip(offset).take(limit).collect();
    serde_json::from_value(json!({
        "guild_id": "1554245914976059392",
        "page_result_count": page.len(),
        "members": page,
        "total_result_count": total,
        "indexing": false,
    }))
    .expect("search answer")
}

/// The `seq` of the search among `effects`, if one was sent.
pub fn search_seq(effects: &[Effect]) -> Option<u64> {
    effects.iter().find_map(|effect| match effect {
        Effect::Api {
            req: ApiRequest::SearchMembers { seq, .. },
            ..
        } => Some(*seq),
        _ => None,
    })
}

/// Opens the members page of "Forked" and answers its first search with `response`.
pub fn open_page(app: &mut App, response: MemberSearchResponse) {
    let effects = app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::MembersPage(MembersPageAction::Open {
            guild_id: super::GUILD,
        }),
    )));
    let seq = search_seq(&effects).expect("the page's first search");
    answer(app, seq, response);
}

/// Answers the search `seq`.
pub fn answer(app: &mut App, seq: u64, response: MemberSearchResponse) {
    app.apply(CoreEvent::Api(ApiResult::MembersFound {
        guild_id: super::GUILD,
        seq,
        response: Box::new(response),
    }));
}
