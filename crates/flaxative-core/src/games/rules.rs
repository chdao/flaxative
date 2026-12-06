//! What the user's game activity is, and whether others may see it (Game activity spec §5.2,
//! §9.3, §9.4; *spikes §1*).
//!
//! [`current`] is the game the user is playing: the most recently started of those the
//! tracker counts as running, hidden ones included (they still count for quick share and the
//! overlay, which are local). [`broadcast`] says whether it goes out in the `activities` of
//! the own presence, and if not, why — checked in the order of [`Why::ALL`], so that the
//! frame can tell a server without the capability (no key at all) from "nothing to show"
//! (`[]`). Only the display name and the start, to the second, ever leave the machine —
//! and, on a server that also has game icons ([`Session::game_icons`]), the Steam app id of a
//! game detected through Steam (game icons spec §5.1, §5.4): [`Broadcast::Show`]'s activity
//! carries it, so the op 3 frame and the own view read the one value, and a changed id is a
//! changed activity under the existing pacing.
//!
//! [`quick_share`] says whether "Stream <game>" is offered (spec §10): the stream button,
//! the tray row, the shortcut and the own line's menu all reduce to
//! `UserAction::QuickShareGame`, which does nothing while it is `None`.

use std::fmt;
use std::num::NonZeroU32;
use std::time::Duration;

use fluxer_proto::models::{ACTIVITY_MAX_AGE, Activity};
use fluxer_proto::{Timestamp, UserStatus};

use super::{
    GameKey, GamesSettings, GamesState, QuickShareProfile, Running, SeenGame, Source, detecting,
};
use crate::app::App;
use crate::session::Session;
use crate::voice::stream::{GoLive, ShareProfile, can_stream};

/// Why the user's game is not broadcast. Append-only: a new reason goes at the end of
/// [`Why::ALL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Why {
    /// The server does not accept `activities` (no capability): the frame has no key.
    Unsupported,
    /// "Detect the games I run" is off (or the settings are not loaded yet).
    Off,
    /// "Show what I'm playing to others" is off.
    ShareOff,
    /// No game is running.
    NoGame,
    /// The game is hidden ("Show as activity" off, "Don't show <game>").
    Hidden,
    /// The user's status is invisible (or not known yet: the presence is then invisible).
    Invisible,
    /// Streaming privacy is on (Settings spec §11): no activity goes out while it is.
    /// Appended; checked just after [`Unsupported`](Self::Unsupported).
    Streaming,
}

impl Why {
    /// Every reason, in the order [`broadcast`] checks them (append-only).
    pub const ALL: [Self; 7] = [
        Self::Unsupported,
        Self::Off,
        Self::ShareOff,
        Self::NoGame,
        Self::Hidden,
        Self::Invisible,
        Self::Streaming,
    ];
}

/// Whether the user's game goes out in the own presence.
#[derive(Clone, PartialEq, Eq)]
pub enum Broadcast {
    /// This activity: the game's display name and, unless left out, its start.
    Show(Activity),
    /// Nothing, for this reason.
    Not(Why),
}

impl fmt::Debug for Broadcast {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // `Activity`'s `Debug` names no game.
            Self::Show(activity) => f.debug_tuple("Show").field(activity).finish(),
            Self::Not(why) => f.debug_tuple("Not").field(why).finish(),
        }
    }
}

/// The game the user is playing: the most recently started of the running games (the later
/// one first seen on a tie), hidden ones included. `None` while detection is off.
#[must_use]
pub fn current(app: &App) -> Option<&Running> {
    current_in(games_settings(app), &app.machine.games)
}

fn current_in<'a>(settings: Option<&GamesSettings>, games: &'a GamesState) -> Option<&'a Running> {
    if !detecting(settings) {
        return None;
    }
    games.running.iter().max_by_key(|running| running.since_ms)
}

fn games_settings(app: &App) -> Option<&GamesSettings> {
    app.machine
        .settings
        .as_ref()
        .map(|settings| &*settings.games)
}

