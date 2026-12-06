//! `GET /users/{id}/profile`, answered from `fixtures/rest/user_profile*.json` the way the
//! fork's `getUserProfile` builds the answer
//! (`fork:fluxer_api/src/api/user/services/UserAccountRequestService.ts:343-433`,
//! `UserAccountLookupService.ts:50-128`):
//!
//! - `guild_member` and `guild_member_profile` only when `guild_id` names a guild the user
//!   is a member of; the member is the fixtures' member of that guild, the member profile
//!   the fixture's (all `null` when the fixture has none, as `mapGuildMemberToProfileResponse`
//!   gives for a member without overrides);
//! - `mutual_friends` and `mutual_guilds` only when asked for, and never on one's own
//!   profile;
//! - `hidden_profile_badge_count` only on one's own profile.
//!
//! A user without a fixture is `404 UNKNOWN_USER`. A scenario adds profiles with
//! `[dailyuse] profiles`.
//!
//! Notes on users (`fork:fluxer_api/src/api/user/controllers/UserAccountController.ts:792-865`,
//! `UserAccountNotesService.ts`): `GET /users/@me/notes` (every note by user id),
//! `GET /users/@me/notes/{id}` (`{note}`, `404 UNKNOWN_USER` without one) and
//! `PUT /users/@me/notes/{id} {note}` (1 to 256 characters; `null` or `""` clears it), which
//! answers 204 and dispatches `USER_NOTE_UPDATE {id, note}` with `""` for a cleared note.

use std::collections::HashMap;
use std::path::Path;

use fluxer_proto::{GuildMember, Snowflake, UserProfileResponse};
use serde_json::{Value, json};

use crate::Error;
use crate::chat::Refused;
use crate::scenario::World;

/// `UserNoteUpdateRequest.note`: at most 256 characters.
const MAX_NOTE: usize = 256;

/// The profiles of the fixtures, by user.
#[derive(Debug, Default)]
pub(crate) struct Profiles {
    by_user: HashMap<Snowflake, Value>,
}

/// What a profile request asked for.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ProfileQuery {
    pub(crate) guild_id: Option<Snowflake>,
    pub(crate) with_mutual_friends: bool,
    pub(crate) with_mutual_guilds: bool,
}

impl Profiles {
    /// Whether `user` has a profile.
    pub(crate) fn has(&self, user: Snowflake) -> bool {
        self.by_user.contains_key(&user)
    }

    /// The profile of `user` as loaded (the own profile's stored changes are laid over it by
    /// `profile_edit.rs`).
    pub(crate) fn get(&self, user: Snowflake) -> Option<&Value> {
        self.by_user.get(&user)
    }

    /// Every `rest/user_profile*.json`, each checked against the model.
    pub(crate) fn load(fixtures_dir: &Path) -> Result<Self, Error> {
        let dir = fixtures_dir.join("rest");
        let by_user = HashMap::new();
        let entries = std::fs::read_dir(&dir).map_err(|source| Error::Read {
            path: dir.clone(),
            source,
        })?;
        let mut paths: Vec<_> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("user_profile") && name.ends_with(".json"))
            })
            .collect();
        paths.sort();
        let mut profiles = Self { by_user };
        for path in paths {
            profiles.add(&path)?;
        }
        Ok(profiles)
    }

    /// Adds the profile of one file, checked against the model; it replaces any earlier one
    /// of the same user.
    pub(crate) fn add(&mut self, path: &Path) -> Result<(), Error> {
        let text = std::fs::read_to_string(path).map_err(|source| Error::Read {
            path: path.to_owned(),
            source,
        })?;
        let value: Value = serde_json::from_str(&text).map_err(|source| Error::Json {
            path: path.to_owned(),
            source,
        })?;
        let profile: UserProfileResponse =
            serde_json::from_value(value.clone()).map_err(|error| Error::Fixture {
                path: path.to_owned(),
                reason: error.to_string(),
            })?;
        self.by_user.insert(profile.user.id, value);
        Ok(())
    }

    /// The answer for `user` as seen by `me`; `member` is the user's member of
    /// `query.guild_id`, if they are in it. `None` for a user without a profile.
    pub(crate) fn answer(
        &self,
        user: Snowflake,
        me: Snowflake,
        query: ProfileQuery,
        member: Option<&GuildMember>,
    ) -> Option<Value> {
        let mut profile = self.by_user.get(&user)?.clone();
        let object = profile.as_object_mut()?;
        let fixture_member_profile = object.remove("guild_member_profile");
        object.remove("guild_member");
        if let (Some(_), Some(member)) = (query.guild_id, member) {
            object.insert(
                "guild_member".to_owned(),
                serde_json::to_value(member).unwrap_or(Value::Null),
            );
            object.insert(
                "guild_member_profile".to_owned(),
                fixture_member_profile.unwrap_or_else(
                    || json!({"bio": null, "pronouns": null, "banner": null, "accent_color": null}),
                ),
            );
        }
        let own = user == me;
        for (key, asked) in [
            ("mutual_friends", query.with_mutual_friends),
            ("mutual_guilds", query.with_mutual_guilds),
        ] {
            if own || !asked {
                object.remove(key);
            } else {
                object.entry(key).or_insert_with(|| json!([]));
            }
        }
        if !own {
            object.remove("hidden_profile_badge_count");
        }
        Some(profile)
    }
}

fn unknown_user() -> Refused {
    Refused::new(404, "UNKNOWN_USER", "Unknown User")
}

impl World {
    /// `GET /users/@me/notes`.
    pub(crate) fn notes(&self) -> Value {
        json!(self.lock().notes)
    }

    /// `GET /users/@me/notes/{id}`.
    pub(crate) fn note(&self, user: Snowflake) -> Result<Value, Refused> {
        self.lock()
            .notes
            .get(&user)
            .map(|note| json!({"note": note}))
            .ok_or_else(unknown_user)
    }

    /// `PUT /users/@me/notes/{id}`.
    pub(crate) fn put_note(&self, user: Snowflake, body: &Value) -> Result<(), Refused> {
        let note = match &body["note"] {
            Value::Null => None,
            Value::String(text) if text.is_empty() => None,
            Value::String(text) if text.chars().count() <= MAX_NOTE => Some(text.clone()),
            _ => return Err(Refused::form("note", "BASE_TYPE_BAD_LENGTH")),
        };
        // `findUniqueAssert`: the user must exist.
        if !self.users.contains_key(&user) && !self.profiles_has(user) {
            return Err(unknown_user());
        }
        {
            let mut mutable = self.lock();
            match &note {
                Some(text) => {
                    mutable.notes.insert(user, text.clone());
                }
                None => {
                    mutable.notes.remove(&user);
                }
            }
        }
        self.dispatch(
            "USER_NOTE_UPDATE",
            json!({"id": user.to_string(), "note": note.unwrap_or_default()}),
        );
        Ok(())
    }
}
