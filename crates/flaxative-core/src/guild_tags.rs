//! Community tags (#1530): a community's short tag and badge, worn by its members after their
//! name.
//!
//! What is stored where:
//!
//! - the tag a user wears is on the user ([`UserPartial::tag`](fluxer_proto::UserPartial)),
//!   merged by [`Users`](crate::users::Users) (a copy without the key keeps a known tag), and on
//!   the session's own user;
//! - a community's own tag is on its guild (`Guild::tag`), with `nameplate_flags` bit 3 (hide
//!   other communities' tags inside it);
//! - `GUILD_TAG_UPDATE` changes the three ([`Users::apply_tag_update`](crate::users::Users),
//!   the guild, the session's user) and drops the cached card here;
//! - [`GuildTags`] holds what this module adds: the tag cards fetched this session, and the
//!   requests on their way with their failures.
//!
//! The capability rule (as flag banners'): nothing here shows without
//! [`App::guild_tags_shown`] (a payload's tag is ignored), and nothing is sent without
//! [`App::guild_tags_live`] (`effect::gate_tags` drops what slips through).
//!
//! The chip ([`tag_chip`]) is what the views draw after a name: the worn tag of the user, in
//! the context of a community (`context_guild`) whose bit 3 hides other communities' tags,
//! unless the user turned "Show community tags" off. Its text is bounded here
//! ([`bounded_text`]): at most [`TAG_TEXT_MAX`] clusters, without control or format characters.

use std::collections::HashMap;
use std::fmt;

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::{
    GuildTagCard, GuildTagRequest, TAG_TEXT_MAX, TagBadge, UserTag, WearGuildTagRequest,
};
use fluxer_proto::{GatewayEvent, Snowflake};

use crate::app::App;
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::EffectId;
use crate::media_urls::MediaImage;

/// What the user does with community tags.
#[derive(Clone, PartialEq, Eq)]
pub enum GuildTagAction {
    /// A chip was clicked: its tag card opens, fetched unless this session has it.
    OpenCard { guild_id: Snowflake },
    /// Settings → Profile → "Community tag": wear this community's tag (`None`: none).
    Wear(Option<Snowflake>),
    /// Community settings → Tag → "Save".
    Save {
        guild_id: Snowflake,
        text: String,
        badge: Option<TagBadge>,
        invite_code: Option<String>,
    },
    /// Community settings → Tag → "Remove tag".
    Remove { guild_id: Snowflake },
    /// The failure line was dismissed (or the screen left).
    DismissErrors,
}

impl fmt::Debug for GuildTagAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OpenCard { .. } => f.write_str("OpenCard"),
            Self::Wear(guild) => write!(f, "Wear({})", guild.is_some()),
            Self::Save { badge, .. } => write!(f, "Save(badge: {badge:?})"),
            Self::Remove { .. } => f.write_str("Remove"),
            Self::DismissErrors => f.write_str("DismissErrors"),
        }
    }
}

/// A tag card as fetched this session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardFetch {
    /// On its way.
    Loading,
    Ready(Box<GuildTagCard>),
    /// 404: the community has no tag (any more).
    NotFound,
    /// Anything else; opening the card again asks again.
    Failed,
}

/// The community tag state of an account.
#[derive(Clone, Debug, Default)]
pub struct GuildTags {
    /// The cards fetched this session, by community; dropped at READY, at the community's
    /// `GUILD_TAG_UPDATE` or `GUILD_UPDATE`, and at logout.
    pub cards: HashMap<Snowflake, CardFetch>,
    card_requests: HashMap<EffectId, Snowflake>,
    /// The wear request on its way, and the community it wears (`None`: none).
    wearing: Option<(EffectId, Option<Snowflake>)>,
    /// Why the last wear failed.
    pub wear_error: Option<String>,
    /// The community tag save (or removal) on its way.
    saving: Option<(EffectId, Snowflake)>,
    /// Why the last save of a community's tag failed, and the community.
    pub save_error: Option<(Snowflake, String)>,
    /// The community whose tag the user chose (`Some(None)`: none), as `GET
    /// /users/@me/guild-tag` or the wear answer last said; `None` until one of them answered.
    /// The Profile selector reads it before the own user, whose READY and `USER_UPDATE` say
    /// `null` while the profile is hidden or restricted.
    pub chosen: Option<Option<Snowflake>>,
    /// `GET /users/@me/guild-tag` on its way.
    choice_request: Option<EffectId>,
}

