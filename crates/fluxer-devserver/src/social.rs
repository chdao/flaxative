//! What the user does about people and conversations: relationships (every verb), DM pins and
//! read-state acknowledgements, each validated and echoed as the fork's API does.
//!
//! - Relationships (`fluxer_api/src/api/user/services/UserRelationshipService.ts`,
//!   `UserRelationshipRequestService.ts`): `POST /users/@me/relationships` by tag, `POST
//!   …/{id}` (send), `PUT …/{id}` (accept, or block with `{type: 2}`), `DELETE …/{id}` (remove,
//!   ignore, cancel, unblock), `PATCH …/{id}` (friend nickname). Only the signed-in user's side
//!   is dispatched: `RELATIONSHIP_ADD` and `RELATIONSHIP_UPDATE` with the whole relationship,
//!   `RELATIONSHIP_REMOVE` with only `id` (`UserRelationshipService.ts:704-756`). Nobody else
//!   answers: a request sent stays outgoing.
//! - DM pins (`UserChannelService.ts:229-255`): `PUT|DELETE /users/@me/channels/{id}/pin`,
//!   only for a DM or group DM, `USER_PINNED_DMS_UPDATE` with the ids pinned.
//! - `POST /read-states/ack` (`ReadStateController.ts`, `ReadStateService.ts:97-140`): 1 to
//!   100 entries; the read states after the write come back, and each goes out as
//!   `MESSAGE_ACK`. A scenario with `legacy_ack = true` answers 404, as an instance without the
//!   endpoint.
//! - `POST /read-states/ack-bulk` (`ReadStateAckBulkRequest`, 204): the older route such an
//!   instance has, 1 to 100 `{channel_id, message_id}` read with no mentions left, each sent
//!   as `MESSAGE_ACK` too.

use std::collections::BTreeMap;

use fluxer_proto::Snowflake;
use serde_json::{Value, json};

use crate::chat::{Refused, now_iso, partial_user, snowflake, unknown_channel};
use crate::scenario::World;

/// `RelationshipTypes` (`C/UserConstants.ts:382`).
const FRIEND: u64 = 1;
const BLOCKED: u64 = 2;
const INCOMING_REQUEST: u64 = 3;
const OUTGOING_REQUEST: u64 = 4;
/// `ReadStateAckRequest.read_states` holds at most this many entries.
const MAX_ACKS: usize = 100;
/// Channel types a DM pin accepts.
const DM: u64 = 1;
const GROUP_DM: u64 = 3;
/// Longest friend nickname (`RelationshipNicknameUpdateRequest`, 0 to 256 characters).
const MAX_NICKNAME: usize = 256;

/// The relationship and read-state side of what changes while the server runs.
#[derive(Debug, Default)]
pub(crate) struct Social {
    /// `READY`'s `pinned_dms`, in pin order.
    pub(crate) pinned_dms: Vec<Snowflake>,
    /// Read states acknowledged since the server started, by channel (`ReadStateResponse`).
    pub(crate) read_states: BTreeMap<Snowflake, Value>,
}

impl Social {
    pub(crate) fn load(ready: &Value) -> Self {
        Self {
            pinned_dms: ready["pinned_dms"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(snowflake)
                .collect(),
            read_states: BTreeMap::new(),
        }
    }

    /// `READY`'s `read_states`, with the acknowledged ones as they are now.
    pub(crate) fn ready_read_states(&self, ready: &Value) -> Value {
        let mut states: Vec<Value> = ready["read_states"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|state| {
                snowflake(&state["id"]).is_none_or(|id| !self.read_states.contains_key(&id))
            })
            .cloned()
            .collect();
        states.extend(self.read_states.values().cloned());
        Value::Array(states)
    }
}

fn bad_request(code: &'static str, message: &str) -> Refused {
    Refused::new(400, code, message)
}

fn unknown_user() -> Refused {
    Refused::new(404, "UNKNOWN_USER", "Unknown User")
}

impl World {
    /// The relationship with `user`, if any.
    fn relationship_with(&self, user: Snowflake) -> Option<Value> {
        self.lock()
            .chat
            .relationships
            .iter()
            .find(|relationship| snowflake(&relationship["id"]) == Some(user))
            .cloned()
    }

    fn relationship_type(&self, user: Snowflake) -> Option<u64> {
        self.relationship_with(user)
            .and_then(|relationship| relationship["type"].as_u64())
    }

