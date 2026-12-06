//! The move to the server's AFK channel (#1554), as the original's `startAfkTracking`,
//! `shouldMoveToAfkOnTick` and `moveToAfkChannel` (`MediaEngineFacade.ts`,
//! `VoiceAfkTracking.ts`).
//!
//! The server does not move idle members: each client moves itself. Every
//! [`AFK_CHECK_INTERVAL`] while its connection is in a guild voice channel, the call's
//! account moves the call to the guild's `afk_channel_id` when:
//!
//! - the guild has an AFK channel and the call is not in it,
//! - the guild's own `afk_timeout` (not the user's) is above `0`,
//! - the user's voice is not being sent right now,
//! - the user has been inactive ([`PresenceState::inactive_for`](crate::presence::PresenceState):
//!   no input, and no voice sent in the call, #1008) for at least `afk_timeout` seconds.
//!
//! The move is the one a click on the channel makes (an op 4 with the connection id); the
//! server decides with the AFK channel's permissions, and a refused move leaves the call
//! where it was, as any move.
//!
//! Deviation: the original tries again every check while the move keeps being refused. Here
//! one attempt is made per stretch of inactivity: the next one waits until the user has been
//! active again.

use std::time::Duration;

use fluxer_proto::Snowflake;

use crate::effect::Effects;
use crate::event::CoreEvent;
use crate::guilds::Guilds;
use crate::ids::TimerId;
use crate::machine::MachineVoice;
use crate::voice::{Voice, VoiceConnection, VoiceTarget};

/// How often the AFK move is considered (`AFK_CHECK_INTERVAL_MS`).
pub const AFK_CHECK_INTERVAL: Duration = Duration::from_secs(10);

/// The check's bookkeeping.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AfkCheck {
    /// The pending check, while the connection is in a guild voice channel.
    timer: Option<TimerId>,
    /// A move was sent in this stretch of inactivity: no other until the user is active.
    tried: bool,
}

/// What a check reads besides the connection.
pub(crate) struct AfkInput<'a> {
    pub guilds: &'a Guilds,
    /// How long the user has been inactive.
    pub inactive: Duration,
    /// The user's voice is being sent right now.
    pub transmitting: bool,
}

/// Whether a check moves a call in `channel_id` (`shouldMoveToAfkOnTick`).
#[must_use]
pub fn should_move(
    channel_id: Snowflake,
    afk_channel_id: Option<Snowflake>,
    afk_timeout_seconds: u32,
    transmitting: bool,
    inactive: Duration,
) -> bool {
    if transmitting {
        return false;
    }
    let Some(afk_channel_id) = afk_channel_id else {
        return false;
    };
    channel_id != afk_channel_id
        && afk_timeout_seconds > 0
        && inactive >= Duration::from_secs(u64::from(afk_timeout_seconds))
}

impl Voice {
    /// Keeps the check running while the connection is in a guild voice channel, and moves
    /// the call when its timer finds the user inactive long enough.
    pub(crate) fn reduce_afk(
        &mut self,
        machine: &MachineVoice,
        event: &CoreEvent,
        input: &AfkInput<'_>,
        effects: &mut Effects<'_>,
    ) {
        let in_guild = match &self.connection {
            VoiceConnection::Connected { target, .. } => target
                .guild_id
                .map(|guild_id| (guild_id, target.channel_id)),
            _ => None,
        };
        if let CoreEvent::Timer(id) = event
            && self.afk.timer == Some(*id)
        {
            self.afk.timer = None;
            if let Some((guild_id, channel_id)) = in_guild {
                self.check_afk(machine, guild_id, channel_id, input, effects);
            }
        }
        match &self.connection {
            VoiceConnection::Connected {
                target: VoiceTarget {
                    guild_id: Some(_), ..
                },
                ..
            } => {
                if self.afk.timer.is_none() {
                    self.afk.timer = Some(effects.schedule(AFK_CHECK_INTERVAL));
                }
            }
            // On the way to another channel: the check waits for the move to end, and a
            // refused one leaves `tried` set.
            VoiceConnection::AwaitingServer {
                moving: Some(_), ..
            }
            | VoiceConnection::Connecting { .. }
            | VoiceConnection::Reconnecting { .. } => self.afk.timer = None,
            _ => self.afk = AfkCheck::default(),
        }
    }

    fn check_afk(
        &mut self,
        machine: &MachineVoice,
        guild_id: Snowflake,
        channel_id: Snowflake,
        input: &AfkInput<'_>,
        effects: &mut Effects<'_>,
    ) {
        let Some(guild) = input
            .guilds
            .by_id
            .get(&guild_id)
            .map(|record| &record.guild)
        else {
            return;
        };
        let timeout = guild.afk_timeout;
        if Duration::from_secs(u64::from(timeout)) > input.inactive || input.transmitting {
            // Active again: the next stretch of inactivity may move once more.
            self.afk.tried = false;
        }
        if self.afk.tried
            || !should_move(
                channel_id,
                guild.afk_channel_id,
                timeout,
                input.transmitting,
                input.inactive,
            )
        {
            return;
        }
        let Some(afk_channel_id) = guild.afk_channel_id else {
            return;
        };
        self.afk.tried = true;
        tracing::info!(
            "voice: moved to the AFK channel after {} s idle",
            input.inactive.as_secs()
        );
        self.join(
            machine,
            VoiceTarget {
                guild_id: Some(guild_id),
                channel_id: afk_channel_id,
            },
            effects,
        );
    }
}
