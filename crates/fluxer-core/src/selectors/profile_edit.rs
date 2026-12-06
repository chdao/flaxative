//! Settings → Profile as the UI draws it (Profile spec §6, §8): the page, the
//! unsaved-changes bar, the preview card and the username modal.
//!
//! The page shows the form's draft (else the server's values), the bar shows while the form
//! is dirty by the trimmed test of [`profile_edit::dirty`](crate::profile_edit::dirty), and
//! the preview is the own popout with the draft over it (Profile plan Task 5); Task 6 fills
//! the username modal.

use std::fmt;

use fluxer_proto::UserPrivate;

use crate::App;
use crate::admin::form::ImageValue;
use crate::media_urls::{self, AVATAR_SIZE_DEFAULT, PROFILE_BANNER_SIZE_POPOUT};
use crate::profile_edit::username::{RuleState, can_submit, rules};
use crate::profile_edit::{ImageNotice, ProfileDraft, ProfileLimits, TextLen, limits};
use crate::profiles::{ProfileAnchor, ProfileKey};
use crate::selectors::profile::{self, ProfilePopout};
use crate::session::Auth;

/// The Profile tab's fields, rows and buttons.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ProfilePage {
    /// The username row.
    pub username: UsernameRow,
    /// The display name field.
    pub global_name: String,
    /// The display name's placeholder: the username.
    pub global_name_placeholder: String,
    pub pronouns: String,
    pub bio: String,
    /// The bio's length in UTF-16 units, for the counter.
    pub bio_length: usize,
    /// `None` is the default colour.
    pub accent_color: Option<u32>,
    /// "Remove avatar" shows.
    pub has_avatar: bool,
    /// "Remove banner" shows.
    pub has_banner: bool,
    /// What the account may do: the banner row, the bio's maximum, the avatar's size.
    pub limits: ProfileLimits,
    /// A refused picture's alert.
    pub notice: Option<ImageNotice>,
    /// Profile local time's IANA time zone, `None` when not set (#1094).
    pub timezone: Option<String>,
    /// Who may see the local time (`ProfileFieldPrivacyFlags`).
    pub timezone_privacy: u32,
    /// Why the form is disabled (an unclaimed or unconfirmed account, or one whose
    /// messaging is paused, #1099): the section's line in place of its description. `None`
    /// while it may be edited.
    pub locked: Option<&'static str>,
    /// The "Unclaimed account" alert above the form: its text.
    pub unclaimed: Option<&'static str>,
    /// The last save's refusal under its fields (#1560).
    pub errors: crate::profile_edit::FieldErrors,
    /// The "Badges" section (#1095).
    pub badges: BadgesSection,
}

/// `VERIFY_YOUR_EMAIL_BEFORE_EDITING_YOUR_PROFILE_YOU_DESCRIPTOR` (`MyProfileTab.tsx:109`).
pub const CONFIRM_EMAIL_TO_EDIT: &str =
    "Confirm your email before editing your profile. You can still preview it here.";
/// `accountGateReason` for `PROFILE_CUSTOMIZE` (`AccountGatePresentation.tsx:129, 247, 456`).
pub const ADD_EMAIL_TO_EDIT: &str = "Add an email to edit your profile.";
pub const ADD_EMAIL_AND_PASSWORD_TO_EDIT: &str =
    "Add an email and a password to edit your profile.";
pub const SET_PASSWORD_TO_EDIT: &str = "Set a password to edit your profile.";
/// `ACCOUNT_LIMITED_NOTICE_DESCRIPTOR` (`AccountLimitUtils.ts:10`).
pub const ACCOUNT_LIMITED: &str =
    "Messaging is paused on your account. Check your email for a quick step to continue.";
/// `UnclaimedAccountAlert.tsx`: the title, and its text by what the account needs
/// (`AccountGatePresentation.tsx:545-581`).
pub const UNCLAIMED_ACCOUNT: &str = "Unclaimed account";
pub const UNCLAIMED_ADD_EMAIL: &str =
    "This account is unclaimed. Add an email to sign in on other devices.";
pub const UNCLAIMED_SET_PASSWORD: &str =
    "This account has no password yet. Set a password to sign in on other devices.";
pub const UNCLAIMED_USERNAME: &str = "Your account is not yet claimed. Without a username and \
     password, you won't be able to sign in from other devices and you could lose access to \
     your account. Claim your account now to secure it.";

