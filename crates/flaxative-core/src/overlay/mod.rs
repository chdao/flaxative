//! The in-game voice overlay (Overlay spec §5.1; sub-project 11): a small click-through panel
//! in a corner that lists the call's participants while another program has the screen.
//!
//! This module holds what the store knows of it: the settings ([`settings`], stored as the
//! `[overlay]` table in [`LocalSettings::overlay`](crate::LocalSettings::overlay)), the ports
//! ([`ports`]: [`OverlayAction`], [`OverlayEvent`], [`OverlayCommand`] and the availability),
//! and [`OverlayState`] (`app.machine.overlay`): whether the shortcut hid the panel, whether a back end
//! can show it, whether the session is locked, and the outputs it knows. On top of them
//! (Overlay plan Task 4): the rule that says when the panel is wanted ([`visibility`]), what
//! it draws ([`frame`]) and the [`Presenter`] that turns the voice status snapshot into
//! frames over time; [`input`] hands the runtime what the presenter takes. The window is
//! `flaxative-platform::overlay`'s and the runtime is `apps/flaxative`'s. Nothing here reads a
//! clock or performs I/O.

pub mod frame;
pub mod ports;
pub mod presenter;
pub mod settings;
pub mod visibility;

pub use frame::{
    AvatarRef, Banner, DeafMark, LINGER_MS, MAX_NOTES, MAX_ROWS, MuteMark, NOTE_MS, NOTE_STORM,
    NoteKind, OverlayFrame, OverlayNote, OverlayRow, PREVIEW_MS,
};
pub use presenter::{Presented, Presenter, PresenterInput};
pub use visibility::{HiddenBecause, Verdict, wanted};

pub use ports::{
    CaptureExclusion, OverlayAction, OverlayAvailability, OverlayBackend, OverlayCommand,
    OverlayEvent, OverlayOutput, Unavailable,
};
pub use settings::{
    OFFSET_MAX, OPACITY_DEFAULT, OPACITY_MAX, OPACITY_MIN, OverlayCorner, OverlayList,
    OverlaySettingChange, OverlaySettingKey, OverlaySettings, OverlaySize, ShowWhen,
};

use crate::app::App;
use crate::client::ClientView;
use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, UserAction};
use crate::selectors::voice_status::voice_status;
use crate::shell::{SessionEvent, ShellEvent};
use crate::voice::{VoiceConnection, VoiceTarget};

/// The overlay's state in the store (`app.machine.overlay`). Nothing of it is stored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OverlayState {
    /// "Toggle voice overlay" hid the panel. Reset when a call is joined.
    pub hidden: bool,
    /// Whether a back end can show the panel, as the runtime last reported.
    pub availability: OverlayAvailability,
    /// The outputs the back end last reported.
    pub outputs: Vec<OverlayOutput>,
    /// The session is locked (`SessionEvent::Locked` until `Unlocked`): the panel is hidden.
    pub locked: bool,
    /// The process of the window in front, as the back end last reported it; `None` where
    /// it cannot tell (#1553).
    pub front_pid: Option<u32>,
}

/// What the presenter takes, from the store: the status snapshot, the overlay's settings
/// (the defaults before they are loaded) and [`wanted`]'s verdict. `opaque` is `false`: the
/// runtime sets it from its surface's transparency.
#[must_use]
pub fn input(app: &App) -> PresenterInput {
    let status = voice_status(app);
    let verdict = visibility::wanted_with(app, status.as_ref());
    PresenterInput {
        status,
        settings: app
            .machine
            .settings
            .as_ref()
            .map(|settings| (*settings.overlay).clone())
            .unwrap_or_default(),
        verdict,
        opaque: false,
    }
}

/// [`input`] of the client (multi-instance spec §8): of the account the call follows
/// ([`ClientView::call_app`]), the call's owner and not the front account; the overlay's
/// settings are the machine's either way.
#[must_use]
pub fn client_input(view: &ClientView<'_>) -> Option<PresenterInput> {
    Some(input(view.call_app()?.1))
}

/// The call the connection is in, the same through a reconnection: its target while
/// connected or reconnecting, `None` otherwise.
#[must_use]
pub fn current_call(connection: &VoiceConnection) -> Option<VoiceTarget> {
    match connection {
        VoiceConnection::Connected { target, .. }
        | VoiceConnection::Reconnecting { target, .. } => Some(*target),
        _ => None,
    }
}

/// Whether this event joined a call: the connection is now in a room it was not in before
/// the event (a first join, or a move to another channel), not back in the same one after a
/// reconnection.
#[must_use]
pub fn joined_call(before: Option<VoiceTarget>, after: &VoiceConnection) -> bool {
    matches!(after, VoiceConnection::Connected { target, .. } if before != Some(*target))
}

/// Reduces one event into `app.machine.overlay`. `settings` are the overlay's settings as the event
/// left them (`None` before the startup load); `joined` says whether the event joined a call
/// ([`joined_call`]). The settings themselves are written by `persist`.
pub(crate) fn reduce(
    state: &mut OverlayState,
    settings: Option<&OverlaySettings>,
    event: &CoreEvent,
    joined: bool,
    effects: &mut Effects<'_>,
) {
    if joined {
        state.hidden = false;
    }
    match event {
        CoreEvent::User(UserAction::Overlay(action)) => match action {
            // `hidden` is the shortcut's: without the overlay it has nothing to hide.
            OverlayAction::ToggleHidden => {
                if settings.is_some_and(|settings| settings.enabled) {
                    state.hidden = !state.hidden;
                }
            }
            // Shown whatever the visibility rule says but "no back end" (spec §7): the
            // runtime decides.
            OverlayAction::Preview => effects.push(Effect::Overlay(OverlayCommand::Preview)),
            OverlayAction::Set(_) => {}
        },
        CoreEvent::Overlay(OverlayEvent::Availability(availability)) => {
            state.availability.clone_from(availability);
        }
        CoreEvent::Overlay(OverlayEvent::Outputs(outputs)) => {
            state.outputs.clone_from(outputs);
        }
        CoreEvent::Overlay(OverlayEvent::FrontWindow(pid)) => state.front_pid = *pid,
        // A suspend is not a lock: a resume without one would never unlock.
        CoreEvent::Shell(ShellEvent::Session(SessionEvent::Locked)) => state.locked = true,
        CoreEvent::Shell(ShellEvent::Session(SessionEvent::Unlocked)) => state.locked = false,
        _ => {}
    }
}
