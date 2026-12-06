//! [`Users`]: every user the client has been told about.

use std::collections::HashMap;

use fluxer_proto::{
    Channel, GatewayEvent, GuildReadyData, Message, Snowflake, UserPartial, UserRef,
};

use crate::event::{ApiResult, CoreEvent};
use crate::guilds::member_rows;

/// The public part of every user seen so far: the `users` of `READY`, the logged-in user, DM
/// recipients, guild members, presences, message authors and mentions, the users of
/// relationships. The newest copy wins.
///
/// A member whose user arrived as a reference (`{"id"}`, as in `READY.guilds[].members`)
/// adds nothing: the full user comes with `READY.users`, and one the client has never seen
/// stays unknown (shown as [`UNKNOWN_USER_NAME`](crate::selectors::members::UNKNOWN_USER_NAME)).
///
/// Users are never removed while the account is logged in: a member who left a guild is
/// still the author of their messages.
///
/// The worn community tag (#1530) follows the rule of avatars and display names, "the newest
/// copy wins", with the server's contract (`fixtures/guild_tags/README.md`): on every whole
/// user (members, message authors and mentions, DM recipients, relationships, profiles, a
/// presence's user that has `username`) no `tag` key means none. A presence's user with only
/// `id` says nothing and changes nothing. The user's own object (READY's `user`,
/// `USER_UPDATE`, `GET /users/@me`) and the answer of `PATCH /users/@me` keep the tag held when
/// they have no key (the server could not read tags, or the route never carries it); `null`
/// there is none. The answer of `PUT /users/@me/guild-tag` sets the own user's.
/// `GUILD_TAG_UPDATE` changes (or takes off) the tag of every user held who wears that
/// community's ([`Users::apply_tag_update`]).
#[derive(Clone, Debug, Default)]
pub struct Users {
    pub by_id: HashMap<Snowflake, UserPartial>,
}

impl Users {
    /// The user with this id, if the client has seen them.
    #[must_use]
    pub fn get(&self, user_id: Snowflake) -> Option<&UserPartial> {
        self.by_id.get(&user_id)
    }

    pub(crate) fn reduce(&mut self, event: &CoreEvent) {
        match event {
            CoreEvent::Gateway(event) => self.on_gateway(event),
            CoreEvent::Api(result) => self.on_api(result),
            _ => {}
        }
    }

    /// Forgets everything, when the account logs out.
    pub(crate) fn clear(&mut self) {
        self.by_id.clear();
    }

    fn on_gateway(&mut self, event: &GatewayEvent) {
        match event {
            GatewayEvent::Ready(ready) => {
                // The own tag as held before this READY: its other copies of the user (members,
                // recipients) must not decide it when its `user` has no key.
                let own_tag = self
                    .by_id
                    .get(&ready.user.id)
                    .and_then(|user| user.tag.clone());
                self.put_all(&ready.users);
                for channel in &ready.private_channels {
                    self.put_channel(channel);
                }
                for presence in &ready.presences {
                    self.put_presence(&presence.user);
                }
                for guild in &ready.guilds {
                    self.put_guild(guild);
                }
                // Last: the private copy of the logged-in user is the freshest one.
                let mut own = ready.user.partial();
                if own.tag.is_none() {
                    own.tag = own_tag;
                }
                self.put(&own);
            }
            GatewayEvent::GuildCreate(guild) | GatewayEvent::GuildSync(guild) => {
                self.put_guild(guild);
            }
            GatewayEvent::GuildMemberAdd { member, .. }
            | GatewayEvent::GuildMemberUpdate { member, .. } => self.put_ref(&member.user),
            GatewayEvent::GuildMemberRemove { user, .. } => self.put_ref(user),
            GatewayEvent::ChannelCreate(channel) | GatewayEvent::ChannelUpdate(channel) => {
                self.put_channel(channel);
            }
            GatewayEvent::MessageCreate(message) => self.put_message(message),
            GatewayEvent::MessageUpdate(update) => {
                if let Some(mentions) = &update.mentions {
                    self.put_all(mentions);
                }
            }
            GatewayEvent::PresenceUpdate(presence) => self.put_presence(&presence.user),
            GatewayEvent::GuildMemberListUpdate(update) => {
                // Member rows carry the full user; an online presence repeats it, an offline
                // one has none.
                for row in update.ops.iter().flat_map(member_rows) {
                    self.put_ref(&row.member.user);
                }
            }
            GatewayEvent::UserUpdate(user) => self.put_keeping_tag(&user.partial()),
            GatewayEvent::GuildTagUpdate(update) => self.apply_tag_update(update),
            GatewayEvent::ChannelRecipientAdd { user, .. } => self.put(user),
            GatewayEvent::RelationshipAdd(relationship)
            | GatewayEvent::RelationshipUpdate(relationship) => {
                if let Some(user) = &relationship.user {
                    self.put(user);
                }
            }
            GatewayEvent::VoiceStateUpdate(state) => {
                if let Some(member) = &state.member {
                    self.put_ref_if_missing(&member.user);
                }
            }
            _ => {}
        }
    }

