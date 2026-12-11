//! The profile form's rules (Profile spec §6.2, §6.3, §9): its life with the Profile tab,
//! editing within the limits, the trimmed dirty test, Reset, Save with only the changed
//! members, the answer, the failure, changes from elsewhere, and the guard of the settings
//! screen.
//!
//! The form is [`admin::form::Form`](crate::admin::form::Form) over a [`ProfileDraft`]. Two
//! things differ from the community forms: the dirty test compares the texts trimmed
//! (`MyProfileTab.tsx:438`), so a draft that differs only in white space is clean; and Reset
//! waits while a save is out (the answer would otherwise rebase onto a draft the user
//! threw away).

use std::time::Duration;

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::UserPatch;
use fluxer_proto::{
    GLOBAL_NAME_MAX, PROFILE_FIELD_EVERYONE, PROFILE_FIELD_FRIENDS, PROFILE_FIELD_MUTUAL_GUILDS,
    PRONOUNS_MAX, UserPrivate,
};

use super::community::{self, ProfileScope};
use super::{ImageSlot, ProfileAction, ProfileDraft, ProfileEdit, ProfileField, images, limits};
use crate::admin::form::{Form, ImageValue};
use crate::channel_create::UNEXPECTED_ERROR;
use crate::chat::port::FileRef;
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::event::{SettingsTab, UserAction};
use crate::ids::EffectId;
use crate::session::Session;
use crate::ui::UiState;

/// The `ProfileFieldPrivacyFlags` bits the local time's switches set.
const TIMEZONE_PRIVACY_BITS: u32 =
    PROFILE_FIELD_EVERYONE | PROFILE_FIELD_FRIENDS | PROFILE_FIELD_MUTUAL_GUILDS;

/// `PROFILE_UPDATED_DESCRIPTOR` (`MyProfileTab.tsx:97`): the toast after a save.
pub const PROFILE_UPDATED: &str = msg!("Profile updated");

/// `RATE_LIMITED_FALLBACK_BODY_DESCRIPTOR` (`RateLimitedConfirmModal.tsx:13`): a 429 that
/// says no wait.
pub const RATE_LIMITED_FALLBACK: &str =
    msg!("Slow down \u{2014} wait a moment before trying again.");

/// Whether the form holds a change: the draft differs from the server's value once the three
/// texts are trimmed. The bar shows and the guard holds while it does.
#[must_use]
pub fn dirty(form: &Form<ProfileDraft>) -> bool {
    trimmed(&form.draft) != trimmed(&form.server)
}

fn trimmed(draft: &ProfileDraft) -> ProfileDraft {
    ProfileDraft {
        global_name: draft.global_name.trim().to_owned(),
        pronouns: draft.pronouns.trim().to_owned(),
        bio: draft.bio.trim().to_owned(),
        accent_color: draft.accent_color,
        avatar: draft.avatar.clone(),
        banner: draft.banner.clone(),
        timezone: draft.timezone.clone(),
        timezone_privacy: draft.timezone_privacy,
        hidden_badges: draft.hidden_badges.clone(),
        badge_variants: draft.badge_variants,
    }
}

/// `text` cut to at most `max` UTF-16 units (an input's `maxLength`, and the server's
/// JavaScript string length), never inside a character.
#[must_use]
pub fn cut_utf16(text: &str, max: usize) -> String {
    let mut units = 0;
    let mut end = 0;
    for (index, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > max {
            break;
        }
        end = index + ch.len_utf8();
    }
    text[..end].to_owned()
}

