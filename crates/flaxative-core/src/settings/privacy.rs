//! The Privacy page's rules (Settings plan Task 17; spec §9.1, §9.2, §9.5).
//!
//! - **Friend requests** (`T/privacy_safety_tab/ConnectionsTab.tsx:303-318`): each switch
//!   toggles its bit on the flags as shown ([`friend_source`]); while "Everyone" (bit 4) is
//!   on, the other two read on and are disabled ([`friend_requests`]).
//! - **Incoming calls and group chats** (`CommunicationTab.tsx:96-123`): the four choices
//!   ([`Permission`]) are read as `resolveBaseValue` reads them and written as
//!   `nextFlagsForBaseChange` writes them (the choice's bit alone; custom keeps the custom
//!   bits shown, or friends of friends when there are none); the custom switches as
//!   `nextFlagsForAdditiveToggle` (the three base bits dropped, friends only when nothing is
//!   left); "Receive calls silently" (bit 32, calls only, hidden for nobody) as
//!   `handleIncomingCallModifierToggle`. The server normalises what it stores
//!   (`UserAccountSettingsService.ts:431-455`); what it answers is what is shown, by the
//!   write queue.
//! - **Direct messages from community members, and from bots** (spec §9.2,
//!   `ConnectionsTab.tsx:94-191,242-294`): with no community, the switch writes its default
//!   alone; otherwise it asks ([`DmQuestion`]) whether to apply it to every community the
//!   user is in now ([`DmAnswer::ApplyToAll`]: the default with every current id, or the
//!   empty list) or only to those joined later ([`DmAnswer::Skip`]: the default alone).
//! - **Voice activity** (spec §9.5, `ActiveNowTab.tsx:111-151`): the switch asks first; the
//!   confirmation sends `PUT /users/@me/settings/voice-activity-sharing`. One change per
//!   [`VOICE_ACTIVITY_COOLDOWN`] (`const/UserConstants.ts:373`), counted from the user's
//!   `last_voice_activity_sharing_change_at`: the switch is disabled with the time left. The
//!   fork refuses a change too soon with `VOICE_ACTIVITY_SHARING_ON_COOLDOWN` and no
//!   `retry_after`; the time left is then counted from that date, or from a wait the server
//!   names (a 429), which wins.
//!
//! Every write is a [`SettingsAction::Write`] applied after the action's event, through the
//! queue. "Now" is always an argument: the store has no clock.

use std::time::Duration;

use flaxative_i18n::{msg, t};
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::{
    FriendSourceFlags, GatewayEvent, GroupDmAddFlags, IncomingCallFlags, Snowflake, Timestamp,
    UserPrivate, UserSettings,
};

use super::{SettingsAction, UserSettingsState};
use crate::effect::{ApiRequest, Effects};
use crate::error::CoreError;
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::ids::EffectId;

/// One change of the voice-activity sharing default per this long
/// (`VOICE_ACTIVITY_SHARING_COOLDOWN_MS`, `const/UserConstants.ts:373`).
pub const VOICE_ACTIVITY_COOLDOWN: Duration = Duration::from_secs(24 * 60 * 60);

/// Whether the account is an adult, for the server's defaults of a member the settings leave
/// out (`friend_source_flags`, `default_guilds_restricted`). The store does not know the
/// account's age; the server sends both members in every answer, and a missing one reads
/// as the more restrictive default.
pub const ADULT_UNKNOWN: bool = false;

/// `ActiveNowTab.tsx:66` (`TOAST_SUCCESS_DESCRIPTOR`).
pub const VOICE_ACTIVITY_UPDATED: &str = msg!("Voice activity sharing updated");
/// `ActiveNowTab.tsx:70` (`TOAST_ERROR_DESCRIPTOR`).
pub const VOICE_ACTIVITY_FAILED: &str = msg!("Couldn't update voice activity sharing right now");

/// The refusal of a second change within [`VOICE_ACTIVITY_COOLDOWN`] (a validation code).
const ON_COOLDOWN: &str = "VOICE_ACTIVITY_SHARING_ON_COOLDOWN";

/// A choice of "Allowed callers" and "Allowed invites" (`CommunicationPermissionValue`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Permission {
    /// "Block all incoming calls" / "No one can add you to group chats without asking".
    Nobody,
    /// "Only friends can call you (recommended)" / "Only friends can add you without
    /// asking (recommended)".
    FriendsOnly,
    /// "Friends and selected groups can …": the two switches below.
    Custom,
    /// "Anyone can call you, including strangers" / "Anyone can add you to group chats".
    Everyone,
}

