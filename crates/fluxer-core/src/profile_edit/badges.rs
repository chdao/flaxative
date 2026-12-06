//! Settings → Profile → "Badges" (#1095; `MP/my_profile_tab/ProfileBadgeSettings.tsx`,
//! `useProfileBadgePreview`, `MyProfileTab.tsx:631-644, 718-733`): which badges other people
//! see, and the badges' variants.
//!
//! The hidden keys and the four variants are fields of the profile form ([`ProfileDraft`]),
//! saved with its bar. The list of badges the user holds comes from
//! `POST /users/@me/profile-badges/preview` with the form's badge settings
//! ([`ApiRequest::PreviewProfileBadges`]): asked when the form is built, and again when a
//! switch changes them. One request is out at a time; a change made meanwhile is asked for
//! once the answer arrives (the original debounces by 250 ms). A failure shows "Your badges
//! couldn't be loaded." with "Try again" ([`ProfileAction::RetryBadges`]).
//!
//! [`ProfileDraft`]: super::ProfileDraft
//! [`ProfileAction::RetryBadges`]: super::ProfileAction::RetryBadges

use fluxer_proto::UserPrivate;
use fluxer_proto::models::{
    OwnProfileBadge, ProfileBadge, ProfileBadgePreview, ProfileBadgePreviewRequest,
};

use super::{ProfileDraft, ProfileEdit};
use crate::effect::{ApiRequest, Effects};
use crate::ids::EffectId;

/// A badge variant of the profile (`ProfileBadgeVariantField`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BadgeVariant {
    /// `premium_badge_masked`: "Mask Visionary as subscription".
    PremiumMasked,
    /// `premium_badge_timestamp_hidden`: "Hide … purchase date".
    PremiumTimestampHidden,
    /// `operator_pass_badge_timestamp_hidden`: "Hide when you got your Operator Pass".
    OperatorPassTimestampHidden,
    /// `operator_pass_badge_count_hidden`: "Hide how many Operator Passes you have".
    OperatorPassCountHidden,
}

/// The four variants as the form holds them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BadgeVariants {
    pub premium_badge_masked: bool,
    pub premium_badge_timestamp_hidden: bool,
    pub operator_pass_badge_timestamp_hidden: bool,
    pub operator_pass_badge_count_hidden: bool,
}

impl BadgeVariants {
    /// As the server has them.
    #[must_use]
    pub fn from_user(user: &UserPrivate) -> Self {
        Self {
            premium_badge_masked: user.premium_badge_masked,
            premium_badge_timestamp_hidden: user.premium_badge_timestamp_hidden,
            operator_pass_badge_timestamp_hidden: user.operator_pass_badge_timestamp_hidden,
            operator_pass_badge_count_hidden: user.operator_pass_badge_count_hidden,
        }
    }

    /// The value of `variant`.
    #[must_use]
    pub fn get(self, variant: BadgeVariant) -> bool {
        match variant {
            BadgeVariant::PremiumMasked => self.premium_badge_masked,
            BadgeVariant::PremiumTimestampHidden => self.premium_badge_timestamp_hidden,
            BadgeVariant::OperatorPassTimestampHidden => self.operator_pass_badge_timestamp_hidden,
            BadgeVariant::OperatorPassCountHidden => self.operator_pass_badge_count_hidden,
        }
    }

    /// Sets `variant` to `on`.
    pub fn set(&mut self, variant: BadgeVariant, on: bool) {
        let slot = match variant {
            BadgeVariant::PremiumMasked => &mut self.premium_badge_masked,
            BadgeVariant::PremiumTimestampHidden => &mut self.premium_badge_timestamp_hidden,
            BadgeVariant::OperatorPassTimestampHidden => {
                &mut self.operator_pass_badge_timestamp_hidden
            }
            BadgeVariant::OperatorPassCountHidden => &mut self.operator_pass_badge_count_hidden,
        };
        *slot = on;
    }
}

/// The hidden keys as the form keeps them: sorted, each once (`sameBadgeKeys` compares them
/// as a set), at most the server's 1008.
#[must_use]
pub fn hidden_keys(keys: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut keys: Vec<String> = keys
        .into_iter()
        .filter(|key| !key.trim().is_empty())
        .collect();
    keys.sort();
    keys.dedup();
    keys.truncate(HIDDEN_MAX);
    keys
}

