//! Editing one's own profile (Profile spec §6): Settings → Profile's form, the image checks,
//! the username change and the account's limits.
//!
//! The form is [`admin::form::Form`](crate::admin::form::Form) over a [`ProfileDraft`]; the
//! save is [`ApiRequest::UpdateProfile`](crate::ApiRequest::UpdateProfile), answered with
//! [`ApiResult::ProfileSaved`](crate::ApiResult::ProfileSaved) (never `Me`, which the mention
//! preference's writes own). Profile plan Task 3 lands the types, the request, the answer and
//! the limits; the reducer does nothing yet. Task 5 gives the form its rules, Task 6 the
//! username change.
//!
//! Nothing here is logged with its content: the `Debug` of every type of this module shows
//! the length of a text, never the text, and a picked file only as its [`FileRef`], whose
//! `Debug` hides the path.

pub mod badges;
pub mod bio;
pub mod community;
pub mod form;
pub mod images;
pub mod limits;
pub mod time_zones;
pub mod username;

use std::fmt;

use fluxer_proto::{GatewayEvent, PROFILE_FIELD_EVERYONE, UserPrivate};

use crate::admin::form::{Form, ImageValue, Rebase, rebase_fields};
use crate::chat::port::FileRef;
use crate::effect::Effects;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::EffectId;
use crate::session::Session;
use crate::ui::UiState;

pub use form::{PROFILE_UPDATED, dirty, refusal_text};
pub use limits::{ProfileLimits, limits};
pub use username::RuleState;

/// The profile editing state, [`App::profile_edit`](crate::App::profile_edit) (spec §6.1).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileEdit {
    /// The form, while the Profile tab shows or while it is dirty.
    pub form: Option<Form<ProfileDraft>>,
    /// The unsaved-changes bar's flash counter: one more each time leaving is refused.
    pub flash: u32,
    /// The save that is out.
    pub write: Option<EffectId>,
    /// The username modal, while open.
    pub username: Option<UsernameChange>,
    /// A picked image that was refused (spec §9).
    pub notice: Option<ImageNotice>,
    /// The server's refusal of the last save, under the fields it names (#1560).
    pub errors: FieldErrors,
    /// The "Badges" section's list (#1095).
    pub badges: badges::Badges,
    /// Which profile the page edits (Community profiles, #1092; spec §5.1).
    pub scope: community::ProfileScope,
    /// The community form of [`scope`](Self::scope)'s community, while it is one.
    pub community: Option<community::CommunityEdit>,
    /// "About me" as a rich field (Bio editor, #1098; spec §5.1), beside the form's draft.
    pub bio: bio::BioEditor,
}

/// A save's refusal field by field (`handleError` of `lib/forms`: the API error's field
/// paths, each message under its field; #1560). A field's message goes when it is edited,
/// all of them on Reset and on the next save.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct FieldErrors {
    pub global_name: Option<String>,
    pub pronouns: Option<String>,
    pub bio: Option<String>,
    pub accent_color: Option<String>,
    pub avatar: Option<String>,
    pub banner: Option<String>,
    /// The time zone and who may see it.
    pub timezone: Option<String>,
}

impl FieldErrors {
    /// The refusal's `fields` placed under the form's fields; the messages of fields the form
    /// does not have, joined, are the rest (the bar's error).
    #[must_use]
    pub fn from_fields(fields: &[fluxer_proto::errors::ApiFieldError]) -> (Self, Option<String>) {
        let mut errors = Self::default();
        let mut rest: Option<String> = None;
        for field in fields {
            let message = field.message.trim();
            if message.is_empty() {
                continue;
            }
            // A nested path (`body.bio`) names its last member.
            let name = field.path.rsplit('.').next().unwrap_or_default();
            let slot = match name {
                "global_name" => &mut errors.global_name,
                "pronouns" => &mut errors.pronouns,
                "bio" => &mut errors.bio,
                "accent_color" => &mut errors.accent_color,
                "avatar" => &mut errors.avatar,
                "banner" => &mut errors.banner,
                "timezone" | "timezone_privacy_flags" => &mut errors.timezone,
                _ => &mut rest,
            };
            match slot {
                Some(existing) => {
                    existing.push(' ');
                    existing.push_str(message);
                }
                None => *slot = Some(message.to_owned()),
            }
        }
        (errors, rest)
    }

