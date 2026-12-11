//! "Change username" (Profile spec §6.4): the modal's draft and its two live rules, the
//! guard of a dirty profile form, the request through the identity check, and its outcome.
//!
//! The original: `FluxerTagChangeModal.tsx` (the instance with unique usernames: one field,
//! `UserCommands.update({username})`, then `ModalCommands.pop()` and the toast "Username
//! updated"), `UsernameValidationRules.tsx` (the rules) and `MyProfileTabUsernameSection.tsx`
//! (the page's button).
//!
//! On an instance with tags (#1093) the modal has the tag beside the username: the current
//! tag, read-only unless the account may choose its own (`feature_custom_discriminator`,
//! [`super::limits::custom_discriminator`]). Without custom tags "Continue" first asks
//! whether `username#tag` is taken (`GET /users/check-tag`); taken (and not the user's own),
//! "Username already taken" says the tag will be rerolled, and its "Continue" sends the
//! change anyway (the server picks a free tag). The patch carries `username` and
//! `discriminator`.
//!
//! The request is `ApiRequest::UpdateProfile` with only `username` set, sent through
//! [`admin::sudo::send`](crate::admin::sudo): the identity check is its second owner and
//! reports back here (`Sudo::take_profile_outcomes`) when it went through, was refused or
//! was given up. The password never passes through this module.

use flaxative_i18n::{msg, t};
use fluxer_proto::models::UserPatch;

use super::{ProfileAction, ProfileEdit, UsernameAction, UsernameChange};
use crate::admin::Admin;
use crate::admin::guild::refusal_text;
use crate::admin::sudo::{self, ProfileOutcome};
use crate::effect::{ApiRequest, Effects};
use crate::event::ApiResult;
use crate::event::{CoreEvent, UserAction};
use crate::session::Session;

/// The modal's title (`CHANGE_YOUR_USERNAME_DESCRIPTOR`, `UserMessageDescriptors.ts:61-62`).
pub const CHANGE_YOUR_USERNAME: &str = msg!("Change your username");
/// The modal's description (`FluxerTagChangeModal.tsx:379-382`).
pub const DESCRIPTION: &str = msg!(
    "Usernames can only contain letters (a-z, A-Z), numbers (0-9), and underscores. Usernames are case-insensitive."
);
/// The field's label (`FluxerTagChangeModal.tsx:386`).
pub const USERNAME: &str = msg!("Username");
/// The field's placeholder (`EXAMPLE_FLUXER_TAG`, `I18nDisplayConstants.ts:33`).
pub const PLACEHOLDER: &str = "Marty_McFly";
/// The secondary button (`FluxerTagChangeModal.tsx:429`).
pub const CANCEL: &str = msg!("Cancel");
/// The primary button (`FluxerTagChangeModal.tsx:432`).
pub const CONTINUE: &str = msg!("Continue");
/// The toast on success (`USERNAME_UPDATED_DESCRIPTOR`, `FluxerTagChangeModal.tsx:46-47`).
pub const USERNAME_UPDATED: &str = msg!("Username updated");
/// The page's button (`MyProfileTabUsernameSection.tsx:101`).
pub const CHANGE_USERNAME: &str = msg!("Change username");
/// The tag field's label for screen readers (`TAG_DESCRIPTOR`).
pub const TAG: &str = msg!("Tag");
/// The read-only tag's tooltip where the instance shows premium
/// (`GET_TO_CUSTOMIZE_YOUR_TAG_OR_KEEP_IT_DESCRIPTOR`, Plutonium the premium product).
pub const TAG_PREMIUM: &str =
    msg!("Get Plutonium to customize your tag or keep it when changing your username");
/// The read-only tag's tooltip elsewhere
/// (`CUSTOM_DISCRIMINATORS_ARE_NOT_AVAILABLE_ON_THIS_INSTANCE_DESCRIPTOR`).
pub const TAG_UNAVAILABLE: &str = msg!("Custom discriminators are not available on this instance");
/// The tag `0000` refused (`THE_0000_TAG_IS_RESERVED_FOR_VISIONARY_SUBSCRIBERS_DESCRIPTOR`).
pub const TAG_RESERVED: &str = msg!(
    "The #0000 tag is reserved for Visionary subscribers. Visionary is no longer available for purchase."
);
/// The upsell under the field without custom tags, where the instance shows premium
/// (`PlutoniumUpsell`).
pub const TAG_UPSELL: &str = msg!("Customize your tag or keep it when changing your username");
/// The reroll's confirm (`USERNAME_ALREADY_TAKEN_DESCRIPTOR` and its two lines; `{tag}` is
/// `username#tag`).
pub const ALREADY_TAKEN: &str = msg!("Username already taken");
pub const REROLL_LINE: &str =
    msg!("The username {tag} is already taken. Continuing will reroll your tag automatically.");
