//! The member cosmetics store of one account (Member cosmetics plan, Task 20): the instance
//! catalogue ([`catalogue`]) and the community banner lists the picker shows
//! ([`guild_lists`]); the user's actions, their outcomes and the community blocklists
//! ([`actions`], Task 21), and who may do what ([`permissions`]).
//!
//! Everything here waits for the capability: while
//! [`App::cosmetics_supported`](crate::App::cosmetics_supported) is `false` the store sends no
//! request and keeps nothing (the capability rule of the plan's Global Constraints; there is
//! no probe). With it:
//!
//! - every `READY` fetches the catalogue (`ApiRequest::CosmeticsCatalogue`) and forgets the
//!   community lists of the previous session; the catalogue is kept to its first
//!   [`CATALOGUE_NAMEPLATES_MAX`] banners and [`NAME_FONTS_PER_INSTANCE_CEILING`] fonts (a
//!   safety ceiling only: every font of a real catalogue is kept);
//! - [`UserAction::OpenCosmeticsPicker`] fetches the catalogue again and the banner list
//!   (`ApiRequest::GuildNameplates`) of each community of the account not yet known, in rail
//!   order and at most [`GUILD_LISTS_IN_FLIGHT`] at a time (Decision 10); a failed list is
//!   asked again at the next opening. Only the account's own communities are asked for,
//!   whatever community the picker opened for;
//! - while community settings show their Banners tab, that community's list
//!   (`ApiRequest::GuildNameplates`) is asked for whenever it is not known or on its way (the
//!   tab opening, a `READY` that forgot it), for a user who may open the tab (plan Task 31):
//!   the same queue, at most [`GUILD_LISTS_IN_FLIGHT`] in flight with the picker's. One that
//!   failed is asked again only when the tab is opened or selected again
//!   ([`Cosmetics::tab_list_failed`]);
//! - `GUILD_NAMEPLATES_UPDATE` replaces a community's list, and a community left forgets it;
//!   a list (event or answer) of a community the account is not in is ignored, and one is
//!   kept to its first [`GUILD_LIST_MAX`] banners;
//! - a member payload wearing a font the catalogue does not list fetches the catalogue
//!   again, at most once per [`UNKNOWN_FONT_REFETCH_MS`] on the machine's clock (spec §5.5,
//!   Decision 11). With every font of a real catalogue kept, only a font the server added
//!   since (or one past a hostile catalogue cut at the ceiling) is unknown.
//!
//! No clock, no I/O: the time comes in from `Machine.clock`, the requests go out as effects.

pub mod actions;
pub mod catalogue;
pub mod guild_lists;
pub mod permissions;
pub mod personal;

use std::collections::hash_map::Entry;
use std::collections::{HashMap, VecDeque};

use fluxer_proto::gateway::member_list::{MemberListItem, MemberListOp};
use fluxer_proto::models::{CosmeticsCatalogue, MyGuildCosmetics, Nameplate, NameplateRef};
use fluxer_proto::{GatewayEvent, GuildMember, Snowflake, Timestamp};

use crate::admin::AdminAction;
use crate::effect::{ApiRequest, Effects};
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::EffectId;
use crate::notif_settings::Clock;

pub use actions::{CosmeticsError, EverywhereResult, PickerOutcome};
pub use catalogue::CatalogueState;
pub use guild_lists::GuildNameplates;
pub use personal::PersonalState;

/// How many community banner lists are on their way at once (Decision 10).
pub const GUILD_LISTS_IN_FLIGHT: usize = 4;

/// The least time between two catalogue fetches for an unknown font, in milliseconds
/// ("at most once a minute", spec §5.5).
pub const UNKNOWN_FONT_REFETCH_MS: i64 = 60_000;

/// The most banners kept for one community; a longer list keeps its first ones. The fork's
/// per-community limit `max_guild_nameplates` defaults to 20
/// (`packages/constants/src/CosmeticsConstants.ts`, `MAX_GUILD_NAMEPLATES`) but is an
/// instance limit an admin may raise, per community too (`resolveGuildLimit` in
/// `fluxer_api/src/api/cosmetics/CosmeticsService.ts`), so the cap is the fork's largest
/// banner set instead, the instance catalogue's `MAX_INSTANCE_NAMEPLATES` (200): only a
/// broken or hostile server's list reaches it.
pub const GUILD_LIST_MAX: usize = 200;