impl GuildTags {
    /// Whether the wear request is on its way, and what it wears.
    #[must_use]
    pub fn wearing(&self) -> Option<Option<Snowflake>> {
        self.wearing.map(|(_, guild)| guild)
    }

    /// Whether a save of `guild_id`'s tag is on its way.
    #[must_use]
    pub fn saving(&self, guild_id: Snowflake) -> bool {
        self.saving.is_some_and(|(_, guild)| guild == guild_id)
    }

    /// Forgets everything (logout).
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// `opened_profile`: this event opens Settings → My Profile, whose selector asks the
    /// server for the user's choice (when live).
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        live: bool,
        opened_profile: bool,
        effects: &mut Effects<'_>,
    ) {
        if opened_profile && live && self.choice_request.is_none() {
            self.choice_request = Some(effects.api(ApiRequest::OwnGuildTag));
        }
        match event {
            CoreEvent::User(UserAction::GuildTags(action)) => self.on_action(action, live, effects),
            CoreEvent::Api(result) => self.on_api(result),
            CoreEvent::EffectFailed { id, error } => self.on_failed(*id, error),
            CoreEvent::Gateway(GatewayEvent::Ready(_)) => {
                self.cards.clear();
                self.card_requests.clear();
                // A request of the connection before is answered or lost; ask again next time.
                self.choice_request = None;
            }
            CoreEvent::Gateway(GatewayEvent::GuildTagUpdate(update)) => {
                self.cards.remove(&update.guild_id);
            }
            // A tag worn from elsewhere. `null` there may only mean a hidden profile: the
            // choice held stays until the selector asks again.
            CoreEvent::Gateway(GatewayEvent::UserUpdate(user)) => {
                if let Some(Some(tag)) = &user.tag {
                    self.chosen = Some(Some(tag.guild_id));
                }
            }
            CoreEvent::Gateway(GatewayEvent::GuildUpdate(guild)) => {
                self.cards.remove(&guild.id);
            }
            _ => {}
        }
    }

    fn on_action(&mut self, action: &GuildTagAction, live: bool, effects: &mut Effects<'_>) {
        if !live {
            // Not partly saved, not asked: the views show nothing to press meanwhile.
            return;
        }
        match action {
            GuildTagAction::OpenCard { guild_id } => {
                if matches!(
                    self.cards.get(guild_id),
                    Some(CardFetch::Loading | CardFetch::Ready(_) | CardFetch::NotFound)
                ) {
                    return;
                }
                self.cards.insert(*guild_id, CardFetch::Loading);
                let id = effects.api(ApiRequest::GuildTagCard {
                    guild_id: *guild_id,
                });
                self.card_requests.insert(id, *guild_id);
            }
            GuildTagAction::Wear(guild_id) => {
                if self.wearing.is_some() {
                    return;
                }
                self.wear_error = None;
                let id = effects.api(ApiRequest::WearGuildTag(WearGuildTagRequest {
                    guild_id: *guild_id,
                }));
                self.wearing = Some((id, *guild_id));
            }
            GuildTagAction::Save {
                guild_id,
                text,
                badge,
                invite_code,
            } => {
                if self.saving.is_some() || fluxer_proto::models::check_tag_text(text).is_err() {
                    return;
                }
                self.save_error = None;
                let id = effects.api(ApiRequest::SetGuildTag {
                    guild_id: *guild_id,
                    request: Box::new(GuildTagRequest {
                        text: text.clone(),
                        badge: badge.clone(),
                        invite_code: invite_code.clone(),
                    }),
                });
                self.saving = Some((id, *guild_id));
            }
            GuildTagAction::Remove { guild_id } => {
                if self.saving.is_some() {
                    return;
                }
                self.save_error = None;
                let id = effects.api(ApiRequest::RemoveGuildTag {
                    guild_id: *guild_id,
                });
                self.saving = Some((id, *guild_id));
            }
            GuildTagAction::DismissErrors => {
                self.wear_error = None;
                self.save_error = None;
            }
        }
    }

    fn on_api(&mut self, result: &ApiResult) {
        match result {
            ApiResult::GuildTagCard { id, guild_id, card } => {
                if self.card_requests.remove(id).is_some() {
                    self.cards.insert(*guild_id, CardFetch::Ready(card.clone()));
                }
            }
            ApiResult::GuildTagWorn { id, tag } => {
                if self.wearing.is_some_and(|(sent, _)| sent == *id) {
                    self.wearing = None;
                }
                if let Some(tag) = tag {
                    self.chosen = Some(tag.as_ref().map(|tag| tag.guild_id));
                }
            }
            ApiResult::OwnGuildTag { id, tag } if self.choice_request == Some(*id) => {
                self.choice_request = None;
                if let Some(tag) = tag {
                    self.chosen = Some(tag.as_ref().map(|tag| tag.guild_id));
                }
            }
            ApiResult::GuildTagSaved { id, guild_id }
                if self.saving.is_some_and(|(sent, _)| sent == *id) =>
            {
                self.saving = None;
                self.cards.remove(guild_id);
            }
            _ => {}
        }
    }

    fn on_failed(&mut self, id: EffectId, error: &CoreError) {
        if self.choice_request == Some(id) {
            // The selector keeps what the own user says.
            self.choice_request = None;
        }
        if let Some(guild_id) = self.card_requests.remove(&id) {
            let fetch = match error {
                CoreError::Http { status: 404, .. } => CardFetch::NotFound,
                _ => CardFetch::Failed,
            };
            self.cards.insert(guild_id, fetch);
        }
        if self.wearing.is_some_and(|(sent, _)| sent == id) {
            self.wearing = None;
            self.wear_error = Some(wear_failure(error));
        }
        if let Some((sent, guild_id)) = self.saving
            && sent == id
        {
            self.saving = None;
            self.save_error = Some((guild_id, save_failure(error)));
        }
    }
}

