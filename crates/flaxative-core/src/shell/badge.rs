//! The app badge, the attention request and the sound gate (Desktop shell spec §9).
//!
//! - [`badge`] is the original's `computeAppBadge` (`feat/app/components/AppBadgeCount.ts`,
//!   `AppNotificationBadge.ts`): mentions across guilds and DMs plus incoming friend
//!   requests as a [`BadgeState::Count`]; else, when a guild has an unread channel and
//!   "Enable unread message badge" is on ([`ShellSettings::unread_badge`]), a
//!   [`BadgeState::Dot`]; else [`BadgeState::None`]. The tray dot, the tooltip and the task
//!   bar badge read this one value. After every event [`follow`] sends
//!   `Effect::Shell(ShellCommand::SetBadge)` when it changed.
//! - Which channels count is the original's `GuildReadState`
//!   (`feat/guild/state/GuildReadState.ts`, `GuildReadStateContributionMachine.ts`): a
//!   mention counts in a DM, a text-based guild channel, a forum, or a thread of a known
//!   parent, muted or not; an unread channel counts only in a guild (`anyGuildUnread`
//!   leaves the DMs out) and only when it is not muted ([`read_state::unread`]), a thread
//!   only when the user joined it.
//! - Attention (`feat/notification/utils/NotificationUtils.ts:352`,
//!   `D/IpcHandlers.ts:345-350`): a notification while the window is unfocused or hidden
//!   (`ShellState::window.visible` false, Task 9) also sends `WindowCommand::Attention`; the next focus sends `StopAttention`
//!   (`feat/window/hooks/useStopFlashFrameOnFocus.ts`), once.
//! - The sound gate: [`ShellEvent::SoundAllowed`] (the system's do-not-disturb or busy
//!   state, from `flaxative-platform`'s `notify::state`) is kept in
//!   [`ShellState::sound_allowed`](super::ShellState::sound_allowed), true until told.
//!   While it is false, the notification sound settings' gate
//!   ([`notif_prefs::sound_volume`](super::notif_prefs::sound_volume), Task 14) drops the
//!   sounds the store asked for, never the notifications.
//!
//! [`ShellSettings::unread_badge`]: super::ShellSettings::unread_badge
//! [`read_state::unread`]: crate::read_state::unread

use fluxer_proto::models::RelationshipType;
use fluxer_proto::{Channel, ChannelType};

use crate::app::App;
use crate::client::{AccountKey, ClientView};
use crate::effect::{Effect, WindowCommand};
use crate::event::{CoreEvent, UserAction};

use super::{BadgeState, ShellCommand, ShellEvent, ShellState};

/// The window's side of the attention request, [`ShellState::attention`](super::ShellState::attention).
/// Whether the window is shown is [`WindowState::visible`](super::window::WindowState::visible)
/// (Task 9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Attention {
    /// An attention request was sent and no focus stopped it yet.
    pub requested: bool,
}

/// The app badge as the client stands (`computeAppBadge`), summed over the accounts that are
/// logged in (multi-instance spec §7): their mentions and incoming friend requests as a count,
/// else a dot when one of them has an unread guild channel and "Enable unread message badge"
/// (machine-wide) is on. [`BadgeState::None`] while no account is logged in.
#[must_use]
pub fn badge(view: &ClientView<'_>) -> BadgeState {
    let logged_in = || {
        view.accounts
            .iter()
            .map(|(_, app)| *app)
            .filter(|app| app.session.user().is_some())
    };
    if logged_in().next().is_none() {
        return BadgeState::None;
    }
    let total = logged_in()
        .map(|app| mention_count(app).saturating_add(incoming_friend_requests(app)))
        .fold(0, u32::saturating_add);
    if total > 0 {
        return BadgeState::Count(total);
    }
    let unread_badge = view
        .machine
        .settings
        .as_ref()
        .is_none_or(|settings| settings.shell.unread_badge);
    if unread_badge && logged_in().any(any_guild_unread) {
        BadgeState::Dot
    } else {
        BadgeState::None
    }
}

/// `GuildReadState.mentionCountAcrossGuilds()`: the server's mention counts of every
/// channel that may carry one.
fn mention_count(app: &App) -> u32 {
    app.channels
        .by_id
        .values()
        .filter(|channel| mention_eligible(app, channel))
        .map(|channel| crate::read_state::mention_count(app, channel.id))
        .fold(0, u32::saturating_add)
}