/// The most instance banners kept from the catalogue: the fork's `MAX_INSTANCE_NAMEPLATES`
/// (`packages/constants/src/CosmeticsConstants.ts`). A longer catalogue keeps its first ones;
/// only a broken or hostile server sends one (Member cosmetics 35, full review).
pub const CATALOGUE_NAMEPLATES_MAX: usize = 200;

/// The most member name fonts the client takes from one instance: the catalogue keeps at most
/// this many fonts (its first ones), and the image cache tries at most this many distinct font
/// URLs per media origin per run (`flaxative_platform::images`).
///
/// **Not a product limit.** The client loads every font an instance offers (Charles,
/// 2026-11-27), whatever the server's own limit (`MAX_INSTANCE_FONTS`, 24 today, which an
/// admin may raise): a real instance never comes near this. It is a safety ceiling against a
/// hostile or broken instance only, which could otherwise have the client download, validate
/// and register fonts without end: each font costs a download, a validation and up to 1 MiB
/// of memory, and each registered family name is interned for the life of the process (iced
/// cannot unload a font). A catalogue cut at it is logged once per account, at warn, with the
/// instance's host only.
pub const NAME_FONTS_PER_INSTANCE_CEILING: usize = 512;

/// The member cosmetics of one account: see the [module](self).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cosmetics {
    /// The instance catalogue.
    pub catalogue: CatalogueState,
    /// The banner lists of the account's communities that the picker asked for or that an
    /// event sent, by community.
    pub guild_lists: HashMap<Snowflake, GuildNameplates>,
    /// When a font the catalogue did not list last fetched it again (`Machine.clock`).
    pub last_unknown_font_fetch: Option<Timestamp>,
    /// What the picker's last save came to ([`actions`], Task 21).
    pub picker: PickerOutcome,
    /// The picker's writes on their way that carry a flag (flag banners).
    flag_writes: std::collections::HashSet<crate::ids::EffectId>,
    /// The picker's writes on their way that set a built-in banner (preset banners): a
    /// `MISSING_PERMISSIONS` refusal of one is the preset's.
    preset_writes: std::collections::HashSet<crate::ids::EffectId>,
    /// The last "Use in all communities" the server took.
    pub everywhere: Option<EverywhereResult>,
    /// Why the Banners tab's last upload, rename or delete was refused, by community
    /// ([`Cosmetics::banners_error`]).
    banners_errors: HashMap<Snowflake, CosmeticsError>,
    /// Why the last reset or blocklist change was refused, by community
    /// ([`Cosmetics::moderation_error`]).
    moderation_errors: HashMap<Snowflake, CosmeticsError>,
    /// The blocklists known ("Banners from other communities"), by community: fetched when
    /// community settings open for a community the user may block banners in, and kept as
    /// last heard from the server (a fetch or a save's answer; a failed save leaves it as it
    /// was). Forgotten at `READY`.
    pub blocklists: HashMap<Snowflake, Vec<Snowflake>>,
    /// The blocklists as last sent, by community, while a save is on its way: the next block
    /// adds to it ([`actions`]).
    blocklists_sent: HashMap<Snowflake, Vec<Snowflake>>,
    /// The writes on their way ([`actions`]).
    writes: actions::Writes,
    /// The newest blocklist save answered, by community: a fetch sent before it is older than
    /// the list it gave, and its answer is dropped (cosmetics re-check, finding 6).
    blocklist_saved_at: HashMap<Snowflake, crate::EffectId>,
    /// "Block this banner here" waiting for the community's blocklist, by community.
    blocks_waiting: HashMap<Snowflake, Vec<Snowflake>>,
    /// The catalogue request on its way.
    catalogue_request: Option<EffectId>,
    /// The banner list requests on their way, by effect id (a failure names only that). At
    /// most one per community, kept across a `READY`: a request sent before it still holds
    /// its slot until it is answered or fails.
    list_requests: HashMap<EffectId, Snowflake>,
    /// The communities waiting for a slot, in rail order.
    queue: VecDeque<Snowflake>,
    /// The community whose open Banners tab saw its list fail: not asked again until the
    /// tab is opened or selected again ("Try again"), or the next `READY`.
    tab_list_failed: Option<Snowflake>,
    /// [`Cosmetics::banner_uploads`] and [`Cosmetics::banner_renames`]: kept when the
    /// capability goes away, as everything else is not.
    banner_uploads: u64,
    banner_renames: u64,
    /// [`Cosmetics::personal_writes`], kept as the two above.
    personal_writes: u64,
    /// The upload or replace of the user's own banner on its way, the picked file's size and
    /// how much of it went ([`Cosmetics::personal_progress`], #1546).
    personal_sending: Option<(EffectId, u64, u64)>,
    /// A catalogue was cut at [`NAME_FONTS_PER_INSTANCE_CEILING`] and logged: not logged
    /// again for this account (kept as the counters are).
    catalogue_cut_said: bool,
    /// The user's own banners and limits ([`personal`], personal name banners client plan
    /// Task 4): forgotten at `READY`, refreshed after every upload, replace and delete.
    pub personal: PersonalState,
    /// The user's own choices by community (`GET /guilds/{g}/members/@me/cosmetics`):
    /// fetched when the sheet opens there, forgotten at `READY` and after a save there.
    pub my_guild: HashMap<Snowflake, MyGuildCosmetics>,
    /// Why the card's last upload, replace or delete was refused ([`Cosmetics::personal_error`]).
    personal_error: Option<CosmeticsError>,
    /// The list request on its way, and whether a write was answered (or a `READY` came)
    /// since it was sent: its answer then predates that, so it is dropped and the list asked
    /// for again.
    personal_request: Option<EffectId>,
    personal_refresh: bool,
    /// The user's own banners of the last list, kept when a `READY` forgets the list: the
    /// next list forgets the pictures of those it no longer holds.
    personal_last: Vec<NameplateRef>,
    /// The `MyGuildCosmetics` requests on their way, by effect id.
    my_guild_requests: HashMap<EffectId, Snowflake>,
    /// The list, and the choices of these communities, were wanted while the connection was
    /// not live: asked for as soon as it is (its `READY`, or a `RESUMED`).
    personal_wanted: bool,
    my_guild_wanted: std::collections::BTreeSet<Snowflake>,
    /// The members' own banners last seen in a payload, by community and member: a payload
    /// that replaces or removes one has its pictures forgotten ([`personal`], Decision 5).
    worn_personal: HashMap<(Snowflake, Snowflake), NameplateRef>,
}