/// What a refused wear says (the fork's refusals, `fixtures/guild_tags/README.md`).
pub const WEAR_NOT_MEMBER: &str = msg!("You're not a member of that community any more.");
pub const WEAR_NO_TAG: &str = msg!("That community has no tag any more.");
pub const WEAR_NOT_ALLOWED: &str = msg!("You can't wear a community tag on this instance.");
/// What a refused save of a community's tag says.
pub const SAVE_NOT_ALLOWED: &str = msg!("You need Manage Community to change its tag.");
pub const SAVE_BADGE_NOT_HERE: &str =
    msg!("That emoji isn't one of this community's any more. Pick another badge.");
pub const SAVE_BADGE_NOT_EMOJI: &str = msg!("That badge isn't a single emoji. Pick another one.");
pub const SAVE_REFUSED: &str = msg!(
    "The server refused this tag. Check the text, and pick an invite that never expires and has no use limit."
);
pub const SAVE_NO_COMMUNITY: &str = msg!("This community is not available.");

fn rate_limited(retry_after: std::time::Duration) -> String {
    // Always "seconds", as before (the original's plural would say "1 second").
    tf!(
        msg!("{seconds, plural, other {You're doing that too often. Try again in # seconds.}}"),
        seconds = retry_after.as_secs().max(1)
    )
}

/// The line a refused `PUT /users/@me/guild-tag` shows: 404 `UNKNOWN_GUILD` (not a member),
/// 400 (`guild_id: INVALID_FORMAT`: no tag), 403 (the feature or a trait), a 429's wait.
fn wear_failure(error: &CoreError) -> String {
    match error {
        CoreError::RateLimited { retry_after } => rate_limited(*retry_after),
        CoreError::Http { status: 404, .. } => t(WEAR_NOT_MEMBER).to_owned(),
        CoreError::Http { status: 400, .. } => t(WEAR_NO_TAG).to_owned(),
        CoreError::Http { status: 403, .. } => t(WEAR_NOT_ALLOWED).to_owned(),
        other => generic_failure(other),
    }
}

