//! The user's own name banners (personal name banners client plan, Task 4; spec §8.1, §8.2,
//! §8.4): the list and limits of `GET /users/@me/nameplates` ([`PersonalState`]), the user's
//! own choices per community (`GET /guilds/{g}/members/@me/cosmetics`,
//! [`Cosmetics::my_guild`]), the upload, replace and delete, and forgetting a member's own
//! banner that was replaced or removed ([`Effect::ForgetMedia`]).
//!
//! Everything here waits for the capability: without `Session::personal_nameplates` the store
//! keeps none of it, and without
//! [`App::personal_nameplates_live`](crate::App::personal_nameplates_live) it sends nothing
//! (the gate of `App::run` holds back anything that would still leave). With it:
//!
//! - `UserAction::LoadPersonalNameplates` (the card shows) asks for the list unless it is
//!   known or on its way, and forgets the card's last refusal; a `READY` forgets the list and
//!   asks again if the card had it; every upload, replace and delete answer keeps the list in
//!   step at once and asks for it again (its `worn_in_count`s), after the one on its way if
//!   any;
//! - `UserAction::LoadMyGuildCosmetics` (the sheet opens) asks for the user's choices there
//!   unless known or on their way; a `READY` forgets them all and asks again for those
//!   known, a save there forgets that
//!   community's and asks again, "everywhere" forgets them all and asks again for those known
//!   or on their way; an answer is taken only for a request still on its way (one a save
//!   overtook is older than the save);
//! - either load wanted while the connection is not live is sent once it is (its `READY`, or
//!   a `RESUMED`), so a card first shown offline does not stay "Loading";
//! - an upload or replace is checked first (the type, and the size against the list's
//!   `upload_max_bytes`); one write at a time; a refusal is kept for the card
//!   ([`Cosmetics::personal_error`]);
//! - a member payload (`READY`, `GUILD_CREATE`, member events, member list rows, the save's
//!   answer) that replaces or removes a member's `personal: true` banner, and the user's own
//!   replace and delete answers, forget its old pictures, memory and disk: one
//!   [`Effect::ForgetMedia`] per event with the still and the animation at both sizes a view
//!   asks for. A community or instance banner never does: its picture never changes.
//!
//! No log line here names a banner id, hash or URL (lesson b).

use std::collections::BTreeSet;

use flaxative_i18n::msg;
use fluxer_proto::gateway::member_list::MemberListOp;
use fluxer_proto::models::{
    NameplateRef, PERSONAL_NAMEPLATES_CEILING, PersonalLimits, PersonalNameplate,
};
use fluxer_proto::{Endpoints, GatewayEvent, GuildMember, Snowflake};
use url::Url;

use super::actions::{Write, refuse_image};
use super::{Cosmetics, CosmeticsCtx, CosmeticsError};
use crate::effect::{ApiRequest, Effect, Effects, MediaUrls};
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::EffectId;
use crate::media_urls::{nameplate_animated, nameplate_still};
use crate::selectors::cosmetics::{BANNER_REQUEST_SIZE, BANNER_REQUEST_SIZE_1X};

/// The text of [`CosmeticsError::Busy`] (spec §8.1, word for word).
pub const PERSONAL_BUSY: &str =
    msg!("Your old banner is still being removed. Try again in a moment.");

/// The text of [`CosmeticsError::MaxPersonal`]. New string: the spec names the error but not
/// its words; these follow the fork's own message for `MAX_PERSONAL_NAMEPLATES`
/// (`cosmetics.max_personal_nameplates_reached`).
pub const PERSONAL_MAX: &str = msg!("You've reached the maximum number of personal name banners.");

/// What the store knows of the user's own banners.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PersonalState {
    /// Not asked for since the last `READY` (or never).
    #[default]
    Unknown,
    /// Asked for; no answer yet.
    Loading,
    /// The server's answer, in slot order, one banner per slot, at most
    /// [`PERSONAL_NAMEPLATES_CEILING`].
    Loaded {
        nameplates: Vec<PersonalNameplate>,
        limits: PersonalLimits,
    },
    /// The request failed: asked again when the card next shows.
    Failed,
}

