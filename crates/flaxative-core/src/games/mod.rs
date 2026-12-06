//! Game activity (Game activity spec; sub-project 12): what the store knows of the games the
//! user runs, and what it lets others see.
//!
//! This module holds the settings ([`settings`], stored as the `[games]` table in
//! [`LocalSettings::games`](crate::LocalSettings::games)), the ports ([`ports`]:
//! [`GamesAction`], [`GamesEvent`], [`GamesCommand`], the availability), the [`tracker`]
//! (in on the first scan that sees a game, out on the first that misses it), the [`rules`]
//! (the current game, and whether it is broadcast) and [`GamesState`] (`app.machine.games`): whether a detector is ready, the games
//! running as the tracker counts them, the games seen this session and the "Add a game"
//! candidates. The own presence's `activities` is [`presence`](crate::presence)'s. Nothing of the state is
//! stored and nothing here names a game in a log or a `Debug`. The detector is
//! `flaxative-platform::games`'s and the runtime `apps/flaxative`'s. Nothing here reads a clock or
//! performs I/O.

pub mod groups;
pub mod icons;
pub mod ports;
pub mod rules;
pub mod settings;
pub mod tracker;

use std::fmt;

pub use ports::{
    Candidate, GamesAction, GamesAvailability, GamesCommand, GamesEvent, Reason, SeenGame, Source,
};
pub use settings::{
    AddedGame, EXE_LIMIT, GameKey, GamesSettingChange, GamesSettingKey, GamesSettings, LIST_LIMIT,
    NAME_LIMIT, QuickShareProfile,
};

use crate::effect::{Effect, Effects};
use crate::event::{CoreEvent, UserAction};

/// A game the store counts as running, and since when (Unix milliseconds): the process
/// start the detector gave, else the scan that first saw it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    pub game: SeenGame,
    pub since_ms: u64,
}

/// A game detected at some point of this session, for the settings' "Games" list. Memory
/// only: no history of what was played is kept (spec §9.2). Its `Debug` names nothing.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionGame {
    pub key: GameKey,
    pub name: String,
    pub source: Source,
}

impl fmt::Debug for SessionGame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionGame")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// Game activity's state in the store (`app.machine.games`). Nothing of it is stored.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GamesState {
    /// Whether a detector is ready, as the runtime last reported.
    pub availability: GamesAvailability,
    /// The games running, as the [`tracker`] counts them (in the order first seen). Empty
    /// while detection is off.
    pub running: Vec<Running>,
    /// The scans behind [`running`](Self::running).
    pub tracker: tracker::Tracker,
    /// Every game seen this session, in the order first seen.
    pub session_seen: Vec<SessionGame>,
    /// The "Add a game" dialog's candidates, while it is open; dropped when it closes.
    pub candidates: Vec<Candidate>,
    /// The "Add a game" dialog asked for candidates and has not closed.
    pub add_dialog_open: bool,
}

/// Whether the settings say to detect games (`false` before the startup load).
#[must_use]
pub fn detecting(settings: Option<&GamesSettings>) -> bool {
    settings.is_some_and(|settings| settings.detect)
}

/// Reduces one event into `app.machine.games` and tells the runtime what changed. `detect_before`
/// is [`detecting`] before the event; `settings` are the settings as the event left them
/// (`persist` writes them first). Emits `SetAdded` then `Watch(true)` when detection turns
/// on (by the switch or the startup load), `Watch(false)` when it turns off, and nothing at
/// all while it stays off.
pub(crate) fn reduce(
    state: &mut GamesState,
    detect_before: bool,
    settings: Option<&GamesSettings>,
    event: &CoreEvent,
    effects: &mut Effects<'_>,
) {
    let detect = detecting(settings);
    match (detect_before, detect) {
        (false, true) => {
            let added = settings
                .map(|settings| settings.added.clone())
                .unwrap_or_default();
            effects.push(Effect::Games(GamesCommand::SetAdded(added)));
            effects.push(Effect::Games(GamesCommand::Watch(true)));
        }
        (true, false) => {
            effects.push(Effect::Games(GamesCommand::Watch(false)));
            state.running.clear();
            state.tracker.clear();
            close_add_dialog(state);
        }
        _ => {}
    }
    match event {
        CoreEvent::User(UserAction::Games(action)) => match action {
            // Detection that was on before and still is: the runtime matches by the new list.
            GamesAction::Add(_) | GamesAction::Remove(_) if detect_before && detect => {
                if let Some(settings) = settings {
                    effects.push(Effect::Games(GamesCommand::SetAdded(
                        settings.added.clone(),
                    )));
                }
                if matches!(action, GamesAction::Add(_)) {
                    close_add_dialog(state);
                }
            }
            GamesAction::Add(_) | GamesAction::CloseAddDialog => close_add_dialog(state),
            // Off means off: no candidates list (spec §9.2).
            GamesAction::OpenAddDialog if detect => {
                state.candidates.clear();
                state.add_dialog_open = true;
                effects.push(Effect::Games(GamesCommand::ListCandidates));
            }
            _ => {}
        },
        CoreEvent::Games(GamesEvent::Availability(availability)) => {
            state.availability = *availability;
        }
        // A scan or candidates arriving after the switch went off are dropped.
        CoreEvent::Games(GamesEvent::Scan { at_ms, games }) if detect => {
            state.tracker.scan(*at_ms, games);
            state.running = state.tracker.running();
            for game in games {
                if !state.session_seen.iter().any(|seen| seen.key == game.key) {
                    state.session_seen.push(SessionGame {
                        key: game.key.clone(),
                        name: game.name.clone(),
                        source: game.source,
                    });
                }
            }
        }
        CoreEvent::Games(GamesEvent::Candidates(candidates)) if detect && state.add_dialog_open => {
            state.candidates.clone_from(candidates);
        }
        _ => {}
    }
}

/// Writes what a user action changes in the settings (called by `persist`, which saves them).
pub(crate) fn store(settings: &mut GamesSettings, action: &GamesAction) {
    match action {
        GamesAction::Set(change) => settings.apply(*change),
        GamesAction::Hide(key) => settings.hide(key.clone()),
        GamesAction::Unhide(key) => settings.unhide(key),
        GamesAction::Add(game) => settings.add(game.clone()),
        GamesAction::Remove(key) => settings.remove(key),
        GamesAction::DismissNotice => settings.notice_seen = true,
        GamesAction::OpenAddDialog | GamesAction::CloseAddDialog => {}
    }
}

fn close_add_dialog(state: &mut GamesState) {
    state.add_dialog_open = false;
    state.candidates.clear();
}
