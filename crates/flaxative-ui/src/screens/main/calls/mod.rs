//! DM calls: the prompt of a call that rings for the user ([`incoming`]), shown over any
//! screen, and in a DM the header's call button and the row of who is in the call above
//! the chat ([`dm_header`]).
//!
//! What a call is, who is rung and when the ring sounds is `flaxative_core::voice::calls`;
//! this module only draws it and says what the user did.

pub mod dm_header;
pub mod incoming;

use flaxative_core::voice::camera::CameraAction;
use flaxative_core::voice::{Call, VoiceConnection, VoiceTarget};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;

use super::call;

/// What the user did about a DM call.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// "Accept" on the prompt, or joining a call that is going on: the call of this DM.
    Accept(Snowflake),
    /// "Reject" on the prompt.
    Decline(Snowflake),
    /// The header's call button in a DM without a call.
    Start(Snowflake),
    /// The header's call button while in the call, or the row's hang-up button.
    HangUp(Snowflake),
    /// Mute, deafen, soundboard or the voice settings, from the row's control bar.
    Controls(call::Message),
    /// The header's video call button while in the call: the camera on or off, without the
    /// preview (`CallButtons.tsx:128-132`).
    ToggleCamera,
    /// "Start voice call" of the confirmation "Confirm before starting calls" puts in front
    /// of a call (Settings plan Task 19): the call starts, without asking again.
    ConfirmStart(Snowflake),
    /// Cancel, Escape or the backdrop of that confirmation.
    CancelStart,
}

impl Message {
    /// The store's word for this message.
    #[must_use]
    pub fn into_action(self) -> Option<UserAction> {
        Some(match self {
            Self::Accept(channel_id) => UserAction::AcceptCall(channel_id),
            Self::Decline(channel_id) => UserAction::DeclineCall(channel_id),
            Self::Start(channel_id) | Self::ConfirmStart(channel_id) => {
                UserAction::StartCall(channel_id)
            }
            Self::CancelStart => return None,
            Self::HangUp(channel_id) => UserAction::EndCall(channel_id),
            Self::ToggleCamera => UserAction::Camera(CameraAction::Toggle),
            Self::Controls(message) => return message.into_action(),
        })
    }
}

// --- "Confirm before starting calls" (Settings plan Task 19) ------------------------------

/// `START_VOICE_CALL_DESCRIPTOR` (`i18n/utils/CommonMessageDescriptors.ts:202-203`): the
/// confirmation's title and its button.
pub const START_VOICE_CALL: &str = msg!("Start voice call");
/// `ARE_YOU_SURE_YOU_WANT_TO_START_A_2_DESCRIPTOR` (`voice/utils/CallUtils.tsx:27-28`).
pub const START_A_VOICE_CALL: &str = msg!("Start a voice call?");

/// Every call the user starts from here (the header's call button, a menu's "Start voice
/// call") that "Confirm before starting calls" holds back (`requestStartCall`,
/// `CallUtils.tsx:104-138`): while the switch is on and Shift is not held, a
/// `StartCall` among `actions` is taken out and its DM becomes `pending`, the confirmation
/// that [`start_confirm`] draws. Its "Start voice call" ([`Message::ConfirmStart`]) is
/// not held back again.
pub fn hold_back_calls(
    pending: &mut Option<Snowflake>,
    actions: &mut Vec<UserAction>,
    app: &App,
    shift: bool,
) {
    let confirm =
        flaxative_core::selectors::settings_pages::accessibility(app).confirm_before_starting_calls;
    if !confirm || shift {
        return;
    }
    actions.retain(|action| match action {
        UserAction::StartCall(channel_id) => {
            *pending = Some(*channel_id);
            false
        }
        _ => true,
    });
}

/// The confirmation of the call to `pending`'s DM (`ConfirmModal`, with the Shift tip).
#[must_use]
pub fn start_confirm(
    pending: Option<Snowflake>,
) -> Option<super::message_actions::confirm::ConfirmModel> {
    use super::message_actions::confirm::{ConfirmModel, Kind};
    pending.map(|_| ConfirmModel {
        kind: Kind::StartCall,
        message: None,
        title: t(START_VOICE_CALL).to_owned(),
        body: t(START_A_VOICE_CALL).to_owned(),
        primary: t(START_VOICE_CALL).to_owned(),
        danger: false,
        shift_tip: true,
        preview: false,
        alert: false,
        waiting: false,
    })
}

/// `base` with the confirmation of the call to `pending`'s DM over it, while there is one.
pub fn start_confirm_over<'a, M: Clone + 'a>(
    base: crate::Element<'a, M>,
    pending: Option<Snowflake>,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> crate::Element<'a, M> {
    use super::message_actions::confirm;
    let (Some(channel_id), Some(model)) = (pending, start_confirm(pending)) else {
        return crate::widgets::covered::alone(base);
    };
    confirm::over(base, &model, None, move |message| {
        wrap(match message {
            confirm::Message::Confirm => Message::ConfirmStart(channel_id),
            confirm::Message::Cancel | confirm::Message::Preview => Message::CancelStart,
        })
    })
}

/// The call of a DM, as the gateway announced it.
fn call_of(app: &App, channel_id: Snowflake) -> Option<&Call> {
    app.voice.calls.by_channel.get(&channel_id)
}

/// The voice connection is in this DM's call or on its way there, and has not failed
/// (`MediaEngine.channelId === channel.id`).
fn in_call(app: &App, channel_id: Snowflake) -> bool {
    let connection = &app.voice.connection;
    !matches!(connection, VoiceConnection::Failed { .. })
        && connection.target()
            == Some(VoiceTarget {
                guild_id: None,
                channel_id,
            })
}

/// Every avatar of the DM call row and the incoming call, with whether it plays.
#[must_use]
pub fn avatars(app: &flaxative_core::App) -> Vec<(flaxative_core::Avatar, bool)> {
    let mut avatars: Vec<(flaxative_core::Avatar, bool)> = dm_header::row_model(app)
        .map(|row| {
            row.participants
                .into_iter()
                .map(|participant| (participant.avatar, participant.speaking))
                .collect()
        })
        .unwrap_or_default();
    if let Some(incoming) = incoming::model(app) {
        avatars.push((incoming.avatar, false));
    }
    avatars
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_map_to_call_actions() {
        let channel = Snowflake(7);
        let told = |message: Message| format!("{:?}", message.into_action());
        assert_eq!(
            told(Message::Accept(channel)),
            format!("{:?}", Some(UserAction::AcceptCall(channel)))
        );
        assert_eq!(
            told(Message::HangUp(channel)),
            format!("{:?}", Some(UserAction::EndCall(channel)))
        );
        assert_eq!(
            told(Message::Controls(call::Message::ToggleSelfMute)),
            format!("{:?}", Some(UserAction::ToggleSelfMute))
        );
        assert!(
            Message::Controls(call::Message::ToggleChat)
                .into_action()
                .is_none()
        );
    }
}
