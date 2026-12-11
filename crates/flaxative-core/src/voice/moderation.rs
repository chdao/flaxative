//! Voice moderation from the participant menu: community mute and deafen, disconnecting a
//! participant and moving them to another voice channel. Each is one member update
//! ([`ApiRequest::UpdateMemberVoice`]) with only its voice fields, as the original's
//! `GuildMemberCommands.update(guildId, userId, {mute | deaf | channel_id, connection_id})`
//! (`fork:fluxer_app/src/features/ui/action_menu/items/VoiceParticipantMenuData.tsx`,
//! `MoveToChannelSubmenu.tsx`).
//!
//! The store does not change anything itself: the server answers with a
//! `VOICE_STATE_UPDATE` (and a member update), which the voice states take in as usual. The
//! permissions are the server's to check; the menu only offers what the user may do. A
//! refused update shows the original's failure modal
//! (`fork:fluxer_app/src/features/app/components/alerts/VoiceMemberModerationFailedModal.tsx:13-62`)
//! until [`UserAction::DismissModerationFailure`].

use std::collections::VecDeque;

use flaxative_i18n::{msg, t};
use fluxer_proto::{ChannelType, Snowflake};

use crate::App;
use crate::channels::Channels;
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::event::{CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::ids::EffectId;

use super::Voice;

/// The voice fields of a member update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberVoiceChange {
    /// `{"mute": …}`: community mute.
    Mute(bool),
    /// `{"deaf": …}`: community deafen.
    Deaf(bool),
    /// `{"channel_id": …, "connection_id": …}`: move the connection to `channel_id`, or
    /// disconnect it with `None`. Without a connection id the field is left out and the
    /// server applies the change to the member.
    Channel {
        channel_id: Option<Snowflake>,
        connection_id: Option<String>,
    },
}

impl MemberVoiceChange {
    /// The label of the menu item that asked for the change, which titles its failure modal
    /// when the server's code is none the modal knows (`VoiceParticipantMenuData.tsx:1199,1221,1244`,
    /// `MoveToChannelSubmenu.tsx:29,94`). Disconnecting one device is titled "Disconnect"
    /// too, as the original does.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Mute(_) => msg!("Community mute"),
            Self::Deaf(_) => msg!("Community deafen"),
            Self::Channel {
                channel_id: None, ..
            } => msg!("Disconnect"),
            Self::Channel {
                channel_id: Some(_),
                ..
            } => msg!("Move to…"),
        }
    }
}

/// Why the server refused a member update, as the failure modal tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MemberModerationFailure {
    /// `MISSING_PERMISSIONS`.
    MissingPermissions,
    /// `USER_NOT_IN_VOICE`: the member left the call meanwhile.
    UserNotInVoice,
    /// `UNKNOWN_MEMBER`: the member left the community.
    UnknownMember,
    /// Anything else, a network failure included.
    Other,
}

/// What the original's body says when the code is none of the known ones
/// (`CommonErrorModalDescriptors.ts:5-8`).
pub const MODERATION_FAILURE_GENERIC_BODY: &str =
    msg!("Something went wrong. Please try again in a moment.");

impl MemberModerationFailure {
    /// The failure a refused request reports, by the API's error code.
    #[must_use]
    pub fn from_error(error: &CoreError) -> Self {
        match error {
            CoreError::Http {
                code: Some(code), ..
            } => match code.as_str() {
                "MISSING_PERMISSIONS" => Self::MissingPermissions,
                "USER_NOT_IN_VOICE" => Self::UserNotInVoice,
                "UNKNOWN_MEMBER" => Self::UnknownMember,
                _ => Self::Other,
            },
            _ => Self::Other,
        }
    }

    /// The modal's title and body; [`Self::Other`] is titled with the action's label.
    #[must_use]
    pub const fn strings(self, change: &MemberVoiceChange) -> (&'static str, &'static str) {
        match self {
            Self::MissingPermissions => (
                msg!("You can't do that"),
                msg!("You don't have permission to do this to this member."),
            ),
            Self::UserNotInVoice => (
                msg!("They left the call"),
                msg!("This member isn't connected to voice anymore."),
            ),
            Self::UnknownMember => (
                msg!("Member not found"),
                msg!("This member is no longer in the community. Refresh and try again."),
            ),
            Self::Other => (change.label(), MODERATION_FAILURE_GENERIC_BODY),
        }
    }
}