    /// Whether no field has a message.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Drops the message of the field `edited` changes.
    pub fn clear(&mut self, edited: &ProfileField) {
        let slot = match edited {
            ProfileField::GlobalName(_) => &mut self.global_name,
            ProfileField::Pronouns(_) => &mut self.pronouns,
            ProfileField::Bio(_) => &mut self.bio,
            ProfileField::AccentColor(_) => &mut self.accent_color,
            ProfileField::Avatar(_) => &mut self.avatar,
            ProfileField::Banner(_) => &mut self.banner,
            ProfileField::Timezone(_) | ProfileField::TimezonePrivacy { .. } => &mut self.timezone,
            ProfileField::BadgeHidden { .. } | ProfileField::BadgeVariant { .. } => return,
        };
        *slot = None;
    }
}

impl fmt::Debug for FieldErrors {
    /// Lengths, never the texts.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn len(text: &Option<String>) -> Option<TextLen<'_>> {
            text.as_deref().map(TextLen)
        }
        f.debug_struct("FieldErrors")
            .field("global_name", &len(&self.global_name))
            .field("pronouns", &len(&self.pronouns))
            .field("bio", &len(&self.bio))
            .field("accent_color", &len(&self.accent_color))
            .field("avatar", &len(&self.avatar))
            .field("banner", &len(&self.banner))
            .field("timezone", &len(&self.timezone))
            .finish()
    }
}

/// The profile form's fields (spec §6.1).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ProfileDraft {
    /// The display name; empty is none.
    pub global_name: String,
    /// Empty is none.
    pub pronouns: String,
    /// Empty is none.
    pub bio: String,
    /// `0xRRGGBB`; `None` is the default.
    pub accent_color: Option<u32>,
    /// The server's avatar hash (or none), or a file just picked.
    pub avatar: ImageValue,
    /// The server's banner hash (or none), or a file just picked.
    pub banner: ImageValue,
    /// Profile local time's IANA time zone; `None` is "Not set" (#1094).
    pub timezone: Option<String>,
    /// Who may see the local time (`ProfileFieldPrivacyFlags`).
    pub timezone_privacy: u32,
    /// The badge keys hidden from other people, sorted, each once (#1095).
    pub hidden_badges: Vec<String>,
    /// The badges' variants (#1095).
    pub badge_variants: badges::BadgeVariants,
}

impl ProfileDraft {
    /// The fields as the server has them (spec §6.2 "Filling"): the texts (empty when
    /// `null`), the accent colour as sent, the pictures as their hashes.
    #[must_use]
    pub fn from_user(user: &UserPrivate) -> Self {
        Self {
            global_name: user.global_name.clone().unwrap_or_default(),
            pronouns: user.pronouns.clone().unwrap_or_default(),
            bio: user.bio.clone().unwrap_or_default(),
            accent_color: user.accent_color,
            avatar: ImageValue::Server(user.avatar.clone()),
            banner: ImageValue::Server(user.banner.clone()),
            timezone: user.timezone.clone().filter(|zone| !zone.trim().is_empty()),
            // `user.timezonePrivacyFlags ?? ProfileFieldPrivacyFlags.EVERYONE`.
            timezone_privacy: user
                .timezone_privacy_flags
                .unwrap_or(PROFILE_FIELD_EVERYONE),
            hidden_badges: badges::hidden_keys(user.hidden_profile_badges.iter().cloned()),
            badge_variants: badges::BadgeVariants::from_user(user),
        }
    }
}

impl Rebase for ProfileDraft {
    fn rebase(&mut self, old: &Self, new: &Self) {
        rebase_fields!(
            self, old, new;
            global_name, pronouns, bio, accent_color, avatar, banner, timezone, timezone_privacy,
            hidden_badges, badge_variants
        );
    }
}

impl fmt::Debug for ProfileDraft {
    /// Lengths, never the texts.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProfileDraft")
            .field("global_name", &TextLen(&self.global_name))
            .field("pronouns", &TextLen(&self.pronouns))
            .field("bio", &TextLen(&self.bio))
            .field("accent_color", &self.accent_color)
            .field("avatar", &self.avatar)
            .field("banner", &self.banner)
            .field("timezone", &self.timezone.as_deref().map(TextLen))
            .field("timezone_privacy", &self.timezone_privacy)
            .field("hidden_badges", &self.hidden_badges.len())
            .field("badge_variants", &self.badge_variants)
            .finish()
    }
}