impl Permission {
    /// The choices in the original's order (`buildCommunicationOptions`).
    pub const ALL: [Self; 4] = [
        Self::Nobody,
        Self::FriendsOnly,
        Self::Custom,
        Self::Everyone,
    ];
}

/// A switch of the custom choice: "Friends of friends", "Community members".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CustomGroup {
    FriendsOfFriends,
    CommunityMembers,
}

/// A switch of "Friend requests".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FriendSource {
    /// "Everyone" (`NO_RELATION`).
    Everyone,
    /// "Friends of friends" (`MUTUAL_FRIENDS`).
    FriendsOfFriends,
    /// "Community members" (`MUTUAL_GUILDS`).
    CommunityMembers,
}

/// The bits one of the two permission sets gives each choice.
struct Bits {
    nobody: u32,
    friends_only: u32,
    everyone: u32,
    friends_of_friends: u32,
    members: u32,
}

const CALL_BITS: Bits = Bits {
    nobody: IncomingCallFlags::NOBODY.bits(),
    friends_only: IncomingCallFlags::FRIENDS_ONLY.bits(),
    everyone: IncomingCallFlags::EVERYONE.bits(),
    friends_of_friends: IncomingCallFlags::FRIENDS_OF_FRIENDS.bits(),
    members: IncomingCallFlags::GUILD_MEMBERS.bits(),
};

const GROUP_BITS: Bits = Bits {
    nobody: GroupDmAddFlags::NOBODY.bits(),
    friends_only: GroupDmAddFlags::FRIENDS_ONLY.bits(),
    everyone: GroupDmAddFlags::EVERYONE.bits(),
    friends_of_friends: GroupDmAddFlags::FRIENDS_OF_FRIENDS.bits(),
    members: GroupDmAddFlags::GUILD_MEMBERS.bits(),
};

impl Bits {
    const fn group(&self, group: CustomGroup) -> u32 {
        match group {
            CustomGroup::FriendsOfFriends => self.friends_of_friends,
            CustomGroup::CommunityMembers => self.members,
        }
    }

    /// `resolveBaseValue`.
    fn base(&self, flags: u32) -> Permission {
        let has = |flag: u32| flags & flag == flag;
        if has(self.nobody) {
            Permission::Nobody
        } else if has(self.everyone) {
            Permission::Everyone
        } else if has(self.friends_only) {
            Permission::FriendsOnly
        } else {
            Permission::Custom
        }
    }

    /// `nextFlagsForBaseChange`.
    fn choose(&self, current: u32, choice: Permission) -> u32 {
        match choice {
            Permission::Nobody => self.nobody,
            Permission::FriendsOnly => self.friends_only,
            Permission::Everyone => self.everyone,
            Permission::Custom => {
                let custom = current & (self.friends_of_friends | self.members);
                if custom == 0 {
                    self.friends_of_friends
                } else {
                    custom
                }
            }
        }
    }

    /// `nextFlagsForAdditiveToggle`.
    fn toggle(&self, current: u32, group: CustomGroup, on: bool) -> u32 {
        let flag = self.group(group);
        let mut next = current & !(self.nobody | self.friends_only | self.everyone);
        if on {
            next |= flag;
        } else {
            next &= !flag;
        }
        if next == 0 { self.friends_only } else { next }
    }
}

/// The choice "Allowed callers" shows for `flags`.
#[must_use]
pub fn call_permission(flags: IncomingCallFlags) -> Permission {
    CALL_BITS.base(flags.bits())
}

/// What choosing `choice` in "Allowed callers" writes, the flags shown being `current`.
#[must_use]
pub fn call_choice(current: IncomingCallFlags, choice: Permission) -> IncomingCallFlags {
    IncomingCallFlags::from_bits_retain(CALL_BITS.choose(current.bits(), choice))
}

/// What turning a custom switch of "Allowed callers" writes.
#[must_use]
pub fn call_custom(current: IncomingCallFlags, group: CustomGroup, on: bool) -> IncomingCallFlags {
    IncomingCallFlags::from_bits_retain(CALL_BITS.toggle(current.bits(), group, on))
}

/// What "Receive calls silently" writes: its bit alone changes.
#[must_use]
pub fn call_silent(current: IncomingCallFlags, on: bool) -> IncomingCallFlags {
    let mut next = current;
    next.set(IncomingCallFlags::SILENT_EVERYONE, on);
    next
}