/// The line a refused `PUT` or `DELETE /guilds/{g}/tag` shows: the badge codes, any other
/// validation refusal, 403, 404, a 429's wait.
fn save_failure(error: &CoreError) -> String {
    match error {
        CoreError::RateLimited { retry_after } => rate_limited(*retry_after),
        CoreError::Http {
            code: Some(code), ..
        } if code == "CUSTOM_EMOJI_NOT_FOUND" => t(SAVE_BADGE_NOT_HERE).to_owned(),
        CoreError::Http {
            code: Some(code), ..
        } if code == "NOT_A_VALID_UNICODE_EMOJI" => t(SAVE_BADGE_NOT_EMOJI).to_owned(),
        CoreError::Http { status: 400, .. } => t(SAVE_REFUSED).to_owned(),
        CoreError::Http { status: 403, .. } => t(SAVE_NOT_ALLOWED).to_owned(),
        CoreError::Http { status: 404, .. } => t(SAVE_NO_COMMUNITY).to_owned(),
        other => generic_failure(other),
    }
}

fn generic_failure(error: &CoreError) -> String {
    match error {
        CoreError::Http { message, .. } if !message.trim().is_empty() => {
            message.chars().take(200).collect()
        }
        CoreError::Other(text) => text.clone(),
        _ => t(msg!("Something went wrong. Try again.")).to_owned(),
    }
}

/// What a view draws after a name: the badge and the bounded text, and what its tooltip and
/// click name. Its `Debug` names no community and no text.
#[derive(Clone, PartialEq, Eq)]
pub struct TagChip {
    /// The community whose tag it is (the click opens its card).
    pub guild_id: Snowflake,
    /// The text as shown ([`bounded_text`]).
    pub text: String,
    pub badge: Option<TagBadge>,
    /// The tooltip: the community's name when the user is in it, else the text.
    pub tooltip: String,
}

impl fmt::Debug for TagChip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TagChip")
            .field(
                "text",
                &format_args!("<{} chars>", self.text.chars().count()),
            )
            .field("badge", &self.badge)
            .finish_non_exhaustive()
    }
}

/// "Show community tags" (Accessibility): on until the settings arrive.
#[must_use]
pub fn tags_switched_on(app: &App) -> bool {
    app.machine
        .settings
        .as_ref()
        .is_none_or(|settings| settings.accessibility.show_community_tags)
}

/// The chip shown after `user_id`'s name in `context_guild` (`None`: a DM, the friends list, a
/// profile seen outside a community). `fallback` is the copy of the user the view has (a
/// message's author) for a user the store does not hold.
///
/// `None` without the capability ([`App::guild_tags_shown`]), with "Show community tags" off,
/// without a worn tag, when `context_guild` hides other communities' tags (bit 3) and the tag
/// is another's, and when nothing of the text is left to show.
#[must_use]
pub fn tag_chip(
    app: &App,
    user_id: Snowflake,
    fallback: Option<&fluxer_proto::UserPartial>,
    context_guild: Option<Snowflake>,
) -> Option<TagChip> {
    if !app.guild_tags_shown() || !tags_switched_on(app) {
        return None;
    }
    let tag = match app.users.get(user_id) {
        Some(user) => user.worn_tag(),
        None => fallback.and_then(fluxer_proto::UserPartial::worn_tag),
    }?;
    chip_in(app, tag, context_guild)
}

/// [`tag_chip`] for a tag already in hand (the own user's, a preview).
#[must_use]
pub fn chip_in(app: &App, tag: &UserTag, context_guild: Option<Snowflake>) -> Option<TagChip> {
    if let Some(context) = context_guild
        && context != tag.guild_id
        && app
            .guilds
            .by_id
            .get(&context)
            .is_some_and(|record| record.guild.nameplate_flags.hide_other_tags())
    {
        return None;
    }
    // The server's rule: a community the client holds is the authoritative copy of its tag
    // (the user object may carry the text from before an edit); `null` there shows nothing.
    let held = app.guilds.by_id.get(&tag.guild_id);
    let (text, badge) = match held {
        Some(record) => {
            let current = record.guild.tag.as_ref()?;
            (current.text.as_str(), current.badge.clone())
        }
        None => (tag.text.as_str(), tag.badge.clone()),
    };
    let text = bounded_text(text)?;
    let tooltip = held
        .map(|record| record.guild.name.clone())
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| text.clone());
    Some(TagChip {
        guild_id: tag.guild_id,
        text,
        badge,
        tooltip,
    })
}

