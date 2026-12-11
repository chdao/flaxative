//! The mute row shared by the channel, category, guild and DM menus (Daily use spec §3.2
//! mute submenu, `AM/items/MuteTargetMenuItem.tsx`): "Mute …" with its nine durations, or,
//! when the target is muted, one "Unmute …" row with its "Muted until …" hint.

use flaxative_i18n::{msg, t, tf};

use super::{MenuItem, MenuItemKind};
use crate::app::App;
use crate::event::{MuteDuration, MuteTarget, UserAction};
use crate::notif_settings;

/// The mute row for `target`, labelled `label` in source text: "Mute channel", "Mute
/// category", "Mute community", or "Mute " and a name ("Mute @ada", "Mute {groupName}"; see
/// [`item_named`]). The row is drawn in the interface language.
///
/// Not muted: a submenu of the durations of `TimeWindowPresets.ts:82-139` and "Until I turn
/// it back on"; a click on the row itself mutes until turned back on
/// (`ContextMenu.tsx:485-497`). Muted: "Unmute …" (the label with "Mute" made "Unmute"),
/// its hint "Muted until {datetime}" or "Muted" (`getMutedText`).
#[must_use]
pub fn item(app: &App, target: MuteTarget, label: &str) -> MenuItem {
    let (mute, unmute) = labels(label);
    row(app, target, mute, unmute)
}

/// [`item`] for a DM or a group: "Mute {label}" with `name` ("@ada", or the group's name).
#[must_use]
pub fn item_named(app: &App, target: MuteTarget, name: &str) -> MenuItem {
    row(
        app,
        target,
        tf!("Mute {label}", label = name),
        tf!("Unmute {label}", label = name),
    )
}

fn row(app: &App, target: MuteTarget, mute: String, unmute: String) -> MenuItem {
    if let Some(state) = notif_settings::muted_until(app, target) {
        return MenuItem::action("unmute", unmute, UserAction::Unmute(target))
            .with_hint(notif_settings::muted_text(app, state));
    }
    MenuItem {
        id: "mute".into(),
        label: mute,
        kind: MenuItemKind::Submenu {
            items: MuteDuration::ALL
                .into_iter()
                .map(|duration| {
                    MenuItem::action(
                        format!("mute-{}", duration_key(duration)),
                        duration_label(duration),
                        UserAction::Mute(target, duration),
                    )
                })
                .collect(),
            on_press: Some(UserAction::Mute(target, MuteDuration::Forever)),
        },
        danger: false,
        hint: None,
    }
}

/// The row's "Mute …" and "Unmute …" for a label in source text ("Mute channel" → "Unmute
/// channel", "Mute @ada" → "Unmute @ada"), translated.
fn labels(label: &str) -> (String, String) {
    let fixed =
        |mute: &'static str, unmute: &'static str| (t(mute).to_owned(), t(unmute).to_owned());
    match label {
        MUTE_CHANNEL => fixed(MUTE_CHANNEL, msg!("Unmute channel")),
        MUTE_CATEGORY => fixed(MUTE_CATEGORY, msg!("Unmute category")),
        MUTE_COMMUNITY => fixed(MUTE_COMMUNITY, msg!("Unmute community")),
        _ => match label.strip_prefix("Mute ") {
            Some(name) => (
                tf!("Mute {label}", label = name),
                tf!("Unmute {label}", label = name),
            ),
            None => (label.to_owned(), tf!("Unmute {label}", label = label)),
        },
    }
}

/// The channel menu's mute row (`MUTE_CHANNEL_DESCRIPTOR`).
pub const MUTE_CHANNEL: &str = msg!("Mute channel");
/// The category menu's mute row.
pub const MUTE_CATEGORY: &str = msg!("Mute category");
/// The community menu's mute row.
pub const MUTE_COMMUNITY: &str = msg!("Mute community");

/// A duration's row (`TIME_WINDOW_FOR_LABEL_MESSAGES`, "Until I turn it back on").
fn duration_label(duration: MuteDuration) -> String {
    match duration {
        MuteDuration::Minutes(n) => for_window(Window::Minutes(n)),
        MuteDuration::Hours(n) => for_window(Window::Hours(n)),
        MuteDuration::Days(n) => for_window(Window::Days(n)),
        MuteDuration::Forever => t(msg!("Until I turn it back on")).to_owned(),
    }
}

/// A finite time window of the mute and status submenus.
#[derive(Clone, Copy)]
pub(crate) enum Window {
    Minutes(u32),
    Hours(u32),
    Days(u32),
}

/// "For 15 minutes", "For 1 hour" (`TIME_WINDOW_FOR_LABEL_MESSAGES`): the original's message
/// for each preset of the submenus, a plural for any other length.
pub(crate) fn for_window(window: Window) -> String {
    match window {
        Window::Minutes(15) => tf!("For {fifteenMinutes} minutes", fifteenMinutes = 15),
        Window::Minutes(30) => tf!("For {thirtyMinutes} minutes", thirtyMinutes = 30),
        Window::Hours(1) => tf!("For {oneHour} hour", oneHour = 1),
        Window::Hours(3) => tf!("For {threeHours} hours", threeHours = 3),
        Window::Hours(4) => tf!("For {fourHours} hours", fourHours = 4),
        Window::Hours(8) => tf!("For {eightHours} hours", eightHours = 8),
        Window::Hours(24) => tf!("For {twentyFourHours} hours", twentyFourHours = 24),
        Window::Days(3) => tf!("For {threeDays} days", threeDays = 3),
        Window::Minutes(n) => tf!(
            "{count, plural, one {For # minute} other {For # minutes}}",
            count = n
        ),
        Window::Hours(n) => {
            tf!(
                "{count, plural, one {For # hour} other {For # hours}}",
                count = n
            )
        }
        Window::Days(n) => {
            tf!(
                "{count, plural, one {For # day} other {For # days}}",
                count = n
            )
        }
    }
}

/// The row id's suffix: the preset's key (`15m`, `1h`, `3d`, `forever`).
fn duration_key(duration: MuteDuration) -> String {
    match duration {
        MuteDuration::Minutes(n) => format!("{n}m"),
        MuteDuration::Hours(n) => format!("{n}h"),
        MuteDuration::Days(n) => format!("{n}d"),
        MuteDuration::Forever => "forever".to_owned(),
    }
}