/// The choice "Allowed invites" shows for `flags`.
#[must_use]
pub fn group_permission(flags: GroupDmAddFlags) -> Permission {
    GROUP_BITS.base(flags.bits())
}

/// What choosing `choice` in "Allowed invites" writes.
#[must_use]
pub fn group_choice(current: GroupDmAddFlags, choice: Permission) -> GroupDmAddFlags {
    GroupDmAddFlags::from_bits_retain(GROUP_BITS.choose(current.bits(), choice))
}

/// What turning a custom switch of "Allowed invites" writes.
#[must_use]
pub fn group_custom(current: GroupDmAddFlags, group: CustomGroup, on: bool) -> GroupDmAddFlags {
    GroupDmAddFlags::from_bits_retain(GROUP_BITS.toggle(current.bits(), group, on))
}

/// What turning a switch of "Friend requests" writes (`handleFriendRequestToggle`).
#[must_use]
pub fn friend_source(
    current: FriendSourceFlags,
    source: FriendSource,
    on: bool,
) -> FriendSourceFlags {
    let flag = match source {
        FriendSource::Everyone => FriendSourceFlags::NO_RELATION,
        FriendSource::FriendsOfFriends => FriendSourceFlags::MUTUAL_FRIENDS,
        FriendSource::CommunityMembers => FriendSourceFlags::MUTUAL_GUILDS,
    };
    let mut next = current;
    next.set(flag, on);
    next
}

/// The "Friend requests" switches as shown.
#[expect(
    clippy::struct_excessive_bools,
    reason = "three switches and whether two of them are disabled"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FriendRequests {
    pub flags: FriendSourceFlags,
    pub everyone: bool,
    /// On while "Everyone" is.
    pub friends_of_friends: bool,
    /// On while "Everyone" is.
    pub community_members: bool,
    /// "Friends of friends" and "Community members" are disabled: "Everyone" is on.
    pub others_disabled: bool,
}

/// The "Friend requests" switches for `flags`.
#[must_use]
pub fn friend_requests(flags: FriendSourceFlags) -> FriendRequests {
    let everyone = flags.contains(FriendSourceFlags::NO_RELATION);
    FriendRequests {
        flags,
        everyone,
        friends_of_friends: everyone || flags.contains(FriendSourceFlags::MUTUAL_FRIENDS),
        community_members: everyone || flags.contains(FriendSourceFlags::MUTUAL_GUILDS),
        others_disabled: everyone,
    }
}

/// The "Incoming calls" section as shown.
#[expect(
    clippy::struct_excessive_bools,
    reason = "three switches and which of them are shown"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallsRow {
    pub flags: IncomingCallFlags,
    pub choice: Permission,
    /// The two custom switches are shown: the choice is custom.
    pub custom_switches: bool,
    pub friends_of_friends: bool,
    pub community_members: bool,
    /// "Receive calls silently" is shown: the choice is not nobody.
    pub silent_switch: bool,
    pub silent: bool,
}

/// The "Incoming calls" section for `flags`.
#[must_use]
pub fn calls(flags: IncomingCallFlags) -> CallsRow {
    let choice = call_permission(flags);
    CallsRow {
        flags,
        choice,
        custom_switches: choice == Permission::Custom,
        friends_of_friends: flags.contains(IncomingCallFlags::FRIENDS_OF_FRIENDS),
        community_members: flags.contains(IncomingCallFlags::GUILD_MEMBERS),
        silent_switch: choice != Permission::Nobody,
        silent: flags.contains(IncomingCallFlags::SILENT_EVERYONE),
    }
}

/// The "Group chats" section as shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupsRow {
    pub flags: GroupDmAddFlags,
    pub choice: Permission,
    /// The two custom switches are shown: the choice is custom.
    pub custom_switches: bool,
    pub friends_of_friends: bool,
    pub community_members: bool,
}

/// The "Group chats" section for `flags`.
#[must_use]
pub fn groups(flags: GroupDmAddFlags) -> GroupsRow {
    let choice = group_permission(flags);
    GroupsRow {
        flags,
        choice,
        custom_switches: choice == Permission::Custom,
        friends_of_friends: flags.contains(GroupDmAddFlags::FRIENDS_OF_FRIENDS),
        community_members: flags.contains(GroupDmAddFlags::GUILD_MEMBERS),
    }
}

/// Whose direct messages a switch of "Direct messages" is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DmSenders {
    /// "Allow direct messages from community members" (`default_guilds_restricted`,
    /// `restricted_guilds`).
    Members,
    /// "Allow direct messages from community bots" (`bot_default_guilds_restricted`,
    /// `bot_restricted_guilds`).
    Bots,
}