/// What a restricted account still needs (`resolveVerificationNeed`): an unverified one
/// confirms its email; an unclaimed one sets a password where people sign in with a
/// username or it has an email, else adds an email.
fn resolved_need(tier: &str, username_sign_in: bool, has_email: bool) -> Option<&'static str> {
    match tier {
        fluxer_proto::ACCOUNT_TIER_UNVERIFIED => {
            Some(fluxer_proto::VERIFICATION_NEED_CONFIRM_EMAIL)
        }
        fluxer_proto::ACCOUNT_TIER_UNCLAIMED if username_sign_in || has_email => {
            Some(fluxer_proto::VERIFICATION_NEED_SET_PASSWORD)
        }
        fluxer_proto::ACCOUNT_TIER_UNCLAIMED => Some(fluxer_proto::VERIFICATION_NEED_ADD_EMAIL),
        _ => None,
    }
}

/// The profile's account gates (`MyProfileTab.tsx:262-265, 742-755`, `canPerform` with
/// `PROFILE_CUSTOMIZE`, #1099): the line that replaces the section's description while the
/// form is disabled, and the "Unclaimed account" alert's text. Under the legacy limits an
/// unclaimed or unverified account may not edit its profile (the enforced ones allow it);
/// an account whose messaging is paused may not either. The account's tier is the server's
/// `account_tier`; a server that does not send it gates nothing.
#[must_use]
pub fn gates(app: &App, me: &UserPrivate) -> (Option<&'static str>, Option<&'static str>) {
    let session = &app.session;
    let tier = me
        .account_tier
        .as_deref()
        .unwrap_or(fluxer_proto::ACCOUNT_TIER_VERIFIED);
    let has_email = me.email.is_some();
    let denied = (!session.interaction_tier_enforced)
        .then(|| resolved_need(tier, session.username_sign_in, has_email))
        .flatten();
    let locked = match denied {
        Some(fluxer_proto::VERIFICATION_NEED_CONFIRM_EMAIL) => Some(CONFIRM_EMAIL_TO_EDIT),
        Some(fluxer_proto::VERIFICATION_NEED_ADD_EMAIL) if session.emails_enabled => {
            Some(ADD_EMAIL_TO_EDIT)
        }
        Some(fluxer_proto::VERIFICATION_NEED_ADD_EMAIL) => Some(ADD_EMAIL_AND_PASSWORD_TO_EDIT),
        Some(_) => Some(SET_PASSWORD_TO_EDIT),
        None => (me.account_limited == Some(true)).then_some(ACCOUNT_LIMITED),
    };
    // `getUnclaimedAccountPresentation`: the server's need while it is for this tier.
    let unclaimed = (tier == fluxer_proto::ACCOUNT_TIER_UNCLAIMED).then(|| {
        let need = me
            .verification_need
            .as_deref()
            .or_else(|| resolved_need(tier, session.username_sign_in, has_email));
        match need {
            Some(fluxer_proto::VERIFICATION_NEED_SET_PASSWORD) if session.username_sign_in => {
                UNCLAIMED_USERNAME
            }
            Some(fluxer_proto::VERIFICATION_NEED_SET_PASSWORD) => UNCLAIMED_SET_PASSWORD,
            _ => UNCLAIMED_ADD_EMAIL,
        }
    });
    (locked, unclaimed)
}

/// `BADGES_DESCRIPTION_DESCRIPTOR` and the section's other texts (`ProfileBadgeSettings.tsx`).
pub const BADGES: &str = "Badges";
pub const BADGES_DESCRIPTION: &str = "Choose which badges other people see on your profile.";
pub const NO_BADGES: &str = "You don't have any badges yet.";
pub const BADGES_LOAD_FAILED: &str = "Your badges couldn't be loaded.";
pub const TRY_AGAIN: &str = "Try again";
pub const VISIONARY_NUMBER_NEEDS_VISIONARY: &str =
    "Shown only when your Visionary badge is visible and not masked.";
/// `DEFAULT_PREMIUM_PRODUCT_NAME`: the instance names no other (`branding` is not read).
pub const PREMIUM_PRODUCT_NAME: &str = "Plutonium";

/// What the "Badges" section shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum BadgesSection {
    /// `Spinner`.
    #[default]
    Loading,
    /// "Your badges couldn't be loaded." and "Try again".
    Failed,
    /// "You don't have any badges yet."
    Empty,
    /// A row per badge held, in display order.
    Loaded(Vec<BadgeRow>),
}