pub const REROLL_CANCEL_LINE: &str =
    msg!("Cancel if you want to choose a different username instead.");

/// The first rule (`UsernameValidationRules.tsx:42`).
pub const LENGTH_RULE: &str = msg!("Between 1 and 32 characters");
/// The second rule (`UsernameValidationRules.tsx:47`).
pub const CHARACTERS_RULE: &str =
    msg!("Letters (a-z, A-Z), numbers (0-9), and underscores (_) only");

/// One live rule of the modal and whether the draft meets it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RuleState {
    /// The rule, in the original's words.
    pub label: &'static str,
    /// The draft meets it: the check mark, else the cross.
    pub valid: bool,
}

/// The two rules over `draft` (`validateUsername`): the trimmed draft has 1 to
/// [`USERNAME_MAX`](fluxer_proto::models::USERNAME_MAX) UTF-16 units (JavaScript's length);
/// it is empty or only `[a-zA-Z0-9_]`.
#[must_use]
pub fn rules(draft: &str) -> [RuleState; 2] {
    let trimmed = draft.trim();
    let length = trimmed.encode_utf16().count();
    [
        RuleState {
            label: LENGTH_RULE,
            valid: (1..=fluxer_proto::models::USERNAME_MAX).contains(&length),
        },
        RuleState {
            label: CHARACTERS_RULE,
            valid: trimmed
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_'),
        },
    ]
}

/// Why the typed tag cannot be sent (custom tags only): `0000` where premium is shown and
/// the account does not wear it already (`isVisionaryDiscriminator0000Blocked`; the
/// Visionary plan is not modelled here, the account's current tag stands for it).
#[must_use]
pub fn tag_error(
    change: &UsernameChange,
    current: &str,
    premium_shown: bool,
) -> Option<&'static str> {
    (premium_shown && change.discriminator == "0000" && current != "0000").then_some(TAG_RESERVED)
}

/// Whether "Continue" sends `change`: not while it or its tag check is out, every rule met,
/// and a new name (or, with tags, a new tag of four digits that is not refused) (spec §6.4).
#[must_use]
pub(crate) fn can_submit(change: &UsernameChange, session: &Session) -> bool {
    let Some(me) = session.user() else {
        return false;
    };
    let ready = !change.saving
        && change.checking.is_none()
        && rules(&change.draft).iter().all(|rule| rule.valid);
    if session.unique_usernames {
        return ready && change.draft.trim() != me.username;
    }
    ready
        && change.discriminator.len() == 4
        && tag_error(change, &me.discriminator, session.premium_features).is_none()
        && (change.draft.trim() != me.username || change.discriminator != me.discriminator)
}

/// The username modal: its actions, and the identity check's word on its request. Runs
/// after the administration reducers (the identity check) on the same event.
pub(crate) fn reduce(
    state: &mut ProfileEdit,
    event: &CoreEvent,
    session: &Session,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
) {
    for outcome in admin.sudo.take_profile_outcomes() {
        on_outcome(state, admin, outcome);
    }
    match event {
        CoreEvent::Api(ApiResult::UsernameTagChecked {
            username,
            discriminator,
            taken,
        }) => on_checked(
            state,
            session,
            admin,
            effects,
            username,
            discriminator,
            *taken,
        ),
        CoreEvent::EffectFailed { id, error } => {
            if let Some(change) = state
                .username
                .as_mut()
                .filter(|change| change.checking == Some(*id))
            {
                change.checking = None;
                change.error = Some(refusal_text(error));
            }
        }
        CoreEvent::User(UserAction::Profile(ProfileAction::Username(action))) => {
            on_action(state, session, admin, effects, action);
        }
        _ => {}
    }
}