/// What the cosmetics reducer reads from the rest of the store.
pub(crate) struct CosmeticsCtx<'a> {
    /// [`App::cosmetics_supported`](crate::App::cosmetics_supported), as this event left it.
    pub supported: bool,
    /// `Machine.clock`, read only when a member wears an unknown font.
    pub clock: Clock,
    /// The clock the UI reads (`App::notif_settings`), read when a write is refused: a
    /// 429's wait counts from then.
    pub shown_clock: Clock,
    /// The account's communities in rail order; read only by
    /// [`UserAction::OpenCosmeticsPicker`].
    pub rail: &'a [Snowflake],
    /// The account's communities: a list of any other is not kept.
    pub guilds: &'a crate::guilds::Guilds,
    /// The logged-in user, for the permissions of [`actions`].
    pub me: Option<Snowflake>,
    /// The community whose settings show their Banners tab, as this event left them (plan
    /// Task 31): its banner list is fetched when the tab opens.
    pub banners_tab: Option<Snowflake>,
    /// The community whose settings are open, as this event left them: selecting one of
    /// their tabs forgets its refusals.
    pub settings_guild: Option<Snowflake>,
    /// The instance's host, for the one log line of a catalogue cut at
    /// [`NAME_FONTS_PER_INSTANCE_CEILING`].
    pub host: Option<&'a str>,
    /// The last live `READY` listed `personal_nameplates` (`Session::personal_nameplates`),
    /// on a server with member cosmetics: the store keeps personal banner state.
    pub personal: bool,
    /// [`App::personal_nameplates_live`](crate::App::personal_nameplates_live): the store
    /// may send a personal request.
    pub personal_live: bool,
    /// [`App::flag_banners_live`](crate::App::flag_banners_live): a moderator reset also
    /// takes off the member's flag (#1528).
    pub flags_live: bool,
    /// [`App::flag_banners_shown`](crate::App::flag_banners_shown): the store keeps the
    /// user's own choices (`GET …/members/@me/cosmetics`) for the "Flag" choice too.
    pub flags: bool,
    /// [`App::preset_banners_live`](crate::App::preset_banners_live): the user's own choices
    /// may be asked for on a server with preset banners alone (preset banners spec §4.2).
    pub presets_live: bool,
    /// [`App::preset_banners_shown`](crate::App::preset_banners_shown): the store keeps the
    /// user's own choices for the "Built-in banners" choice too.
    pub presets: bool,
    /// The account's media endpoints, for the pictures a forget names.
    pub endpoints: Option<&'a fluxer_proto::Endpoints>,
}