/// The answers of the question a "Direct messages" switch asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DmAnswer {
    /// "Allow for all communities" / "Block for all communities".
    ApplyToAll,
    /// "Skip this step": communities joined from now on only.
    Skip,
}

/// The open question of a "Direct messages" switch (`DirectMessagesConfirmModal`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DmQuestion {
    pub senders: DmSenders,
    /// The switch was turned on.
    pub allow: bool,
    /// The communities the user was in when the switch turned, lowest id first: "apply to
    /// all" restricts these.
    guild_ids: Vec<Snowflake>,
}

/// What the switch of `senders` writes: the default, and with `apply_to` the per-community
/// list (every id when blocking, none when allowing).
#[must_use]
pub fn dm_write(
    senders: DmSenders,
    allow: bool,
    apply_to: Option<&[Snowflake]>,
) -> UserSettingsPatch {
    let list = apply_to.map(|ids| if allow { Vec::new() } else { ids.to_vec() });
    match senders {
        DmSenders::Members => UserSettingsPatch {
            default_guilds_restricted: Some(!allow),
            restricted_guilds: list,
            ..UserSettingsPatch::default()
        },
        DmSenders::Bots => UserSettingsPatch {
            bot_default_guilds_restricted: Some(!allow),
            bot_restricted_guilds: list,
            ..UserSettingsPatch::default()
        },
    }
}

/// The "Direct messages" switches as shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirectMessagesRow<'a> {
    /// Members of a community joined from now on may send direct messages.
    pub members: bool,
    /// So may its bots.
    pub bots: bool,
    /// The question open, if any.
    pub question: Option<&'a DmQuestion>,
}

/// The "Direct messages" switches over `settings` (the account's as shown).
#[must_use]
pub fn direct_messages<'a>(
    state: &'a PrivacyState,
    settings: Option<&UserSettings>,
) -> DirectMessagesRow<'a> {
    DirectMessagesRow {
        members: settings.is_some_and(|s| !s.default_guilds_restricted(ADULT_UNKNOWN)),
        bots: settings.is_none_or(|s| !s.bot_default_guilds_restricted()),
        question: state.dm_question.as_ref(),
    }
}

/// The voice-activity switch's request on its way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VoiceSent {
    id: EffectId,
    /// When it was sent, as the confirmation said.
    at: Timestamp,
    value: bool,
}

/// The voice-activity switch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoiceActivity {
    /// The confirmation open, with the value it would set.
    pub confirm: Option<bool>,
    sent: Option<VoiceSent>,
    /// The value the server took, until the next settings from the server.
    set_to: Option<bool>,
    /// The change the server answered, dated.
    changed_at: Option<Timestamp>,
    /// The end of a wait the server's refusal named.
    refused_until: Option<Timestamp>,
}

/// The voice-activity switch as shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceActivityRow {
    pub sharing: bool,
    /// Off: a change is on its way, or one was made less than a day ago.
    pub disabled: bool,
    /// "Available again in {time}": the cooldown left, if any.
    pub time_left: Option<Duration>,
    /// The confirmation open, with the value it would set.
    pub confirm: Option<bool>,
    pub submitting: bool,
}

/// The time left in the original's units (`formatRemaining`: whole seconds, rounded up).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remaining {
    pub hours: u64,
    pub minutes: u64,
    pub seconds: u64,
}

/// `formatRemaining`'s parts of `left`: hours and minutes when there are hours, minutes
/// alone when there are minutes, else the seconds.
#[must_use]
pub fn remaining(left: Duration) -> Remaining {
    let total = left.as_millis().div_ceil(1000);
    let total = u64::try_from(total).unwrap_or(u64::MAX);
    Remaining {
        hours: total / 3600,
        minutes: (total % 3600) / 60,
        seconds: total % 60,
    }
}

/// The voice-activity switch at `now`.
#[must_use]
pub fn voice_activity(
    state: &PrivacyState,
    settings: Option<&UserSettings>,
    me: Option<&UserPrivate>,
    now: Timestamp,
) -> VoiceActivityRow {
    let voice = &state.voice_activity;
    let sharing = voice
        .set_to
        .unwrap_or_else(|| settings.is_none_or(UserSettings::default_share_voice_activity));
    let until = [cooldown_end(voice, me), voice.refused_until]
        .into_iter()
        .flatten()
        .max();
    let time_left = until.and_then(|until| {
        let left = until.unix_millis().saturating_sub(now.unix_millis());
        u64::try_from(left)
            .ok()
            .filter(|left| *left > 0)
            .map(Duration::from_millis)
    });
    let submitting = voice.sent.is_some();
    VoiceActivityRow {
        sharing,
        disabled: submitting || time_left.is_some(),
        time_left,
        confirm: voice.confirm,
        submitting,
    }
}

