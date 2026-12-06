//! When the microphone transmits: voice activity or push-to-talk (Voice spec §5.2
//! "Push-to-talk"; the original's `Keybind` store and `HoldSources`).
//!
//! With push-to-talk the microphone is muted except while the key is held, and for the
//! release delay after it is let go: the track is muted, not unpublished, and the others
//! are shown the mute (`self_mute` of op 4), exactly as with the mute button. The user's
//! own mute switch is not touched, and wins: a muted or deafened user stays so whatever
//! the key does.
//!
//! A hold has sources ([`HoldSource`], `feat/input/state/HoldSources.ts`): the window's key
//! ([`UserAction::PttKey`]), which a focus loss lets go, and the global shortcuts
//! ([`ShellEvent::Shortcut`], Desktop shell spec §8.2), which a lock, a suspend or the back
//! end stopping let go. The release delay starts when the last push-to-talk source lets go.
//! Push-to-mute (voice activity mode only) mutes while held and releases at once.

use std::time::Duration;

use crate::effect::Effects;
use crate::event::{CoreEvent, UserAction};
use crate::ids::TimerId;
use crate::machine::MachineVoice;
use crate::shell::{BackendStatus, SessionEvent, ShellEvent, ShortcutAction, ShortcutEvent};
use crate::voice::settings::VoiceProcessingMode;

/// The shortest and longest release delay, in milliseconds (the original's
/// `MIN_RELEASE_DELAY_MS` and `MAX_RELEASE_DELAY_MS`).
pub const PTT_RELEASE_DELAY_MIN_MS: u16 = 20;
pub const PTT_RELEASE_DELAY_MAX_MS: u16 = 2000;
/// The release delay nothing was chosen for (`DEFAULT_RELEASE_DELAY_MS`).
pub const PTT_RELEASE_DELAY_DEFAULT_MS: u16 = 20;

/// What makes the microphone transmit (the original's `transmitMode`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TransmitMode {
    /// The voice-activity gate decides.
    #[default]
    VoiceActivity,
    /// Only while the push-to-talk key is held.
    PushToTalk,
}

impl TransmitMode {
    /// The original's name of the mode, which is also how it is stored.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VoiceActivity => "voice_activity",
            Self::PushToTalk => "voice_push_to_talk",
        }
    }

    /// The mode with this name; `None` for anything else.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        [Self::VoiceActivity, Self::PushToTalk]
            .into_iter()
            .find(|mode| mode.as_str() == text)
    }
}

/// Where a hold comes from (`feat/input/state/HoldSources.ts`): the window's own key
/// ([`UserAction::PttKey`]), or a global shortcut ([`ShellEvent::Shortcut`], from the matcher
/// or the portal).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HoldSource {
    Window,
    Global,
}

/// The sources holding one action.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sources {
    window: bool,
    global: bool,
}

impl Sources {
    fn slot(&mut self, source: HoldSource) -> &mut bool {
        match source {
            HoldSource::Window => &mut self.window,
            HoldSource::Global => &mut self.global,
        }
    }

    const fn contains(self, source: HoldSource) -> bool {
        match source {
            HoldSource::Window => self.window,
            HoldSource::Global => self.global,
        }
    }

    const fn is_empty(self) -> bool {
        !self.window && !self.global
    }

    fn insert(&mut self, source: HoldSource) {
        *self.slot(source) = true;
    }

    /// Whether the source was holding.
    fn remove(&mut self, source: HoldSource) -> bool {
        std::mem::take(self.slot(source))
    }
}

/// Push-to-talk and push-to-mute as the store sees them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Transmit {
    /// Push-to-talk is down, or was let go less than the release delay ago.
    held: bool,
    /// The last push-to-talk source let go; this timer ends the hold.
    release: Option<TimerId>,
    /// What holds push-to-talk.
    ptt: Sources,
    /// What holds push-to-mute.
    ptm: Sources,
}

impl Transmit {
    /// Whether push-to-talk transmits right now: a source holds it, or the release delay
    /// after the last one let go has not passed.
    #[must_use]
    pub fn held(self) -> bool {
        self.held
    }

    /// Whether this source holds push-to-talk or push-to-mute.
    #[must_use]
    pub fn holding(self, source: HoldSource) -> bool {
        self.ptt.contains(source) || self.ptm.contains(source)
    }

    /// Forgets every hold (the original's `resetPushToTalkState` and `resetPushToMute`).
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }
}

impl MachineVoice {
    /// Whether push-to-talk applies: it is the transmit mode, a key is set for it, and the
    /// processing mode is not "studio" (which transmits everything). Without a key the mode
    /// would mute for good, so it does not apply, as in the original
    /// (`isPushToTalkEffective`).
    #[must_use]
    pub fn ptt_active(&self) -> bool {
        self.settings.transmit_mode == TransmitMode::PushToTalk
            && self.settings.ptt_key.is_some()
            && self.settings.processing_mode != VoiceProcessingMode::Studio
    }

