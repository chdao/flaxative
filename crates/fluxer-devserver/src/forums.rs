//! Channel types (spec §18.6): forum and media posts, the thread lists and their gateway
//! frames, thread administration, announcement channels (publish, follow) and personal notes,
//! each validated and echoed as the fork's API and gateway do. Cited per method; paths are under
//! `fluxer_api/src/api/` and `fluxer_gateway/src/guild/` of the fork.
//!
//! Threads are kept as the JSON the server answers with ([`ChatState::threads`]), the user's own
//! membership under `member` as the gateway writes it; every membership, the user's included, is
//! also in [`ChatState::thread_members`].
//!
//! [`ChatState::threads`]: crate::chat::ChatState
//! [`ChatState::thread_members`]: crate::chat::ChatState

use std::collections::HashSet;

use fluxer_proto::{Permissions, Snowflake, Timestamp};
use serde_json::{Map, Value, json};

use crate::chat::{
    NewFile, Refused, missing_permissions, now_iso, snowflake, unknown_channel, unknown_message,
};
use crate::scenario::{Mutable, World};

type Result<T, E = Refused> = std::result::Result<T, E>;

/// Channel types (`C/ChannelConstants.ts:5-19`).
pub(crate) const GUILD_TEXT: u64 = 0;
pub(crate) const GUILD_CATEGORY: u64 = 4;
pub(crate) const GUILD_ANNOUNCEMENT: u64 = 5;
pub(crate) const ANNOUNCEMENT_THREAD: u64 = 10;
pub(crate) const PUBLIC_THREAD: u64 = 11;
pub(crate) const PRIVATE_THREAD: u64 = 12;
pub(crate) const GUILD_FORUM: u64 = 15;
pub(crate) const GUILD_MEDIA: u64 = 16;
pub(crate) const GUILD_LINK: u64 = 998;
pub(crate) const DM_PERSONAL_NOTES: u64 = 999;
/// `MessageTypes.CHANNEL_FOLLOW_ADD`.
const CHANNEL_FOLLOW_ADD: u64 = 12;
/// `MessageFlags.CROSSPOSTED` and `IS_CROSSPOST`.
const CROSSPOSTED: u64 = 1;
const IS_CROSSPOST: u64 = 2;
/// `ChannelFlags.PINNED` and `REQUIRE_TAG` (`C/ThreadConstants.ts:44-48`).
const PINNED: u64 = 1 << 1;
const REQUIRE_TAG: u64 = 1 << 4;
/// The notification bits of `ThreadMemberFlags` (`C/ThreadConstants.ts:64-79`).
const NOTIFICATION_BITS: u64 = (1 << 1) | (1 << 2) | (1 << 3);
/// Limits of `C/ThreadConstants.ts:134-148`.
const MAX_APPLIED_TAGS: usize = 5;
const POST_DATA_MAX_IDS: usize = 100;
const FORUM_UNREADS_MAX_THREADS: usize = 40;
const FORUM_UNREAD_COUNT_CAP: usize = 25;
const THREAD_MEMBER_LISTS_MAX: usize = 10;
const ARCHIVED_LIMIT: std::ops::RangeInclusive<u64> = 2..=100;
const ARCHIVED_DEFAULT_LIMIT: u64 = 50;
const AUTO_ARCHIVE_DURATIONS: [u64; 4] = [60, 1440, 4320, 10080];
const RATE_LIMIT_MAX: u64 = 21_600;

fn invalid_channel_type() -> Refused {
    Refused::new(400, "INVALID_CHANNEL_TYPE", "Invalid channel type")
}

fn unknown_thread_member() -> Refused {
    Refused::new(404, "UNKNOWN_THREAD_MEMBER", "Unknown thread member")
}

/// Whether `kind` is a thread (10, 11, 12).
pub(crate) fn is_thread(kind: u64) -> bool {
    matches!(kind, ANNOUNCEMENT_THREAD | PUBLIC_THREAD | PRIVATE_THREAD)
}

/// Whether `kind` holds posts instead of messages (forum, media).
pub(crate) fn is_thread_only(kind: u64) -> bool {
    matches!(kind, GUILD_FORUM | GUILD_MEDIA)
}

/// A thread as REST lists and `THREAD_LIST_SYNC` carry it: without the user's membership, which
/// travels beside it (`mapThreadToResponse`).
fn listed(thread: &Value) -> Value {
    let mut thread = thread.clone();
    if let Some(object) = thread.as_object_mut() {
        object.remove("member");
    }
    thread
}

/// A thread's archive time, for sorting and paging.
fn archived_at(thread: &Value) -> Option<Timestamp> {
    thread["thread_metadata"]["archive_timestamp"]
        .as_str()?
        .parse()
        .ok()
}

fn is_archived(thread: &Value) -> bool {
    thread["thread_metadata"]["archived"].as_bool() == Some(true)
}

/// A query parameter that must be an integer in `range`, else the schema's form error.
fn integer(
    value: Option<&str>,
    field: &'static str,
    default: u64,
    range: std::ops::RangeInclusive<u64>,
) -> Result<u64> {
    let Some(value) = value else {
        return Ok(default);
    };
    value
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|value| range.contains(value))
        .ok_or_else(|| Refused::form(field, "INVALID_FORMAT"))
}

/// The ids of a JSON array, or `None` when it is not an array of ids.
fn ids(value: &Value) -> Option<Vec<Snowflake>> {
    value
        .as_array()?
        .iter()
        .map(|id| match id {
            Value::String(text) => text.parse().ok(),
            Value::Number(number) => number.as_u64().map(Snowflake),
            _ => None,
        })
        .collect()
}

/// A thread membership as the server writes it (`ThreadMemberResponse`).
pub(crate) fn thread_member(thread: Snowflake, user: Snowflake, joined: &str) -> Value {
    json!({
        "id": thread,
        "user_id": user,
        "join_timestamp": joined,
        "flags": 0,
        "muted": false,
        "mute_config": null,
    })
}

impl World {
    // ---- channels ---------------------------------------------------------------------------

