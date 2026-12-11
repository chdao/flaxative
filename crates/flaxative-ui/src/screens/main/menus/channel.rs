//! The channel and category menus' own parts (spec §3.2 (a)–(c)): the toasts of their copy
//! rows (`AM/items/ChannelMenuData.tsx:94-104,264-280,399-402`,
//! `AM/items/CategoryMenuData.tsx:66-68,236-239`). The rows themselves are
//! `flaxative_core::menus::{channel, category}`'s.

use flaxative_core::menus::MenuItem;
use flaxative_i18n::msg;

/// `CHANNEL_LINK_COPIED_DESCRIPTOR`.
pub const CHANNEL_LINK_COPIED: &str = msg!("Channel link copied");
/// `LINK_COPIED_TO_CLIPBOARD_DESCRIPTOR`: a link channel's "Copy link".
pub const LINK_COPIED: &str = msg!("Link copied to clipboard");
/// `CHANNEL_ID_COPIED_DESCRIPTOR`.
pub const CHANNEL_ID_COPIED: &str = msg!("Channel ID copied");
/// `CATEGORY_ID_COPIED_DESCRIPTOR`.
pub const CATEGORY_ID_COPIED: &str = msg!("Category ID copied");

/// The toast after a click on `item`, when it is a copy row of the channel or category menu.
#[must_use]
pub fn toast(item: &MenuItem) -> Option<&'static str> {
    Some(match item.id.as_str() {
        "copy-channel-link" => CHANNEL_LINK_COPIED,
        "copy-link" => LINK_COPIED,
        "copy-channel-id" => CHANNEL_ID_COPIED,
        "copy-category-id" => CATEGORY_ID_COPIED,
        _ => return None,
    })
}