    /// Stores a relationship (replacing the one with the same user) and answers it as
    /// `RelationshipResponse` (`UserMappers.ts:375-394`).
    fn store_relationship(
        &self,
        user: Snowflake,
        kind: u64,
        nickname: Option<String>,
        since: Option<Value>,
    ) -> Value {
        let partial = self.users.get(&user).map(partial_user);
        let relationship = json!({
            "id": user.to_string(),
            "type": kind,
            "user": partial,
            "since": since.unwrap_or_else(|| json!(now_iso())),
            "nickname": nickname,
            "share_voice_activity": true,
            // Without an inverse resolver the server says `true`.
            "friend_shares_voice_activity": true,
        });
        let mut mutable = self.lock();
        let relationships = &mut mutable.chat.relationships;
        relationships.retain(|known| snowflake(&known["id"]) != Some(user));
        relationships.push(relationship.clone());
        relationship
    }

    /// Takes in a relationship event of the scenario's timeline (`RELATIONSHIP_ADD`,
    /// `RELATIONSHIP_UPDATE`, `RELATIONSHIP_REMOVE`) as the gateway plays it, so that the
    /// relationship routes (accepting or ignoring a scripted friend request) see what the
    /// gateway said (#948). A later session plays it again and is told so; nothing is
    /// dispatched here.
    pub(crate) fn remember_relationship(&self, t: &str, d: &Value) {
        let Some(user) = snowflake(&d["id"]) else {
            return;
        };
        let mut mutable = self.lock();
        let relationships = &mut mutable.chat.relationships;
        match t {
            "RELATIONSHIP_ADD" | "RELATIONSHIP_UPDATE" => {
                let mut relationship = d.clone();
                // An update may leave the user out; keep the one already known.
                if relationship["user"].is_null()
                    && let Some(known) = relationships
                        .iter()
                        .find(|known| snowflake(&known["id"]) == Some(user))
                {
                    relationship["user"] = known["user"].clone();
                }
                relationships.retain(|known| snowflake(&known["id"]) != Some(user));
                relationships.push(relationship);
            }
            "RELATIONSHIP_REMOVE" => {
                relationships.retain(|known| snowflake(&known["id"]) != Some(user));
            }
            _ => {}
        }
    }

    fn drop_relationship(&self, user: Snowflake) {
        self.lock()
            .chat
            .relationships
            .retain(|known| snowflake(&known["id"]) != Some(user));
        self.dispatch("RELATIONSHIP_REMOVE", json!({"id": user.to_string()}));
    }

    /// `POST /users/@me/relationships {username, discriminator}`.
    pub(crate) fn send_friend_request_by_tag(&self, body: &Value) -> Result<Value, Refused> {
        let Some(username) = body["username"].as_str() else {
            return Err(Refused::form("username", "BASE_TYPE_REQUIRED"));
        };
        // An instance with tags needs the discriminator (`InvalidDiscriminatorError`).
        let discriminator = match &body["discriminator"] {
            Value::String(text) => text.parse::<u16>().ok(),
            Value::Number(number) => number.as_u64().and_then(|n| u16::try_from(n).ok()),
            _ => None,
        }
        .filter(|discriminator| *discriminator <= 9999)
        .ok_or_else(|| bad_request("DISCRIMINATOR_REQUIRED", "Discriminator is required."))?;
        let target = self
            .users
            .iter()
            .find(|(_, user)| {
                user["username"].as_str() == Some(username)
                    && user["discriminator"]
                        .as_str()
                        .and_then(|text| text.parse::<u16>().ok())
                        == Some(discriminator)
            })
            .map(|(id, _)| *id)
            .ok_or_else(|| {
                bad_request(
                    "NO_USERS_WITH_FLUXERTAG_EXIST",
                    "No users with that FluxerTag exist.",
                )
            })?;
        if self.relationship_type(target) == Some(FRIEND) {
            return Err(bad_request(
                "ALREADY_FRIENDS",
                "You're already friends with this user.",
            ));
        }
        self.send_friend_request(target)
    }