/// `HiddenProfileBadgesType`'s `maxItems`.
const HIDDEN_MAX: usize = 1008;

/// The list of badges the user holds, as the preview answered it.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum BadgeList {
    /// Not answered yet (`Spinner`).
    #[default]
    Loading,
    /// The preview failed ("Your badges couldn't be loaded.", "Try again").
    Failed,
    /// Every badge held, in display order.
    Loaded(Vec<OwnProfileBadge>),
}

/// The badge preview's state ([`ProfileEdit::badges`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Badges {
    pub list: BadgeList,
    /// What other people would see with the form's settings, as the last answered preview
    /// had it (`profile_badges`): the preview card draws these instead of the saved badges
    /// (`ProfilePreview.tsx:119`). Kept while a later preview is out; `None` before the
    /// first answer.
    pub shown: Option<Vec<ProfileBadge>>,
    /// The request out, if any, and the last one sent.
    request: Option<EffectId>,
    last: Option<EffectId>,
    /// The settings of the last request sent, answered or not: a change of the form's
    /// asks again.
    asked: Option<ProfileBadgePreviewRequest>,
}

impl Eq for Badges {}

impl Badges {
    /// Whether `id` is the preview out.
    #[must_use]
    pub fn is_request(&self, id: EffectId) -> bool {
        self.request == Some(id)
    }

    /// Whether `id` was the last preview sent (out, or just answered or failed).
    #[must_use]
    pub(super) fn was_request(&self, id: EffectId) -> bool {
        self.last == Some(id)
    }
}

/// The preview's request for `draft`'s badge settings.
#[must_use]
pub fn request(draft: &ProfileDraft) -> ProfileBadgePreviewRequest {
    let variants = draft.badge_variants;
    ProfileBadgePreviewRequest {
        hidden_profile_badges: draft.hidden_badges.clone(),
        premium_badge_masked: variants.premium_badge_masked,
        premium_badge_timestamp_hidden: variants.premium_badge_timestamp_hidden,
        operator_pass_badge_timestamp_hidden: variants.operator_pass_badge_timestamp_hidden,
        operator_pass_badge_count_hidden: variants.operator_pass_badge_count_hidden,
    }
}

/// After every event: while the form shows, asks for the preview of its badge settings when
/// none is out and they differ from the last asked; without a form, forgets it all (the next
/// opening asks again).
pub(super) fn follow(state: &mut ProfileEdit, effects: &mut Effects<'_>) {
    let Some(form) = state.form.as_ref() else {
        if state.badges.request.is_none() && state.badges != Badges::default() {
            state.badges = Badges::default();
        }
        return;
    };
    if state.badges.request.is_some() {
        return;
    }
    let wanted = request(&form.draft);
    if state.badges.asked.as_ref() == Some(&wanted) {
        return;
    }
    let id = effects.api(ApiRequest::PreviewProfileBadges(wanted.clone()));
    state.badges.request = Some(id);
    state.badges.last = Some(id);
    state.badges.asked = Some(wanted);
}

/// "Try again": the last settings are asked for again.
pub(super) fn retry(state: &mut ProfileEdit) {
    if state.badges.request.is_none() {
        state.badges.asked = None;
        state.badges.list = BadgeList::Loading;
    }
}

/// The preview `id` answered with `preview`.
pub(super) fn answered(state: &mut ProfileEdit, id: EffectId, preview: &ProfileBadgePreview) {
    if state.badges.is_request(id) {
        state.badges.request = None;
        state.badges.list = BadgeList::Loaded(preview.own_badges.clone());
        state.badges.shown = Some(preview.profile_badges.clone());
    }
}

/// The preview `id` failed: the list says so unless it has one already (a later change's
/// failure keeps the list it had).
pub(super) fn failed(state: &mut ProfileEdit, id: EffectId) {
    if state.badges.is_request(id) {
        state.badges.request = None;
        if !matches!(state.badges.list, BadgeList::Loaded(_)) {
            state.badges.list = BadgeList::Failed;
        }
    }
}