impl Eq for BadgesSection {}

/// A badge's row: its art, its label and its switch ("Show {label} on your profile"), then
/// its variants while it is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct BadgeRow {
    pub key: String,
    /// The art, the label and the link, as the popout draws the badge.
    pub badge: profile::ProfileBadgeView,
    /// The switch: shown to other people.
    pub shown: bool,
    /// The switch can be used: not for the Visionary number while the Visionary badge is
    /// hidden or masked, which then says why ([`VISIONARY_NUMBER_NEEDS_VISIONARY`]).
    pub enabled: bool,
    pub needs_visionary: bool,
    pub variants: Vec<VariantRow>,
}

/// A variant switch under a shown badge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VariantRow {
    pub variant: crate::profile_edit::badges::BadgeVariant,
    pub label: String,
    pub description: Option<String>,
    pub on: bool,
    /// The switch can be used: not while the account may not edit its profile (#1099).
    pub enabled: bool,
}

/// The variants of the badge `key` (`BADGE_VARIANTS`), its product named `product`.
fn variants_of(key: &str, values: crate::profile_edit::badges::BadgeVariants) -> Vec<VariantRow> {
    use crate::profile_edit::badges::BadgeVariant as V;
    let product = if key == "visionary" {
        "Visionary"
    } else {
        PREMIUM_PRODUCT_NAME
    };
    let purchase_date = VariantRow {
        variant: V::PremiumTimestampHidden,
        label: format!("Hide {product} purchase date"),
        description: Some(format!(
            "Remove when you first bought {product} from your badge"
        )),
        on: values.premium_badge_timestamp_hidden,
        enabled: true,
    };
    match key {
        "visionary" => vec![
            VariantRow {
                variant: V::PremiumMasked,
                label: "Mask Visionary as subscription".to_owned(),
                description: Some(
                    "Show your Visionary as a regular subscription instead".to_owned(),
                ),
                on: values.premium_badge_masked,
                enabled: true,
            },
            purchase_date,
        ],
        "plutonium" | "premium" => vec![purchase_date],
        "operator_pass" => vec![
            VariantRow {
                variant: V::OperatorPassTimestampHidden,
                label: "Hide when you got your Operator Pass".to_owned(),
                description: None,
                on: values.operator_pass_badge_timestamp_hidden,
                enabled: true,
            },
            VariantRow {
                variant: V::OperatorPassCountHidden,
                label: "Hide how many Operator Passes you have".to_owned(),
                description: None,
                on: values.operator_pass_badge_count_hidden,
                enabled: true,
            },
        ],
        _ => Vec::new(),
    }
}

/// The "Badges" section for `draft` (`ProfileBadgeSettings`, `BadgeList`).
fn badges_section(app: &App, draft: &ProfileDraft) -> BadgesSection {
    use crate::profile_edit::badges::BadgeList;
    let own = match &app.profile_edit.badges.list {
        BadgeList::Loading => return BadgesSection::Loading,
        BadgeList::Failed => return BadgesSection::Failed,
        BadgeList::Loaded(own) if own.is_empty() => return BadgesSection::Empty,
        BadgeList::Loaded(own) => own,
    };
    let static_cdn = match &app.session.auth {
        Auth::LoggedIn { endpoints, .. } => Some(endpoints.static_cdn.as_str()),
        _ => None,
    };
    let hidden = |key: &str| draft.hidden_badges.iter().any(|known| known == key);
    let plain: Vec<fluxer_proto::models::ProfileBadge> =
        own.iter().map(|own| own.badge.clone()).collect();
    let views = profile::badges(static_cdn, &plain);
    BadgesSection::Loaded(
        own.iter()
            .zip(views)
            .map(|(own, badge)| {
                let key = own.badge.key.clone();
                let shown = !hidden(&key);
                let needs_visionary = key == "visionary_number"
                    && (hidden("visionary") || draft.badge_variants.premium_badge_masked);
                BadgeRow {
                    variants: if shown {
                        variants_of(&key, draft.badge_variants)
                    } else {
                        Vec::new()
                    },
                    key,
                    badge,
                    shown,
                    enabled: !needs_visionary,
                    needs_visionary,
                }
            })
            .collect(),
    )
}