/// Whether the user's game goes out, at `now` (the store's clock), and as what: the name of
/// [`current`] and its start — left out when "Show how long I've been playing" is off or
/// the game started more than [`ACTIVITY_MAX_AGE`] before `now` — and, while the server has
/// game icons, the Steam app id of a game whose key is [`GameKey::Steam`].
#[must_use]
pub fn broadcast(app: &App, now: Timestamp) -> Broadcast {
    let invisible =
        crate::presence::own_status(app).is_none_or(|status| status == UserStatus::Invisible);
    decide(
        app.session.presence_activities,
        app.session.game_icons,
        games_settings(app),
        &app.machine.games,
        Flags {
            invisible,
            streaming: crate::settings::streamer::active(app),
        },
        now,
    )
}

/// What of the user's own state stops the broadcast besides the settings.
#[derive(Clone, Copy)]
struct Flags {
    /// The own status is invisible.
    invisible: bool,
    /// Streaming privacy is on.
    streaming: bool,
}

/// [`broadcast`] over the parts of the store it reads. `game_icons` is the server's game
/// icons capability: with it, a shown game keyed [`GameKey::Steam`] carries its app id.
fn decide(
    supported: bool,
    game_icons: bool,
    settings: Option<&GamesSettings>,
    games: &GamesState,
    flags: Flags,
    now: Timestamp,
) -> Broadcast {
    if !supported {
        return Broadcast::Not(Why::Unsupported);
    }
    if flags.streaming {
        return Broadcast::Not(Why::Streaming);
    }
    let Some(settings) = settings.filter(|settings| settings.detect) else {
        return Broadcast::Not(Why::Off);
    };
    if !settings.share {
        return Broadcast::Not(Why::ShareOff);
    }
    let Some(running) = current_in(Some(settings), games) else {
        return Broadcast::Not(Why::NoGame);
    };
    if settings.is_hidden(&running.game.key) {
        return Broadcast::Not(Why::Hidden);
    }
    if flags.invisible {
        return Broadcast::Not(Why::Invisible);
    }
    let started_at = settings
        .show_elapsed
        .then(|| start(running.since_ms, now))
        .flatten();
    match Activity::playing(&running.game.name, started_at) {
        Some(activity) => Broadcast::Show(match steam_app_id(game_icons, &running.game) {
            Some(id) => activity.with_steam_app_id(id),
            None => activity,
        }),
        // A name of nothing but spaces: there is nothing to show.
        None => Broadcast::Not(Why::NoGame),
    }
}

/// The app id the own activity carries (game icons spec §5.1): a Steam-detected game's, and
/// only while the server has game icons. Hand-added games (keyed by executable) send none.
///
/// Only with the name Steam's manifest gives ([`Source::Steam`]): a name the user chose
/// ([`Source::Added`], the only way a user names a game today) must never be paired with an
/// app id, whose icon would show the game the chosen name hides (privacy review,
/// 2026-11-28). A future rename of a Steam game must arrive with another source, or check
/// here.
fn steam_app_id(game_icons: bool, game: &SeenGame) -> Option<NonZeroU32> {
    match (&game.key, game.source) {
        (GameKey::Steam(id), Source::Steam) if game_icons => NonZeroU32::new(*id),
        (GameKey::Steam(_) | GameKey::Exe(_), Source::Steam | Source::Added) => None,
    }
}

/// The start to send: `since_ms`, unless it is more than [`ACTIVITY_MAX_AGE`] before `now`
/// (the server would refuse, and so clear, the whole entry).
fn start(since_ms: u64, now: Timestamp) -> Option<Timestamp> {
    let since = Timestamp::from_unix_millis(i64::try_from(since_ms).ok()?)?;
    let age = now.unix_millis().saturating_sub(since.unix_millis());
    let age = Duration::from_millis(u64::try_from(age).unwrap_or(0));
    (age <= ACTIVITY_MAX_AGE).then_some(since)
}