/// The request of a save: the members where the draft differs from the server's value
/// (spec §5.1, D1). A text goes trimmed, `null` when empty; the accent colour as it is
/// (`null` is the default); a removed picture as `null`; a picked one as the request's file,
/// whose member the runtime fills.
fn request(
    draft: &ProfileDraft,
    server: &ProfileDraft,
) -> (UserPatch, Option<FileRef>, Option<FileRef>) {
    let text = |draft: &str, server: &str| {
        let draft = draft.trim();
        (draft != server.trim()).then(|| (!draft.is_empty()).then(|| draft.to_owned()))
    };
    let mut patch = UserPatch {
        global_name: text(&draft.global_name, &server.global_name),
        pronouns: text(&draft.pronouns, &server.pronouns),
        bio: text(&draft.bio, &server.bio),
        accent_color: (draft.accent_color != server.accent_color).then_some(draft.accent_color),
        timezone: (draft.timezone != server.timezone).then(|| draft.timezone.clone()),
        timezone_privacy_flags: (draft.timezone_privacy != server.timezone_privacy)
            .then_some(draft.timezone_privacy),
        // The whole list, only when it changed (`sameBadgeKeys`, #1095).
        hidden_profile_badges: (draft.hidden_badges != server.hidden_badges)
            .then(|| draft.hidden_badges.clone()),
        ..UserPatch::default()
    };
    let variant = |pick: fn(super::badges::BadgeVariants) -> bool| {
        let value = pick(draft.badge_variants);
        (value != pick(server.badge_variants)).then_some(value)
    };
    patch.premium_badge_masked = variant(|v| v.premium_badge_masked);
    patch.premium_badge_timestamp_hidden = variant(|v| v.premium_badge_timestamp_hidden);
    patch.operator_pass_badge_timestamp_hidden =
        variant(|v| v.operator_pass_badge_timestamp_hidden);
    patch.operator_pass_badge_count_hidden = variant(|v| v.operator_pass_badge_count_hidden);
    let image = |draft: &ImageValue, server: &ImageValue, member: &mut Option<Option<String>>| {
        if draft == server {
            return None;
        }
        match draft {
            ImageValue::Picked(file) => Some(file.clone()),
            ImageValue::Server(None) => {
                *member = Some(None);
                None
            }
            // A hash the server never had for this account cannot be sent back to it; the
            // store never puts one in the draft.
            ImageValue::Server(Some(_)) => None,
        }
    };
    let avatar = image(&draft.avatar, &server.avatar, &mut patch.avatar);
    let banner = image(&draft.banner, &server.banner, &mut patch.banner);
    (patch, avatar, banner)
}

/// What the bar says when a save fails (spec §9): the server's message (for a validation
/// refusal, its fields' messages, which `fluxer-api` joins), the original's rate-limit
/// sentence with the wait, else the generic error, as the community Overview form does.
#[must_use]
pub fn refusal_text(error: &CoreError) -> String {
    match error {
        CoreError::RateLimited { retry_after } if retry_after.is_zero() => {
            t(RATE_LIMITED_FALLBACK).to_owned()
        }
        // `RATE_LIMITED_DURATION_BODY_DESCRIPTOR` (`RateLimitDuration.ts:11`).
        CoreError::RateLimited { retry_after } => tf!(
            "You're being rate limited. Wait {duration} before trying again.",
            duration = rate_limit_duration(*retry_after)
        ),
        CoreError::Http { message, .. } | CoreError::Invalid { message, .. }
            if !message.trim().is_empty() =>
        {
            message.clone()
        }
        _ => t(UNEXPECTED_ERROR).to_owned(),
    }
}

/// `formatRateLimitDuration` (`RateLimitDuration.ts:17-28`): whole seconds, at
/// least one, then minutes and seconds.
fn rate_limit_duration(wait: Duration) -> String {
    let mut seconds = wait.as_secs();
    if wait.subsec_nanos() > 0 {
        seconds += 1;
    }
    let seconds = seconds.max(1);
    if seconds < 60 {
        return tf!(
            "{seconds, plural, one {# second} other {# seconds}}",
            seconds = seconds
        );
    }
    let (minutes, rest) = (seconds / 60, seconds % 60);
    if rest == 0 {
        tf!(
            "{minutes, plural, one {# minute} other {# minutes}}",
            minutes = minutes
        )
    } else {
        tf!(
            "{minutes, plural, one {# minute} other {# minutes}} and {seconds, plural, one {# second} other {# seconds}}",
            minutes = minutes,
            seconds = rest
        )
    }
}

/// Whether the settings screen's own navigation is refused (spec §6.2 "The guard"): while
/// the Profile tab shows a dirty form, another tab and the close button (and Escape, which
/// sends it) raise the flash counter by one and do nothing else. The same tab and
/// `OpenSettings(None)` (the last tab, this one) always pass; so does everything once the
/// screen shows another tab (spec §13 D5). The store applies it before any domain sees the
/// action.
pub fn guard(state: &mut ProfileEdit, action: &UserAction, ui: &UiState) -> bool {
    let leaves = match action {
        UserAction::OpenSettings(Some(tab)) => *tab != SettingsTab::MyProfile,
        UserAction::CloseSettings => true,
        _ => false,
    };
    if !leaves || ui.settings != Some(SettingsTab::MyProfile) {
        return false;
    }
    // The form of the scope: the community's while it is one (Community profiles spec §5.1).
    let held = match state.scope {
        ProfileScope::Global => state.form.as_ref().is_some_and(dirty),
        ProfileScope::Community(_) => community::reduce::dirty(state),
    };
    if !held {
        return false;
    }
    state.flash = state.flash.wrapping_add(1);
    true
}

