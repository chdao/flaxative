//! [`VoiceStates`]: every voice state the client has been told about.
//!
//! A port of the fork's `VoiceGatewayStateMachine.ts`. A state is one connection (one device
//! of one user) in one channel; the store keeps it under its connection id and indexes it by
//! channel and by user. A state without a channel is a connection that left and is not kept.

use std::collections::{BTreeSet, HashMap};

use fluxer_proto::Snowflake;
use fluxer_proto::gateway::VoiceState;

/// Every known voice state, one per connection, in guild voice channels and in DM calls.
///
/// States are stored as the server sent them, whether or not the client knows their user,
/// channel or guild: a state is only ever listed under the channel it names, so one the
/// client cannot place shows up nowhere.
#[derive(Clone, Debug, Default)]
pub struct VoiceStates {
    by_connection: HashMap<String, VoiceState>,
    /// Connection ids per channel. Channel ids are unique across guilds and DMs.
    by_channel: HashMap<Snowflake, BTreeSet<String>>,
    /// Connection ids per user, over all guilds and calls.
    by_user: HashMap<Snowflake, BTreeSet<String>>,
}

impl VoiceStates {
    /// Applies a `VOICE_STATE_UPDATE`: the connection joins, moves, changes in place or,
    /// when the state has no channel, leaves. A state without a connection id is ignored.
    ///
    /// When the same gateway session of the user is already in that channel under another
    /// connection id, that older connection is dropped: its leave was lost.
    pub fn apply(&mut self, state: &VoiceState) {
        self.apply_keeping(state, None);
    }

    /// [`apply`](Self::apply), never dropping the connection `own` (this client's own,
    /// [`VoiceConnection::connection_id`](super::VoiceConnection::connection_id)) as the
    /// stale one of its session (#1543). That connection is the one the client is in: the
    /// server ends it with a state without a channel, never by sending another connection of
    /// the session. A state of an older connection that arrives after it (the gateway
    /// restores a connection that was left less than a minute ago when LiveKit confirms it
    /// late; a snapshot lists both) would otherwise take the user's own row out of the
    /// channel, and when that older connection then leaves, nothing brings the row back.
    pub fn apply_keeping(&mut self, state: &VoiceState, own: Option<&str>) {
        if state.connection_id.is_empty() {
            tracing::debug!(user = %state.user_id, "ignoring a voice state without connection id");
            return;
        }
        self.remove_connection(&state.connection_id);
        let Some(channel_id) = state.channel_id else {
            return;
        };
        if let Some(session_id) = &state.session_id {
            let stale: Vec<String> = self
                .of_user(state.user_id)
                .filter(|other| {
                    other.guild_id == state.guild_id
                        && other.channel_id == Some(channel_id)
                        && other.session_id.as_ref() == Some(session_id)
                        && Some(other.connection_id.as_str()) != own
                })
                .map(|other| other.connection_id.clone())
                .collect();
            for connection_id in stale {
                tracing::debug!(
                    dropped = %connection_id,
                    by = %state.connection_id,
                    channel = %channel_id,
                    "voice: dropping a stale connection of the same gateway session"
                );
                self.remove_connection(&connection_id);
            }
        }
        self.by_channel
            .entry(channel_id)
            .or_default()
            .insert(state.connection_id.clone());
        self.by_user
            .entry(state.user_id)
            .or_default()
            .insert(state.connection_id.clone());
        self.by_connection
            .insert(state.connection_id.clone(), state.clone());
    }

    /// The connections in a channel, ordered by connection id.
    pub fn in_channel(&self, channel_id: Snowflake) -> impl Iterator<Item = &VoiceState> {
        self.indexed(self.by_channel.get(&channel_id))
    }

    /// The connections of a user, in every guild and call, ordered by connection id.
    pub fn of_user(&self, user_id: Snowflake) -> impl Iterator<Item = &VoiceState> {
        self.indexed(self.by_user.get(&user_id))
    }

    /// The state of one connection.
    #[must_use]
    pub fn by_connection(&self, connection_id: &str) -> Option<&VoiceState> {
        self.by_connection.get(connection_id)
    }

    /// Drops every state of a guild. States of DM calls have no guild and stay.
    pub fn remove_guild(&mut self, guild_id: Snowflake) {
        let connections: Vec<String> = self
            .by_connection
            .values()
            .filter(|state| state.guild_id == Some(guild_id))
            .map(|state| state.connection_id.clone())
            .collect();
        for connection_id in connections {
            self.remove_connection(&connection_id);
        }
    }

    /// Replaces the states of a guild with the `voice_states` of its `READY` entry or
    /// `GUILD_CREATE`. The guild that lists a state is its guild, whatever the state says.
    pub fn replace_guild(&mut self, guild_id: Snowflake, states: &[VoiceState]) {
        self.replace_guild_keeping(guild_id, states, None);
    }

    /// [`replace_guild`](Self::replace_guild), never dropping the connection `own` as a
    /// stale one ([`apply_keeping`](Self::apply_keeping)): which of two connections of one
    /// session a snapshot lists last is chance.
    pub fn replace_guild_keeping(
        &mut self,
        guild_id: Snowflake,
        states: &[VoiceState],
        own: Option<&str>,
    ) {
        self.remove_guild(guild_id);
        for state in states {
            if state.guild_id == Some(guild_id) {
                self.apply_keeping(state, own);
            } else {
                let mut state = state.clone();
                state.guild_id = Some(guild_id);
                self.apply_keeping(&state, own);
            }
        }
    }

    /// Every state, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = &VoiceState> {
        self.by_connection.values()
    }

    /// The number of connections.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_connection.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_connection.is_empty()
    }

    /// Forgets everything.
    pub fn clear(&mut self) {
        self.by_connection.clear();
        self.by_channel.clear();
        self.by_user.clear();
    }

    fn indexed<'a>(
        &'a self,
        connections: Option<&'a BTreeSet<String>>,
    ) -> impl Iterator<Item = &'a VoiceState> {
        connections
            .into_iter()
            .flatten()
            .filter_map(|connection_id| self.by_connection.get(connection_id))
    }

    pub(crate) fn remove_connection(&mut self, connection_id: &str) {
        let Some(state) = self.by_connection.remove(connection_id) else {
            return;
        };
        if let Some(channel_id) = state.channel_id {
            unindex(&mut self.by_channel, channel_id, connection_id);
        }
        unindex(&mut self.by_user, state.user_id, connection_id);
    }
}

/// Removes a connection from an index, and the key with its last connection.
fn unindex(index: &mut HashMap<Snowflake, BTreeSet<String>>, key: Snowflake, connection_id: &str) {
    if let Some(connections) = index.get_mut(&key) {
        connections.remove(connection_id);
        if connections.is_empty() {
            index.remove(&key);
        }
    }
}