    /// Any channel the scenario knows, as `GET /channels/{id}` answers it.
    pub(crate) fn channel_value(&self, mutable: &Mutable, id: Snowflake) -> Option<Value> {
        self.chat
            .channels
            .get(&id)
            .or_else(|| mutable.chat.threads.get(&id))
            .or_else(|| mutable.chat.private_channels.get(&id))
            .or_else(|| {
                mutable
                    .created_dms
                    .values()
                    .find(|dm| snowflake(&dm["id"]) == Some(id))
            })
            .cloned()
    }

    /// The type of a known channel.
    pub(crate) fn channel_kind(&self, mutable: &Mutable, id: Snowflake) -> Option<u64> {
        self.channel_value(mutable, id)
            .and_then(|channel| channel["type"].as_u64())
    }

    /// Whether `id` is a thread, a forum or a media channel: what a client without
    /// `X-Fluxer-Features: channel_threads` never sees (`BaseChannelAuthService.ts:133-138`).
    pub(crate) fn needs_thread_feature(&self, id: Snowflake) -> bool {
        let mutable = self.lock();
        self.channel_kind(&mutable, id)
            .is_some_and(|kind| is_thread(kind) || is_thread_only(kind))
    }

    /// `GET /channels/{id}` (`ChannelController.ts:45`): the channel, a thread without the
    /// user's membership.
    pub(crate) fn get_channel(&self, id: Snowflake) -> Result<Value> {
        let mutable = self.lock();
        let channel = self
            .channel_value(&mutable, id)
            .ok_or_else(unknown_channel)?;
        if channel.get("guild_id").is_some() {
            self.require(&mutable, id, Permissions::empty())?;
        }
        Ok(if channel["thread_metadata"].is_object() {
            listed(&channel)
        } else {
            channel
        })
    }

    /// Messages cannot be read or sent in forum, media, link and category channels
    /// (`MessageRequestService.ts:64`, `MessageHelpers.ts:491-494`).
    pub(crate) fn refuse_messages(&self, channel: Snowflake) -> Result<()> {
        let mutable = self.lock();
        match self.channel_kind(&mutable, channel) {
            Some(GUILD_FORUM | GUILD_MEDIA | GUILD_LINK | GUILD_CATEGORY) => {
                Err(invalid_channel_type())
            }
            _ => Ok(()),
        }
    }

    /// The thread of a path, its guild and its JSON.
    fn thread_of(&self, mutable: &Mutable, thread: Snowflake) -> Result<(Snowflake, Value)> {
        let value = mutable.chat.threads.get(&thread).cloned().ok_or_else(|| {
            match self.channel_kind(mutable, thread) {
                Some(_) => invalid_channel_type(),
                None => unknown_channel(),
            }
        })?;
        let guild = snowflake(&value["guild_id"]).ok_or_else(unknown_channel)?;
        Ok((guild, value))
    }

    fn can(&self, mutable: &Mutable, channel: Snowflake, permission: Permissions) -> bool {
        self.my_permissions(mutable, channel)
            .is_some_and(|permissions| permissions.contains(permission))
    }

    // ---- forum posts -----------------------------------------------------------------------