/// `!ineligible` of `resolveGuildReadStateContribution`: a private channel, a text-based
/// guild channel (`GUILD_TEXT_BASED_CHANNEL_TYPES`), a forum, or a thread whose parent is
/// known (`getThreadContribution`).
fn mention_eligible(app: &App, channel: &Channel) -> bool {
    if channel.guild_id.is_none() {
        return true;
    }
    match channel.r#type {
        ChannelType::GuildText
        | ChannelType::GuildVoice
        | ChannelType::GuildAnnouncement
        | ChannelType::GuildForum
        | ChannelType::GuildMedia => true,
        ChannelType::AnnouncementThread
        | ChannelType::PublicThread
        | ChannelType::PrivateThread => channel
            .parent_id
            .is_some_and(|parent| app.channels.by_id.contains_key(&parent)),
        _ => false,
    }
}

/// `GuildReadState.anyGuildUnread`: a guild channel shows as unread (not muted), or a
/// joined thread of a known parent that is not muted has unread messages. Forums count
/// through their joined threads.
fn any_guild_unread(app: &App) -> bool {
    app.channels.by_id.values().any(|channel| {
        if channel.guild_id.is_none() {
            return false;
        }
        match channel.r#type {
            ChannelType::GuildText | ChannelType::GuildVoice | ChannelType::GuildAnnouncement => {
                crate::read_state::unread(app, channel.id)
            }
            ChannelType::AnnouncementThread
            | ChannelType::PublicThread
            | ChannelType::PrivateThread => {
                channel.member.is_some()
                    && mention_eligible(app, channel)
                    && crate::read_state::unread(app, channel.id)
            }
            _ => false,
        }
    })
}