/// The longest run of marks kept on one cluster: more is dropped (stacked diacritics).
const MARKS_PER_CLUSTER: usize = 2;

/// What of a tag's `text` is shown: control and format characters (bidirectional overrides,
/// zero-width characters, the BOM, the soft hyphen) dropped, then at most [`TAG_TEXT_MAX`]
/// clusters (a character and up to [`MARKS_PER_CLUSTER`] combining marks or variation
/// selectors after it; a mark with nothing before it is dropped). `None` when nothing is left.
#[must_use]
pub fn bounded_text(text: &str) -> Option<String> {
    let mut shown = String::new();
    let mut clusters = 0;
    let mut marks = 0;
    for c in text.chars() {
        if c.is_control() || is_format(c) || c.is_whitespace() {
            continue;
        }
        if is_mark(c) {
            if clusters == 0 || marks >= MARKS_PER_CLUSTER {
                continue;
            }
            marks += 1;
            shown.push(c);
            continue;
        }
        if clusters == TAG_TEXT_MAX {
            break;
        }
        clusters += 1;
        marks = 0;
        shown.push(c);
    }
    (!shown.is_empty()).then_some(shown)
}

/// Format characters (`Cf`) a tag's text must not carry: invisible, or turning the text
/// around the chip.
fn is_format(c: char) -> bool {
    matches!(c,
        '\u{00AD}' | '\u{061C}' | '\u{180E}'
        | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{206F}'
        | '\u{FEFF}'
        | '\u{FFF9}'..='\u{FFFB}'
        | '\u{1D173}'..='\u{1D17A}'
        | '\u{E0000}'..='\u{E007F}')
}

/// Combining marks and variation selectors: part of the cluster before them.
fn is_mark(c: char) -> bool {
    matches!(c,
        '\u{0300}'..='\u{036F}'
        | '\u{0483}'..='\u{0489}'
        | '\u{0591}'..='\u{05BD}'
        | '\u{0610}'..='\u{061A}'
        | '\u{064B}'..='\u{065F}'
        | '\u{0900}'..='\u{0903}'
        | '\u{093A}'..='\u{094F}'
        | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}'
        | '\u{20D0}'..='\u{20FF}'
        | '\u{3099}'..='\u{309A}'
        | '\u{FE00}'..='\u{FE0F}'
        | '\u{FE20}'..='\u{FE2F}'
        | '\u{E0100}'..='\u{E01EF}')
}

/// One community the user may wear the tag of (Settings → Profile → "Community tag").
#[derive(Clone, PartialEq, Eq)]
pub struct WearOption {
    pub guild_id: Snowflake,
    pub name: String,
    /// Its icon (`None`: the acronym is drawn).
    pub icon: Option<MediaImage>,
    /// The chip as it would show.
    pub chip: TagChip,
}

impl fmt::Debug for WearOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WearOption")
            .field("chip", &self.chip)
            .finish_non_exhaustive()
    }
}

/// Settings → Profile → "Community tag".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WearModel {
    /// The communities the user is in that have a tag, in rail order.
    pub options: Vec<WearOption>,
    /// The community whose tag the user chose (`None`: none): what `GET
    /// /users/@me/guild-tag` or the last wear answer said, else what their own user says.
    pub worn: Option<Snowflake>,
    /// The wear request on its way, and what it wears.
    pub pending: Option<Option<Snowflake>>,
    pub error: Option<String>,
    /// Whether a choice can be saved now ([`App::guild_tags_live`]); the choices are disabled
    /// otherwise.
    pub live: bool,
}

