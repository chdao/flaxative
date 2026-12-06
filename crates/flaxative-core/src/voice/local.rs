//! The user's own mute and deafen switches, and what they add up to together with what the
//! server imposes (Voice spec §5.2 "Effective mute").
//!
//! A port of the mute and deafen transitions of the fork's `LocalVoiceStateMachine.ts`.

use crate::app::App;
use crate::machine::MachineVoice;
use crate::voice::Voice;

/// The user's own switches. They belong to this machine, not to a call: they are kept in
/// the local settings and apply to the next call too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalVoiceState {
    /// The user muted their microphone. Always set while `self_deaf` is.
    pub self_mute: bool,
    /// The user deafened themselves.
    pub self_deaf: bool,
}

impl LocalVoiceState {
    /// The state as loaded from the settings file, where anything can be written: deafened
    /// implies muted.
    #[must_use]
    pub fn normalized(self) -> Self {
        Self {
            self_mute: self.self_mute || self.self_deaf,
            self_deaf: self.self_deaf,
        }
    }
}

impl Voice {
    /// Voice messages (spec §6.1): a recording's tap is open (`on`) or closed. The hold mutes
    /// the call through [`MachineVoice::hold_muted`] (the track sends nothing, op 4 says
    /// `self_mute: true`, push-to-talk cannot open it, what a mute blocks is blocked) and
    /// never touches `machine.local`, so releasing it gives back exactly the user's own
    /// state, their latest choice included. Not persisted: a crash cannot leave the user
    /// muted. Returns whether it changed.
    pub(crate) fn set_recording_hold(&mut self, machine: &mut MachineVoice, on: bool) -> bool {
        let changed = machine.recording_hold != on;
        machine.recording_hold = on;
        changed
    }

    /// The mute button. Unmuting while deafened undeafens too, as the original does.
    pub(crate) fn toggle_self_mute(&mut self, machine: &mut MachineVoice) {
        if machine.local.self_mute && machine.local.self_deaf {
            machine.local = LocalVoiceState::default();
            machine.unmute_on_undeafen = false;
            return;
        }
        machine.local.self_mute = !machine.local.self_mute;
        if !machine.local.self_deaf {
            machine.unmute_on_undeafen = false;
        }
    }

    /// The deafen button. Deafening mutes; undeafening unmutes again unless the microphone
    /// was muted before.
    pub(crate) fn toggle_self_deaf(&mut self, machine: &mut MachineVoice) {
        if machine.local.self_deaf {
            machine.local.self_deaf = false;
            if machine.unmute_on_undeafen {
                machine.local.self_mute = false;
            }
            machine.unmute_on_undeafen = false;
        } else {
            machine.unmute_on_undeafen = !machine.local.self_mute;
            machine.local.self_deaf = true;
            machine.local.self_mute = true;
        }
    }

    /// Whether the microphone is silent: muted or deafened by a moderator, not allowed to
    /// speak, muted or deafened by the user, waiting for the push-to-talk key, or held by
    /// push-to-mute.
    #[must_use]
    pub fn effective_mute(&self, machine: &MachineVoice) -> bool {
        machine.local.self_mute
            || machine.local.self_deaf
            || machine.hold_muted()
            || self
                .own_state()
                .is_some_and(|state| state.mute || state.deaf || state.suppress)
    }

    /// Whether the call gets nothing from the microphone: [`Voice::effective_mute`], or the
    /// settings' microphone test runs (#1353). The test mutes the track only, the way a
    /// push-to-talk key not held does, without telling the others and without blocking what
    /// a mute blocks (the soundboard): the mute the call had comes back when it ends.
    #[must_use]
    pub fn mic_withheld(&self, machine: &MachineVoice) -> bool {
        self.effective_mute(machine) || machine.mic_test
    }

    /// Whether the user hears nothing: deafened by a moderator or by themselves.
    #[must_use]
    pub fn effective_deaf(&self, machine: &MachineVoice) -> bool {
        machine.local.self_deaf || self.own_state().is_some_and(|state| state.deaf)
    }
}

/// Effective mute = server mute ∨ server deaf ∨ suppress ∨ self mute ∨ self deaf ∨
/// push-to-talk without the key held, for this client's own connection. The microphone
/// track is muted, not unpublished.
#[must_use]
pub fn effective_mute(app: &App) -> bool {
    let machine = &app.machine.voice;
    app.voice.effective_mute(machine)
}

/// Effective deaf = server deaf ∨ self deaf, for this client's own connection.
#[must_use]
pub fn effective_deaf(app: &App) -> bool {
    let machine = &app.machine.voice;
    app.voice.effective_deaf(machine)
}