impl PersonalState {
    /// The banners and limits, once loaded.
    #[must_use]
    pub fn loaded(&self) -> Option<(&[PersonalNameplate], PersonalLimits)> {
        match self {
            Self::Loaded { nameplates, limits } => Some((nameplates, *limits)),
            _ => None,
        }
    }
}

/// The pictures a view asks for of `plate`: the still and the animation, at
/// [`BANNER_REQUEST_SIZE`] and [`BANNER_REQUEST_SIZE_1X`].
#[must_use]
pub fn banner_urls(endpoints: &Endpoints, plate: &NameplateRef) -> Vec<Url> {
    [BANNER_REQUEST_SIZE, BANNER_REQUEST_SIZE_1X]
        .into_iter()
        .flat_map(|size| {
            [
                nameplate_still(endpoints, plate, size),
                nameplate_animated(endpoints, plate, size),
            ]
        })
        .flatten()
        .collect()
}

/// The list as kept: slot order, one banner per slot, at most the ceiling.
fn kept(mut nameplates: Vec<PersonalNameplate>) -> Vec<PersonalNameplate> {
    nameplates.sort_by_key(|plate| plate.slot);
    nameplates.dedup_by_key(|plate| plate.slot);
    nameplates.truncate(usize::from(PERSONAL_NAMEPLATES_CEILING));
    nameplates
}

/// What one event forgets: the refs whose pictures go, deduplicated.
#[derive(Default)]
struct Forget(Vec<NameplateRef>);

impl Forget {
    fn add(&mut self, plate: &NameplateRef) {
        if !self.0.iter().any(|known| same_picture(known, plate)) {
            self.0.push(plate.clone());
        }
    }

    fn emit(self, endpoints: Option<&Endpoints>, effects: &mut Effects<'_>) {
        let Some(endpoints) = endpoints else {
            return;
        };
        let urls: BTreeSet<Url> = self
            .0
            .iter()
            .flat_map(|plate| banner_urls(endpoints, plate))
            .collect();
        if !urls.is_empty() {
            tracing::debug!(
                pictures = urls.len(),
                "forgetting a member's own banner that was replaced or removed"
            );
            effects.push(Effect::ForgetMedia(MediaUrls(urls.into_iter().collect())));
        }
    }
}

fn same_picture(a: &NameplateRef, b: &NameplateRef) -> bool {
    a.id == b.id && a.asset == b.asset
}

impl Cosmetics {
    /// Why the card's last upload, replace or delete was refused, until the next one or the
    /// card's next showing (`UserAction::LoadPersonalNameplates`).
    #[must_use]
    pub fn personal_error(&self) -> Option<&CosmeticsError> {
        self.personal_error.as_ref()
    }

    /// How many `UserAction::{Upload,Replace,Delete}PersonalNameplate` this store has taken,
    /// whether it sent, refused or ignored them ([`Cosmetics::banner_uploads`] of the "Your
    /// banner" card): the card notes it at its press, and only a snapshot past it closes or
    /// reopens the form.
    #[must_use]
    pub fn personal_writes(&self) -> u64 {
        self.personal_writes
    }

    /// How far the upload or replace of the user's own banner on its way is: bytes of the
    /// picked file sent, and its size (#1546). `None` when none is on its way.
    #[must_use]
    pub fn personal_progress(&self) -> Option<(u64, u64)> {
        let (id, size, sent) = self.personal_sending?;
        self.writes.contains_key(&id).then_some((sent, size))
    }

    /// Whether an upload, replace or delete of the user's own banner is on its way.
    #[must_use]
    pub fn personal_busy(&self) -> bool {
        self.writes.values().any(|write| {
            matches!(
                write,
                Write::PersonalUpload | Write::PersonalReplace(_) | Write::PersonalDelete(_)
            )
        })
    }

