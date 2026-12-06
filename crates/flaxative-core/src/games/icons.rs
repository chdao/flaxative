//! The own game's icon (game icons spec §6.7, client plan Decision 4). A user never receives
//! his own presence, so the own member row and the own profile card cannot learn the icon of
//! the game they broadcast from it: they ask `POST /game-icons/steam/lookup`
//! ([`ApiRequest::OwnGameIcon`]).
//!
//! - Only for the app id the own op 3 carries ([`OwnPresence::last_sent`], the paced
//!   broadcast: the instance knows the id only once that frame went out, and validating it
//!   is what stores the icon), so only while both `presence_activities` and
//!   [`Session::game_icons`](crate::Session::game_icons) hold and a Steam-detected game is
//!   shown. Hand-added games carry no id and are never looked up.
//! - Once per app id per run. The route answers from the instance's store and never starts a
//!   fetch, so right after the first play of a new game it may answer `null` while the
//!   server is still fetching: after a `null`, one more request [`OWN_ICON_RETRY`] later,
//!   through [`Effect::Schedule`](crate::Effect::Schedule). A failed request (transport,
//!   5xx, 429) counts as a `null`. After that, nothing more for that id this run.
//! - An icon answered WITHOUT a cover may be an early answer: the server stores the icon
//!   first and the cover a moment later (issue #1523), and a game stored before covers
//!   existed gets one at a later refresh. So such an answer is asked once more
//!   [`OWN_ICON_RETRY`] later, and once more each time the game is shown again after not
//!   being shown (the user started it again), until an answer carries a cover. Never while a
//!   request for that id is on its way. An answer with a cover ends it for the run.
//! - The map is emptied on logout and whenever `game_icons` is false, so an answer or a
//!   timer of before is taken by nothing.
//!
//! The own view (`flaxative-ui`'s `status_popout::activity`) reads [`own_icon`]. Nothing here
//! names an app id or an icon hash in a log or a `Debug`.
//!
//! [`OwnPresence::last_sent`]: crate::presence::OwnPresence::last_sent

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fmt;
use std::num::NonZeroU32;
use std::time::Duration;

use fluxer_proto::GatewayEvent;
use fluxer_proto::models::GameIcon;

use crate::app::App;
use crate::effect::{ApiRequest, Effects};
use crate::event::{ApiResult, CoreEvent};
use crate::ids::{EffectId, TimerId};

/// How long after a `null` answer (or a failure) the own icon is asked for once more.
pub const OWN_ICON_RETRY: Duration = Duration::from_secs(10);

/// A Steam app id, as the own lookup carries it. Its `Debug` prints `SteamAppId(..)`: logs
/// never name the game (spec §5.4).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SteamAppId(NonZeroU32);

impl SteamAppId {
    #[must_use]
    pub const fn new(id: NonZeroU32) -> Self {
        Self(id)
    }

    /// The id, for the request's path.
    #[must_use]
    pub const fn get(self) -> NonZeroU32 {
        self.0
    }
}

impl fmt::Debug for SteamAppId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SteamAppId(..)")
    }
}

/// Where the lookup of one app id stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lookup {
    /// The first request is on its way.
    Pending,
    /// The instance has this icon.
    Icon(GameIcon),
    /// The first answer was `null` (or the request failed): the retry waits on its timer
    /// (`Some`), or is on its way (`None`).
    Null { retry: Option<TimerId> },
    /// Asked twice and no icon: nothing more this run.
    Done,
}

/// The own icon lookups of one account (`App::own_game_icons`): app id → [`Lookup`], and the
/// requests on their way. Its `Debug` prints counts only.
#[derive(Clone, Default)]
pub struct OwnIcons {
    lookups: HashMap<SteamAppId, Lookup>,
    requests: HashMap<EffectId, SteamAppId>,
    /// The timers of the one re-ask after an icon came without a cover.
    cover_retries: HashMap<TimerId, SteamAppId>,
    /// The app id the last own broadcast showed, to notice a game shown again.
    shown: Option<SteamAppId>,
}

impl fmt::Debug for OwnIcons {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OwnIcons")
            .field("lookups", &self.lookups.len())
            .field("requests", &self.requests.len())
            .field("cover_retries", &self.cover_retries.len())
            .finish()
    }
}

impl OwnIcons {
    /// Where the lookup of `app_id` stands; `None` when it was never asked (this run, since
    /// the last logout or loss of the capability).
    #[must_use]
    pub fn lookup(&self, app_id: NonZeroU32) -> Option<Lookup> {
        self.lookups.get(&SteamAppId(app_id)).copied()
    }

    /// The effect id of the lookup of `app_id` on its way, if one is.
    #[must_use]
    pub fn request_of(&self, app_id: NonZeroU32) -> Option<EffectId> {
        self.requests
            .iter()
            .find(|(_, asked)| asked.0 == app_id)
            .map(|(id, _)| *id)
    }

    fn clear(&mut self) {
        self.lookups.clear();
        self.requests.clear();
        self.cover_retries.clear();
        self.shown = None;
    }

    /// Whether a lookup of `app_id` is on its way.
    fn asking(&self, app_id: SteamAppId) -> bool {
        self.requests.values().any(|asked| *asked == app_id)
    }

    /// Whether the icon known for `app_id` has no cover yet.
    fn lacks_cover(&self, app_id: SteamAppId) -> bool {
        matches!(self.lookups.get(&app_id), Some(Lookup::Icon(icon)) if icon.cover.is_none())
    }

