//! The DM list's menus (spec §3.2 (f)): a right press on a DM or group DM row opens
//! `flaxative_core::menus::dm` (`DMListItem.tsx:304-324`, `AM/DMContextMenu.tsx`,
//! `AM/GroupDMContextMenu.tsx`). "Close DM" asks first and "Leave group" opens the leave
//! confirm with its "Leave silently" switch; Shift skips neither (`CloseDMConfirmation.tsx`,
//! `useLeaveGroup.tsx`). Its "Copy user ID" toasts "User ID copied" and its "Copy channel
//! ID" "Channel ID copied" (`AM/items/DMMenuData.tsx:489-505`); the latter is the channel
//! menu's toast ([`super::channel::toast`]).

use flaxative_core::menus::MenuItem;
use flaxative_i18n::msg;
use fluxer_proto::Snowflake;

use super::Target;

/// `USER_ID_COPIED_DESCRIPTOR` (`AM/items/dm_menu_data/shared.ts`).
pub const USER_ID_COPIED: &str = msg!("User ID copied");

/// The toast after a click on `item` of the menu of `target`, when it is the DM menu's
/// "Copy user ID". The user and member menus' "Copy user ID" has none
/// (`CopyUserIdMenuItem`: `TextCopyCommands.copy(i18n, user.id, true)`).
#[must_use]
pub fn toast(target: Target, item: &MenuItem) -> Option<&'static str> {
    (matches!(target, Target::Dm(_)) && item.id.as_str() == "copy-user-id")
        .then_some(USER_ID_COPIED)
}

/// The menu of the DM or group DM `channel_id`.
#[must_use]
pub const fn target(channel_id: Snowflake) -> Target {
    Target::Dm(channel_id)
}