/// The username modal (spec §6.4).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct UsernameChange {
    /// What the field shows; it starts as the current username.
    pub draft: String,
    /// "Continue" was pressed and the request is out.
    pub saving: bool,
    /// The server's refusal, in its words.
    pub error: Option<String>,
    /// The tag field on an instance with tags (#1093): the current tag, or (with custom tags)
    /// the one typed, digits only.
    pub discriminator: String,
    /// The tag check is on its way (`checkFluxerTagAvailability`).
    pub checking: Option<crate::ids::EffectId>,
    /// "Username already taken": the `username#tag` the check found taken; "Continue" there
    /// sends the change and the server rerolls the tag.
    pub reroll: Option<String>,
    /// The reroll was accepted for this username (`confirmedRerollRef`): no new check until
    /// the username is edited.
    pub rerolled: bool,
}

impl fmt::Debug for UsernameChange {
    /// Lengths, never the texts.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UsernameChange")
            .field("draft", &TextLen(&self.draft))
            .field("saving", &self.saving)
            .field("error", &self.error.as_deref().map(TextLen))
            .field("discriminator", &self.discriminator)
            .field("checking", &self.checking.is_some())
            .field("reroll", &self.reroll.as_deref().map(TextLen))
            .finish()
    }
}

/// A picked image the store refused (spec §6.2 "Images", §9). The page shows the original's
/// alert for it; the draft is left alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageNotice {
    /// Over the account's `avatar_max_size` (`max` bytes).
    TooLarge { slot: ImageSlot, max: u64 },
    /// A GIF or APNG avatar without `feature_animated_avatar`.
    AnimatedAvatarNotAllowed,
    /// A media type outside the format list.
    InvalidImage { slot: ImageSlot },
    /// A banner without `feature_animated_banner`.
    BannerNotAllowed,
}

/// Which picture of the profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageSlot {
    Avatar,
    Banner,
}

/// Settings → Profile (spec §6.1): the form, the bar and the username modal.
#[derive(Clone, PartialEq, Eq)]
pub enum ProfileAction {
    /// A field changed.
    Edit(ProfileField),
    /// The bar's "Reset".
    Reset,
    /// The bar's "Save changes".
    Save,
    /// The refused-image alert was closed.
    DismissNotice,
    /// The username modal.
    Username(UsernameAction),
    /// "Try again" of the "Badges" section (#1095).
    RetryBadges,
    /// The "Profile type" selector (#1092): the global profile or a community's.
    SelectScope(community::ProfileScope),
    /// A field of the community form changed (#1092).
    Community(community::CommunityField),
    /// "Try again" of a community profile that could not be loaded (#1092).
    RetryCommunity,
    /// The bio's rich field (#1098).
    Bio(bio::BioAction),
}

impl fmt::Debug for ProfileAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Edit(field) => f.debug_tuple("Edit").field(field).finish(),
            Self::Reset => f.write_str("Reset"),
            Self::Save => f.write_str("Save"),
            Self::DismissNotice => f.write_str("DismissNotice"),
            Self::Username(action) => f.debug_tuple("Username").field(action).finish(),
            Self::RetryBadges => f.write_str("RetryBadges"),
            Self::SelectScope(scope) => f.debug_tuple("SelectScope").field(scope).finish(),
            Self::Community(field) => f.debug_tuple("Community").field(field).finish(),
            Self::RetryCommunity => f.write_str("RetryCommunity"),
            Self::Bio(action) => f.debug_tuple("Bio").field(action).finish(),
        }
    }
}

/// One field of the profile form.
#[derive(Clone, PartialEq, Eq)]
pub enum ProfileField {
    /// The display name, as typed.
    GlobalName(String),
    /// As typed.
    Pronouns(String),
    /// As typed.
    Bio(String),
    /// A colour, or (`None`) back to the default.
    AccentColor(Option<u32>),
    /// A picked avatar (cropped or as picked), or (`None`) "Remove avatar".
    Avatar(Option<FileRef>),
    /// A picked banner, or (`None`) "Remove banner".
    Banner(Option<FileRef>),
    /// Profile local time's time zone, or (`None`) "Not set" (#1094). The first one chosen
    /// shows the local time to everyone (`handleTimezoneChange`).
    Timezone(Option<String>),
    /// One of the local time's switches: this `ProfileFieldPrivacyFlags` bit on or off.
    TimezonePrivacy { flag: u32, on: bool },
    /// A badge's switch (#1095): the badge `key` hidden from other people or shown.
    BadgeHidden { key: String, hidden: bool },
    /// A variant switch of a badge (#1095).
    BadgeVariant {
        variant: badges::BadgeVariant,
        on: bool,
    },
}

