//! Settings → Desktop's "Desktop window" section (Desktop shell plan, Task 38; spec §6,
//! §7.3), drawn from `flaxative_core::shell::autostart::desktop_model`
//! (`fork:fluxer_app/src/features/user/components/modals/tabs/DesktopSettingsTab.tsx`):
//! "Launch Flaxative at login", "Start minimized", "Remember window size and position",
//! "Show system tray icon", "Use colored tray icon", "Use dark taskbar badge" (Windows),
//! "Minimize to tray" and "Close to tray", in the original's order, each a form `Switch`.
//!
//! The model decides which rows can be flipped and why not; a row that cannot shows its
//! note under its description ("Your desktop has no system tray. …", "Turned off in Windows
//! settings." or, on Linux, "Turned off in your desktop's autostart settings.", "Only available for an installed build.") and its switch at half opacity
//! (`FormSwitch.module.css`). The section sits above the tab's Companion apps section.

use flaxative_core::shell::ShellSettingKey;
use flaxative_core::shell::autostart::{self, DesktopRow, DesktopSettingsModel};
use flaxative_core::{App, UserAction};
use iced::widget::{Column, column, container, row, text, toggler};
use iced::{Center, Fill, Padding, Pixels};

use super::{BODY_SIZE, section};
use crate::Element;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::{DARK, Theme, palette};

/// `.label { line-height: 1.25rem }`, the description's too.
const LINE_HEIGHT: f32 = 20.0;
/// `.container { min-height: 2.75rem; padding: 0.25rem 0 }`.
const ROW_MIN_HEIGHT: f32 = 44.0;
const ROW_PADDING: f32 = 4.0;
/// `.container { gap: 1rem }`: between the label and the switch.
const ROW_GAP: f32 = 16.0;
/// `.labelContainer { gap: 0.25rem }`.
const LABEL_GAP: f32 = 4.0;

/// What the user did in the section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// The switch of the row for this setting was flipped to this position.
    Toggled(ShellSettingKey, bool),
}

/// The section for the OS the client runs on.
#[must_use]
pub fn model(app: &App) -> DesktopSettingsModel {
    autostart::desktop_model(app)
}

/// The store's action for `message`: the row's setting change. `None` when the row is not
/// on the page or cannot be flipped (the message was sent for an older state).
#[must_use]
pub fn update(message: Message, app: &App) -> Option<UserAction> {
    let Message::Toggled(key, on) = message;
    let model = model(app);
    let row = model
        .sections
        .iter()
        .flat_map(|section| &section.rows)
        .find(|row| row.key == key)?;
    if !row.enabled {
        return None;
    }
    row.toggle(on).map(UserAction::Shell)
}

/// Draws the section: one `SettingsSection` per model section, its switches 16 px apart.
pub fn view<'a>(model: &DesktopSettingsModel) -> Element<'a, Message> {
    let mut sections = Column::new().spacing(DARK.spacing.s6).width(Fill);
    for desktop_section in &model.sections {
        let mut rows = Column::new().spacing(DARK.spacing.s4).width(Fill);
        for desktop_row in &desktop_section.rows {
            rows = rows.push(switch(desktop_row));
        }
        sections = sections.push(section(desktop_section.title, None, Some(rows.into())));
    }
    sections.into()
}

/// A form `Switch`: the label, its description and the row's note under it, the switch at
/// the end; inert and at half opacity when the row is disabled.
fn switch<'a>(desktop_row: &DesktopRow) -> Element<'a, Message> {
    let mut words = column![
        text(desktop_row.label)
            .size(BODY_SIZE)
            .line_height(Pixels(LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
    ]
    .spacing(LABEL_GAP)
    .width(Fill);
    for line in [desktop_row.description, desktop_row.note]
        .into_iter()
        .flatten()
    {
        // `.description { color: var(--text-primary-muted) }`
        words = words.push(
            text(line)
                .size(BODY_SIZE)
                .line_height(Pixels(LINE_HEIGHT))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        );
    }
    let key = desktop_row.key;
    let control = toggler(desktop_row.value)
        .size(20)
        .on_toggle_maybe(
            desktop_row
                .enabled
                .then_some(move |on| Message::Toggled(key, on)),
        )
        .style(palette::toggler::form);
    // The switch's box holds the row at its minimum height.
    let control = container(control).center_y(ROW_MIN_HEIGHT - 2.0 * ROW_PADDING);
    container(row![words, control].spacing(ROW_GAP).align_y(Center))
        .padding(Padding {
            top: ROW_PADDING,
            bottom: ROW_PADDING,
            ..Padding::ZERO
        })
        .width(Fill)
        .into()
}