/// The game the local status API names to companion apps (`VoiceStatusPayload::game`,
/// #1146): the display name of [`current`], as the activity would carry it (normalised and
/// cut as [`Activity::playing`] does), and nothing else of it — no start, no app id.
///
/// `None` while detection is off, when the game is hidden, while the user's status is
/// invisible (or not known yet) and while streaming privacy is on, the activity's rules of
/// spec §9.4 (a companion app's overlay may be on the stream). The others do not apply:
/// the companion apps are the user's own programs on this machine, not other people, so
/// neither the server's capability nor "Show what I'm playing to others" matters here.
#[must_use]
pub fn status_api_game(app: &App) -> Option<String> {
    let settings = games_settings(app)?;
    let running = current_in(Some(settings), &app.machine.games)?;
    if settings.is_hidden(&running.game.key) {
        return None;
    }
    let invisible =
        crate::presence::own_status(app).is_none_or(|status| status == UserStatus::Invisible);
    if invisible || crate::settings::streamer::active(app) {
        return None;
    }
    Activity::playing(&running.game.name, None).map(|activity| activity.name)
}

/// What the own presence's frame takes from game activity at `now`: whether the server has
/// the capability, and the activity to show whatever the status (the frame leaves it out
/// while invisible, on the status the event left); nothing while `streaming` (streaming
/// privacy is on).
pub(crate) fn frame_input(
    session: &Session,
    settings: Option<&GamesSettings>,
    games: &GamesState,
    streaming: bool,
    now: Timestamp,
) -> (bool, Option<Activity>) {
    let supported = session.presence_activities;
    let flags = Flags {
        invisible: false,
        streaming,
    };
    let wanted = match decide(supported, session.game_icons, settings, games, flags, now) {
        Broadcast::Show(activity) => Some(activity),
        Broadcast::Not(_) => None,
    };
    (supported, wanted)
}

/// "Stream <game>", as offered: the game's display name. Its `Debug` names nothing.
#[derive(Clone, PartialEq, Eq)]
pub struct QuickShare {
    pub name: String,
}

impl fmt::Debug for QuickShare {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("QuickShare(..)")
    }
}

/// Whether "Stream <game>" is offered (spec §10): "Stream button" is on, a game is running
/// ([`current`], hidden ones included: this is local), the user is in a voice channel or
/// call where he may stream ([`can_stream`]), and no share of his is open, starting, live
/// or stopping.
#[must_use]
pub fn quick_share(app: &App) -> Option<QuickShare> {
    offered(app).map(|running| QuickShare {
        name: running.game.name.clone(),
    })
}

/// The share profile a quick share starts with when it is offered: the game's processes,
/// its executable's name for a game added by hand, and whether "Stream with" is the gaming
/// preset.
pub(crate) fn quick_share_profile(app: &App) -> Option<ShareProfile> {
    let running = offered(app)?;
    let gaming = games_settings(app)
        .is_some_and(|settings| settings.quick_share_profile == QuickShareProfile::Gaming);
    let exe = match &running.game.key {
        GameKey::Exe(exe) => Some(exe.clone()),
        GameKey::Steam(_) => None,
    };
    Some(ShareProfile::Game {
        pids: running.game.pids.clone(),
        exe,
        gaming,
    })
}

fn offered(app: &App) -> Option<&Running> {
    if !games_settings(app).is_some_and(|settings| settings.quick_share) {
        return None;
    }
    let running = current(app)?;
    if app.voice.streams.outgoing != GoLive::Idle || can_stream(app).is_err() {
        return None;
    }
    Some(running)
}

/// The running clock of another user's game in the member list (#1413): the time played
/// since `started_at` at `now`, `m:ss` under an hour and `h:mm:ss` from an hour on, the hours
/// uncounted past 99 (`123:04:05`), as the profile card's `presence::elapsed_label` counts it.
/// A start in the future (clocks differ) counts as now; a start more than
/// [`ACTIVITY_MAX_AGE`] before `now`, which no client sends, shows no clock at all. Computed
/// from the clock at draw time: nothing in the store changes as it counts.
#[must_use]
pub fn row_clock(started_at: Timestamp, now: Timestamp) -> Option<String> {
    let age = now.unix_millis().saturating_sub(started_at.unix_millis());
    let age = Duration::from_millis(u64::try_from(age).unwrap_or(0));
    (age <= ACTIVITY_MAX_AGE).then(|| crate::presence::elapsed_label(started_at, now))
}