/// Incoming friend requests (`RelationshipTypes.INCOMING_REQUEST`).
fn incoming_friend_requests(app: &App) -> u32 {
    let count = app
        .social
        .relationships
        .values()
        .filter(|relationship| relationship.r#type == RelationshipType::IncomingRequest)
        .count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// After every event, once the other reducers ran: the system's sound state, the badge when
/// it changed, the attention request for a notification of this event (`notified`), and its
/// end on focus. The sounds themselves are gated by
/// [`notif_prefs::follow`](super::notif_prefs::follow), which reads `sound_allowed`.
///
/// `shell` is the machine's shell state being written: the view's `machine.shell` is what it
/// was before this call, so everything this function reads of the shell it reads from
/// `shell`. `from` is the account the event was applied to (`None` for a machine event); the
/// badge and the attention request are the client's, so nothing here depends on it.
///
/// The view must be the whole client. A store among several sees only itself: it runs
/// [`follow_window_only`] instead and leaves the badge to the [`Client`](crate::Client), which
/// sums it over every account after the event ([`follow_badge`]; multi-instance spec §7).
pub(crate) fn follow(
    view: &ClientView<'_>,
    shell: &mut ShellState,
    event: &CoreEvent,
    from: Option<AccountKey>,
    notified: bool,
    effects: &mut Vec<Effect>,
) {
    let _ = from;
    follow_sound(shell, event);
    follow_badge(view, shell, effects);
    follow_window(view, shell, event, notified, effects);
}

/// [`follow`] without the badge: the system's sound state and the attention request, for a
/// store whose view is not the whole client.
pub(crate) fn follow_window_only(
    view: &ClientView<'_>,
    shell: &mut ShellState,
    event: &CoreEvent,
    notified: bool,
    effects: &mut Vec<Effect>,
) {
    follow_sound(shell, event);
    follow_window(view, shell, event, notified, effects);
}

/// Keeps the system's sound state ([`ShellEvent::SoundAllowed`]).
fn follow_sound(shell: &mut ShellState, event: &CoreEvent) {
    if let CoreEvent::Shell(ShellEvent::SoundAllowed(allowed)) = event {
        shell.sound_allowed = *allowed;
    }
}

/// The attention request for a notification while the window is unfocused or hidden, and
/// its end on the next focus, once.
fn follow_window(
    view: &ClientView<'_>,
    shell: &mut ShellState,
    event: &CoreEvent,
    notified: bool,
    effects: &mut Vec<Effect>,
) {
    if notified && (!view.machine.ui.window_focused || !shell.window.visible) {
        shell.attention.requested = true;
        effects.push(Effect::Window(WindowCommand::Attention));
    }
    if matches!(event, CoreEvent::User(UserAction::WindowFocus(true)))
        && std::mem::take(&mut shell.attention.requested)
    {
        effects.push(Effect::Window(WindowCommand::StopAttention));
    }
}

/// Sends the badge of `view` ([`badge`]) when it differs from `shell`'s and keeps it there.
/// While streaming privacy masks notifications the badge stays as it was (Settings spec
/// §11); it catches up on the first event after.
pub(crate) fn follow_badge(
    view: &ClientView<'_>,
    shell: &mut ShellState,
    effects: &mut Vec<Effect>,
) {
    let now = badge(view);
    if now != shell.badge && !crate::settings::streamer::masks_in(view.machine).notifications {
        shell.badge = now;
        effects.push(Effect::Shell(ShellCommand::SetBadge(now)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::test_support::{
        DM, GENERAL, all_read, general_unread, loaded, logged_in, read_state, ready_with, two,
    };
    use crate::shell::{ShellAction, ShellSettingChange};

    /// The badge of one store before the client view (Desktop shell plan, Task 13), the
    /// oracle the solo view must agree with.
    fn old_badge_of_app(app: &App) -> BadgeState {
        if app.session.user().is_none() {
            return BadgeState::None;
        }
        let total = mention_count(app).saturating_add(incoming_friend_requests(app));
        if total > 0 {
            return BadgeState::Count(total);
        }
        let unread_badge = app
            .machine
            .settings
            .as_ref()
            .is_none_or(|settings| settings.shell.unread_badge);
        if unread_badge && any_guild_unread(app) {
            BadgeState::Dot
        } else {
            BadgeState::None
        }
    }

    fn unread_badge_off(app: &mut App) {
        app.apply(CoreEvent::User(UserAction::Shell(ShellAction::SetSetting(
            ShellSettingChange::UnreadBadge(false),
        ))));
    }

    /// An incoming friend request from a user `READY` does not know.
    fn incoming_request(ready: &mut serde_json::Value) {
        ready["relationships"] = serde_json::json!([{
            "id": "1554240000000000042",
            "type": 3,
            "since": "2026-10-03T10:00:00.000Z",
            "nickname": null,
            "friend_shares_voice_activity": false,
            "share_voice_activity": false,
        }]);
    }

    #[test]
    fn badge_of_solo_view_equals_old_badge_of_app() {
        let mut dot_off = ready_with(general_unread);
        unread_badge_off(&mut dot_off);
        let cases: Vec<(&str, App, BadgeState)> = vec![
            (
                "settings not loaded",
                App::new(crate::CoreConfig::new(
                    url::Url::parse("https://fluxer.forked.io").expect("instance URL"),
                )),
                BadgeState::None,
            ),
            ("logged out", loaded(), BadgeState::None),
            ("logged in before READY", logged_in(), BadgeState::None),
            ("one mention", ready_with(|_| {}), BadgeState::Count(1)),
            (
                "mentions add up",
                ready_with(|ready| {
                    ready["read_states"] = serde_json::json!([
                        read_state(GENERAL, Some(1_554_250_000_000_000_001), 2),
                        read_state(DM, Some(1_554_250_000_000_000_001), 3),
                    ]);
                }),
                BadgeState::Count(5),
            ),
            (
                "a friend request",
                ready_with(|ready| {
                    all_read(ready);
                    incoming_request(ready);
                }),
                BadgeState::Count(1),
            ),
            ("unread only", ready_with(general_unread), BadgeState::Dot),
            ("unread, badge off", dot_off, BadgeState::None),
            ("all read", ready_with(all_read), BadgeState::None),
        ];
        for (name, app, expected) in cases {
            let solo = badge(&ClientView::solo(&app));
            assert_eq!(solo, old_badge_of_app(&app), "{name}");
            assert_eq!(solo, expected, "{name}");
        }
    }

    #[test]
    fn badge_sums_mentions_over_two_accounts() {
        // One mention on each account, and a friend request on the second.
        let first = ready_with(|_| {});
        let second_app = ready_with(incoming_request);
        assert_eq!(badge(&ClientView::solo(&first)), BadgeState::Count(1));
        assert_eq!(badge(&ClientView::solo(&second_app)), BadgeState::Count(2));
        assert_eq!(badge(&two(&first, &second_app)), BadgeState::Count(3));

        // Unread on one account only is the client's dot; a logged-out account adds nothing.
        let read = ready_with(all_read);
        let unread = ready_with(general_unread);
        assert_eq!(badge(&two(&read, &unread)), BadgeState::Dot);
        assert_eq!(badge(&two(&unread, &read)), BadgeState::Dot);
        let out = loaded();
        assert_eq!(badge(&two(&out, &read)), BadgeState::None);
        assert_eq!(badge(&two(&out, &first)), BadgeState::Count(1));
        assert_eq!(badge(&two(&out, &loaded())), BadgeState::None);
    }
}
