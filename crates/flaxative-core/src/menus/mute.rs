//! The mute row shared by the channel, category, guild and DM menus (Daily use spec §3.2
//! mute submenu, `AM/items/MuteTargetMenuItem.tsx`): "Mute …" with its nine durations, or,
//! when the target is muted, one "Unmute …" row with its "Muted until …" hint.

use super::{MenuItem, MenuItemKind};
use crate::app::App;
use crate::event::{MuteDuration, MuteTarget, UserAction};
use crate::notif_settings;

/// The mute row for `target`, labelled `label` ("Mute channel", "Mute category", "Mute
/// community", "Mute @{name}", "Mute {groupName}").
///
/// Not muted: a submenu of the durations of `TimeWindowPresets.ts:82-139` and "Until I turn
/// it back on"; a click on the row itself mutes until turned back on
/// (`ContextMenu.tsx:485-497`). Muted: "Unmute …" (the label with "Mute" made "Unmute"),
/// its hint "Muted until {datetime}" or "Muted" (`getMutedText`).
#[must_use]
pub fn item(app: &App, target: MuteTarget, label: &str) -> MenuItem {
    if let Some(state) = notif_settings::muted_until(app, target) {
        return MenuItem::action("unmute", unmute_label(label), UserAction::Unmute(target))
            .with_hint(notif_settings::muted_text(app, state));
    }
    MenuItem {
        id: "mute".into(),
        label: label.to_owned(),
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

/// "Mute channel" → "Unmute channel", "Mute @ada" → "Unmute @ada".
fn unmute_label(label: &str) -> String {
    match label.strip_prefix("Mute") {
        Some(rest) => format!("Unmute{rest}"),
        None => format!("Unmute {label}"),
    }
}

/// A duration's row (`TIME_WINDOW_FOR_LABEL_MESSAGES`, "Until I turn it back on").
fn duration_label(duration: MuteDuration) -> String {
    let plural = |n: u32, one: &str, many: &str| {
        if n == 1 {
            format!("For 1 {one}")
        } else {
            format!("For {n} {many}")
        }
    };
    match duration {
        MuteDuration::Minutes(n) => plural(n, "minute", "minutes"),
        MuteDuration::Hours(n) => plural(n, "hour", "hours"),
        MuteDuration::Days(n) => plural(n, "day", "days"),
        MuteDuration::Forever => "Until I turn it back on".to_owned(),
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