    /// The tags a post may carry (`ForumTagRules.ts`): known to the forum, a moderated one only
    /// for moderators, at least one when the forum has `REQUIRE_TAG`. Duplicates count once.
    fn resolve_tags(
        forum: &Value,
        requested: &[Snowflake],
        previous: &[Snowflake],
        moderator: bool,
    ) -> Result<Vec<Snowflake>> {
        let available: Vec<(Snowflake, bool)> = forum["available_tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|tag| Some((snowflake(&tag["id"])?, tag["moderated"] == json!(true))))
            .collect();
        let moderated = |id: &Snowflake| {
            available
                .iter()
                .any(|(tag, moderated)| tag == id && *moderated)
        };
        let mut tags: Vec<Snowflake> = Vec::new();
        for tag in requested {
            if !tags.contains(tag) {
                tags.push(*tag);
            }
        }
        if tags
            .iter()
            .any(|tag| !available.iter().any(|(known, _)| known == tag))
        {
            return Err(Refused::new(404, "UNKNOWN_FORUM_TAG", "Unknown forum tag"));
        }
        if !moderator {
            let changed = tags
                .iter()
                .filter(|tag| !previous.contains(tag))
                .chain(previous.iter().filter(|tag| !tags.contains(tag)));
            if changed.into_iter().any(moderated) {
                return Err(missing_permissions());
            }
        }
        let require = forum["flags"].as_u64().unwrap_or(0) & REQUIRE_TAG != 0;
        if require && tags.is_empty() {
            if !moderator && available.iter().all(|(_, moderated)| *moderated) {
                return Err(Refused::new(
                    400,
                    "NO_TAGS_AVAILABLE_TO_NON_MODERATORS",
                    "No tags are available to you",
                ));
            }
            return Err(Refused::new(400, "FORUM_TAG_REQUIRED", "A tag is required"));
        }
        Ok(tags)
    }

    /// `POST /channels/{forum}/threads` for a forum or media channel (`ThreadController.ts:
    /// 173-222`, `ThreadCreationService.ts:227-293`, `StartForumThreadRequest` of
    /// `ForumRequestSchemas.ts:139-153`): validates the body and the tags, creates the post
    /// (`THREAD_CREATE` with `newly_created`), then sends its starter, whose id is the post's
    /// (`MESSAGE_CREATE`). A starter the server refuses discards the post (`THREAD_DELETE`).
    pub(crate) fn create_forum_post(
        &self,
        forum: Snowflake,
        body: &Value,
        files: Vec<(u32, NewFile)>,
    ) -> Result<Value> {
        let guild = self.chat_channel(forum)?.ok_or_else(invalid_channel_type)?;
        let (name, auto_archive) = Self::thread_request(body)?;
        if !body["type"].is_null() && body["type"].as_u64() != Some(PUBLIC_THREAD) {
            return Err(invalid_channel_type());
        }
        let requested = match &body["applied_tags"] {
            Value::Null => Vec::new(),
            tags => ids(tags).ok_or_else(|| Refused::form("applied_tags", "INVALID_FORMAT"))?,
        };
        if requested.len() > MAX_APPLIED_TAGS {
            return Err(Refused::form("applied_tags", "INVALID_FORMAT"));
        }
        let rate_limit = match &body["rate_limit_per_user"] {
            Value::Null => None,
            value => Some(
                value
                    .as_u64()
                    .filter(|seconds| *seconds <= RATE_LIMIT_MAX)
                    .ok_or_else(|| Refused::form("rate_limit_per_user", "INVALID_FORMAT"))?,
            ),
        };
        let message = body["message"].clone();
        if !message.is_object() {
            return Err(Refused::form("message", "BASE_TYPE_REQUIRED"));
        }
        let starter_empty = message["content"].as_str().unwrap_or_default().is_empty()
            && files.is_empty()
            && message["attachments"].as_array().is_none_or(Vec::is_empty)
            && message["sticker_ids"].as_array().is_none_or(Vec::is_empty);

        let mut mutable = self.lock();
        let parent = self
            .channel_value(&mutable, forum)
            .ok_or_else(unknown_channel)?;
        if !is_thread_only(parent["type"].as_u64().unwrap_or(GUILD_TEXT)) {
            return Err(invalid_channel_type());
        }
        self.require(&mutable, forum, Permissions::SEND_MESSAGES)?;
        let moderator = self.can(&mutable, forum, Permissions::MANAGE_THREADS);
        let tags = Self::resolve_tags(&parent, &requested, &[], moderator)?;
        if starter_empty {
            return Err(Refused::new(
                400,
                "CANNOT_SEND_EMPTY_MESSAGE",
                "Cannot send an empty message",
            ));
        }
        let id = Self::new_id(&mut mutable);
        let auto_archive = if body["auto_archive_duration"].is_null() {
            parent["default_auto_archive_duration"]
                .as_u64()
                .unwrap_or(auto_archive)
        } else {
            auto_archive
        };
        let mut thread = self.thread_json(id, guild, forum, &name, auto_archive);
        thread["applied_tags"] = json!(tags);
        thread["rate_limit_per_user"] = json!(rate_limit.unwrap_or(0));
        let member = thread["member"].clone();
        mutable.chat.threads.insert(id, thread.clone());
        mutable.chat.thread_members.insert(id, vec![member]);
        mutable.extra_channels.insert(id, Some(guild));
        drop(mutable);
        let mut created = thread;
        created["newly_created"] = json!(true);
        self.dispatch("THREAD_CREATE", created);

        let starter = match self.post_message_as(id, &message, files, Some(id)) {
            Ok(sent) => sent.message,
            Err(refused) => {
                let mut mutable = self.lock();
                mutable.chat.threads.remove(&id);
                mutable.chat.thread_members.remove(&id);
                mutable.history.remove(&id);
                drop(mutable);
                self.dispatch(
                    "THREAD_DELETE",
                    json!({"id": id, "guild_id": guild, "parent_id": forum, "type": PUBLIC_THREAD}),
                );
                return Err(refused);
            }
        };
        let mut mutable = self.lock();
        let thread = mutable
            .chat
            .threads
            .get_mut(&id)
            .ok_or_else(unknown_channel)?;
        thread["last_message_id"] = json!(id);
        thread["total_message_sent"] = json!(1);
        let mut answer = listed(thread);
        answer["member_ids_preview"] = json!([self.me_id]);
        answer["message"] = starter;
        Ok(answer)
    }

    /// The starter of a post: the message whose id is the post's.
    fn starter(mutable: &Mutable, post: Snowflake) -> Option<Value> {
        mutable
            .history
            .get(&post)?
            .iter()
            .find(|(id, _)| *id == post)
            .map(|(_, message)| message.clone())
    }

    /// The members shown on a post card (`member_ids_preview`): the first five.
    pub(crate) fn member_preview(mutable: &Mutable, thread: Snowflake) -> Vec<Value> {
        mutable
            .chat
            .thread_members
            .get(&thread)
            .into_iter()
            .flatten()
            .take(5)
            .map(|member| member["user_id"].clone())
            .collect()
    }

    /// The user's membership of a thread, as REST lists carry it beside the threads.
    fn my_membership(&self, thread: &Value) -> Option<Value> {
        thread
            .get("member")
            .filter(|member| !member.is_null())
            .cloned()
    }

    /// `POST /channels/{forum}/post-data` (`ThreadForumService.ts:46-100`): the owner (a guild
    /// member) and the starter of each requested post; every requested id has an entry, `null`s
    /// for a post that is not in this channel.
    pub(crate) fn post_data(&self, forum: Snowflake, body: &Value) -> Result<Value> {
        let guild = self.chat_channel(forum)?.ok_or_else(invalid_channel_type)?;
        let requested = ids(&body["thread_ids"])
            .filter(|ids| (1..=POST_DATA_MAX_IDS).contains(&ids.len()))
            .ok_or_else(|| Refused::form("thread_ids", "INVALID_FORMAT"))?;
        let mutable = self.lock();
        if !self
            .channel_kind(&mutable, forum)
            .is_some_and(is_thread_only)
        {
            return Err(invalid_channel_type());
        }
        self.require(&mutable, forum, Permissions::READ_MESSAGE_HISTORY)?;
        let mut threads = Map::new();
        for id in requested {
            let post = mutable
                .chat
                .threads
                .get(&id)
                .filter(|post| snowflake(&post["parent_id"]) == Some(forum));
            let (owner, first) = match post {
                Some(post) => (
                    snowflake(&post["owner_id"])
                        .and_then(|owner| self.members.member(guild, owner))
                        .and_then(|member| serde_json::to_value(member).ok())
                        .unwrap_or(Value::Null),
                    Self::starter(&mutable, id).unwrap_or(Value::Null),
                ),
                None => (Value::Null, Value::Null),
            };
            threads.insert(
                id.to_string(),
                json!({"owner": owner, "first_message": first}),
            );
        }
        Ok(json!({"threads": threads}))
    }

    // ---- thread lists ----------------------------------------------------------------------

    /// `GET /channels/{parent}/threads/archived/public`, `…/archived/private` and
    /// `GET /channels/{parent}/users/@me/threads/archived/private` (`ThreadListService.ts:
    /// 83-187`): archived threads of the parent, newest archived first (the user's own private
    /// list by id), `limit` 2–100 (default 50), with the user's memberships and `has_more`.
    pub(crate) fn archived_threads(
        &self,
        parent: Snowflake,
        query: &[(String, String)],
        private: bool,
        mine: bool,
    ) -> Result<Value> {
        let param = |name: &str| {
            query
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        let limit = integer(
            param("limit"),
            "limit",
            ARCHIVED_DEFAULT_LIMIT,
            ARCHIVED_LIMIT,
        )?;
        let limit = usize::try_from(limit).unwrap_or(50);
        self.chat_channel(parent)?
            .ok_or_else(invalid_channel_type)?;
        let mutable = self.lock();
        let kind = self.channel_kind(&mutable, parent).unwrap_or(GUILD_TEXT);
        let allowed = if private || mine {
            kind == GUILD_TEXT
        } else {
            matches!(
                kind,
                GUILD_TEXT | GUILD_ANNOUNCEMENT | GUILD_FORUM | GUILD_MEDIA
            )
        };
        if !allowed {
            return Err(invalid_channel_type());
        }
        self.require(&mutable, parent, Permissions::READ_MESSAGE_HISTORY)?;
        if private && !mine && !self.can(&mutable, parent, Permissions::MANAGE_THREADS) {
            return Err(missing_permissions());
        }
        let mut threads: Vec<&Value> = mutable
            .chat
            .threads
            .values()
            .filter(|thread| snowflake(&thread["parent_id"]) == Some(parent))
            .filter(|thread| is_archived(thread))
            .filter(|thread| (thread["type"].as_u64() == Some(PRIVATE_THREAD)) == (private || mine))
            .filter(|thread| !mine || self.my_membership(thread).is_some())
            .collect();
        if mine {
            threads.sort_by_key(|thread| std::cmp::Reverse(snowflake(&thread["id"])));
            if let Some(before) = param("before") {
                let before: Snowflake = before
                    .parse()
                    .map_err(|_| Refused::form("before", "INVALID_SNOWFLAKE"))?;
                threads.retain(|thread| snowflake(&thread["id"]).is_some_and(|id| id < before));
            }
        } else {
            threads.sort_by_key(|thread| std::cmp::Reverse(archived_at(thread)));
            if let Some(before) = param("before") {
                let before: Timestamp = before
                    .parse()
                    .map_err(|_| Refused::form("before", "INVALID_FORMAT"))?;
                threads.retain(|thread| archived_at(thread).is_some_and(|at| at < before));
            }
        }
        let has_more = threads.len() > limit;
        threads.truncate(limit);
        let members: Vec<Value> = threads
            .iter()
            .filter_map(|thread| self.my_membership(thread))
            .collect();
        let threads: Vec<Value> = threads.into_iter().map(listed).collect();
        Ok(json!({"threads": threads, "members": members, "has_more": has_more}))
    }

    /// `THREAD_LIST_SYNC` of a whole guild (`guild_thread_view.erl:100-123`, scope `all`): every
    /// active thread the user can see (the gateway's store holds active threads only), and the
    /// user's memberships of them.
    pub(crate) fn thread_list_sync(&self, guild: Snowflake) -> Value {
        let mutable = self.lock();
        let visible: Vec<&Value> = mutable
            .chat
            .threads
            .values()
            .filter(|thread| snowflake(&thread["guild_id"]) == Some(guild))
            .filter(|thread| !is_archived(thread))
            .filter(|thread| {
                // A private thread: its members and the thread moderators.
                thread["type"].as_u64() != Some(PRIVATE_THREAD)
                    || self.my_membership(thread).is_some()
                    || snowflake(&thread["parent_id"]).is_some_and(|parent| {
                        self.can(&mutable, parent, Permissions::MANAGE_THREADS)
                    })
            })
            .collect();
        let members: Vec<Value> = visible
            .iter()
            .filter_map(|thread| self.my_membership(thread))
            .collect();
        let threads: Vec<Value> = visible.into_iter().map(listed).collect();
        json!({"guild_id": guild, "threads": threads, "members": members})
    }

    /// What op 14 asks of threads (`guild_unified_subscriptions.erl:140-165`): for each
    /// thread-enabled guild, `threads: true` is answered by a `THREAD_LIST_SYNC` of the whole
    /// guild, and `thread_member_lists` by a `THREAD_MEMBER_LIST_UPDATE` per thread.
    pub(crate) fn thread_subscriptions(
        &self,
        request: &fluxer_proto::gateway::LazyRequest,
    ) -> Vec<(&'static str, Value)> {
        let mut dispatches = Vec::new();
        for (guild, subscription) in &request.subscriptions {
            if !self.chat.thread_guilds.contains(guild) {
                continue;
            }
            if subscription.threads == Some(true) {
                dispatches.push(("THREAD_LIST_SYNC", self.thread_list_sync(*guild)));
            }
            if let Some(threads) = &subscription.thread_member_lists {
                for update in self.thread_member_lists(*guild, threads) {
                    dispatches.push(("THREAD_MEMBER_LIST_UPDATE", update));
                }
            }
        }
        dispatches
    }

    /// `READY.guilds[].threads` as they are now: the active threads the user joined
    /// (`guild_thread_view.erl:14-50`), each with its `member`.
    pub(crate) fn ready_threads(&self, guild: Snowflake) -> Vec<Value> {
        self.lock()
            .chat
            .threads
            .values()
            .filter(|thread| snowflake(&thread["guild_id"]) == Some(guild))
            .filter(|thread| !is_archived(thread) && self.my_membership(thread).is_some())
            .cloned()
            .collect()
    }

    /// `THREAD_MEMBER_LIST_UPDATE` for the threads op 14 named in `thread_member_lists`, the
    /// first ten (`guild_thread_subscriptions.erl:535-578`): each member with their guild member
    /// and presence. Threads the scenario does not have are skipped.
    pub(crate) fn thread_member_lists(
        &self,
        guild: Snowflake,
        threads: &[Snowflake],
    ) -> Vec<Value> {
        let mutable = self.lock();
        threads
            .iter()
            .take(THREAD_MEMBER_LISTS_MAX)
            .filter(|thread| {
                mutable
                    .chat
                    .threads
                    .get(thread)
                    .is_some_and(|value| snowflake(&value["guild_id"]) == Some(guild))
            })
            .map(|thread| {
                let members: Vec<Value> = mutable
                    .chat
                    .thread_members
                    .get(thread)
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| {
                        let user = snowflake(&entry["user_id"])?;
                        let member = self
                            .members
                            .member(guild, user)
                            .and_then(|member| serde_json::to_value(member).ok())
                            .unwrap_or(Value::Null);
                        // The signed-in user is online while connected; the scenario's
                        // other presences live in the guild member list.
                        let status = if user == self.me_id {
                            "online"
                        } else {
                            "offline"
                        };
                        Some(json!({
                            "user_id": user,
                            "join_timestamp": entry["join_timestamp"],
                            "flags": entry["flags"],
                            "member": member,
                            "presence": {
                                "user": {"id": user},
                                "status": status,
                                "mobile": false,
                                "afk": false,
                            },
                        }))
                    })
                    .collect();
                json!({"guild_id": guild, "thread_id": thread, "members": members})
            })
            .collect()
    }

    /// `FORUM_UNREADS`, the answer to op 28 (`guild_request_forum_unreads.erl`): for the first
    /// 40 distinct posts of the forum, `{missing: true}` when the user never read the post, else
    /// the messages after the acknowledged one (at most 25). Posts of other channels are left
    /// out. `None` when the frame is not readable.
    pub(crate) fn forum_unreads(&self, d: &Value) -> Option<Value> {
        let guild = snowflake(&d["guild_id"])?;
        let forum = snowflake(&d["channel_id"])?;
        let mutable = self.lock();
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for request in d["threads"].as_array()? {
            let Some(thread) = snowflake(&request["thread_id"]) else {
                continue;
            };
            if !seen.insert(thread) || seen.len() > FORUM_UNREADS_MAX_THREADS {
                continue;
            }
            let Some(post) = mutable.chat.threads.get(&thread) else {
                continue;
            };
            if snowflake(&post["parent_id"]) != Some(forum)
                || snowflake(&post["guild_id"]) != Some(guild)
            {
                continue;
            }
            let entry = match snowflake(&request["ack_message_id"]) {
                None => json!({"thread_id": thread, "missing": true}),
                Some(ack) => {
                    let count = mutable
                        .history
                        .get(&thread)
                        .map_or(0, |messages| {
                            messages.iter().filter(|(id, _)| *id > ack).count()
                        })
                        .min(FORUM_UNREAD_COUNT_CAP);
                    json!({"thread_id": thread, "count": count})
                }
            };
            entries.push(entry);
        }
        Some(json!({"guild_id": guild, "channel_id": forum, "threads": entries}))
    }

    // ---- thread administration -------------------------------------------------------------

    /// `PATCH /channels/{thread}` (`ThreadModifyService.ts`, `ChannelRequestSchemas.ts:
    /// 370-378`): name, archived, locked, invitable (private threads), auto-archive, slowmode,
    /// a post's tags and `PINNED` (one pinned post per forum). The owner may rename, close and
    /// retag; the rest needs MANAGE_THREADS. `THREAD_UPDATE` for each changed thread.
    pub(crate) fn edit_thread(&self, id: Snowflake, body: &Value) -> Result<Value> {
        let Some(changes) = body.as_object() else {
            return Err(Refused::form("body", "INVALID_FORMAT"));
        };
        let mut mutable = self.lock();
        let (_, thread) = self.thread_of(&mutable, id)?;
        let parent = snowflake(&thread["parent_id"]).ok_or_else(unknown_channel)?;
        self.require(&mutable, id, Permissions::empty())?;
        let moderator = self.can(&mutable, id, Permissions::MANAGE_THREADS);
        let owner = snowflake(&thread["owner_id"]) == Some(self.me_id);
        let mut thread = thread;
        let mut pinned_elsewhere = None;
        for (key, value) in changes {
            match key.as_str() {
                "name" => {
                    let name = value
                        .as_str()
                        .filter(|name| (1..=100).contains(&name.chars().count()))
                        .ok_or_else(|| Refused::form("name", "STRING_LENGTH_INVALID"))?;
                    thread["name"] = json!(name);
                }
                "archived" => {
                    let archived = value
                        .as_bool()
                        .ok_or_else(|| Refused::form("archived", "INVALID_FORMAT"))?;
                    if is_archived(&thread) != archived {
                        thread["thread_metadata"]["archived"] = json!(archived);
                        thread["thread_metadata"]["archive_timestamp"] = json!(now_iso());
                    }
                }
                "locked" => {
                    let locked = value
                        .as_bool()
                        .ok_or_else(|| Refused::form("locked", "INVALID_FORMAT"))?;
                    if !moderator {
                        return Err(missing_permissions());
                    }
                    thread["thread_metadata"]["locked"] = json!(locked);
                }
                "invitable" => {
                    let invitable = value
                        .as_bool()
                        .ok_or_else(|| Refused::form("invitable", "INVALID_FORMAT"))?;
                    if thread["type"].as_u64() != Some(PRIVATE_THREAD) {
                        return Err(invalid_channel_type());
                    }
                    thread["thread_metadata"]["invitable"] = json!(invitable);
                }
                "auto_archive_duration" => {
                    let minutes = value
                        .as_u64()
                        .filter(|minutes| AUTO_ARCHIVE_DURATIONS.contains(minutes))
                        .ok_or_else(|| {
                            Refused::form("auto_archive_duration", "INVALID_AUTO_ARCHIVE_DURATION")
                        })?;
                    thread["thread_metadata"]["auto_archive_duration"] = json!(minutes);
                }
                "rate_limit_per_user" => {
                    let seconds = value
                        .as_u64()
                        .filter(|seconds| *seconds <= RATE_LIMIT_MAX)
                        .ok_or_else(|| Refused::form("rate_limit_per_user", "INVALID_FORMAT"))?;
                    if !moderator {
                        return Err(missing_permissions());
                    }
                    thread["rate_limit_per_user"] = json!(seconds);
                }
                "applied_tags" => {
                    let requested = ids(value)
                        .filter(|tags| tags.len() <= MAX_APPLIED_TAGS)
                        .ok_or_else(|| Refused::form("applied_tags", "INVALID_FORMAT"))?;
                    let forum = self
                        .channel_value(&mutable, parent)
                        .ok_or_else(unknown_channel)?;
                    if !is_thread_only(forum["type"].as_u64().unwrap_or(GUILD_TEXT)) {
                        return Err(invalid_channel_type());
                    }
                    let previous = ids(&thread["applied_tags"]).unwrap_or_default();
                    let tags = Self::resolve_tags(&forum, &requested, &previous, moderator)?;
                    thread["applied_tags"] = json!(tags);
                }
                "flags" => {
                    let flags = value
                        .as_u64()
                        .ok_or_else(|| Refused::form("flags", "INVALID_FORMAT"))?;
                    let forum_kind = self.channel_kind(&mutable, parent).unwrap_or(GUILD_TEXT);
                    let current = thread["flags"].as_u64().unwrap_or(0);
                    if (flags ^ current) & !PINNED != 0 {
                        return Err(Refused::form("flags", "INVALID_FORMAT"));
                    }
                    if (flags ^ current) & PINNED != 0 {
                        if !is_thread_only(forum_kind) {
                            return Err(invalid_channel_type());
                        }
                        if !moderator {
                            return Err(missing_permissions());
                        }
                        if flags & PINNED != 0 {
                            pinned_elsewhere = Some(parent);
                        }
                    }
                    thread["flags"] = json!(flags);
                }
                _ => {}
            }
        }
        if !owner && !moderator {
            return Err(missing_permissions());
        }
        let mut updates = Vec::new();
        if let Some(forum) = pinned_elsewhere {
            for (other, value) in &mut mutable.chat.threads {
                if *other != id
                    && snowflake(&value["parent_id"]) == Some(forum)
                    && value["flags"].as_u64().unwrap_or(0) & PINNED != 0
                {
                    value["flags"] = json!(value["flags"].as_u64().unwrap_or(0) & !PINNED);
                    updates.push(listed(value));
                }
            }
        }
        mutable.chat.threads.insert(id, thread.clone());
        drop(mutable);
        let answer = listed(&thread);
        for update in updates {
            self.dispatch("THREAD_UPDATE", update);
        }
        self.dispatch("THREAD_UPDATE", answer.clone());
        Ok(answer)
    }

    /// `DELETE /channels/{thread}` (`ThreadDeletionService.ts`, `ThreadDispatch.ts:52-63`): the
    /// post's owner or MANAGE_THREADS; the thread and its messages go, `THREAD_DELETE`.
    pub(crate) fn delete_thread(&self, id: Snowflake) -> Result<()> {
        let mut mutable = self.lock();
        let (guild, thread) = self.thread_of(&mutable, id)?;
        let owner = snowflake(&thread["owner_id"]) == Some(self.me_id);
        if !owner && !self.can(&mutable, id, Permissions::MANAGE_THREADS) {
            return Err(missing_permissions());
        }
        mutable.chat.threads.remove(&id);
        mutable.chat.thread_members.remove(&id);
        mutable.history.remove(&id);
        drop(mutable);
        self.dispatch(
            "THREAD_DELETE",
            json!({
                "id": id,
                "guild_id": guild,
                "parent_id": thread["parent_id"],
                "type": thread["type"],
            }),
        );
        Ok(())
    }

    /// `GET /channels/{thread}/thread-members` (`ThreadController.ts:351`).
    pub(crate) fn thread_members(&self, id: Snowflake) -> Result<Value> {
        let mutable = self.lock();
        self.thread_of(&mutable, id)?;
        self.require(&mutable, id, Permissions::empty())?;
        Ok(json!(
            mutable
                .chat
                .thread_members
                .get(&id)
                .cloned()
                .unwrap_or_default()
        ))
    }

    /// `GET /channels/{thread}/thread-members/{user}`.
    pub(crate) fn thread_member_of(&self, id: Snowflake, user: Snowflake) -> Result<Value> {
        let mutable = self.lock();
        self.thread_of(&mutable, id)?;
        mutable
            .chat
            .thread_members
            .get(&id)
            .into_iter()
            .flatten()
            .find(|member| snowflake(&member["user_id"]) == Some(user))
            .cloned()
            .ok_or_else(unknown_thread_member)
    }

    /// `PUT|DELETE /channels/{thread}/thread-members/{user}` (`ThreadMemberService.ts`): adds a
    /// guild member (a private thread needs `invitable` or MANAGE_THREADS) or removes one
    /// (MANAGE_THREADS); `THREAD_MEMBERS_UPDATE` (`ThreadDispatch.ts:65-82`). The user's own
    /// membership goes through [`World::thread_membership`].
    pub(crate) fn thread_member_change(
        &self,
        id: Snowflake,
        user: Snowflake,
        add: bool,
    ) -> Result<()> {
        if user == self.me_id {
            return self.thread_membership(id, add);
        }
        let mut mutable = self.lock();
        let (guild, thread) = self.thread_of(&mutable, id)?;
        let moderator = self.can(&mutable, id, Permissions::MANAGE_THREADS);
        if add {
            if self.members.member(guild, user).is_none() {
                return Err(Refused::new(404, "UNKNOWN_MEMBER", "Unknown member"));
            }
            let invitable = thread["thread_metadata"]["invitable"].as_bool() != Some(false);
            if thread["type"].as_u64() == Some(PRIVATE_THREAD) && !invitable && !moderator {
                return Err(missing_permissions());
            }
        } else if !moderator {
            return Err(missing_permissions());
        }
        let members = mutable.chat.thread_members.entry(id).or_default();
        let at = members
            .iter()
            .position(|member| snowflake(&member["user_id"]) == Some(user));
        let mut d = json!({"id": id, "guild_id": guild});
        match (add, at) {
            (true, Some(_)) => return Ok(()),
            (false, None) => return Err(unknown_thread_member()),
            (true, None) => {
                let member = thread_member(id, user, &now_iso());
                members.push(member.clone());
                d["added_members"] = json!([member]);
            }
            (false, Some(at)) => {
                members.remove(at);
                d["removed_member_ids"] = json!([user]);
            }
        }
        let count = members.len();
        d["member_count"] = json!(count);
        if let Some(thread) = mutable.chat.threads.get_mut(&id) {
            thread["member_count"] = json!(count);
        }
        drop(mutable);
        self.dispatch("THREAD_MEMBERS_UPDATE", d);
        Ok(())
    }

    /// `PATCH /channels/{thread}/thread-members/@me/settings` (`ThreadMemberSettingsService.ts`,
    /// `ThreadMemberSettingsRequest`): the notification level (exactly one of the three bits),
    /// `muted` and `mute_config`; the membership back (200) and `THREAD_MEMBER_UPDATE`, or 204
    /// when nothing changed.
    pub(crate) fn thread_member_settings(
        &self,
        id: Snowflake,
        body: &Value,
    ) -> Result<Option<Value>> {
        if let Some(flags) = body.get("flags").filter(|flags| !flags.is_null()) {
            let level = flags
                .as_u64()
                .map(|flags| flags & NOTIFICATION_BITS)
                .ok_or_else(|| Refused::form("flags", "INVALID_FORMAT"))?;
            if level.count_ones() != 1 {
                return Err(Refused::form("flags", "INVALID_FORMAT"));
            }
        }
        if body.get("muted").is_some_and(|muted| !muted.is_boolean()) {
            return Err(Refused::form("muted", "INVALID_FORMAT"));
        }
        let mut mutable = self.lock();
        let (guild, mut thread) = self.thread_of(&mutable, id)?;
        let Some(mut member) = self.my_membership(&thread) else {
            return Err(unknown_thread_member());
        };
        let before = member.clone();
        if let Some(flags) = body["flags"].as_u64() {
            let kept = member["flags"].as_u64().unwrap_or(0) & !NOTIFICATION_BITS;
            member["flags"] = json!(kept | (flags & NOTIFICATION_BITS));
        }
        if let Some(muted) = body["muted"].as_bool() {
            member["muted"] = json!(muted);
        }
        if let Some(config) = body.get("mute_config") {
            member["mute_config"] = config.clone();
        }
        if member == before {
            return Ok(None);
        }
        thread["member"] = member.clone();
        mutable.chat.threads.insert(id, thread);
        if let Some(entry) = mutable
            .chat
            .thread_members
            .entry(id)
            .or_default()
            .iter_mut()
            .find(|entry| snowflake(&entry["user_id"]) == Some(self.me_id))
        {
            *entry = member.clone();
        }
        drop(mutable);
        let mut d = member.clone();
        d["guild_id"] = json!(guild);
        self.dispatch("THREAD_MEMBER_UPDATE", d);
        Ok(Some(member))
    }

    // ---- announcement channels -------------------------------------------------------------

    /// `POST /channels/{c}/messages/{m}/crosspost` (`MessageCrosspostService.ts:60-140`): an
    /// announcement channel's default message, once; the author needs SEND_MESSAGES, anyone
    /// else MANAGE_MESSAGES too. Sets `CROSSPOSTED` (`MESSAGE_UPDATE`) and delivers a copy
    /// (`IS_CROSSPOST`, by the follower webhook) to every following channel.
    pub(crate) fn crosspost(&self, channel: Snowflake, id: Snowflake) -> Result<Value> {
        let guild = self.chat_channel(channel)?;
        let mut mutable = self.lock();
        if self.channel_kind(&mutable, channel) != Some(GUILD_ANNOUNCEMENT) || guild.is_none() {
            return Err(Refused::new(
                400,
                "ANNOUNCEMENT_CHANNEL_REQUIRED",
                "An announcement channel is required",
            ));
        }
        let mine = Self::find_mut(&mut mutable, channel, id).ok_or_else(unknown_message)?["author"]
            ["id"]
            == json!(self.me_id);
        self.require(&mutable, channel, Permissions::SEND_MESSAGES)?;
        if !mine {
            self.require(&mutable, channel, Permissions::MANAGE_MESSAGES)?;
        }
        let message = Self::find_mut(&mut mutable, channel, id).ok_or_else(unknown_message)?;
        let flags = message["flags"].as_u64().unwrap_or(0);
        let snapshots = message["message_snapshots"]
            .as_array()
            .is_some_and(|snapshots| !snapshots.is_empty());
        if flags & IS_CROSSPOST != 0 || message["type"].as_u64() != Some(0) || snapshots {
            return Err(Refused::new(
                400,
                "MESSAGE_NOT_CROSSPOSTABLE",
                "This message cannot be published",
            ));
        }
        if flags & CROSSPOSTED != 0 {
            return Err(Refused::new(
                400,
                "MESSAGE_ALREADY_CROSSPOSTED",
                "This message was already published",
            ));
        }
        message["flags"] = json!(flags | CROSSPOSTED);
        let answer = message.clone();
        let update = self.event_of(guild, &answer);
        let followers: Vec<(Snowflake, Snowflake, String)> = mutable
            .chat
            .follows
            .iter()
            .filter(|follow| follow.0 == channel)
            .map(|follow| (follow.1, follow.2, follow.3.clone()))
            .collect();
        let mut copies = Vec::new();
        for (target, webhook, name) in followers {
            let author = json!({
                "id": webhook,
                "username": name,
                "discriminator": "0000",
                "global_name": null,
                "avatar": null,
                "avatar_color": null,
                "flags": 0,
                "bot": true,
            });
            let content = answer["content"].as_str().unwrap_or_default();
            let mut copy = self.new_message(&mut mutable, target, &author, 0, content);
            copy["flags"] = json!(IS_CROSSPOST);
            copy["webhook_id"] = json!(webhook);
            copy["attachments"] = answer["attachments"].clone();
            copy["embeds"] = answer["embeds"].clone();
            copy["message_reference"] =
                json!({"channel_id": channel, "guild_id": guild, "message_id": id, "type": 0});
            copies.push((self.guild_of_in(&mutable, target).flatten(), copy));
        }
        self.dispatch("MESSAGE_UPDATE", update);
        for (target_guild, copy) in copies {
            self.store_and_announce(&mut mutable, target_guild, copy);
        }
        Ok(answer)
    }

    /// `GET /channels/{c}/messages/{m}/crosspost-source` (`CrosspostSourceService.ts`): the
    /// community a crossposted copy or a follow notice came from; any other message is
    /// UNKNOWN_MESSAGE.
    pub(crate) fn crosspost_source(&self, channel: Snowflake, id: Snowflake) -> Result<Value> {
        self.chat_channel(channel)?;
        let mutable = self.lock();
        let message = mutable
            .history
            .get(&channel)
            .and_then(|messages| messages.iter().find(|(at, _)| *at == id))
            .map(|(_, message)| message.clone())
            .ok_or_else(unknown_message)?;
        let copy = message["flags"].as_u64().unwrap_or(0) & IS_CROSSPOST != 0;
        let notice = message["type"].as_u64() == Some(CHANNEL_FOLLOW_ADD);
        let source = snowflake(&message["message_reference"]["guild_id"])
            .filter(|_| copy || notice)
            .ok_or_else(unknown_message)?;
        let guild = self
            .chat
            .guilds
            .get(&source)
            .ok_or_else(|| Refused::new(404, "UNKNOWN_GUILD", "Unknown Guild"))?;
        Ok(json!({"guild": {
            "id": source,
            "name": guild["name"],
            "icon": guild["icon"],
            "banner": guild["banner"],
            "description": null,
            "features": [],
            "approximate_member_count": guild["member_count"],
            "approximate_presence_count": guild["online_count"],
            "discoverable": false,
        }}))
    }

    /// `POST /channels/{announcement}/followers` (`ChannelFollowService.ts:78-275`): a text
    /// channel (MANAGE_WEBHOOKS in its community) follows an announcement channel, once; a
    /// follower webhook named "{community} #{channel}" is made, and the `CHANNEL_FOLLOW_ADD`
    /// notice (`content` the webhook's name, a reference to the source) is sent in the target.
    pub(crate) fn follow_channel(&self, source: Snowflake, body: &Value) -> Result<Value> {
        let source_guild = self.chat_channel(source)?;
        let target = snowflake(&body["webhook_channel_id"])
            .ok_or_else(|| Refused::form("webhook_channel_id", "BASE_TYPE_REQUIRED"))?;
        let mut mutable = self.lock();
        let (Some(source_guild), Some(GUILD_ANNOUNCEMENT)) =
            (source_guild, self.channel_kind(&mutable, source))
        else {
            return Err(Refused::new(
                400,
                "ANNOUNCEMENT_CHANNEL_REQUIRED",
                "An announcement channel is required",
            ));
        };
        let target_guild = self
            .guild_of_in(&mutable, target)
            .ok_or_else(unknown_channel)?;
        let (Some(target_guild), Some(GUILD_TEXT)) =
            (target_guild, self.channel_kind(&mutable, target))
        else {
            return Err(Refused::new(
                400,
                "INVALID_FOLLOW_TARGET_CHANNEL",
                "This channel cannot follow an announcement channel",
            ));
        };
        self.require(&mutable, source, Permissions::empty())?;
        self.require(&mutable, target, Permissions::MANAGE_WEBHOOKS)?;
        if mutable
            .chat
            .follows
            .iter()
            .any(|follow| follow.0 == source && follow.1 == target)
        {
            return Err(Refused::new(
                400,
                "CHANNEL_ALREADY_FOLLOWED",
                "This channel already follows that announcement channel",
            ));
        }
        let source_name = self
            .channel_value(&mutable, source)
            .and_then(|channel| channel["name"].as_str().map(str::to_owned))
            .unwrap_or_default();
        let community = self
            .chat
            .guilds
            .get(&source_guild)
            .and_then(|guild| guild["name"].as_str())
            .unwrap_or_default();
        let name: String = format!("{community} #{source_name}")
            .chars()
            .take(80)
            .collect();
        let webhook = Self::new_id(&mut mutable);
        mutable
            .chat
            .follows
            .push((source, target, webhook, name.clone()));
        let mut notice = self.new_message(
            &mut mutable,
            target,
            &self.author.clone(),
            CHANNEL_FOLLOW_ADD,
            &name,
        );
        notice["message_reference"] = json!({
            "channel_id": source,
            "guild_id": source_guild,
            "message_id": null,
            "type": 0,
        });
        self.store_and_announce(&mut mutable, Some(target_guild), notice);
        Ok(json!({"channel_id": source, "webhook_id": webhook}))
    }

    // ---- personal notes --------------------------------------------------------------------

    /// `POST /channels/{notes}/messages/purge` (`MessageDeleteService.ts:235-270`): only the
    /// user's own personal notes (whose id is the user's); every message goes, in
    /// `MESSAGE_DELETE_BULK`s of up to 100.
    pub(crate) fn purge_notes(&self, channel: Snowflake) -> Result<Value> {
        self.chat_channel(channel)?;
        let mut mutable = self.lock();
        if self.channel_kind(&mutable, channel) != Some(DM_PERSONAL_NOTES) || channel != self.me_id
        {
            return Err(invalid_channel_type());
        }
        let removed = mutable.history.remove(&channel).unwrap_or_default();
        for (id, _) in &removed {
            mutable.chat.forget_message(*id);
        }
        drop(mutable);
        let ids: Vec<Snowflake> = removed.iter().rev().map(|(id, _)| *id).collect();
        for page in ids.chunks(100) {
            self.dispatch(
                "MESSAGE_DELETE_BULK",
                json!({"channel_id": channel, "ids": page}),
            );
        }
        Ok(json!({"deleted_count": ids.len()}))
    }
}