impl fmt::Debug for ProfilePage {
    /// Lengths, never the texts.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProfilePage")
            .field("username", &self.username)
            .field("global_name", &TextLen(&self.global_name))
            .field(
                "global_name_placeholder",
                &TextLen(&self.global_name_placeholder),
            )
            .field("pronouns", &TextLen(&self.pronouns))
            .field("bio", &TextLen(&self.bio))
            .field("bio_length", &self.bio_length)
            .field("accent_color", &self.accent_color)
            .field("has_avatar", &self.has_avatar)
            .field("has_banner", &self.has_banner)
            .field("limits", &self.limits)
            .field("notice", &self.notice)
            .field("timezone", &self.timezone.as_deref().map(TextLen))
            .field("timezone_privacy", &self.timezone_privacy)
            .field("locked", &self.locked)
            .field("unclaimed", &self.unclaimed)
            .field("errors", &self.errors)
            .field("badges", &self.badges)
            .finish()
    }
}

/// The username row of the page.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct UsernameRow {
    /// The username (or `username#0001` on an instance with tags).
    pub name: String,
    /// "Change username" shows: the instance has unique usernames (spec §6.4).
    pub can_change: bool,
}

impl fmt::Debug for UsernameRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UsernameRow")
            .field("name", &TextLen(&self.name))
            .field("can_change", &self.can_change)
            .finish()
    }
}

/// The unsaved-changes bar of the settings screen (the shape of the community settings'
/// `BarModel`; the UI owns its strings).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileBar {
    /// The save is out: "Save changes" spins.
    pub saving: bool,
    /// The last save's failure, under the bar's text.
    pub error: Option<String>,
    /// Each new value flashes the bar.
    pub flash: u32,
}

/// The username modal.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct UsernameModel {
    /// The field.
    pub draft: String,
    /// The two live rules over the draft, with their state.
    pub rules: [RuleState; 2],
    /// The primary button answers: every rule met, a new name, nothing out.
    pub can_submit: bool,
    /// The request is out: the primary button spins.
    pub saving: bool,
    /// The server's refusal.
    pub error: Option<String>,
    /// The tag beside the username, on an instance with tags (#1093).
    pub tag: Option<TagField>,
    /// "Username already taken" over the modal: the `username#tag` found taken.
    pub reroll: Option<String>,
}

/// The username modal's tag field (#1093).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TagField {
    /// Four digits.
    pub discriminator: String,
    /// The account may choose its tag (`feature_custom_discriminator`).
    pub editable: bool,
    /// The read-only field's tooltip.
    pub note: Option<&'static str>,
    /// Why the typed tag cannot be sent.
    pub error: Option<&'static str>,
    /// "Customize your tag or keep it when changing your username" under the field.
    pub upsell: bool,
}

impl fmt::Debug for UsernameModel {
    /// Lengths, never the texts.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UsernameModel")
            .field("draft", &TextLen(&self.draft))
            .field("rules", &self.rules)
            .field("can_submit", &self.can_submit)
            .field("saving", &self.saving)
            .field("error", &self.error.as_deref().map(TextLen))
            .field("tag", &self.tag)
            .field("reroll", &self.reroll.as_deref().map(TextLen))
            .finish()
    }
}

/// The draft the page shows: the form's, else the server's.
fn shown_draft(app: &App, me: &UserPrivate) -> ProfileDraft {
    app.profile_edit
        .form
        .as_ref()
        .map_or_else(|| ProfileDraft::from_user(me), |form| form.draft.clone())
}

/// The Profile tab; the empty page while logged out.
#[must_use]
pub fn page(app: &App) -> ProfilePage {
    let Some(me) = app.session.user() else {
        return ProfilePage::default();
    };
    let draft = shown_draft(app, me);
    let partial = me.partial();
    let (locked, unclaimed) = gates(app, me);
    let mut badges = badges_section(app, &draft);
    // A locked form's badge switches are off too (`isProfileCustomizationLocked`, #1099).
    if locked.is_some()
        && let BadgesSection::Loaded(rows) = &mut badges
    {
        for row in rows {
            row.enabled = false;
            for variant in &mut row.variants {
                variant.enabled = false;
            }
        }
    }
    ProfilePage {
        username: UsernameRow {
            name: profile::user_tag(&partial, app.session.unique_usernames),
            // With tags too (#1093): the modal has the tag beside the name.
            can_change: true,
        },
        global_name_placeholder: me.username.clone(),
        bio_length: draft.bio.encode_utf16().count(),
        has_avatar: !matches!(draft.avatar, ImageValue::Server(None)),
        has_banner: !matches!(draft.banner, ImageValue::Server(None)),
        global_name: draft.global_name,
        pronouns: draft.pronouns,
        bio: draft.bio,
        accent_color: draft.accent_color,
        limits: limits(&app.session),
        notice: app.profile_edit.notice,
        timezone: draft.timezone,
        timezone_privacy: draft.timezone_privacy,
        locked,
        unclaimed,
        errors: app.profile_edit.errors.clone(),
        badges,
    }
}