/// A day after the last change known.
fn cooldown_end(voice: &VoiceActivity, me: Option<&UserPrivate>) -> Option<Timestamp> {
    let last = [
        me.and_then(|me| me.last_voice_activity_sharing_change_at),
        voice.changed_at,
    ]
    .into_iter()
    .flatten()
    .max()?;
    later(last, VOICE_ACTIVITY_COOLDOWN)
}

fn later(at: Timestamp, by: Duration) -> Option<Timestamp> {
    let by = i64::try_from(by.as_millis()).ok()?;
    Timestamp::from_unix_millis(at.unix_millis().saturating_add(by))
}

/// The Privacy page's state ([`UserSettingsState::privacy`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrivacyState {
    /// The question a "Direct messages" switch asked.
    pub dm_question: Option<DmQuestion>,
    pub voice_activity: VoiceActivity,
}

/// Something done on the Privacy page, carried by
/// [`SettingsAction::Privacy`](super::SettingsAction::Privacy).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrivacyAction {
    /// A switch of "Friend requests".
    SetFriendSource { source: FriendSource, on: bool },
    /// A choice of "Allowed callers".
    SetCallers(Permission),
    /// A custom switch of "Allowed callers".
    SetCallCustom { group: CustomGroup, on: bool },
    /// "Receive calls silently".
    SetCallsSilent(bool),
    /// A choice of "Allowed invites".
    SetGroupInvites(Permission),
    /// A custom switch of "Allowed invites".
    SetGroupCustom { group: CustomGroup, on: bool },
    /// A switch of "Direct messages": written, or asked about while the user is in a
    /// community.
    SetDirectMessages { senders: DmSenders, allow: bool },
    /// The answer to the open [`DmQuestion`].
    AnswerDmQuestion(DmAnswer),
    /// The question closed without an answer: nothing changes.
    CloseDmQuestion,
    /// The voice-activity switch turned: the confirmation opens.
    AskVoiceActivity(bool),
    /// The confirmation's primary button, at `now`.
    ConfirmVoiceActivity { now: Timestamp },
    /// The confirmation closed.
    CloseVoiceActivity,
}

/// What the Privacy page's rules read from the rest of the store.
pub(crate) struct PrivacyCtx<'a> {
    pub guilds: &'a Guilds,
    pub me: Option<&'a UserPrivate>,
}

impl PrivacyCtx<'_> {
    /// The communities the user is in, lowest id first.
    fn guild_ids(&self) -> Vec<Snowflake> {
        let mut ids: Vec<Snowflake> = self.guilds.by_id.keys().copied().collect();
        ids.sort_unstable();
        ids
    }
}

/// The Privacy page's reducer. Its writes are [`SettingsAction::Write`]s in
/// `state.follow_ups`, applied after the event.
pub(crate) fn reduce(
    state: &mut UserSettingsState,
    event: &CoreEvent,
    ctx: &PrivacyCtx<'_>,
    toast: &mut Option<String>,
    effects: &mut Effects<'_>,
) {
    match event {
        CoreEvent::User(UserAction::Settings(SettingsAction::Privacy(action))) => {
            if let Some(patch) = act(state, action, ctx, effects) {
                state.follow_ups.push(CoreEvent::User(UserAction::Settings(
                    SettingsAction::Write(Box::new(patch)),
                )));
            }
        }
        CoreEvent::Gateway(GatewayEvent::Ready(_) | GatewayEvent::UserSettingsUpdate(_)) => {
            state.privacy.voice_activity.set_to = None;
        }
        CoreEvent::Api(ApiResult::VoiceActivitySharingSet(user)) => {
            let voice = &mut state.privacy.voice_activity;
            if let Some(sent) = voice.sent.take() {
                voice.set_to = Some(sent.value);
                voice.changed_at = user.last_voice_activity_sharing_change_at.or(Some(sent.at));
                voice.refused_until = None;
                *toast = Some(t(VOICE_ACTIVITY_UPDATED).to_owned());
            }
        }
        CoreEvent::EffectFailed { id, error } => {
            let voice = &mut state.privacy.voice_activity;
            let Some(sent) = voice.sent.take_if(|sent| sent.id == *id) else {
                return;
            };
            voice.refused_until = match error {
                CoreError::RateLimited { retry_after } => later(sent.at, *retry_after),
                CoreError::Http {
                    code: Some(code), ..
                } if code == ON_COOLDOWN => cooldown_end(voice, ctx.me),
                _ => None,
            };
            *toast = Some(t(VOICE_ACTIVITY_FAILED).to_owned());
        }
        _ => {}
    }
}