impl Cosmetics {
    /// Takes one event of a logged-in account. Never panics and never performs I/O.
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        ctx: &CosmeticsCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        if !ctx.supported {
            // Nothing of a server without member cosmetics, and nothing kept from before a
            // READY that took the capability away.
            self.forget();
            return;
        }
        self.reduce_actions(event, ctx, effects);
        self.reduce_personal(event, ctx, effects);
        self.reduce_lists(event, ctx, effects);
        self.keep_tab_list(ctx, effects);
    }

    /// Forgets everything but the upload and rename counters, which stay so that a Banners
    /// tab that noted one never sees it go back (the capability going away and coming back,
    /// a logout; whole-branch review of the cosmetics branch), and whether a catalogue cut at
    /// [`NAME_FONTS_PER_INSTANCE_CEILING`] was logged (once per account).
    pub(crate) fn forget(&mut self) {
        let blank = Self {
            banner_uploads: self.banner_uploads,
            banner_renames: self.banner_renames,
            personal_writes: self.personal_writes,
            catalogue_cut_said: self.catalogue_cut_said,
            ..Self::default()
        };
        if *self != blank {
            *self = blank;
        }
    }

    /// The catalogue and the community lists.
    fn reduce_lists(
        &mut self,
        event: &CoreEvent,
        ctx: &CosmeticsCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::Gateway(GatewayEvent::Ready(_)) => {
                // A new session: the lists are asked again when the picker next opens. The
                // requests on their way stay counted: their answers still come.
                self.guild_lists.clear();
                self.queue.clear();
                self.tab_list_failed = None;
                self.fetch_catalogue(effects);
            }
            CoreEvent::Gateway(GatewayEvent::GuildNameplatesUpdate(update)) => {
                // The server sends it to members only; one for another community is not ours.
                if !ctx.guilds.by_id.contains_key(&update.guild_id) {
                    return;
                }
                self.queue.retain(|guild| *guild != update.guild_id);
                self.guild_lists
                    .insert(update.guild_id, bounded_list(&update.nameplates));
            }
            CoreEvent::Gateway(GatewayEvent::GuildDelete {
                id,
                unavailable: false,
            }) => {
                self.guild_lists.remove(id);
                self.queue.retain(|guild| guild != id);
            }
            CoreEvent::Gateway(gateway) => {
                if wears_unknown_font(gateway, &self.catalogue) {
                    self.refetch_for_unknown_font(ctx.clock.now(), effects);
                }
            }
            // The rail only, whatever community the picker opened for: one the account does
            // not hold (another account's, a stale view, one just left) is never asked for.
            CoreEvent::User(UserAction::OpenCosmeticsPicker(_)) => {
                self.fetch_catalogue(effects);
                for &guild in ctx.rail {
                    self.want_list(guild);
                }
                self.pump(effects);
            }
            // Opening the settings or selecting a tab (the Banners tab's "Try again" selects
            // it again) asks again for a list that failed; [`Cosmetics::keep_tab_list`] then
            // asks for it.
            CoreEvent::User(UserAction::Admin(
                AdminAction::OpenGuildSettings { .. } | AdminAction::SelectTab(_),
            )) => {
                self.tab_list_failed = None;
            }
            // Taken whatever request it answers: only this account's runtime sends it, and a
            // `READY` without the capability resets the store before any answer is read.
            CoreEvent::Api(ApiResult::CosmeticsCatalogue(catalogue)) => {
                self.catalogue_request = None;
                if catalogue.fonts.len() > NAME_FONTS_PER_INSTANCE_CEILING
                    && !self.catalogue_cut_said
                {
                    self.catalogue_cut_said = true;
                    tracing::warn!(
                        host = ctx.host.unwrap_or("?"),
                        fonts = catalogue.fonts.len(),
                        ceiling = NAME_FONTS_PER_INSTANCE_CEILING,
                        "the instance's cosmetics catalogue lists more name fonts than the \
                         client takes from one instance; the first ones are kept"
                    );
                }
                self.catalogue = CatalogueState::Loaded(bounded_catalogue(catalogue));
            }
            CoreEvent::Api(ApiResult::GuildNameplates {
                guild_id,
                nameplates,
            }) => {
                // A REST answer carries no effect id, so it is matched by community: there is
                // at most one request per community on its way (the picker reuses one sent
                // before a reconnect), so this frees exactly its slot, and a duplicate frees
                // none.
                self.list_requests.retain(|_, guild| guild != guild_id);
                // Only for a list still waiting for it, of a community the account is in: an
                // event that came meanwhile is newer, and a community left is nobody's.
                if ctx.guilds.by_id.contains_key(guild_id)
                    && let Some(entry) = self.guild_lists.get_mut(guild_id)
                    && *entry == GuildNameplates::Loading
                {
                    *entry = bounded_list(nameplates);
                }
                self.pump(effects);
            }
            CoreEvent::EffectFailed { id, .. } => {
                if self.catalogue_request == Some(*id) {
                    self.catalogue_request = None;
                    if self.catalogue == CatalogueState::Loading {
                        self.catalogue = CatalogueState::NotLoaded;
                    }
                } else if let Some(guild) = self.list_requests.remove(id) {
                    if self.guild_lists.get(&guild) == Some(&GuildNameplates::Loading) {
                        self.guild_lists.remove(&guild);
                        // The open tab says so rather than asking again and again.
                        if ctx.banners_tab == Some(guild) {
                            self.tab_list_failed = Some(guild);
                        }
                    }
                    self.pump(effects);
                }
            }
            _ => {}
        }
    }

    /// The Banners tab shows the community's own list (plan Task 31): while it is open, its
    /// list is asked for whenever it is not known or on its way (the tab opening, a `READY`
    /// that forgot it), unless it failed since the tab was last opened or selected.
    fn keep_tab_list(&mut self, ctx: &CosmeticsCtx<'_>, effects: &mut Effects<'_>) {
        let Some(guild) = ctx.banners_tab else {
            return;
        };
        if self.tab_list_failed == Some(guild) || self.guild_lists.contains_key(&guild) {
            return;
        }
        let who = permissions::Who {
            guilds: ctx.guilds,
            supported: ctx.supported,
            me: ctx.me,
        };
        if !who.can_open_banners_tab(guild) {
            return;
        }
        self.want_list(guild);
        self.pump(effects);
    }

    /// Whether the list of `guild` failed while its Banners tab was open, and was not asked
    /// again since.
    #[must_use]
    pub fn tab_list_failed(&self, guild: Snowflake) -> bool {
        self.tab_list_failed == Some(guild) && !self.guild_lists.contains_key(&guild)
    }

    /// Queues the list of `guild` unless it is known, queued or on its way.
    fn want_list(&mut self, guild: Snowflake) {
        if let Entry::Vacant(entry) = self.guild_lists.entry(guild) {
            if self.list_requests.values().any(|asked| *asked == guild) {
                // Asked before a reconnect and still on its way: that answer fills it.
                entry.insert(GuildNameplates::Loading);
            } else {
                entry.insert(GuildNameplates::Queued);
                self.queue.push_back(guild);
            }
        }
    }

    /// Asks for the catalogue unless a request is on its way.
    fn fetch_catalogue(&mut self, effects: &mut Effects<'_>) {
        if self.catalogue_request.is_some() {
            return;
        }
        self.catalogue_request = Some(effects.api(ApiRequest::CosmeticsCatalogue));
        if self.catalogue == CatalogueState::NotLoaded {
            self.catalogue = CatalogueState::Loading;
        }
    }

    /// A member wears a font the catalogue does not list: fetch it again, unless it is on its
    /// way or was fetched for this reason less than a minute ago.
    fn refetch_for_unknown_font(&mut self, now: Timestamp, effects: &mut Effects<'_>) {
        if self.catalogue_request.is_some() {
            return;
        }
        // A negative time (the clock was set back) is stale, not recent: otherwise no
        // refetch would happen until the clock caught up again.
        let recent = self.last_unknown_font_fetch.is_some_and(|last| {
            (0..UNKNOWN_FONT_REFETCH_MS)
                .contains(&now.unix_millis().saturating_sub(last.unix_millis()))
        });
        if recent {
            return;
        }
        self.last_unknown_font_fetch = Some(now);
        self.fetch_catalogue(effects);
    }

    /// Sends the queued list requests while a slot is free.
    fn pump(&mut self, effects: &mut Effects<'_>) {
        while self.list_requests.len() < GUILD_LISTS_IN_FLIGHT {
            let Some(guild) = self.queue.pop_front() else {
                return;
            };
            if let Some(entry) = self.guild_lists.get_mut(&guild)
                && *entry == GuildNameplates::Queued
            {
                *entry = GuildNameplates::Loading;
                let id = effects.api(ApiRequest::GuildNameplates(guild));
                self.list_requests.insert(id, guild);
            }
        }
    }
}

