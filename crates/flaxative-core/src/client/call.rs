//! One call for the whole client (multi-instance spec §8, plan Task 25).
//!
//! [`machine.voice.owner`](crate::machine::MachineVoice::owner) is the account whose
//! connection is in a call ([`MachineRequest::CallJoined`](crate::MachineRequest::CallJoined)
//! and `CallLeft`). At most one account is in voice at a time, in a call or on its way into
//! one ([`Voice::in_voice`](crate::voice::Voice::in_voice)):
//!
//! - Joining, answering or starting a call on another account leaves the call: once the
//!   account's own reducers have put it on its way into a call (a click on a channel that is
//!   not full, an answer, the server letting a started call ring, a retry of a failed join,
//!   watching a stream elsewhere), the client sends `LeaveVoice` to the account in voice (its
//!   op 4 with no channel), whose effects go before the joining account's. The leaving
//!   account's disconnect chime becomes the move chime (none while deafened) and the joining
//!   room plays no self-join chime: the feedback of a move between channels. No confirmation
//!   is asked. An action that does not join (a full channel, a call that may not ring, a
//!   stream that cannot be watched) leaves the call alone.
//! - Anything else that puts a second account in voice makes the other account leave.
//! - The rejoin after a restart never ends a call: an intent whose account's live `READY`
//!   comes while another account is in voice is forgotten, as on a client of one account
//!   when the user joined by hand first.
//! - The voice engine's machine events (mute, deafen, devices, push-to-talk, the voice
//!   settings, the microphone test, audio, capture, camera, the updater) run through the
//!   account in voice ([`Client::voice_host`]): until #1345 the engine's state lives in that
//!   account's `Voice`, and only its connection has an op 4 to send. The end of a sound
//!   preview goes to the account shown, whose settings page played it.
//! - A restart of the app's own asked through another account (the tray's "Restart") writes
//!   the rejoin intent of the account in voice.

use std::sync::Arc;

use crate::client::{AccountKey, Client};
use crate::effect::Effect;
use fluxer_proto::GatewayEvent;

use crate::event::{CoreEvent, UserAction};
use crate::persist::PersistOp;
use crate::shell::{ShellAction, ShellEvent, ShortcutEvent};
use crate::voice::soundboard::PREVIEW_CLIP_TAG;
use crate::voice::{AudioCommand, AudioEvent, Chime};

/// Effects as [`Client::apply`] returns them.
type Out = Vec<(Option<AccountKey>, Effect)>;

impl Client {
    /// The account in voice: the call's owner, else the account whose connection is on its
    /// way into a call; `None` when no account is in voice. The account being added counts.
    #[must_use]
    pub fn voice_account(&self) -> Option<AccountKey> {
        if let Some(owner) = self.machine.voice.owner
            && self.account(owner).is_some()
        {
            return Some(owner);
        }
        self.accounts
            .iter()
            .chain(self.adding.as_ref())
            .find(|account| account.app.voice.in_voice())
            .map(|account| account.key)
    }

    /// The account in voice other than `key`, if any.
    fn in_voice_elsewhere(&self, key: AccountKey) -> Option<AccountKey> {
        self.accounts
            .iter()
            .chain(self.adding.as_ref())
            .find(|account| account.key != key && account.app.voice.in_voice())
            .map(|account| account.key)
    }

    /// The account a machine `event` runs through: the account in voice for the voice
    /// engine's events, else `host` (the one it came through).
    pub(super) fn voice_host(&self, event: &CoreEvent, host: AccountKey) -> AccountKey {
        if !engine_event(event) {
            return host;
        }
        self.voice_account().unwrap_or(host)
    }

    /// After an event of the account `key`, from `out[from]` on: when it put the account in
    /// voice while another account is, that account leaves, its effects (its op 4 with no
    /// channel first) put before the joining account's. A join (`was_in_voice` false) gets a
    /// move's feedback: the leaving room's move chime and no self-join chime. Only an event
    /// that really joins does this: a full channel, a call the server will not let ring, a
    /// retry with nothing failed or a stream that cannot be watched leave the call alone.
    /// Never two calls.
    pub(super) fn one_call(
        &mut self,
        key: AccountKey,
        was_in_voice: bool,
        from: usize,
        out: &mut Out,
    ) {
        if !self.is_in_voice(key) {
            return;
        }
        let mut left = Vec::new();
        let mut moved = false;
        while let Some(other) = self.in_voice_elsewhere(key) {
            if was_in_voice {
                tracing::warn!(account = %key, other = %other, "two accounts in voice; the other one leaves");
            } else {
                tracing::info!(account = %key, from = %other, "joining voice: the call on the other account is left");
            }
            moved |= self.leave_voice(other, &mut left);
            if self.in_voice_elsewhere(key) == Some(other) {
                // `LeaveVoice` always ends a connection; never loop even so.
                tracing::warn!(account = %key, other = %other, "the other account is still in voice");
                break;
            }
        }
        if left.is_empty() {
            return;
        }
        let from = from.min(out.len());
        out.splice(from..from, left);
        if moved
            && !was_in_voice
            && let Some(account) = self
                .accounts
                .iter_mut()
                .chain(self.adding.as_mut())
                .find(|account| account.key == key)
        {
            Arc::make_mut(&mut account.app).voice.arrive_by_move();
        }
    }

    /// Whether the account `key`'s connection is in a call or on its way into one.
    pub(super) fn is_in_voice(&self, key: AccountKey) -> bool {
        self.account(key)
            .is_some_and(|account| account.app.voice.in_voice())
    }

