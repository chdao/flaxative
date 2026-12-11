//! The guild menu's own parts (spec §3.2 (d)): the toast of "Copy community ID", which goes
//! through `TextCopyCommands.copy` without its own text (`AM/items/GuildMenuData.tsx:265-268`,
//! `TextCopyCommands.ts`: "Copied to clipboard"). The rows themselves are
//! `flaxative_core::menus::guild`'s.

use flaxative_core::menus::MenuItem;
use flaxative_i18n::msg;

/// `COPIED_TO_CLIPBOARD_DESCRIPTOR` (`TextCopyCommands.ts`); the status popout's "Copy user ID"
/// shows it too.
pub const COPIED_TO_CLIPBOARD: &str = msg!("Copied to clipboard");

/// The toast after a click on `item`, when it is a copy row of the guild menu.
#[must_use]
pub fn toast(item: &MenuItem) -> Option<&'static str> {
    (item.id.as_str() == "copy-community-id").then_some(COPIED_TO_CLIPBOARD)
}