/// The catalogue as kept: its first [`CATALOGUE_NAMEPLATES_MAX`] banners and
/// [`NAME_FONTS_PER_INSTANCE_CEILING`] fonts, and its personal presets.
fn bounded_catalogue(catalogue: &CosmeticsCatalogue) -> CosmeticsCatalogue {
    CosmeticsCatalogue {
        nameplates: catalogue
            .nameplates
            .iter()
            .take(CATALOGUE_NAMEPLATES_MAX)
            .cloned()
            .collect(),
        fonts: catalogue
            .fonts
            .iter()
            .take(NAME_FONTS_PER_INSTANCE_CEILING)
            .cloned()
            .collect(),
        limits: catalogue.limits,
        personal_presets: catalogue.personal_presets.clone(),
    }
}

/// A community's list as kept: its first [`GUILD_LIST_MAX`] banners.
fn bounded_list(nameplates: &[Nameplate]) -> GuildNameplates {
    GuildNameplates::Loaded(nameplates.iter().take(GUILD_LIST_MAX).cloned().collect())
}

/// Whether a member payload of `event` wears a font that `catalogue` does not list.
fn wears_unknown_font(event: &GatewayEvent, catalogue: &CatalogueState) -> bool {
    let unknown = |member: &GuildMember| {
        member
            .cosmetics
            .as_ref()
            .and_then(|cosmetics| cosmetics.name_font.as_ref())
            .is_some_and(|font| !catalogue.knows_font(font.id))
    };
    match event {
        GatewayEvent::GuildMemberAdd { member, .. }
        | GatewayEvent::GuildMemberUpdate { member, .. } => unknown(member),
        GatewayEvent::GuildCreate(data) | GatewayEvent::GuildSync(data) => {
            data.members.iter().any(unknown)
        }
        GatewayEvent::GuildMemberListUpdate(update) => update.ops.iter().any(|op| match op {
            MemberListOp::Sync { items, .. } => items.iter().any(|item| match item {
                MemberListItem::Member(row) => unknown(&row.member),
                _ => false,
            }),
            MemberListOp::Unknown => false,
        }),
        _ => false,
    }
}