/// The "Community tag" section of Settings → Profile; `None` without the capability.
#[must_use]
pub fn wear_model(app: &App) -> Option<WearModel> {
    if !app.guild_tags_shown() {
        return None;
    }
    let endpoints = match &app.session.auth {
        crate::session::Auth::LoggedIn { endpoints, .. } => Some(endpoints),
        _ => None,
    };
    let options = crate::selectors::sidebar::guild_order(app)
        .into_iter()
        .filter_map(|guild_id| {
            let record = app.guilds.by_id.get(&guild_id)?;
            let tag = record.guild.tag.as_ref()?;
            let text = bounded_text(&tag.text)?;
            Some(WearOption {
                guild_id,
                name: record.guild.name.clone(),
                icon: endpoints.and_then(|endpoints| {
                    crate::media_urls::guild_icon(endpoints, guild_id, record.guild.icon.as_deref())
                }),
                chip: TagChip {
                    guild_id,
                    text,
                    badge: tag.badge.clone(),
                    tooltip: record.guild.name.clone(),
                },
            })
        })
        .collect();
    let worn = app.guild_tags.chosen.unwrap_or_else(|| {
        app.session
            .user()
            .and_then(fluxer_proto::UserPrivate::worn_tag)
            .map(|tag| tag.guild_id)
    });
    Some(WearModel {
        options,
        worn,
        pending: app.guild_tags.wearing(),
        error: app.guild_tags.wear_error.clone(),
        live: app.guild_tags_live(),
    })
}

/// What the tag card shows.
#[derive(Clone, PartialEq, Eq)]
pub enum CardModel {
    Loading,
    /// The community has no tag (404).
    NotFound,
    /// The card could not be loaded.
    Failed,
    Ready(Box<ReadyCard>),
}

impl fmt::Debug for CardModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Loading => f.write_str("Loading"),
            Self::NotFound => f.write_str("NotFound"),
            Self::Failed => f.write_str("Failed"),
            Self::Ready(card) => write!(f, "Ready(action: {:?})", card.action),
        }
    }
}

/// A loaded tag card.
#[derive(Clone, PartialEq, Eq)]
pub struct ReadyCard {
    pub guild_id: Snowflake,
    pub name: String,
    pub icon: Option<MediaImage>,
    pub chip: TagChip,
    pub action: Option<CardAction>,
}

/// The card's button.
#[derive(Clone, PartialEq, Eq)]
pub enum CardAction {
    /// The user is in the community: "Go to community".
    GoTo(Snowflake),
    /// The card has an invite: "Join" (the invite accept flow).
    Join(String),
}

impl fmt::Debug for CardAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GoTo(_) => f.write_str("GoTo"),
            Self::Join(_) => f.write_str("Join"),
        }
    }
}

/// The tag card of `guild_id` as this session has it; `None` before it was opened, or without
/// the capability.
#[must_use]
pub fn card_model(app: &App, guild_id: Snowflake) -> Option<CardModel> {
    if !app.guild_tags_shown() {
        return None;
    }
    Some(match app.guild_tags.cards.get(&guild_id)? {
        CardFetch::Loading => CardModel::Loading,
        CardFetch::NotFound => CardModel::NotFound,
        CardFetch::Failed => CardModel::Failed,
        CardFetch::Ready(card) => {
            let member = app.guilds.by_id.contains_key(&card.guild_id);
            let endpoints = match &app.session.auth {
                crate::session::Auth::LoggedIn { endpoints, .. } => Some(endpoints),
                _ => None,
            };
            let text = bounded_text(&card.tag.text).unwrap_or_default();
            CardModel::Ready(Box::new(ReadyCard {
                guild_id: card.guild_id,
                name: card.name.clone(),
                icon: endpoints.and_then(|endpoints| {
                    crate::media_urls::guild_icon(endpoints, card.guild_id, card.icon.as_deref())
                }),
                chip: TagChip {
                    guild_id: card.guild_id,
                    text,
                    badge: card.tag.badge.clone(),
                    tooltip: card.name.clone(),
                },
                action: if member {
                    Some(CardAction::GoTo(card.guild_id))
                } else {
                    card.invite_code.clone().map(CardAction::Join)
                },
            }))
        }
    })
}