    /// Forgets the personal banner state (a `READY` without the feature): the answers still
    /// on their way find nothing to change. The writes on their way are forgotten too: no
    /// arm takes their answers while the feature is gone, so a kept one would hold
    /// [`Cosmetics::personal_busy`] true for good once a later `READY` grants it again.
    fn forget_personal(&mut self) {
        self.writes.retain(|_, write| {
            !matches!(
                write,
                Write::PersonalUpload | Write::PersonalReplace(_) | Write::PersonalDelete(_)
            )
        });
        self.personal = PersonalState::Unknown;
        self.my_guild.clear();
        self.personal_error = None;
        self.personal_sending = None;
        self.personal_request = None;
        self.personal_refresh = false;
        self.personal_last.clear();
        self.personal_wanted = false;
        self.my_guild_wanted.clear();
        self.my_guild_requests.clear();
        self.worn_personal.clear();
    }

    /// The personal banner events. The member cosmetics capability was checked.
    pub(crate) fn reduce_personal(
        &mut self,
        event: &CoreEvent,
        ctx: &CosmeticsCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        if let CoreEvent::User(
            UserAction::UploadPersonalNameplate { .. }
            | UserAction::ReplacePersonalNameplate { .. }
            | UserAction::DeletePersonalNameplate { .. },
        ) = event
        {
            self.personal_writes = self.personal_writes.wrapping_add(1);
        }
        if !ctx.personal {
            // Flag and preset banners use the user's own choices too (`flag`,
            // `flag_displayed`, `preset`, `preset_displayed`): without personal banners, that
            // part alone.
            let my_guild = std::mem::take(&mut self.my_guild);
            let requests = std::mem::take(&mut self.my_guild_requests);
            let wanted = std::mem::take(&mut self.my_guild_wanted);
            self.forget_personal();
            if ctx.flags || ctx.presets {
                self.my_guild = my_guild;
                self.my_guild_requests = requests;
                self.my_guild_wanted = wanted;
                self.reduce_my_guild_only(event, ctx, effects);
            }
            return;
        }
        let mut forget = Forget::default();
        match event {
            CoreEvent::Gateway(gateway) => self.on_gateway(gateway, ctx, &mut forget, effects),
            CoreEvent::User(action) => self.on_personal_action(action, ctx, effects),
            CoreEvent::Api(result) => self.on_personal_answer(result, ctx, &mut forget, effects),
            CoreEvent::EffectFailed { id, .. } => self.on_personal_failure(*id),
            CoreEvent::RequestProgress { id, sent, total } => {
                self.on_personal_progress(*id, *sent, *total);
            }
            _ => {}
        }
        if ctx.personal_live {
            self.send_wanted(ctx, effects);
        }
        // A picture another row or the user's own card still draws is not forgotten yet: it
        // goes with the last payload that stops showing it.
        forget.0.retain(|plate| !self.still_shown(plate));
        forget.emit(ctx.endpoints, effects);
    }

    /// Asks again for the user's own choices in `guild` when `member` is the user and those
    /// choices were known or asked for (see the member arms of the gateway reducers).
    fn own_member_changed(
        &mut self,
        guild: Snowflake,
        member: &GuildMember,
        ctx: &CosmeticsCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        if ctx.me != Some(member.user.id()) {
            return;
        }
        let asked = self.forget_my_guild(|known| known == guild);
        if asked.contains(&guild) {
            self.fetch_my_guild(guild, ctx, effects);
        }
    }