    /// Whether push-to-talk keeps the microphone muted right now.
    #[must_use]
    pub fn ptt_muted(&self) -> bool {
        self.ptt_active() && !self.transmit.held
    }

    /// Whether push-to-mute is held: in voice activity mode only, as it is armed there only.
    #[must_use]
    pub fn ptm_held(&self) -> bool {
        !self.transmit.ptm.is_empty()
    }

    /// Whether a hold mutes the microphone: push-to-talk not held, or push-to-mute held
    /// (`targetMute = held || self_mute`), or a voice message records (voice messages spec
    /// §6.1: the call is muted the normal way while the message's tap is open, on top of
    /// the user's own switches, which it never writes).
    #[must_use]
    pub fn hold_muted(&self) -> bool {
        self.ptt_muted() || self.ptm_held() || self.recording_hold
    }

    /// The `self_mute` the others are shown: the user's own switch, or a hold muting (the
    /// original sends `self_mute: true` then).
    pub(crate) fn announced_self_mute(&self) -> bool {
        self.local.self_mute || self.hold_muted()
    }

    /// Follows the holds. Called for every event, before the connection brings the
    /// microphone track and the gateway in line.
    pub(crate) fn reduce_transmit(&mut self, event: &CoreEvent, effects: &mut Effects<'_>) {
        match event {
            CoreEvent::User(UserAction::PttKey { down: true }) => {
                self.press_ptt(HoldSource::Window);
            }
            // A window without the focus does not see the key go up.
            CoreEvent::User(
                UserAction::PttKey { down: false } | UserAction::WindowFocus(false),
            ) => self.release_holds(HoldSource::Window, effects),
            CoreEvent::Shell(ShellEvent::Shortcut(ShortcutEvent { action, pressed })) => {
                match (action, pressed) {
                    (ShortcutAction::PushToTalk, true) => self.press_ptt(HoldSource::Global),
                    (ShortcutAction::PushToTalk, false) => {
                        self.release_ptt(HoldSource::Global, effects);
                    }
                    (ShortcutAction::PushToMute, true) => {
                        if self.settings.transmit_mode == TransmitMode::VoiceActivity {
                            self.transmit.ptm.insert(HoldSource::Global);
                        }
                    }
                    (ShortcutAction::PushToMute, false) => {
                        self.transmit.ptm.remove(HoldSource::Global);
                    }
                    _ => {}
                }
            }
            // Nothing global stays held through a lock, a suspend or a back end going away.
            CoreEvent::Shell(
                ShellEvent::Session(SessionEvent::Locked | SessionEvent::Suspending)
                | ShellEvent::Backend(BackendStatus::Stopped | BackendStatus::Failed { .. }),
            ) => self.release_holds(HoldSource::Global, effects),
            CoreEvent::Timer(id) if self.transmit.release == Some(*id) => {
                self.transmit.held = false;
                self.transmit.release = None;
            }
            _ => {}
        }
    }

    /// A source presses push-to-talk; nothing outside push-to-talk mode.
    fn press_ptt(&mut self, source: HoldSource) {
        if self.settings.transmit_mode == TransmitMode::PushToTalk {
            self.transmit.ptt.insert(source);
            self.transmit.held = true;
            // A release on its way is called off; its timer fires for nothing.
            self.transmit.release = None;
        }
    }

    /// A source lets push-to-talk go: the release delay starts when it was the last.
    fn release_ptt(&mut self, source: HoldSource, effects: &mut Effects<'_>) {
        if self.transmit.ptt.remove(source)
            && self.transmit.ptt.is_empty()
            && self.transmit.held
            && self.transmit.release.is_none()
        {
            let delay = self
                .settings
                .ptt_release_delay_ms
                .clamp(PTT_RELEASE_DELAY_MIN_MS, PTT_RELEASE_DELAY_MAX_MS);
            self.transmit.release = Some(effects.schedule(Duration::from_millis(u64::from(delay))));
        }
    }

    /// A source lets both holds go; push-to-mute releases at once.
    fn release_holds(&mut self, source: HoldSource, effects: &mut Effects<'_>) {
        self.release_ptt(source, effects);
        self.transmit.ptm.remove(source);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_read_their_own_spelling() {
        for mode in [TransmitMode::VoiceActivity, TransmitMode::PushToTalk] {
            assert_eq!(TransmitMode::parse(mode.as_str()), Some(mode));
        }
        assert_eq!(TransmitMode::parse("push_to_talk"), None);
        assert_eq!(TransmitMode::default(), TransmitMode::VoiceActivity);
    }
}
