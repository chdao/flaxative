//! Streaming privacy (Settings spec §11; plan Task 21): the state, the `active` rule, the four
//! masks, and when the capture-program detector is wanted.
//!
//! The six switches are the `[streamer]` table ([`StreamerLocal`], spec §5.4); the one fact
//! the store learns from outside is whether a capture program runs ([`StreamerState::detected`],
//! [`StreamerEvent::Detected`]). As `app/streamer_mode/state/StreamerMode.ts:82-113`:
//! `active = enabled || (auto_enable && detected)` ([`is_active`]) and each mask is
//! `active && <its switch>` ([`masks_of`]).
//!
//! **The detector reads nothing unless asked.** [`reduce`] emits
//! [`StreamerCommand::Watch`]`(true)` when "auto enable" turns on (by its switch or the
//! startup load) and `Watch(false)` when it turns off, and nothing while it stays off; an
//! answer that arrives while it is off is not taken, and turning it off forgets what was seen.
//! "auto enable" is off by default (spec §15 D6, §18 Q4).
//!
//! What the masks do in the store: the overlay is hidden while active
//! ([`HiddenBecause::Streaming`](crate::overlay::HiddenBecause::Streaming)); game activity
//! sends nothing while active ([`Why::Streaming`](crate::games::rules::Why::Streaming)); the
//! sounds mask drops the bundled sounds and plays the call's soundboard and entrance clips at
//! no volume (`shell::notif_prefs::follow`); the notifications mask shows no desktop
//! notification and holds the badge as it was (`notifications`, `shell::badge`). The local
//! status API is not touched (companion hardware must keep working). The masks the UI draws
//! (personal information, invite links) are read by `flaxative-ui` through [`masks`].

use crate::app::App;
use crate::effect::{Effect, Effects};
use crate::event::CoreEvent;
use crate::games::Reason;
use crate::machine::Machine;
use crate::machine::settings::MachineSettings;

use super::local::StreamerLocal;

/// What the store knows beyond the switches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamerState {
    /// The detector's last answer: a capture program runs. Always `false` while "auto
    /// enable" is off.
    pub detected: bool,
    /// Why no detector could be made, since "auto enable" last turned on; `None` while one
    /// answers or none was asked for.
    pub unavailable: Option<Reason>,
}

/// What the streamer runtime reports ([`CoreEvent::Streamer`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamerEvent {
    /// One look's answer: whether a capture program runs. Its `Debug` names nothing.
    Detected(bool),
    /// No detector could be made, or it failed; nothing restarts until "auto enable" is
    /// turned off and on.
    Unavailable(Reason),
}

/// What [`Effect::Streamer`] asks the runtime for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamerCommand {
    /// Start (`true`) or stop (`false`) the detector: started only while "auto enable" is
    /// on.
    Watch(bool),
}

/// Something done to streaming privacy beyond its switches, carried by
/// [`SettingsAction::Streamer`](super::SettingsAction::Streamer). Append-only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamerAction {
    /// The bar's "Turn off": the switch and "auto enable" both off, as the original's
    /// `disable()` (`StreamerMode.ts:142-148`).
    TurnOff,
}

/// The four masks: each is `active && <its switch>`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Masks {
    /// "Hide personal information": the account pages are the gate, email and notes hidden,
    /// no name in the tray or the window title (drawn by `flaxative-ui`).
    pub personal_information: bool,
    /// "Hide invite links" (drawn by `flaxative-ui`).
    pub invite_links: bool,
    /// "Disable sounds": every bundled sound, the soundboard and entrance sounds.
    pub sounds: bool,
    /// "Disable notifications": no desktop notification, no badge change.
    pub notifications: bool,
}

/// `enabled || (auto_enable && detected)`.
#[must_use]
pub const fn is_active(local: &StreamerLocal, detected: bool) -> bool {
    local.enabled || (local.auto_enable && detected)
}

/// The masks of `local` with `detected`.
#[must_use]
pub const fn masks_of(local: &StreamerLocal, detected: bool) -> Masks {
    let active = is_active(local, detected);
    Masks {
        personal_information: active && local.hide_personal_information,
        invite_links: active && local.hide_invite_links,
        sounds: active && local.disable_sounds,
        notifications: active && local.disable_notifications,
    }
}

/// Whether streaming privacy is on in the store (off before the settings load).
#[must_use]
pub fn active(app: &App) -> bool {
    active_in(app.machine.settings.as_ref(), &app.machine.streamer)
}

/// [`active`] over the parts of the store it reads.
#[must_use]
pub fn active_in(settings: Option<&MachineSettings>, state: &StreamerState) -> bool {
    settings.is_some_and(|settings| is_active(&settings.streamer, state.detected))
}

/// The masks in the store (none before the settings load).
#[must_use]
pub fn masks(app: &App) -> Masks {
    masks_in(&app.machine)
}

/// [`masks`] over the machine, the only part of the store it reads: the aggregators, which
/// read a [`ClientView`](crate::ClientView) and no one store, use it.
#[must_use]
pub fn masks_in(machine: &Machine) -> Masks {
    machine
        .settings
        .as_ref()
        .map_or_else(Masks::default, |settings| {
            masks_of(&settings.streamer, machine.streamer.detected)
        })
}

/// Whether "auto enable" is on (`false` before the settings load).
#[must_use]
pub fn auto_enable(settings: Option<&MachineSettings>) -> bool {
    settings.is_some_and(|settings| settings.streamer.auto_enable)
}

/// The events "Turn off" stands for (two local writes), applied after its event, logged in or
/// not.
pub(crate) fn follow_ups(event: &CoreEvent) -> Vec<CoreEvent> {
    use super::SettingsAction;
    use super::local::{LocalChange, StreamerKey};
    use crate::event::UserAction;
    match event {
        CoreEvent::User(UserAction::Settings(SettingsAction::Streamer(
            StreamerAction::TurnOff,
        ))) => [StreamerKey::Enabled, StreamerKey::AutoEnable]
            .into_iter()
            .map(|key| {
                CoreEvent::User(UserAction::Settings(SettingsAction::Local(
                    LocalChange::Streamer(key, false),
                )))
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Reduces one event into `state` and tells the runtime when the detector is wanted.
/// `auto_before` is [`auto_enable`] before the event; `settings` are the settings as the event
/// left them (`persist` writes them first).
pub(crate) fn reduce(
    state: &mut StreamerState,
    auto_before: bool,
    settings: Option<&MachineSettings>,
    event: &CoreEvent,
    effects: &mut Effects<'_>,
) {
    let auto = auto_enable(settings);
    match (auto_before, auto) {
        (false, true) => {
            state.unavailable = None;
            effects.push(Effect::Streamer(StreamerCommand::Watch(true)));
        }
        (true, false) => {
            *state = StreamerState::default();
            effects.push(Effect::Streamer(StreamerCommand::Watch(false)));
        }
        _ => {}
    }
    match event {
        CoreEvent::Streamer(StreamerEvent::Detected(running)) if auto => {
            state.detected = *running;
        }
        CoreEvent::Streamer(StreamerEvent::Unavailable(reason)) if auto => {
            state.detected = false;
            state.unavailable = Some(*reason);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_names_nothing() {
        // The answer is a bool; no process, name or id can be in it.
        assert_eq!(
            format!("{:?}", StreamerEvent::Detected(true)),
            "Detected(true)"
        );
    }

    #[test]
    fn masks_follow_the_switches() {
        let local = StreamerLocal {
            auto_enable: true,
            ..StreamerLocal::default()
        };
        assert_eq!(masks_of(&local, false), Masks::default());
        assert!(masks_of(&local, true).sounds);
    }
}