    /// The user's own choices in a community on a server with flag or preset banners and
    /// without personal ones: asked for, answered, forgotten at a READY and after a save.
    fn reduce_my_guild_only(
        &mut self,
        event: &CoreEvent,
        ctx: &CosmeticsCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::User(UserAction::LoadMyGuildCosmetics { guild }) => {
                if ctx.guilds.by_id.contains_key(guild) && !self.my_guild.contains_key(guild) {
                    self.fetch_my_guild(*guild, ctx, effects);
                }
            }
            CoreEvent::Gateway(
                GatewayEvent::GuildMemberAdd { guild_id, member }
                | GatewayEvent::GuildMemberUpdate { guild_id, member },
            ) => self.own_member_changed(*guild_id, member, ctx, effects),
            CoreEvent::Gateway(GatewayEvent::Ready(_)) => {
                let known: Vec<Snowflake> = self.my_guild.drain().map(|(guild, _)| guild).collect();
                self.my_guild_requests.clear();
                for guild in known {
                    self.fetch_my_guild(guild, ctx, effects);
                }
            }
            CoreEvent::Api(
                ApiResult::MyGuildCosmetics { .. }
                | ApiResult::MemberCosmeticsSaved { .. }
                | ApiResult::CosmeticsEverywhere { .. },
            ) => {
                let CoreEvent::Api(result) = event else {
                    return;
                };
                match result {
                    ApiResult::MyGuildCosmetics {
                        id,
                        guild_id,
                        cosmetics,
                    } => {
                        if self.my_guild_requests.remove(id) == Some(*guild_id)
                            && ctx.guilds.by_id.contains_key(guild_id)
                        {
                            self.my_guild.insert(*guild_id, cosmetics.clone());
                        }
                    }
                    ApiResult::MemberCosmeticsSaved { guild_id, .. } => {
                        let asked = self.forget_my_guild(|guild| guild == *guild_id);
                        if asked.contains(guild_id) {
                            self.fetch_my_guild(*guild_id, ctx, effects);
                        }
                    }
                    _ => {
                        for guild in self.forget_my_guild(|_| true) {
                            self.fetch_my_guild(guild, ctx, effects);
                        }
                    }
                }
            }
            CoreEvent::EffectFailed { id, .. } => {
                self.my_guild_requests.remove(id);
            }
            _ => {}
        }
        if ctx.flags_live || ctx.presets_live {
            for guild in std::mem::take(&mut self.my_guild_wanted) {
                self.fetch_my_guild(guild, ctx, effects);
            }
        }
    }

    /// The connection is live: what the card or the sheet wanted while it was not goes now.
    fn send_wanted(&mut self, ctx: &CosmeticsCtx<'_>, effects: &mut Effects<'_>) {
        if self.personal_wanted {
            self.fetch_personal(ctx, effects);
        }
        for guild in std::mem::take(&mut self.my_guild_wanted) {
            if ctx.guilds.by_id.contains_key(&guild) && !self.my_guild.contains_key(&guild) {
                self.fetch_my_guild(guild, ctx, effects);
            }
        }
    }

    /// The pictures of every member's own banner this store still shows (the members' rows
    /// and the user's own list), as `endpoints` names them: what a forget of another
    /// account's store on the same instance leaves in the shared image cache (#1522).
    #[must_use]
    pub fn personal_urls_shown(&self, endpoints: &Endpoints) -> BTreeSet<Url> {
        let own = self
            .personal
            .loaded()
            .map(|(nameplates, _)| nameplates)
            .unwrap_or_default()
            .iter()
            .map(PersonalNameplate::nameplate_ref);
        self.worn_personal
            .values()
            .cloned()
            .chain(own)
            .flat_map(|plate| banner_urls(endpoints, &plate))
            .collect()
    }

    /// Whether a row of the store (a member's own banner in any community) or the user's own
    /// list still shows the picture of `plate`.
    fn still_shown(&self, plate: &NameplateRef) -> bool {
        self.worn_personal
            .values()
            .any(|worn| same_picture(worn, plate))
            || self.personal.loaded().is_some_and(|(nameplates, _)| {
                nameplates
                    .iter()
                    .any(|mine| same_picture(&mine.nameplate_ref(), plate))
            })
    }

    fn on_gateway(
        &mut self,
        event: &GatewayEvent,
        ctx: &CosmeticsCtx<'_>,
        forget: &mut Forget,
        effects: &mut Effects<'_>,
    ) {
        match event {
            GatewayEvent::Ready(ready) => {
                // Another session: asked again when needed, at once for a card that had it.
                let had = self.personal != PersonalState::Unknown;
                if let Some((nameplates, _)) = self.personal.loaded() {
                    self.personal_last = nameplates
                        .iter()
                        .map(PersonalNameplate::nameplate_ref)
                        .collect();
                }
                self.personal = PersonalState::Unknown;
                self.personal_refresh = false;
                if had {
                    self.fetch_personal(ctx, effects);
                }
                // The choices known are asked for again at once: an open sheet would
                // otherwise fall back to the member object, which cannot say why a banner is
                // not shown.
                let known: Vec<Snowflake> = self.my_guild.drain().map(|(guild, _)| guild).collect();
                for guild in known {
                    self.fetch_my_guild(guild, ctx, effects);
                }
                for data in &ready.guilds {
                    for member in &data.members {
                        self.seen(data.id, member, forget);
                    }
                }
            }
            GatewayEvent::GuildCreate(data) | GatewayEvent::GuildSync(data) => {
                for member in &data.members {
                    self.seen(data.id, member, forget);
                }
            }
            GatewayEvent::GuildMemberAdd { guild_id, member }
            | GatewayEvent::GuildMemberUpdate { guild_id, member } => {
                self.seen(*guild_id, member, forget);
                // The user's own member changed: what is known of their own choices there
                // may be out of date ("Use in all communities" answers at once and applies
                // later, so the choices fetched after its answer are the OLD ones; another
                // device or a moderator's reset changes them too). Ask again, if they were
                // known or asked for, so the sheet shows what is really worn.
                self.own_member_changed(*guild_id, member, ctx, effects);
            }
            // A member who left still wears the banner elsewhere: nothing is forgotten.
            GatewayEvent::GuildMemberRemove { guild_id, user } => {
                self.worn_personal.remove(&(*guild_id, user.id()));
            }
            GatewayEvent::GuildMemberListUpdate(update) => {
                for op in &update.ops {
                    if let MemberListOp::Sync { .. } = op {
                        for row in crate::guilds::member_rows(op) {
                            self.seen(update.guild_id, &row.member, forget);
                        }
                    }
                }
            }
            GatewayEvent::GuildDelete {
                id,
                unavailable: false,
            } => {
                self.worn_personal.retain(|(guild, _), _| guild != id);
                self.my_guild.remove(id);
            }
            _ => {}
        }
    }

    /// A payload of `member` in `guild`: a personal banner it no longer shows (another
    /// picture, another banner, or none) is forgotten.
    fn seen(&mut self, guild: Snowflake, member: &GuildMember, forget: &mut Forget) {
        let key = (guild, member.user.id());
        let shown = member
            .cosmetics
            .as_ref()
            .and_then(|cosmetics| cosmetics.nameplate.as_ref());
        if let Some(old) = self.worn_personal.get(&key)
            && !shown.is_some_and(|shown| same_picture(old, shown))
        {
            forget.add(old);
        }
        match shown {
            Some(plate) if plate.personal => {
                self.worn_personal.insert(key, plate.clone());
            }
            _ => {
                self.worn_personal.remove(&key);
            }
        }
    }

    fn on_personal_action(
        &mut self,
        action: &UserAction,
        ctx: &CosmeticsCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::LoadPersonalNameplates => {
                self.personal_error = None;
                if matches!(
                    self.personal,
                    PersonalState::Unknown | PersonalState::Failed
                ) {
                    self.fetch_personal(ctx, effects);
                }
            }
            UserAction::LoadMyGuildCosmetics { guild } => {
                if ctx.guilds.by_id.contains_key(guild) && !self.my_guild.contains_key(guild) {
                    self.fetch_my_guild(*guild, ctx, effects);
                }
            }
            UserAction::UploadPersonalNameplate { file } => {
                if !self.may_write(ctx) {
                    return;
                }
                if let Some(refusal) = refuse_image(file, self.upload_limit()) {
                    self.personal_error = Some(CosmeticsError::Other(refusal));
                    return;
                }
                self.personal_error = None;
                let id = effects.api(ApiRequest::UploadPersonalNameplate { file: file.clone() });
                self.writes.insert(id, Write::PersonalUpload);
                self.personal_sending = Some((id, file.size, 0));
            }
            UserAction::ReplacePersonalNameplate { slot, file } => {
                if !self.may_write(ctx) {
                    return;
                }
                if let Some(refusal) = refuse_image(file, self.upload_limit()) {
                    self.personal_error = Some(CosmeticsError::Other(refusal));
                    return;
                }
                self.personal_error = None;
                let id = effects.api(ApiRequest::ReplacePersonalNameplate {
                    slot: *slot,
                    file: file.clone(),
                });
                self.writes.insert(id, Write::PersonalReplace(*slot));
                self.personal_sending = Some((id, file.size, 0));
            }
            UserAction::DeletePersonalNameplate { slot } => {
                if !self.may_write(ctx) {
                    return;
                }
                self.personal_error = None;
                let id = effects.api(ApiRequest::DeletePersonalNameplate { slot: *slot });
                self.writes.insert(id, Write::PersonalDelete(*slot));
            }
            _ => {}
        }
    }

    /// A write may go: live, and none on its way (the card's buttons wait for it).
    fn may_write(&self, ctx: &CosmeticsCtx<'_>) -> bool {
        ctx.personal_live && !self.personal_busy()
    }

    /// The largest upload: the list's, else the server's default.
    fn upload_limit(&self) -> u64 {
        self.personal
            .loaded()
            .map_or(PersonalLimits::default(), |(_, limits)| limits)
            .upload_max_bytes
    }

    /// Asks for the list unless that is on its way; with one on its way, its answer is taken
    /// and the list asked for again.
    fn fetch_personal(&mut self, ctx: &CosmeticsCtx<'_>, effects: &mut Effects<'_>) {
        if !ctx.personal_live {
            self.personal_wanted = true;
            return;
        }
        self.personal_wanted = false;
        if self.personal_request.is_some() {
            self.personal_refresh = true;
            return;
        }
        self.personal_request = Some(effects.api(ApiRequest::PersonalNameplates));
        if matches!(
            self.personal,
            PersonalState::Unknown | PersonalState::Failed
        ) {
            self.personal = PersonalState::Loading;
        }
    }

    /// Forgets the user's choices known or on their way in the communities `which` names,
    /// and gives those communities, so that the caller asks again.
    fn forget_my_guild(&mut self, which: impl Fn(Snowflake) -> bool) -> BTreeSet<Snowflake> {
        let mut asked: BTreeSet<Snowflake> = self
            .my_guild
            .keys()
            .copied()
            .filter(|guild| which(*guild))
            .collect();
        self.my_guild.retain(|guild, _| !which(*guild));
        self.my_guild_requests.retain(|_, guild| {
            if which(*guild) {
                asked.insert(*guild);
                false
            } else {
                true
            }
        });
        asked
    }

    fn fetch_my_guild(
        &mut self,
        guild: Snowflake,
        ctx: &CosmeticsCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        // Its route is the personal, flag and preset banners' (`flag`, `flag_displayed`,
        // `preset`, `preset_displayed`).
        if !ctx.personal_live && !ctx.flags_live && !ctx.presets_live {
            self.my_guild_wanted.insert(guild);
            return;
        }
        if self.my_guild_requests.values().any(|asked| *asked == guild) {
            return;
        }
        let id = effects.api(ApiRequest::MyGuildCosmetics { guild_id: guild });
        self.my_guild_requests.insert(id, guild);
    }

    fn on_personal_answer(
        &mut self,
        result: &ApiResult,
        ctx: &CosmeticsCtx<'_>,
        forget: &mut Forget,
        effects: &mut Effects<'_>,
    ) {
        match result {
            // Matched by nothing but the one request on its way (only this account's runtime
            // sends it). One sent before a write's answer, or before a `READY`, may predate
            // that: it is dropped and the list asked for again, so a deleted banner or an old
            // picture never comes back.
            ApiResult::PersonalNameplates(list) => {
                self.personal_request = None;
                if std::mem::take(&mut self.personal_refresh) {
                    self.fetch_personal(ctx, effects);
                    return;
                }
                let nameplates = kept(list.nameplates.clone());
                let before = match self.personal.loaded() {
                    Some((known, _)) => {
                        known.iter().map(PersonalNameplate::nameplate_ref).collect()
                    }
                    None => std::mem::take(&mut self.personal_last),
                };
                self.personal_last.clear();
                for old in &before {
                    if !nameplates
                        .iter()
                        .any(|plate| same_picture(&plate.nameplate_ref(), old))
                    {
                        forget.add(old);
                    }
                }
                self.personal = PersonalState::Loaded {
                    nameplates,
                    limits: list.limits,
                };
            }
            ApiResult::PersonalNameplateUploaded { id, nameplate } => {
                if self.writes.remove(id).is_none() {
                    return;
                }
                self.put(nameplate, forget);
                self.fetch_personal(ctx, effects);
            }
            ApiResult::PersonalNameplateReplaced { id, nameplate } => {
                if self.writes.remove(id).is_none() {
                    return;
                }
                self.put(nameplate, forget);
                self.fetch_personal(ctx, effects);
            }
            ApiResult::PersonalNameplateDeleted { id, slot } => {
                if self.writes.remove(id).is_none() {
                    return;
                }
                if let PersonalState::Loaded { nameplates, .. } = &mut self.personal
                    && let Some(index) = nameplates.iter().position(|plate| plate.slot == *slot)
                {
                    let gone = nameplates.remove(index);
                    forget.add(&gone.nameplate_ref());
                    for mine in self.my_guild.values_mut() {
                        if mine.personal_nameplate_id == Some(gone.id) {
                            mine.personal_nameplate_id = None;
                        }
                    }
                }
                self.fetch_personal(ctx, effects);
            }
            // Only the answer of a request still on its way: one a save (or "everywhere")
            // overtook was dropped from the list, and its answer is older than the save.
            ApiResult::MyGuildCosmetics {
                id,
                guild_id,
                cosmetics,
            } => {
                if self.my_guild_requests.remove(id) != Some(*guild_id) {
                    return;
                }
                if ctx.guilds.by_id.contains_key(guild_id) {
                    self.my_guild.insert(*guild_id, cosmetics.clone());
                }
            }
            // A save changes the choices there; its member object is a payload like any. The
            // choices known or on their way there are older: asked for again.
            ApiResult::MemberCosmeticsSaved {
                guild_id, member, ..
            } => {
                self.seen(*guild_id, member, forget);
                let asked = self.forget_my_guild(|guild| guild == *guild_id);
                if asked.contains(guild_id) {
                    self.fetch_my_guild(*guild_id, ctx, effects);
                }
            }
            ApiResult::CosmeticsEverywhere { .. } => {
                for guild in self.forget_my_guild(|_| true) {
                    self.fetch_my_guild(guild, ctx, effects);
                }
            }
            _ => {}
        }
    }

    /// An upload or replace answer: the banner in its slot at once, the old picture of that
    /// slot forgotten.
    fn put(&mut self, nameplate: &PersonalNameplate, forget: &mut Forget) {
        let PersonalState::Loaded { nameplates, .. } = &mut self.personal else {
            return;
        };
        match nameplates
            .iter_mut()
            .find(|plate| plate.slot == nameplate.slot)
        {
            Some(known) => {
                let old = known.nameplate_ref();
                if !same_picture(&old, &nameplate.nameplate_ref()) {
                    forget.add(&old);
                }
                *known = nameplate.clone();
            }
            None => {
                nameplates.push(nameplate.clone());
                *nameplates = kept(std::mem::take(nameplates));
            }
        }
    }

    /// The request body of the upload on its way moved: the share of the body sent, as bytes
    /// of the picked file (the body is its `data:` URI, a third larger).
    fn on_personal_progress(&mut self, id: EffectId, sent: u64, total: u64) {
        let Some((sending, size, done)) = self.personal_sending.as_mut() else {
            return;
        };
        if *sending != id || total == 0 {
            return;
        }
        let share = u128::from(sent.min(total)) * u128::from(*size) / u128::from(total);
        // Never back: the runtime's reports do not decrease, and the share keeps that.
        *done = (*done).max(u64::try_from(share).unwrap_or(*size));
    }

    fn on_personal_failure(&mut self, id: EffectId) {
        if self.personal_request == Some(id) {
            self.personal_request = None;
            self.personal_refresh = false;
            if self.personal == PersonalState::Loading {
                self.personal = PersonalState::Failed;
            }
        }
        self.my_guild_requests.remove(&id);
    }
}