/// The write `action` stands for, if any.
fn act(
    state: &mut UserSettingsState,
    action: &PrivacyAction,
    ctx: &PrivacyCtx<'_>,
    effects: &mut Effects<'_>,
) -> Option<UserSettingsPatch> {
    let shown = state.queue.settings();
    let privacy = &mut state.privacy;
    match *action {
        PrivacyAction::SetFriendSource { source, on } => Some(UserSettingsPatch {
            friend_source_flags: Some(friend_source(
                shown?.friend_source_flags(ADULT_UNKNOWN),
                source,
                on,
            )),
            ..UserSettingsPatch::default()
        }),
        PrivacyAction::SetCallers(choice) => Some(calls_patch(call_choice(
            shown?.incoming_call_flags(),
            choice,
        ))),
        PrivacyAction::SetCallCustom { group, on } => Some(calls_patch(call_custom(
            shown?.incoming_call_flags(),
            group,
            on,
        ))),
        PrivacyAction::SetCallsSilent(on) => {
            Some(calls_patch(call_silent(shown?.incoming_call_flags(), on)))
        }
        PrivacyAction::SetGroupInvites(choice) => Some(groups_patch(group_choice(
            shown?.group_dm_add_permission_flags(),
            choice,
        ))),
        PrivacyAction::SetGroupCustom { group, on } => Some(groups_patch(group_custom(
            shown?.group_dm_add_permission_flags(),
            group,
            on,
        ))),
        PrivacyAction::SetDirectMessages { senders, allow } => {
            shown?;
            let guild_ids = ctx.guild_ids();
            if guild_ids.is_empty() {
                return Some(dm_write(senders, allow, None));
            }
            privacy.dm_question = Some(DmQuestion {
                senders,
                allow,
                guild_ids,
            });
            None
        }
        PrivacyAction::AnswerDmQuestion(answer) => {
            let question = privacy.dm_question.take()?;
            let apply_to = (answer == DmAnswer::ApplyToAll).then_some(&question.guild_ids[..]);
            Some(dm_write(question.senders, question.allow, apply_to))
        }
        PrivacyAction::CloseDmQuestion => {
            privacy.dm_question = None;
            None
        }
        PrivacyAction::AskVoiceActivity(value) => {
            if privacy.voice_activity.sent.is_none() {
                privacy.voice_activity.confirm = Some(value);
            }
            None
        }
        PrivacyAction::ConfirmVoiceActivity { now } => {
            let voice = &mut privacy.voice_activity;
            if voice.sent.is_some() {
                return None;
            }
            let value = voice.confirm.take()?;
            let id = effects.api(ApiRequest::SetVoiceActivitySharing {
                share_voice_activity: value,
            });
            voice.sent = Some(VoiceSent { id, at: now, value });
            None
        }
        PrivacyAction::CloseVoiceActivity => {
            privacy.voice_activity.confirm = None;
            None
        }
    }
}

fn calls_patch(flags: IncomingCallFlags) -> UserSettingsPatch {
    UserSettingsPatch {
        incoming_call_flags: Some(flags),
        ..UserSettingsPatch::default()
    }
}

fn groups_patch(flags: GroupDmAddFlags) -> UserSettingsPatch {
    UserSettingsPatch {
        group_dm_add_permission_flags: Some(flags),
        ..UserSettingsPatch::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remaining_counts_as_the_original() {
        let parts = remaining(Duration::from_millis(3_600_000 + 60_000 * 45 + 1));
        assert_eq!((parts.hours, parts.minutes), (1, 45));
        let parts = remaining(Duration::from_millis(1));
        assert_eq!((parts.hours, parts.minutes, parts.seconds), (0, 0, 1));
    }

    #[test]
    fn group_bits_are_the_calls_bits_without_silent() {
        assert_eq!(CALL_BITS.nobody, GROUP_BITS.nobody);
        assert_eq!(CALL_BITS.friends_only, GROUP_BITS.friends_only);
        assert_eq!(CALL_BITS.everyone, GROUP_BITS.everyone);
    }
}