    fn on_api(&mut self, result: &ApiResult) {
        match result {
            // The own object: without the key the tag held stays (`PATCH /users/@me` never
            // carries it).
            ApiResult::Me(user) | ApiResult::ProfileSaved(user) => {
                self.put_keeping_tag(&user.partial());
            }
            // The web app puts the profile's user into its user store (`UserProfileCommands.tsx:66-72`).
            ApiResult::Profile { profile, .. } => self.put(&profile.user),
            ApiResult::Messages { items, .. } => {
                for message in items {
                    self.put_message(message);
                }
            }
            ApiResult::Sent { message, .. } | ApiResult::Edited(message) => {
                self.put_message(message);
            }
            ApiResult::Relationships(relationships) => {
                for user in relationships.iter().filter_map(|r| r.user.as_ref()) {
                    self.put(user);
                }
            }
            ApiResult::DmOpened(channel) | ApiResult::ChannelEdited(channel) => {
                self.put_channel(channel);
            }
            _ => {}
        }
    }

    /// The newest copy: it replaces what is held, its tag included (no `tag` key: none).
    fn put(&mut self, user: &UserPartial) {
        self.by_id.insert(user.id, user.clone());
    }

    /// A copy of the own user: it replaces what is held, but without the `tag` key the tag
    /// held stays.
    fn put_keeping_tag(&mut self, user: &UserPartial) {
        let mut user = user.clone();
        if user.tag.is_none()
            && let Some(known) = self.by_id.get(&user.id)
        {
            user.tag.clone_from(&known.tag);
        }
        self.by_id.insert(user.id, user);
    }

    /// A presence's user (#1530): sent whole (with `username`), it replaces what is held, its
    /// tag included (no key: none); a reference (`{"id"}`) changes nothing.
    fn put_presence(&mut self, user: &UserRef) {
        self.put_ref(user);
    }

    /// The answer of `PUT /users/@me/guild-tag`: the own user's tag.
    pub(crate) fn set_own_tag(
        &mut self,
        me: Snowflake,
        tag: &Option<fluxer_proto::models::UserTag>,
    ) {
        if let Some(user) = self.by_id.get_mut(&me) {
            user.tag = Some(tag.clone().map(Box::new));
        }
    }

    /// `GUILD_TAG_UPDATE` (#1530): every user held who wears `update.guild_id`'s tag takes its
    /// new text and badge, or (`tag: None`) wears none.
    pub(crate) fn apply_tag_update(&mut self, update: &fluxer_proto::models::GuildTagUpdate) {
        for user in self.by_id.values_mut() {
            if let Some(Some(worn)) = &mut user.tag
                && worn.guild_id == update.guild_id
            {
                match &update.tag {
                    Some(tag) => {
                        worn.text.clone_from(&tag.text);
                        worn.badge.clone_from(&tag.badge);
                    }
                    None => user.tag = Some(None),
                }
            }
        }
    }

    /// For copies that ride along with something else and may be older than what is known.
    fn put_if_missing(&mut self, user: &UserPartial) {
        self.by_id.entry(user.id).or_insert_with(|| user.clone());
    }

    /// A member's user, when it was sent in full.
    fn put_ref(&mut self, user: &UserRef) {
        if let Some(user) = user.full() {
            self.put(user);
        }
    }

    fn put_ref_if_missing(&mut self, user: &UserRef) {
        if let Some(user) = user.full() {
            self.put_if_missing(user);
        }
    }

    fn put_all(&mut self, users: &[UserPartial]) {
        for user in users {
            self.put(user);
        }
    }

    fn put_channel(&mut self, channel: &Channel) {
        self.put_all(&channel.recipients);
    }

    fn put_guild(&mut self, guild: &GuildReadyData) {
        for member in guild
            .voice_states
            .iter()
            .filter_map(|state| state.member.as_deref())
        {
            self.put_ref_if_missing(&member.user);
        }
        for presence in &guild.presences {
            self.put_presence(&presence.user);
        }
        for member in &guild.members {
            self.put_ref(&member.user);
        }
    }

    fn put_message(&mut self, message: &Message) {
        self.put(&message.author);
        self.put_all(&message.mentions);
    }
}