/// The form follows the settings screen: opening the Profile tab builds it (if no dirty one
/// waits), leaving the tab or the settings with a clean form drops it. The community scope
/// goes back to `Global` on leaving with nothing unsaved (Community profiles spec §5.1); while
/// a community draft waits, the global form stays too (its accent colour is the one the
/// community's counts from).
pub(super) fn follow_tab(
    state: &mut ProfileEdit,
    action: &UserAction,
    ui: &UiState,
    session: &Session,
) {
    let on_profile = match action {
        UserAction::OpenSettings(tab) => {
            tab.unwrap_or(ui.last_settings_tab) == SettingsTab::MyProfile
        }
        UserAction::CloseSettings => false,
        _ => return,
    };
    if on_profile {
        ensure_form(state, session);
        return;
    }
    community::reduce::left_tab(state);
    if state.community.is_none()
        && state
            .form
            .as_ref()
            .is_some_and(|form| !dirty(form) && !form.saving)
    {
        state.form = None;
        state.notice = None;
    }
}

/// The form, built from the session's user when there is none.
pub(super) fn ensure_form<'a>(
    state: &'a mut ProfileEdit,
    session: &Session,
) -> Option<&'a mut Form<ProfileDraft>> {
    if state.form.is_none() {
        let user = session.user()?;
        state.form = Some(Form::new(ProfileDraft::from_user(user)));
    }
    state.form.as_mut()
}

/// The page's actions (the username modal's are Task 6's). `Reset`, `Save` and
/// `DismissNotice` act on the scope's form; the global form's fields are not edited while the
/// scope is a community (Community profiles spec §8.1).
pub(super) fn on_action(
    state: &mut ProfileEdit,
    action: &ProfileAction,
    session: &Session,
    ui: &UiState,
    inputs: &community::reduce::Inputs<'_>,
    effects: &mut Effects<'_>,
) {
    use community::reduce as community_reduce;
    let in_community = matches!(state.scope, ProfileScope::Community(_));
    match action {
        ProfileAction::Edit(_) if in_community => {}
        ProfileAction::Reset if in_community => community_reduce::reset(state),
        ProfileAction::Save if in_community => community_reduce::save(state, session, effects),
        ProfileAction::DismissNotice if in_community => community_reduce::dismiss_notice(state),
        ProfileAction::Edit(field) => on_edit(state, field, session),
        ProfileAction::Reset => {
            if let Some(form) = state.form.as_mut().filter(|form| !form.saving) {
                form.reset();
                state.notice = None;
                state.errors = super::FieldErrors::default();
            }
        }
        ProfileAction::Save => on_save(state, effects),
        ProfileAction::DismissNotice => state.notice = None,
        ProfileAction::RetryBadges => super::badges::retry(state),
        ProfileAction::Username(_) => {}
        // "Profile type" works on the tab only.
        ProfileAction::SelectScope(scope) => {
            if ui.settings == Some(SettingsTab::MyProfile) {
                community_reduce::select_scope(state, *scope, session, inputs, effects);
            }
        }
        ProfileAction::Community(field) => community_reduce::edit(state, field, session, inputs),
        ProfileAction::RetryCommunity => community_reduce::retry(state, session, effects),
        // The bio's field has its own reducer (`profile_edit::bio`).
        ProfileAction::Bio(_) => {}
    }
}