impl fmt::Debug for ProfileField {
    /// Lengths, never the texts; a file as its [`FileRef`] (no path).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::GlobalName(text) => f.debug_tuple("GlobalName").field(&TextLen(text)).finish(),
            Self::Pronouns(text) => f.debug_tuple("Pronouns").field(&TextLen(text)).finish(),
            Self::Bio(text) => f.debug_tuple("Bio").field(&TextLen(text)).finish(),
            Self::AccentColor(color) => f.debug_tuple("AccentColor").field(color).finish(),
            Self::Avatar(file) => f.debug_tuple("Avatar").field(file).finish(),
            Self::Banner(file) => f.debug_tuple("Banner").field(file).finish(),
            Self::Timezone(zone) => f
                .debug_tuple("Timezone")
                .field(&zone.as_deref().map(TextLen))
                .finish(),
            Self::TimezonePrivacy { flag, on } => f
                .debug_struct("TimezonePrivacy")
                .field("flag", flag)
                .field("on", on)
                .finish(),
            Self::BadgeHidden { key, hidden } => f
                .debug_struct("BadgeHidden")
                .field("key", key)
                .field("hidden", hidden)
                .finish(),
            Self::BadgeVariant { variant, on } => f
                .debug_struct("BadgeVariant")
                .field("variant", variant)
                .field("on", on)
                .finish(),
        }
    }
}

/// The username modal (spec §6.4).
#[derive(Clone, PartialEq, Eq)]
pub enum UsernameAction {
    /// The page's "Change username".
    Open,
    /// The field, as typed.
    Edit(String),
    /// The tag field, as typed (#1093): kept to its digits, at most four.
    EditTag(String),
    /// "Username already taken"'s "Continue": send it, the tag rerolled.
    ConfirmReroll,
    /// "Username already taken"'s "Cancel": back to the field.
    CancelReroll,
    /// The primary button, or Enter.
    Submit,
    /// "Cancel", the X, Escape.
    Close,
}

impl fmt::Debug for UsernameAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open => f.write_str("Open"),
            Self::Edit(text) => f.debug_tuple("Edit").field(&TextLen(text)).finish(),
            Self::EditTag(text) => f.debug_tuple("EditTag").field(text).finish(),
            Self::ConfirmReroll => f.write_str("ConfirmReroll"),
            Self::CancelReroll => f.write_str("CancelReroll"),
            Self::Submit => f.write_str("Submit"),
            Self::Close => f.write_str("Close"),
        }
    }
}

/// The time zone of [`time_zones::TIME_ZONES`] whose identifier is `id`, or whose group has
/// it (`findTimeZone`: a zone saved as `America/Detroit` is the Eastern Time entry).
#[must_use]
pub fn time_zone(id: &str) -> Option<&'static time_zones::TimeZone> {
    let id = id.trim();
    time_zones::TIME_ZONES
        .iter()
        .find(|zone| zone.name == id)
        .or_else(|| {
            time_zones::TIME_ZONES
                .iter()
                .find(|zone| zone.search.split(' ').any(|word| word == id))
        })
}

/// A text in `Debug` output: its length in bytes, never its content.
pub(crate) struct TextLen<'a>(pub(crate) &'a str);

impl fmt::Debug for TextLen<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "<{} bytes>", self.0.len())
    }
}