    /// `POST /users/@me/relationships/{id}` (`sendFriendRequest`).
    pub(crate) fn send_friend_request(&self, target: Snowflake) -> Result<Value, Refused> {
        if target == self.me_id {
            return Err(bad_request(
                "CANNOT_SEND_FRIEND_REQUEST_TO_SELF",
                "You can't send a friend request to yourself.",
            ));
        }
        let Some(user) = self.users.get(&target) else {
            return Err(unknown_user());
        };
        match self.relationship_type(target) {
            // Their request is waiting: sending one accepts it.
            Some(INCOMING_REQUEST) => return self.accept_friend_request(target),
            Some(FRIEND | OUTGOING_REQUEST) => {
                return self.relationship_with(target).ok_or_else(unknown_user);
            }
            _ => {}
        }
        if user["bot"].as_bool() == Some(true) {
            return Err(bad_request(
                "FRIEND_REQUEST_BLOCKED",
                "User does not accept friend requests at this time.",
            ));
        }
        if self.relationship_type(target) == Some(BLOCKED) {
            return Err(bad_request(
                "CANNOT_SEND_FRIEND_REQUEST_TO_BLOCKED_USER",
                "Unblock them first to send a friend request.",
            ));
        }
        let relationship = self.store_relationship(target, OUTGOING_REQUEST, None, None);
        self.dispatch("RELATIONSHIP_ADD", relationship.clone());
        Ok(relationship)
    }

    /// `PUT /users/@me/relationships/{id}`: `{type: 2}` blocks, anything else accepts.
    pub(crate) fn put_relationship(
        &self,
        target: Snowflake,
        body: &Value,
    ) -> Result<Value, Refused> {
        match &body["type"] {
            Value::Null => self.accept_friend_request(target),
            kind if kind.as_u64() == Some(BLOCKED) => self.block_user(target),
            kind if kind.as_u64().is_some_and(|kind| (1..=4).contains(&kind)) => {
                self.accept_friend_request(target)
            }
            _ => Err(Refused::form("type", "INVALID_ENUM_VALUE")),
        }
    }

    /// `acceptFriendRequest`: only an incoming request; the DM with them is opened.
    fn accept_friend_request(&self, target: Snowflake) -> Result<Value, Refused> {
        if self.relationship_type(target) != Some(INCOMING_REQUEST) {
            return Err(unknown_user());
        }
        let relationship = self.store_relationship(target, FRIEND, None, None);
        self.dispatch("RELATIONSHIP_UPDATE", relationship.clone());
        // `ensureDmOpenForBothUsers`: a new DM is announced with `CHANNEL_CREATE`.
        let _ = self.open_dm(target);
        Ok(relationship)
    }

    /// `blockUser`: ends any friendship or request, then `RELATIONSHIP_ADD` with type 2.
    fn block_user(&self, target: Snowflake) -> Result<Value, Refused> {
        let Some(user) = self.users.get(&target) else {
            return Err(unknown_user());
        };
        if user["system"].as_bool() == Some(true) {
            return Err(bad_request(
                "CANNOT_BLOCK_SYSTEM_USER",
                "You cannot block a system user.",
            ));
        }
        if let Some(existing) = self
            .relationship_with(target)
            .filter(|relationship| relationship["type"].as_u64() == Some(BLOCKED))
        {
            return Ok(existing);
        }
        let relationship = self.store_relationship(target, BLOCKED, None, None);
        self.dispatch("RELATIONSHIP_ADD", relationship.clone());
        Ok(relationship)
    }

    /// `DELETE /users/@me/relationships/{id}`.
    pub(crate) fn remove_relationship(&self, target: Snowflake) -> Result<(), Refused> {
        if self.relationship_type(target).is_none() {
            return Err(unknown_user());
        }
        self.drop_relationship(target);
        Ok(())
    }

    /// `PATCH /users/@me/relationships/{id} {nickname}`: friends only.
    pub(crate) fn set_friend_nickname(
        &self,
        target: Snowflake,
        body: &Value,
    ) -> Result<Value, Refused> {
        let nickname = match &body["nickname"] {
            Value::Null => None,
            Value::String(text) if text.chars().count() <= MAX_NICKNAME => Some(text.clone()),
            _ => return Err(Refused::form("nickname", "BASE_TYPE_BAD_LENGTH")),
        };
        let existing = self
            .relationship_with(target)
            .filter(|relationship| relationship["type"].as_u64() == Some(FRIEND))
            .ok_or_else(unknown_user)?;
        let relationship =
            self.store_relationship(target, FRIEND, nickname, Some(existing["since"].clone()));
        self.dispatch("RELATIONSHIP_UPDATE", relationship.clone());
        Ok(relationship)
    }