    /// Before the account `key`'s live `READY`: when the stored rejoin intent is its own and
    /// another account is in voice, the intent is forgotten, as a client of one account
    /// forgets it when the user is in voice already (joined by hand before the `READY`): the
    /// rejoin never ends the call the user is in.
    pub(super) fn keep_call_over_rejoin(
        &mut self,
        key: AccountKey,
        event: &CoreEvent,
        out: &mut Out,
    ) {
        if !matches!(event, CoreEvent::Gateway(GatewayEvent::Ready(_))) {
            return;
        }
        let Some(elsewhere) = self.in_voice_elsewhere(key) else {
            return;
        };
        // Whose an intent without a key is: the first account in rail order.
        let first = self.machine.accounts.first().map_or(key, |brief| brief.key);
        let whose = self
            .machine
            .settings
            .as_ref()
            .and_then(|settings| settings.rejoin_voice.as_ref())
            .map(|intent| intent.account.unwrap_or(first));
        if whose != Some(key) {
            return;
        }
        tracing::info!(account = %key, %elsewhere, "voice not joined after the restart: the user is in voice on another account");
        let mut effects = Vec::new();
        crate::rejoin::forget(
            Arc::make_mut(&mut self.machine).settings.as_mut(),
            "the user is in voice on another account",
            &mut effects,
        );
        out.extend(effects.into_iter().map(|effect| (None, effect)));
        self.share_machine(None, out);
    }

    /// Sends `LeaveVoice` to the account `key`; its disconnect chime becomes the move chime,
    /// or nothing while deafened. Returns whether it left a room (the chime was replaced).
    fn leave_voice(&mut self, key: AccountKey, out: &mut Out) -> bool {
        let deaf = self
            .account(key)
            .is_some_and(|account| account.app.voice.effective_deaf(&account.app.machine.voice));
        let mut left = Vec::new();
        self.deliver(key, CoreEvent::User(UserAction::LeaveVoice), &mut left);
        let disconnect = left.iter().position(|(_, effect)| {
            matches!(
                effect,
                Effect::Audio(AudioCommand::PlayChime(Chime::VoiceDisconnect))
            )
        });
        if let Some(at) = disconnect {
            if deaf {
                left.remove(at);
            } else {
                left[at].1 = Effect::Audio(AudioCommand::PlayChime(Chime::UserMove));
            }
        }
        out.extend(left);
        disconnect.is_some()
    }

    /// After the account `key`'s effects from `from` on: a restart of the app's own among
    /// them while another account is in voice writes that account's rejoin intent, saved
    /// just before the restart (the account `key` had no call to remember).
    pub(super) fn remember_call(&mut self, key: AccountKey, from: usize, out: &mut Out) {
        let Some(at) = out
            .iter()
            .skip(from)
            .position(|(_, effect)| crate::rejoin::restarts(effect))
            .map(|at| at + from)
        else {
            return;
        };
        let Some(owner) = self.voice_account().filter(|owner| *owner != key) else {
            return;
        };
        let Some(intent) = self
            .account(owner)
            .and_then(|account| account.app.rejoin_intent())
        else {
            return;
        };
        let Some(settings) = Arc::make_mut(&mut self.machine).settings.as_mut() else {
            return;
        };
        if settings.rejoin_voice.as_deref() == Some(&intent) {
            return;
        }
        crate::rejoin::write(settings, intent);
        let saved = Effect::Persist(PersistOp::SaveMachineSettings(Box::new(settings.clone())));
        out.insert(at, (None, saved));
    }
}

/// Whether the machine `event` is a tray row or a global shortcut's press: its follow-ups
/// that act on the call ([`call_action`]) go to the account in voice.
pub(super) fn acts_on_the_call(event: &CoreEvent) -> bool {
    matches!(
        event,
        CoreEvent::User(UserAction::Shell(ShellAction::Tray(_)))
            | CoreEvent::Shell(ShellEvent::Shortcut(ShortcutEvent { pressed: true, .. }))
    )
}

/// The actions on the call a tray row or a global shortcut leads to: "Disconnect", the
/// camera ("Turn off camera", the camera shortcut) and "Stream <game>".
pub(super) fn call_action(event: &CoreEvent) -> bool {
    matches!(
        event,
        CoreEvent::User(
            UserAction::LeaveVoice | UserAction::Camera(_) | UserAction::QuickShareGame
        )
    )
}

/// The machine events the voice engine answers: they run through the account in voice. The
/// end of a sound preview is the shown account's, whose settings page played it.
fn engine_event(event: &CoreEvent) -> bool {
    match event {
        CoreEvent::Audio(AudioEvent::ClipFinished { tag }) => *tag != PREVIEW_CLIP_TAG,
        CoreEvent::Audio(_)
        | CoreEvent::Capture(_)
        | CoreEvent::Camera(_)
        | CoreEvent::CameraFx(_)
        | CoreEvent::Update(_) => true,
        CoreEvent::User(action) => matches!(
            action,
            UserAction::ToggleSelfMute
                | UserAction::ToggleSelfDeaf
                | UserAction::SetVoiceSetting(..)
                | UserAction::RefreshAudioSources
                | UserAction::SetInputDevice(..)
                | UserAction::SetOutputDevice(..)
                | UserAction::SetStreamOutputDevice(..)
                | UserAction::PttKey { .. }
                | UserAction::StartMicTest
                | UserAction::StopMicTest
                | UserAction::Update(..)
        ),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice::ClipTag;

    #[test]
    fn a_preview_ends_on_the_shown_account_other_clips_on_the_call() {
        let finished = |tag| CoreEvent::Audio(AudioEvent::ClipFinished { tag });
        assert!(!engine_event(&finished(PREVIEW_CLIP_TAG)));
        assert!(engine_event(&finished(ClipTag(1))));
        assert!(engine_event(&CoreEvent::User(UserAction::ToggleSelfMute)));
        assert!(!engine_event(&CoreEvent::User(UserAction::WindowFocus(
            true
        ))));
    }
}