fn on_edit(state: &mut ProfileEdit, field: &ProfileField, session: &Session) {
    let limits = limits(session);
    if let ProfileField::Bio(text) = field {
        set_bio(state, &cut_utf16(text, limits.bio_max), session);
        return;
    }
    let picked = |slot, file: &Option<FileRef>| match file {
        Some(file) => images::check(file, slot, &limits).map(|()| ImageValue::Picked(file.clone())),
        None => Ok(ImageValue::Server(None)),
    };
    // A refused picture changes nothing but the alert.
    let image = match field {
        ProfileField::Avatar(file) => Some((ImageSlot::Avatar, picked(ImageSlot::Avatar, file))),
        ProfileField::Banner(file) => Some((ImageSlot::Banner, picked(ImageSlot::Banner, file))),
        _ => None,
    };
    if let Some((_, Err(notice))) = &image {
        state.notice = Some(*notice);
        return;
    }
    state.errors.clear(field);
    let Some(form) = ensure_form(state, session) else {
        return;
    };
    let draft = &mut form.draft;
    match (field, image) {
        (ProfileField::GlobalName(text), _) => draft.global_name = cut_utf16(text, GLOBAL_NAME_MAX),
        (ProfileField::Pronouns(text), _) => draft.pronouns = cut_utf16(text, PRONOUNS_MAX),
        (ProfileField::AccentColor(color), _) => {
            draft.accent_color = color.map(|color| color & 0x00FF_FFFF);
        }
        (ProfileField::Timezone(zone), _) => {
            let zone = zone.clone().filter(|zone| !zone.trim().is_empty());
            // `handleTimezoneChange`: the first zone chosen shows the local time to everyone.
            if draft.timezone.is_none() && zone.is_some() {
                draft.timezone_privacy = PROFILE_FIELD_EVERYONE;
            }
            draft.timezone = zone;
        }
        (ProfileField::TimezonePrivacy { flag, on }, _) => {
            let flag = flag & TIMEZONE_PRIVACY_BITS;
            if *on {
                draft.timezone_privacy |= flag;
            } else {
                draft.timezone_privacy &= !flag;
            }
        }
        // `handleBadgeHiddenToggle`, `handleBadgeVariantToggle` (#1095).
        (ProfileField::BadgeHidden { key, hidden }, _) => {
            let mut keys = std::mem::take(&mut draft.hidden_badges);
            keys.retain(|known| known != key);
            if *hidden {
                keys.push(key.clone());
            }
            draft.hidden_badges = super::badges::hidden_keys(keys);
        }
        (ProfileField::BadgeVariant { variant, on }, _) => {
            draft.badge_variants.set(*variant, *on);
        }
        (_, Some((ImageSlot::Avatar, Ok(value)))) => {
            draft.avatar = value;
            state.notice = None;
        }
        (_, Some((ImageSlot::Banner, Ok(value)))) => {
            draft.banner = value;
            state.notice = None;
        }
        _ => {}
    }
}

/// Writes `wire` as the draft's bio (the form built if there is none) and drops the bio's
/// refusal: an edit of the bio, from `ProfileField::Bio` (cut to the limit first) or from the
/// bio's rich field (Bio editor plan Task 5, which keeps to the limit itself).
pub(super) fn set_bio(state: &mut ProfileEdit, wire: &str, session: &Session) {
    state.errors.bio = None;
    if let Some(form) = ensure_form(state, session) {
        wire.clone_into(&mut form.draft.bio);
    }
}

fn on_save(state: &mut ProfileEdit, effects: &mut Effects<'_>) {
    let Some(form) = state.form.as_mut() else {
        return;
    };
    if form.saving || !dirty(form) {
        return;
    }
    let (patch, avatar, banner) = request(&form.draft, &form.server);
    if !form.begin_save() {
        return;
    }
    state.errors = super::FieldErrors::default();
    let id = effects.api(ApiRequest::UpdateProfile {
        patch: Box::new(patch),
        avatar,
        banner,
        sudo: None,
    });
    state.write = Some(id);
}

/// `ProfileSaved`: the answer to this form's save settles it and toasts (`toast`, the
/// settings forms' toast); any other (the
/// username change's) is the server's new word, as a `USER_UPDATE`.
pub(super) fn on_saved(state: &mut ProfileEdit, user: &UserPrivate, toast: &mut Option<String>) {
    let server = ProfileDraft::from_user(user);
    if state.write.take().is_some() {
        if let Some(form) = state.form.as_mut() {
            form.saved(server);
        }
        state.errors = super::FieldErrors::default();
        *toast = Some(t(PROFILE_UPDATED).to_owned());
    } else {
        resync(state, server);
    }
}

/// `USER_UPDATE`: a clean form follows; a dirty one keeps the touched fields
/// (`RemoteFormReset`).
pub(super) fn resync(state: &mut ProfileEdit, server: ProfileDraft) {
    let Some(form) = state.form.as_mut() else {
        return;
    };
    if !dirty(form) && !form.saving {
        // A difference in white space alone is not a change to keep.
        form.draft = form.server.clone();
    }
    form.resync(server);
}

/// The save failed: the draft stays; a validation refusal naming the form's fields shows
/// under them (#1560), anything else in the bar.
pub(super) fn on_failed(state: &mut ProfileEdit, id: EffectId, error: &CoreError) {
    if state.write != Some(id) {
        return;
    }
    state.write = None;
    let Some(form) = state.form.as_mut() else {
        return;
    };
    if let CoreError::Invalid { fields, .. } = error {
        let (errors, rest) = super::FieldErrors::from_fields(fields);
        if !errors.is_empty() {
            state.errors = errors;
            match rest {
                Some(rest) => form.failed(rest),
                None => form.abandon(),
            }
            return;
        }
    }
    form.failed(refusal_text(error));
}