    /// A new connection (READY): every lookup that found no icon (pending, waiting on its
    /// retry, or done) is forgotten with its requests, so the shown game is asked again, at
    /// most twice more (whole-branch review: a lookup that failed offline gave up for the
    /// run). Their answers still on their way are then dropped (matched by request).
    fn forget_misses(&mut self) {
        self.lookups
            .retain(|_, lookup| matches!(lookup, Lookup::Icon(_)));
        let lookups = &self.lookups;
        self.requests.retain(|_, asked| lookups.contains_key(asked));
    }

    /// Sends a lookup of `app_id` and remembers it.
    fn ask(&mut self, app_id: SteamAppId, effects: &mut Effects<'_>) {
        let id = effects.api(ApiRequest::OwnGameIcon { app_id });
        self.requests.insert(id, app_id);
    }
}

/// The icon of the own game `app_id` (the `steam_app_id` of the own broadcast), once the
/// lookup found one, and only while the server has game icons. `None` while it is on its
/// way, when the instance has none, and for an id never asked: the UI draws the glyph.
#[must_use]
pub fn own_icon(app: &App, app_id: NonZeroU32) -> Option<GameIcon> {
    if !app.session.game_icons {
        return None;
    }
    match app.own_game_icons.lookup(app_id) {
        Some(Lookup::Icon(icon)) => Some(icon),
        _ => None,
    }
}

/// The lookup's part of one event: an answer, a failure or a timer, then the own broadcast as
/// the event left it. Called once per event, after the own op 3 was decided.
pub(crate) fn reduce(app: &mut App, event: &CoreEvent, effects: &mut Effects<'_>) {
    match event {
        CoreEvent::Api(ApiResult::OwnGameIcon { id, icon, .. }) => {
            on_result(app, *id, *icon, effects);
        }
        CoreEvent::EffectFailed { id, .. } => on_result(app, *id, None, effects),
        CoreEvent::Gateway(GatewayEvent::Ready(_)) => app.own_game_icons.forget_misses(),
        CoreEvent::Timer(id) => on_timer(app, *id, effects),
        _ => {}
    }
    on_broadcast(app, effects);
}

/// Asks for the app id the last op 3 carried, unless it was asked this run; empties the map
/// while logged out or without the capability.
pub(crate) fn on_broadcast(app: &mut App, effects: &mut Effects<'_>) {
    if app.session.user().is_none() || !app.session.game_icons {
        app.own_game_icons.clear();
        return;
    }
    let Some(app_id) = app
        .presence
        .me
        .last_sent
        .as_ref()
        .and_then(|frame| frame.activities.as_ref())
        .and_then(|activities| activities.first())
        .and_then(|activity| activity.steam_app_id)
        .map(SteamAppId)
    else {
        app.own_game_icons.shown = None;
        return;
    };
    let icons = &mut app.own_game_icons;
    let shown_again = icons.shown.replace(app_id) != Some(app_id);
    if let Entry::Vacant(entry) = icons.lookups.entry(app_id) {
        entry.insert(Lookup::Pending);
        icons.ask(app_id, effects);
    } else if shown_again && icons.lacks_cover(app_id) && !icons.asking(app_id) {
        // The game was started again and its picture is still the icon alone: the cover may
        // have been stored since.
        icons.ask(app_id, effects);
    }
}

/// The answer to request `id` (a failure is `icon: None`): an icon is kept; the first `null`
/// times the retry, the second ends the lookup. An answer to a request nothing waits for (a
/// stale one, from before the map was emptied or its entry forgotten) is dropped.
pub(crate) fn on_result(
    app: &mut App,
    id: EffectId,
    icon: Option<GameIcon>,
    effects: &mut Effects<'_>,
) {
    let icons = &mut app.own_game_icons;
    let Some(app_id) = icons.requests.remove(&id) else {
        return;
    };
    let Some(lookup) = icons.lookups.get_mut(&app_id) else {
        return;
    };
    *lookup = match (*lookup, icon) {
        (Lookup::Pending | Lookup::Null { retry: None }, Some(icon)) => {
            if icon.cover.is_none() {
                // Perhaps an early answer: the cover is stored a moment after the icon.
                let timer = effects.schedule(OWN_ICON_RETRY);
                icons.cover_retries.insert(timer, app_id);
            }
            Lookup::Icon(icon)
        }
        // A later answer for an icon that had no cover: what the instance has now.
        (Lookup::Icon(known), Some(icon)) if known.cover.is_none() => Lookup::Icon(icon),
        (Lookup::Pending, None) => Lookup::Null {
            retry: Some(effects.schedule(OWN_ICON_RETRY)),
        },
        (Lookup::Null { retry: None }, None) => Lookup::Done,
        // A duplicate or late answer: what is known stands.
        (other @ (Lookup::Icon(_) | Lookup::Null { retry: Some(_) } | Lookup::Done), _) => other,
    };
}

/// The retry's timer: one more request for its app id.
pub(crate) fn on_timer(app: &mut App, id: TimerId, effects: &mut Effects<'_>) {
    let icons = &mut app.own_game_icons;
    if let Some(app_id) = icons.cover_retries.remove(&id) {
        if icons.lacks_cover(app_id) && !icons.asking(app_id) {
            icons.ask(app_id, effects);
        }
        return;
    }
    let Some((&app_id, lookup)) = icons
        .lookups
        .iter_mut()
        .find(|(_, lookup)| **lookup == Lookup::Null { retry: Some(id) })
    else {
        return;
    };
    *lookup = Lookup::Null { retry: None };
    icons.ask(app_id, effects);
}