    /// `PUT|DELETE /users/@me/channels/{id}/pin`.
    pub(crate) fn pin_dm(&self, channel: Snowflake, pinned: bool) -> Result<(), Refused> {
        let pins = {
            let mut mutable = self.lock();
            let kind = mutable
                .chat
                .private_channels
                .get(&channel)
                .and_then(|dm| dm["type"].as_u64());
            let not_a_dm = || Refused::form("channel_id", "CHANNEL_MUST_BE_DM_OR_GROUP_DM");
            match kind {
                Some(DM | GROUP_DM) => {}
                Some(_) => return Err(not_a_dm()),
                // A DM opened while the server runs.
                None => match self.guild_of_in(&mutable, channel) {
                    Some(None) => {}
                    Some(Some(_)) => return Err(not_a_dm()),
                    None => return Err(unknown_channel()),
                },
            }
            let pins = &mut mutable.social.pinned_dms;
            pins.retain(|known| *known != channel);
            if pinned {
                pins.push(channel);
            }
            pins.clone()
        };
        let ids: Vec<String> = pins.iter().map(ToString::to_string).collect();
        self.dispatch("USER_PINNED_DMS_UPDATE", json!(ids));
        Ok(())
    }

    /// `POST /read-states/ack`.
    /// `POST /read-states/ack-bulk`: the entries' ids only (a `manual` or `mention_count` is
    /// not part of this route), applied as automatic acks.
    pub(crate) fn ack_bulk(&self, body: &Value) -> Result<(), Refused> {
        let Some(entries) = body["read_states"].as_array() else {
            return Err(Refused::form("read_states", "BASE_TYPE_BAD_LENGTH"));
        };
        let ids: Vec<Value> = entries
            .iter()
            .map(|entry| json!({"channel_id": entry["channel_id"], "message_id": entry["message_id"]}))
            .collect();
        self.ack_read_states(&json!({ "read_states": ids }))
            .map(|_| ())
    }

    pub(crate) fn ack_read_states(&self, body: &Value) -> Result<Value, Refused> {
        let Some(entries) = body["read_states"]
            .as_array()
            .filter(|entries| (1..=MAX_ACKS).contains(&entries.len()))
        else {
            return Err(Refused::form("read_states", "BASE_TYPE_BAD_LENGTH"));
        };
        let mut parsed = Vec::with_capacity(entries.len());
        for entry in entries {
            let (Some(channel), Some(message)) = (
                snowflake(&entry["channel_id"]),
                snowflake(&entry["message_id"]),
            ) else {
                return Err(Refused::form("read_states", "INVALID_SNOWFLAKE"));
            };
            let mention_count = match &entry["mention_count"] {
                Value::Null => None,
                value => Some(
                    value
                        .as_u64()
                        .and_then(|count| u32::try_from(count).ok())
                        .ok_or_else(|| Refused::form("read_states", "BASE_TYPE_INVALID"))?,
                ),
            };
            let manual = match &entry["manual"] {
                Value::Null => false,
                Value::Bool(manual) => *manual,
                _ => return Err(Refused::form("read_states", "BASE_TYPE_INVALID")),
            };
            if !self.has_channel(channel) {
                return Err(unknown_channel());
            }
            parsed.push((channel, message, mention_count.unwrap_or(0), manual));
        }
        let mut answers = Vec::with_capacity(parsed.len());
        for (channel, message, mention_count, manual) in parsed {
            let state = {
                let mut mutable = self.lock();
                let version = mutable
                    .social
                    .read_states
                    .get(&channel)
                    .and_then(|state| state["version"].as_str()?.parse::<u64>().ok())
                    .unwrap_or(0)
                    + 1;
                let state = json!({
                    "id": channel.to_string(),
                    "mention_count": mention_count,
                    "last_message_id": message.to_string(),
                    "last_pin_timestamp": null,
                    "version": version.to_string(),
                });
                mutable.social.read_states.insert(channel, state.clone());
                state
            };
            self.dispatch(
                "MESSAGE_ACK",
                json!({
                    "channel_id": channel.to_string(),
                    "message_id": message.to_string(),
                    "mention_count": mention_count,
                    "manual": manual,
                    "version": state["version"],
                }),
            );
            answers.push(state);
        }
        Ok(json!({"read_states": answers}))
    }
}
