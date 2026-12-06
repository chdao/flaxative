//! `POST /search/messages` (`api/search/GlobalSearchService.ts`): the first search of a scope
//! answers HTTP 200 `{indexing: true}`, as the server does while it indexes a channel; later
//! ones are a case-insensitive substring search over the scenario's messages, newest first.
//!
//! `GET /channels/{parent}/threads/search` (`ForumController.ts:40`): the first search of a
//! channel answers HTTP 202 `SEARCH_INDEX_NOT_READY`; later ones filter, sort and page the
//! parent's threads.

use fluxer_proto::Snowflake;
use fluxer_proto::models::SearchResponse;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::chat::{Refused, snowflake};
use crate::forums::{GUILD_ANNOUNCEMENT, GUILD_FORUM, GUILD_MEDIA, GUILD_TEXT, PRIVATE_THREAD};
use crate::scenario::World;

impl World {
    /// `POST /search/messages` (`GlobalSearchService.ts`): the first search of a scope answers
    /// HTTP 200 `{indexing: true}`, as the server does while it indexes; then a substring
    /// search over the scenario's messages.
    pub(crate) fn search(&self, body: &Value) -> Result<Value, Refused> {
        let hits_per_page = body["hits_per_page"].as_u64().unwrap_or(25);
        let page = body["page"].as_u64().unwrap_or(1);
        if !(1..=25).contains(&hits_per_page) || !(1..=400).contains(&page) {
            return Err(Refused::form("hits_per_page", "INVALID_MESSAGE_DATA"));
        }
        let mut channels: Vec<Snowflake> = body["channel_id"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(snowflake)
            .collect();
        if channels.is_empty()
            && let Some(context) = snowflake(&body["context_channel_id"])
            && body["scope"]
                .as_str()
                .is_none_or(|scope| scope == "current")
        {
            channels.push(context);
        }
        channels.sort();
        let scope = if channels.is_empty() {
            "all".to_owned()
        } else {
            channels
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",")
        };
        let mut mutable = self.lock();
        if mutable.chat.indexed.insert(scope) {
            return Ok(json!({"indexing": true}));
        }
        let needle = body["content"].as_str().map(str::to_lowercase);
        let authors: Vec<Value> = body["author_id"].as_array().cloned().unwrap_or_default();
        let pinned = body["pinned"].as_bool();
        let mut found: Vec<Value> = mutable
            .history
            .iter()
            .filter(|(channel, _)| channels.is_empty() || channels.contains(channel))
            .flat_map(|(_, messages)| messages.iter().map(|(_, message)| message))
            .filter(|message| {
                needle.as_ref().is_none_or(|needle| {
                    message["content"]
                        .as_str()
                        .is_some_and(|content| content.to_lowercase().contains(needle))
                })
            })
            .filter(|message| authors.is_empty() || authors.contains(&message["author"]["id"]))
            .filter(|message| {
                pinned.is_none_or(|pinned| message["pinned"].as_bool() == Some(pinned))
            })
            .cloned()
            .collect();
        found.sort_by_key(|message| snowflake(&message["id"]));
        if body["sort_order"].as_str() != Some("asc") {
            found.reverse();
        }
        let total = found.len();
        let per_page = usize::try_from(hits_per_page).unwrap_or(25);
        let skip = usize::try_from(page - 1)
            .unwrap_or(0)
            .saturating_mul(per_page);
        let messages: Vec<Value> = found.into_iter().skip(skip).take(per_page).collect();
        let mut channel_ids: Vec<Snowflake> = messages
            .iter()
            .filter_map(|message| snowflake(&message["channel_id"]))
            .collect();
        channel_ids.sort();
        channel_ids.dedup();
        let channel_list: Vec<Value> = channel_ids
            .iter()
            .filter_map(|id| {
                self.chat
                    .channels
                    .get(id)
                    .or_else(|| mutable.chat.private_channels.get(id))
                    .or_else(|| mutable.chat.threads.get(id))
                    .cloned()
            })
            .collect();
        drop(mutable);
        let answer = json!({
            "messages": messages,
            "channels": channel_list,
            "total": total,
            "hits_per_page": hits_per_page,
            "page": page,
        });
        // What the client reads: a typed answer, never something it cannot parse.
        debug_assert!(SearchResponse::deserialize(&answer).is_ok());
        Ok(answer)
    }
}