/// The settings screen's unsaved-changes bar: `None` while the form is clean or closed.
#[must_use]
pub fn bar(app: &App) -> Option<ProfileBar> {
    let form = app.profile_edit.form.as_ref()?;
    crate::profile_edit::dirty(form).then(|| ProfileBar {
        saving: form.saving,
        error: form.error.clone(),
        flash: app.profile_edit.flash,
    })
}

/// The preview card: the own popout without a guild, with the draft's texts and accent
/// colour over it. The pictures of a picked file are the UI's.
#[must_use]
pub fn preview(app: &App) -> ProfilePopout {
    let Some(me) = app.session.user() else {
        return profile::model(
            app,
            ProfileKey {
                user_id: fluxer_proto::Snowflake(0),
                guild_id: None,
            },
            ProfileAnchor::default(),
        );
    };
    let mut card = profile::model(
        app,
        ProfileKey {
            user_id: me.id,
            guild_id: None,
        },
        ProfileAnchor::default(),
    );
    if let Some(form) = &app.profile_edit.form {
        let draft = &form.draft;
        let trimmed = |text: &str| {
            let text = text.trim();
            (!text.is_empty()).then(|| text.to_owned())
        };
        card.display_name = trimmed(&draft.global_name).unwrap_or_else(|| me.username.clone());
        card.pronouns = trimmed(&draft.pronouns);
        card.bio = trimmed(&draft.bio);
        // The pictures the server has for the draft: a removed one is gone, a picked one
        // is the UI's to draw over the server's.
        let mut partial = me.partial();
        if let ImageValue::Server(hash) = &draft.avatar {
            partial.avatar.clone_from(hash);
            if let Auth::LoggedIn { endpoints, .. } = &app.session.auth {
                card.avatar = media_urls::user_avatar(endpoints, &partial, AVATAR_SIZE_DEFAULT);
            }
        }
        if let ImageValue::Server(hash) = &draft.banner {
            card.banner = match &app.session.auth {
                Auth::LoggedIn { endpoints, .. } => media_urls::user_banner(
                    endpoints,
                    me.id,
                    hash.as_deref(),
                    PROFILE_BANNER_SIZE_POPOUT,
                ),
                _ => None,
            };
        }
        card.accent = profile::accent_color(&partial, draft.accent_color);
        // The badges the draft's settings show, once the preview has answered
        // (`previewProfileBadges ?? cachedProfileBadges`).
        if let Some(shown) = &app.profile_edit.badges.shown {
            let static_cdn = match &app.session.auth {
                Auth::LoggedIn { endpoints, .. } => Some(endpoints.static_cdn.as_str()),
                _ => None,
            };
            card.badges = profile::badges(static_cdn, shown);
        }
    }
    card
}

/// The username modal, while open.
#[must_use]
pub fn username(app: &App) -> Option<UsernameModel> {
    let change = app.profile_edit.username.as_ref()?;
    let session = &app.session;
    let tags = !session.unique_usernames;
    let custom = crate::profile_edit::limits::custom_discriminator(session);
    let current_tag = session
        .user()
        .map(|me| me.discriminator.as_str())
        .unwrap_or_default();
    Some(UsernameModel {
        draft: change.draft.clone(),
        rules: rules(&change.draft),
        can_submit: can_submit(change, session),
        saving: change.saving || change.checking.is_some(),
        error: change.error.clone(),
        tag: tags.then(|| TagField {
            discriminator: change.discriminator.clone(),
            editable: custom,
            note: (!custom).then_some(if session.premium_features {
                crate::profile_edit::username::TAG_PREMIUM
            } else {
                crate::profile_edit::username::TAG_UNAVAILABLE
            }),
            error: custom
                .then(|| {
                    crate::profile_edit::username::tag_error(
                        change,
                        current_tag,
                        session.premium_features,
                    )
                })
                .flatten(),
            upsell: !custom && session.premium_features,
        }),
        reroll: change.reroll.clone(),
    })
}