/// The failure modal of a refused member update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModerationFailureModal {
    pub kind: MemberModerationFailure,
    pub title: &'static str,
    pub body: &'static str,
}

/// How many member updates are remembered while their answer is out. The success answer
/// names no request, so the oldest are forgotten past this.
const PENDING_MAX: usize = 32;

/// The member updates in flight and the failure shown.
#[derive(Clone, Debug, Default)]
pub(crate) struct Moderation {
    pending: VecDeque<(EffectId, MemberVoiceChange)>,
    failure: Option<ModerationFailureModal>,
}

/// The failure modal of the last refused member update, until
/// [`UserAction::DismissModerationFailure`].
#[must_use]
pub fn moderation_failure(app: &App) -> Option<ModerationFailureModal> {
    // Kept in source text; translated here, where it is shown.
    app.voice
        .moderation
        .failure
        .map(|failure| ModerationFailureModal {
            title: t(failure.title),
            body: t(failure.body),
            ..failure
        })
}

impl Voice {
    /// Sends the member updates the moderation actions ask for and shows the modal of a
    /// refused one. Called only while an account is logged in.
    pub(crate) fn reduce_moderation(
        &mut self,
        event: &CoreEvent,
        guilds: &Guilds,
        channels: &Channels,
        effects: &mut Effects<'_>,
    ) {
        let action = match event {
            CoreEvent::User(action) => action,
            CoreEvent::EffectFailed { id, error } => {
                let moderation = &mut self.moderation;
                if let Some(index) = moderation.pending.iter().position(|(sent, _)| sent == id)
                    && let Some((_, change)) = moderation.pending.remove(index)
                {
                    let kind = MemberModerationFailure::from_error(error);
                    let (title, body) = kind.strings(&change);
                    moderation.failure = Some(ModerationFailureModal { kind, title, body });
                }
                return;
            }
            _ => return,
        };
        if matches!(action, UserAction::DismissModerationFailure) {
            self.moderation.failure = None;
            return;
        }
        let (guild_id, user_id, change) = match action {
            UserAction::ServerMute {
                guild_id,
                user_id,
                muted,
            } => (*guild_id, *user_id, MemberVoiceChange::Mute(*muted)),
            UserAction::ServerDeafen {
                guild_id,
                user_id,
                deafened,
            } => (*guild_id, *user_id, MemberVoiceChange::Deaf(*deafened)),
            UserAction::DisconnectUser {
                guild_id,
                user_id,
                connection_id,
            } => (
                *guild_id,
                *user_id,
                MemberVoiceChange::Channel {
                    channel_id: None,
                    connection_id: connection_id.clone(),
                },
            ),
            UserAction::MoveUser {
                guild_id,
                user_id,
                connection_id,
                channel_id,
            } => {
                let voice_channel_of_guild =
                    channels.by_id.get(channel_id).is_some_and(|channel| {
                        channel.guild_id == Some(*guild_id)
                            && channel.r#type == ChannelType::GuildVoice
                    });
                if !voice_channel_of_guild {
                    tracing::debug!(
                        "not moving a member to a channel that is no voice channel of its guild"
                    );
                    return;
                }
                (
                    *guild_id,
                    *user_id,
                    MemberVoiceChange::Channel {
                        channel_id: Some(*channel_id),
                        connection_id: connection_id.clone(),
                    },
                )
            }
            _ => return,
        };
        if !guilds.by_id.contains_key(&guild_id) {
            tracing::debug!("not moderating a member of a guild the client does not know");
            return;
        }
        let id = effects.api(ApiRequest::UpdateMemberVoice {
            guild_id,
            user_id,
            change: change.clone(),
        });
        let pending = &mut self.moderation.pending;
        if pending.len() == PENDING_MAX {
            pending.pop_front();
        }
        pending.push_back((id, change));
    }
}