/// What `GET /channels/{parent}/threads/search` answers: HTTP 202 while the index is built, or
/// 200 with the results.
pub(crate) enum ThreadSearch {
    NotReady(Value),
    Results(Value),
}

/// `archived` values the schema accepts (`ForumRequestSchemas.ts:215`).
const ARCHIVED_VALUES: [&str; 6] = ["true", "false", "True", "False", "1", "0"];
const SEARCH_NAME_MAX: usize = 100;
const SEARCH_MAX_TAGS: usize = 20;
const SEARCH_LIMIT_MAX: u64 = 25;
const SEARCH_OFFSET_MAX: u64 = 9975;

impl World {
    /// `GET /channels/{parent}/threads/search` (`ForumController.ts:40`, `ThreadSearchQuery` of
    /// `ForumRequestSchemas.ts:208-283`): the first search of a channel answers 202
    /// `SEARCH_INDEX_NOT_READY`, as the server does while it builds the guild's index; later
    /// ones filter the parent's threads (name, tags with `match_some`/`match_all`, archived),
    /// sort them and return one page with the user's memberships and, for forum and media
    /// channels, each post's starter. With `thread_search = false` in the scenario the search
    /// backend is off: 404, as on an instance without it.
    pub(crate) fn thread_search(
        &self,
        parent: Snowflake,
        query: &[(String, String)],
    ) -> Result<ThreadSearch, Refused> {
        if !self.chat.thread_search {
            return Err(Refused::new(404, "NOT_FOUND", "Not Found"));
        }
        let param = |name: &str| {
            query
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        let number = |name: &'static str, default: u64, max: u64, min: u64| match param(name) {
            None => Ok(default),
            Some(value) => value
                .trim()
                .parse::<u64>()
                .ok()
                .filter(|value| (min..=max).contains(value))
                .ok_or_else(|| Refused::form(name, "INVALID_FORMAT")),
        };
        let name = param("name").map(str::to_lowercase);
        if name
            .as_ref()
            .is_some_and(|name| name.chars().count() > SEARCH_NAME_MAX)
        {
            return Err(Refused::form("name", "CONTENT_EXCEEDS_MAX_LENGTH"));
        }
        let tags: Vec<Snowflake> = query
            .iter()
            .filter(|(key, _)| key == "tag")
            .map(|(_, value)| {
                value
                    .parse()
                    .map_err(|_| Refused::form("tag", "INVALID_SNOWFLAKE"))
            })
            .collect::<Result<_, _>>()?;
        if tags.len() > SEARCH_MAX_TAGS {
            return Err(Refused::form("tag", "INVALID_FORMAT"));
        }
        let match_all = match param("tag_setting") {
            None | Some("match_some") => false,
            Some("match_all") => true,
            Some(_) => return Err(Refused::form("tag_setting", "INVALID_FORMAT")),
        };
        let archived = match param("archived") {
            None => None,
            Some(value) if ARCHIVED_VALUES.contains(&value) => {
                Some(matches!(value, "true" | "True" | "1"))
            }
            Some(_) => return Err(Refused::form("archived", "INVALID_FORMAT")),
        };
        let sort_by = param("sort_by").unwrap_or("last_message_time");
        if ![
            "last_message_time",
            "archive_time",
            "relevance",
            "creation_time",
        ]
        .contains(&sort_by)
        {
            return Err(Refused::form("sort_by", "INVALID_FORMAT"));
        }
        let ascending = match param("sort_order") {
            None | Some("desc") => false,
            Some("asc") => true,
            Some(_) => return Err(Refused::form("sort_order", "INVALID_FORMAT")),
        };
        let limit = number("limit", SEARCH_LIMIT_MAX, SEARCH_LIMIT_MAX, 1)?;
        let offset = number("offset", 0, SEARCH_OFFSET_MAX, 0)?;

        let guild = self
            .guild_of(parent)
            .ok_or_else(|| Refused::new(404, "UNKNOWN_CHANNEL", "Unknown Channel"))?;
        let mut mutable = self.lock();
        let kind = self.channel_kind(&mutable, parent).unwrap_or(0);
        if guild.is_none()
            || !matches!(
                kind,
                GUILD_TEXT | GUILD_ANNOUNCEMENT | GUILD_FORUM | GUILD_MEDIA
            )
        {
            return Err(Refused::new(
                400,
                "INVALID_CHANNEL_TYPE",
                "Invalid channel type",
            ));
        }
        if mutable.chat.thread_search_ready.insert(parent) {
            return Ok(ThreadSearch::NotReady(json!({
                "code": "SEARCH_INDEX_NOT_READY",
                "message": "The search index isn't ready yet. Try again in a moment.",
                "documents_indexed": 0,
                "retry_after": 2,
            })));
        }
        let mut found: Vec<&Value> = mutable
            .chat
            .threads
            .values()
            .filter(|thread| snowflake(&thread["parent_id"]) == Some(parent))
            .filter(|thread| {
                // Private threads only for their members.
                thread["type"].as_u64() != Some(PRIVATE_THREAD)
                    || thread.get("member").is_some_and(|member| !member.is_null())
            })
            .filter(|thread| {
                name.as_ref().is_none_or(|name| {
                    thread["name"]
                        .as_str()
                        .is_some_and(|thread| thread.to_lowercase().contains(name))
                })
            })
            .filter(|thread| {
                let applied: Vec<Snowflake> = thread["applied_tags"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(snowflake)
                    .collect();
                tags.is_empty()
                    || if match_all {
                        tags.iter().all(|tag| applied.contains(tag))
                    } else {
                        tags.iter().any(|tag| applied.contains(tag))
                    }
            })
            .filter(|thread| {
                archived.is_none_or(|archived| {
                    (thread["thread_metadata"]["archived"].as_bool() == Some(true)) == archived
                })
            })
            .collect();
        let key = |thread: &Value| -> (String, Option<Snowflake>) {
            let id = snowflake(&thread["id"]);
            match sort_by {
                "archive_time" => (
                    thread["thread_metadata"]["archive_timestamp"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    id,
                ),
                "creation_time" => (String::new(), id),
                _ => (String::new(), snowflake(&thread["last_message_id"]).or(id)),
            }
        };
        found.sort_by_key(|thread| key(thread));
        if !ascending {
            found.reverse();
        }
        let total = found.len();
        let start = usize::try_from(offset).unwrap_or(usize::MAX).min(total);
        let end = start
            .saturating_add(usize::try_from(limit).unwrap_or(25))
            .min(total);
        let page: Vec<Value> = found[start..end]
            .iter()
            .map(|thread| (*thread).clone())
            .collect();
        let posts = matches!(kind, GUILD_FORUM | GUILD_MEDIA);
        let mut threads = Vec::with_capacity(page.len());
        let mut members = Vec::new();
        let mut first_messages = Vec::new();
        for mut thread in page {
            let id = snowflake(&thread["id"]).unwrap_or_default();
            if let Some(member) = thread
                .as_object_mut()
                .and_then(|object| object.remove("member"))
                .filter(|member| !member.is_null())
            {
                members.push(member);
            }
            if posts {
                thread["member_ids_preview"] = json!(World::member_preview(&mutable, id));
                if let Some(first) = mutable
                    .history
                    .get(&id)
                    .and_then(|messages| messages.iter().find(|(at, _)| *at == id))
                {
                    first_messages.push(first.1.clone());
                }
            }
            threads.push(thread);
        }
        let mut answer = json!({
            "threads": threads,
            "members": members,
            "has_more": end < total,
            "total_results": total,
        });
        if posts {
            answer["first_messages"] = json!(first_messages);
        }
        debug_assert!(fluxer_proto::models::ThreadSearchResponse::deserialize(&answer).is_ok());
        Ok(ThreadSearch::Results(answer))
    }
}