/// The badges of every chip the client may draw: those of the tags worn by the users it holds
/// and of the communities' own tags, each once (a few, one per community). The views ask for
/// their pictures.
#[must_use]
pub fn badges_shown(app: &App) -> Vec<TagBadge> {
    if !app.guild_tags_shown() || !tags_switched_on(app) {
        return Vec::new();
    }
    let mut badges: Vec<TagBadge> = app
        .users
        .by_id
        .values()
        .filter_map(|user| user.worn_tag()?.badge.clone())
        .chain(
            app.guilds
                .by_id
                .values()
                .filter_map(|record| record.guild.tag.as_ref()?.badge.clone()),
        )
        .chain(
            app.guild_tags
                .cards
                .values()
                .filter_map(|fetch| match fetch {
                    CardFetch::Ready(card) => card.tag.badge.clone(),
                    _ => None,
                }),
        )
        .collect();
    badges.sort_by_key(badge_key);
    badges.dedup();
    badges.truncate(256);
    badges
}

fn badge_key(badge: &TagBadge) -> String {
    match badge {
        TagBadge::Unicode(text) => format!("u{text}"),
        TagBadge::Custom { id, .. } => format!("c{id}"),
    }
}

/// The invites the Tag tab offers: the community's invites that never expire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InviteChoices {
    Loading,
    /// The list could not be loaded (the selector is hidden, with the reason).
    Failed(String),
    /// Their codes, newest first as the list has them; empty: the selector is hidden and a
    /// hint says how to make one.
    Loaded(Vec<String>),
}

/// Community settings → Tag (#1530): what the tab shows for `guild_id`.
#[derive(Clone, PartialEq, Eq)]
pub struct EditorModel {
    pub guild_id: Snowflake,
    pub guild_name: String,
    /// The tag the community has now.
    pub current: Option<fluxer_proto::models::GuildTag>,
    pub invites: InviteChoices,
    /// The community's own custom emoji (the badge picker offers them with the Unicode ones).
    pub custom_emoji: Vec<fluxer_proto::models::GuildEmoji>,
    /// A save or removal is on its way.
    pub saving: bool,
    /// Why the last one failed.
    pub error: Option<String>,
    /// Whether a change can be saved now ([`App::guild_tags_live`]).
    pub live: bool,
}

impl fmt::Debug for EditorModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EditorModel")
            .field("current", &self.current)
            .field("saving", &self.saving)
            .field("live", &self.live)
            .finish_non_exhaustive()
    }
}

/// The Tag tab of the open community settings, when it is open on `guild_id` and the server has
/// community tags; `None` otherwise (the tab is not offered without `MANAGE_GUILD`).
#[must_use]
pub fn editor_model(app: &App, guild_id: Snowflake) -> Option<EditorModel> {
    if !app.guild_tags_shown() {
        return None;
    }
    let settings = app
        .admin
        .guild_settings
        .as_ref()
        .filter(|settings| settings.guild_id == guild_id)?;
    let record = app.guilds.by_id.get(&guild_id)?;
    let invites = match &settings.invites {
        crate::admin::Loadable::Idle | crate::admin::Loadable::Loading => InviteChoices::Loading,
        crate::admin::Loadable::Failed(why) => InviteChoices::Failed(why.clone()),
        crate::admin::Loadable::Loaded(list) => InviteChoices::Loaded(
            list.iter()
                .filter(|invite| {
                    invite.invite.expires_at.is_none() && invite.max_age.unwrap_or(0) == 0
                })
                .map(|invite| invite.invite.code.clone())
                .collect(),
        ),
    };
    let custom_emoji = app
        .chat
        .expressions
        .guild_emojis
        .get(&guild_id)
        .cloned()
        .unwrap_or_else(|| record.guild.emojis.clone());
    Some(EditorModel {
        guild_id,
        guild_name: record.guild.name.clone(),
        current: record.guild.tag.clone(),
        invites,
        custom_emoji,
        saving: app.guild_tags.saving(guild_id),
        error: app
            .guild_tags
            .save_error
            .as_ref()
            .filter(|(guild, _)| *guild == guild_id)
            .map(|(_, why)| why.clone()),
        live: app.guild_tags_live(),
    })
}