/// The profile form, the bar and the username modal, while an account is logged in (the
/// store drops [`ProfileEdit`] when it is not). `ui` is the settings screen as it was
/// before the event; `toast` is the client's toast of the settings forms
/// ([`Admin::toast`](crate::Admin::toast)); `inputs` what the community form needs to know of
/// the guilds (Community profiles plan Decision 7); `bio_env` what the bio's field reads of
/// the store (Bio editor plan Decision 6). Task 5 gives the form its rules ([`form`]); Task 6
/// the username modal; Community profiles 6 the community form ([`community`]); Bio editor 5
/// the bio's field ([`bio`]), whose [`bio::sync`] keeps its invariant after every event.
pub(crate) fn reduce(
    state: &mut ProfileEdit,
    event: &CoreEvent,
    session: &Session,
    ui: &UiState,
    inputs: &community::reduce::Inputs<'_>,
    bio_env: &bio::Env<'_>,
    toast: &mut Option<String>,
    effects: &mut Effects<'_>,
) {
    use community::reduce as community_reduce;
    let had_form = state.form.is_some();
    match event {
        CoreEvent::User(UserAction::Profile(ProfileAction::Bio(action))) => {
            bio::reduce(state, action, session, bio_env);
        }
        CoreEvent::User(UserAction::Profile(action)) => {
            form::on_action(state, action, session, ui, inputs, effects);
        }
        CoreEvent::User(action @ (UserAction::OpenSettings(_) | UserAction::CloseSettings)) => {
            form::follow_tab(state, action, ui, session);
        }
        CoreEvent::User(UserAction::OpenCommunityProfile(guild_id)) => {
            form::ensure_form(state, session);
            community_reduce::open(state, *guild_id, session, inputs, effects);
        }
        CoreEvent::Api(ApiResult::ProfileSaved(user)) => {
            let old = state.form.as_ref().map(|form| form.server.accent_color);
            if let Some(old) = old {
                community_reduce::global_accent_changed(state, old, user.accent_color);
            }
            form::on_saved(state, user, toast);
        }
        CoreEvent::Gateway(GatewayEvent::UserUpdate(user)) => {
            let old = state.form.as_ref().map(|form| form.server.accent_color);
            if let Some(old) = old {
                community_reduce::global_accent_changed(state, old, user.accent_color);
            }
            form::resync(state, ProfileDraft::from_user(user));
        }
        CoreEvent::Api(ApiResult::Profile {
            user_id,
            guild_id,
            profile,
        }) => community_reduce::answered(state, *user_id, *guild_id, profile, session),
        CoreEvent::Api(ApiResult::OwnMemberProfileSaved { guild_id, member }) => {
            community_reduce::saved(state, *guild_id, member, session, toast);
        }
        CoreEvent::Gateway(GatewayEvent::GuildMemberUpdate { guild_id, member }) => {
            community_reduce::member_updated(state, *guild_id, member, session, effects);
        }
        CoreEvent::Gateway(GatewayEvent::GuildMemberRemove { guild_id, user })
            if session.user().is_some_and(|me| me.id == user.id()) =>
        {
            community_reduce::left_community(state, *guild_id);
        }
        CoreEvent::Gateway(GatewayEvent::GuildDelete {
            id,
            unavailable: false,
        }) => community_reduce::left_community(state, *id),
        CoreEvent::Api(ApiResult::ProfileBadgePreview { id, preview }) => {
            badges::answered(state, *id, preview);
        }
        CoreEvent::EffectFailed { id, error } => {
            badges::failed(state, *id);
            form::on_failed(state, *id, error);
            community_reduce::failed(state, *id, error);
        }
        _ => {}
    }
    // The badge preview follows the tab's opening, the badge switches, "Try again" and the
    // preview's own outcome; nothing else asks for it.
    let badge_event = match event {
        CoreEvent::User(
            UserAction::OpenSettings(_)
            | UserAction::CloseSettings
            | UserAction::OpenCommunityProfile(_),
        ) => true,
        CoreEvent::User(UserAction::Profile(action)) => matches!(
            action,
            ProfileAction::RetryBadges
                | ProfileAction::Reset
                | ProfileAction::Edit(
                    ProfileField::BadgeHidden { .. } | ProfileField::BadgeVariant { .. }
                )
        ),
        CoreEvent::Api(ApiResult::ProfileBadgePreview { .. }) => true,
        CoreEvent::EffectFailed { id, .. } => state.badges.was_request(*id),
        _ => false,
    };
    if badge_event {
        badges::follow(state, effects);
    }
    // Opening the tab fills the field afresh even when the bio is the one it already shows:
    // the names it was filled with may have been learnt since (the original's
    // `hydrationKey`).
    if !had_form
        && state.form.is_some()
        && matches!(event, CoreEvent::User(UserAction::OpenSettings(_)))
    {
        bio::refill(state, session, bio_env);
    } else {
        bio::sync(state, session, bio_env);
    }
}

/// The guard of the settings screen (spec §6.2): `true` when `event` is a tab switch or a
/// close a dirty profile form (the global one, or the community one; Community profiles
/// spec §5.1) refuses; the bar flashes and the store does nothing else.
pub(crate) fn guard(state: &mut ProfileEdit, event: &CoreEvent, ui: &UiState) -> bool {
    match event {
        CoreEvent::User(action) => form::guard(state, action, ui),
        _ => false,
    }
}
