//! What a tab or section shows while it is not built: its heading and [`TEXT`]. Who builds
//! it is the skeleton's owner (`flaxative_core::settings_tabs`), which the page does not show:
//! a sub-project number means nothing to the person reading it (Settings spec §14).

use flaxative_core::SettingsTab;
use flaxative_i18n::{msg, t};

use super::{Message, section};
use crate::Element;

/// New string (Settings spec §14): the placeholder's one line of text.
pub const TEXT: &str = msg!("Not available in Flaxative yet.");
/// New string: the heading of what is not built under a tab's built sections.
pub const OTHER_SETTINGS: &str = msg!("Other settings");

/// Draws the placeholder for `section_label` of `tab`, or for the settings of `tab` outside
/// its sections when there is none. `owner` is the sub-project that builds it; the model
/// keeps it (`Panel::Placeholder`) and the page does not draw it.
pub fn view<'a>(
    tab: SettingsTab,
    section_label: Option<&'static str>,
    _owner: u8,
) -> Element<'a, Message> {
    // A tab that is one page is named; under built sections, the rest is "Other settings".
    // A section's label is source text; the tab's label comes translated.
    let title = section_label.map_or_else(
        || {
            if tab.sections().is_empty() {
                tab.label()
            } else {
                t(OTHER_SETTINGS)
            }
        },
        t,
    );
    section(title, Some(t(TEXT)), None)
}