fn on_action(
    state: &mut ProfileEdit,
    session: &Session,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
    action: &UsernameAction,
) {
    match action {
        UsernameAction::Open => open(state, session),
        UsernameAction::Edit(text) => {
            if let Some(change) = state.username.as_mut() {
                if change.draft != *text {
                    change.rerolled = false;
                }
                change.draft.clone_from(text);
            }
        }
        UsernameAction::EditTag(text) => {
            if let Some(change) = state
                .username
                .as_mut()
                .filter(|_| super::limits::custom_discriminator(session))
            {
                change.discriminator = text.chars().filter(char::is_ascii_digit).take(4).collect();
            }
        }
        UsernameAction::Submit => submit(state, session, admin, effects, false),
        UsernameAction::ConfirmReroll => {
            if state
                .username
                .as_mut()
                .and_then(|change| change.reroll.take())
                .is_some()
            {
                if let Some(change) = state.username.as_mut() {
                    change.rerolled = true;
                }
                submit(state, session, admin, effects, true);
            }
        }
        UsernameAction::CancelReroll => {
            if let Some(change) = state.username.as_mut() {
                change.reroll = None;
            }
        }
        UsernameAction::Close => state.username = None,
    }
}

/// The tag check's answer: taken (and not the user's own tag) asks to reroll; else the change
/// goes.
fn on_checked(
    state: &mut ProfileEdit,
    session: &Session,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
    username: &str,
    discriminator: &str,
    taken: bool,
) {
    let Some(change) = state
        .username
        .as_mut()
        .filter(|change| change.checking.is_some())
    else {
        return;
    };
    if change.draft.trim() != username || change.discriminator != discriminator {
        // The fields changed meanwhile: the check says nothing about them.
        change.checking = None;
        return;
    }
    change.checking = None;
    let same = session
        .user()
        .is_some_and(|me| me.username == username && me.discriminator == discriminator);
    if taken && !same {
        change.reroll = Some(format!("{username}#{discriminator}"));
        return;
    }
    submit(state, session, admin, effects, true);
}

/// "Change username": only while the profile form is clean (the guard: the bar flashes
/// instead).
fn open(state: &mut ProfileEdit, session: &Session) {
    if state.username.is_some() {
        return;
    }
    let Some(me) = session.user() else {
        return;
    };
    if state.form.as_ref().is_some_and(|form| form.dirty()) {
        state.flash = state.flash.wrapping_add(1);
        return;
    }
    state.username = Some(UsernameChange {
        draft: me.username.clone(),
        discriminator: me.discriminator.clone(),
        ..UsernameChange::default()
    });
}

/// "Continue": the trimmed draft goes out (with the tag on an instance with tags) through
/// the identity check; without custom tags the tag is checked first, unless `checked` (the
/// check answered, or the reroll was accepted). The last refusal goes (`handleSubmit` clears
/// the errors).
fn submit(
    state: &mut ProfileEdit,
    session: &Session,
    admin: &mut Admin,
    effects: &mut Effects<'_>,
    checked: bool,
) {
    let Some(change) = state.username.as_mut() else {
        return;
    };
    if !can_submit(change, session) {
        return;
    }
    change.error = None;
    let tags = !session.unique_usernames;
    if tags && !checked && !change.rerolled && !super::limits::custom_discriminator(session) {
        change.checking = Some(effects.api(ApiRequest::CheckUsernameTag {
            username: change.draft.trim().to_owned(),
            discriminator: change.discriminator.clone(),
        }));
        return;
    }
    change.saving = true;
    let patch = UserPatch {
        username: Some(change.draft.trim().to_owned()),
        discriminator: tags.then(|| change.discriminator.clone()),
        ..UserPatch::default()
    };
    sudo::send(
        &mut admin.sudo,
        effects,
        ApiRequest::UpdateProfile {
            patch: Box::new(patch),
            avatar: None,
            banner: None,
            sudo: None,
        },
    );
}

/// The identity check's word on the request. A modal closed meanwhile, or not waiting for
/// an answer, ignores it (the stores take the user anyway).
fn on_outcome(state: &mut ProfileEdit, admin: &mut Admin, outcome: ProfileOutcome) {
    let Some(change) = state.username.as_mut().filter(|change| change.saving) else {
        return;
    };
    match outcome {
        ProfileOutcome::Done => {
            state.username = None;
            admin.toast = Some(t(USERNAME_UPDATED).to_owned());
        }
        ProfileOutcome::Failed(error) => {
            change.saving = false;
            change.error = Some(refusal_text(&error));
        }
        ProfileOutcome::Abandoned => change.saving = false,
    }
}
