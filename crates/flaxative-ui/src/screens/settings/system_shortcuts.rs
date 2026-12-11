//! Settings → Keybinds → "System-wide shortcuts" and the push-to-talk notice of Voice & video
//! (Desktop shell plan, Task 37; spec §8.3, §8.5), after the original's
//! `fork:fluxer_app/src/features/user/components/modals/tabs/components/SystemShortcutsSection.tsx`
//! and `keybinds_tab/SystemShortcutRowHint.tsx`.
//!
//! Everything shown is decided by the core (`flaxative_core::shell::system_shortcuts::panel`,
//! `ptt_notice`, `row_hint`), with the original's strings; this module draws it:
//!
//! - [`model`], [`view`]: the section between "Custom shortcuts" and "Default shortcuts", as
//!   `KeybindsTab.tsx` puts it. On Linux the portal's state: a `WarningAlert` with "Set up",
//!   "Try again" or "Check again" before it is bound, "Waiting for your desktop…" and
//!   "Reconnecting to your desktop…" with a spinner, the bound shortcuts with the triggers the
//!   desktop assigned ("Not assigned" where it gave none), "Change in system settings", where
//!   to change the keys, the notes (the KDE push-to-talk recommendation among them), on
//!   Hyprland the config lines with their copy buttons; then "Use direct input device access"
//!   with its description and push-to-talk warning, and its start error. On Windows one line
//!   with the hook's state and the elevated-window note.
//! - [`hint_view`]: the hint under a global-capable action's row ("Works while Flaxative is
//!   focused", "System-wide: {trigger}" or "System-wide: not assigned", the modifier note,
//!   the GNOME hold warning), drawn by the Keybinds page and under the push-to-talk key.
//! - [`ptt_notice`], [`ptt_notice_view`]: `SystemShortcutsPushToTalkAlert` under the
//!   push-to-talk controls of Voice & video, with the button the original gives each state
//!   and, on Hyprland, the push-to-talk line.
//!
//! Triggers are the desktop's names of keys: they are drawn, never logged (spec §12); the
//! core's models print none in their `Debug`.

use flaxative_core::shell::system_shortcuts::{
    self as core, DirectInputSwitch, HyprlandLines, PanelButton, PanelStyle, PortalRow,
    PortalSection, RowHint, SystemShortcutsPanel, WindowsLine,
};
use flaxative_core::shell::{
    Desktop, PortalState, ShellAction, ShellSettingChange, ShortcutAction,
};
use flaxative_core::{App, UserAction};
use flaxative_i18n::t;
use iced::widget::{Column, Row, column, container, row, space, svg, text};
use iced::{Border, Center, Color, Fill, Length, Padding, Pixels};

use super::Outcome;
use crate::Element;
use crate::theme::fonts::{FONT_MONO, FONT_SANS_ITALIC, FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme};
use crate::widgets::button as form_button;

/// What the user did in the section or the push-to-talk notice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// "Set up", "Try again", "Check again" or "Change in system settings".
    Button(PanelButton),
    /// "Use direct input device access".
    DirectInput(bool),
    /// "Copy lines" of a Hyprland config block: these lines (they name no key).
    Copy(String),
}

/// What the shell does about `message`: the store's action, or the lines to copy.
#[must_use]
pub fn update(message: Message) -> Outcome {
    match message {
        Message::Button(button) => Outcome::Action(UserAction::Shell(
            ShellAction::SystemShortcuts(button.action()),
        )),
        Message::DirectInput(on) => Outcome::Action(UserAction::Shell(ShellAction::SetSetting(
            ShellSettingChange::DirectInput(on),
        ))),
        Message::Copy(lines) => Outcome::Copy(lines),
    }
}

/// The section for the store; `None` where nothing applies (no environment reported yet, an
/// X11 session without a readable keyboard, `--input-hook off`).
#[must_use]
pub fn model(app: &App) -> Option<SystemShortcutsPanel> {
    let panel = core::panel(app);
    let shown = panel.windows.is_some()
        || panel.portal.is_some()
        || panel.direct_input.is_some()
        || panel.direct_input_error.is_some();
    shown.then_some(panel)
}

/// The notice under the push-to-talk controls (`SystemShortcutsPushToTalkAlert`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PttNotice {
    /// The core's notice (`system_shortcuts::ptt_notice`).
    pub text: String,
    /// Its button: "Set up", "Try again", "Check again", or "Change in system settings"
    /// while push-to-talk has no system-wide key.
    pub buttons: Vec<PanelButton>,
    /// Hyprland, bound: the notice is a plain card, not an alert (`HyprlandPushToTalkCard`).
    pub card: bool,
    /// Hyprland, bound, the app id registered: the push-to-talk line in both config formats.
    pub hyprland: Option<HyprlandLines>,
}

/// The notice under the push-to-talk controls for the store (Linux), `None` where the
/// original shows none.
#[must_use]
pub fn ptt_notice(app: &App) -> Option<PttNotice> {
    let text = core::ptt_notice(app)?;
    let panel = core::panel(app);
    let state = &app.machine.shell.system_shortcuts.portal;
    let hyprland_desktop = app
        .machine
        .shell
        .system_shortcuts
        .env
        .is_some_and(|env| env.desktop == Desktop::Hyprland);
    let section_buttons = || {
        panel
            .portal
            .as_ref()
            .map(|section| section.buttons.clone())
            .unwrap_or_default()
    };
    let error = panel.direct_input_error.as_deref() == Some(text.as_str());
    let reconnecting = panel.portal.as_ref().is_some_and(|section| section.busy);
    let mut hyprland = None;
    let mut card = false;
    let buttons = if error || reconnecting {
        Vec::new()
    } else {
        match &state.state {
            PortalState::NotSetUp
            | PortalState::Declined
            | PortalState::Error(_)
            | PortalState::Unsupported => section_buttons(),
            PortalState::Bound { .. } if hyprland_desktop => {
                card = true;
                hyprland = state
                    .registered
                    .then(|| core::hyprland_lines(&[ShortcutAction::PushToTalk]));
                Vec::new()
            }
            PortalState::Bound { triggers }
                if triggers.get(ShortcutAction::PushToTalk).is_none() =>
            {
                section_buttons()
                    .into_iter()
                    .filter(|button| *button == PanelButton::ChangeInSystemSettings)
                    .collect()
            }
            _ => Vec::new(),
        }
    };
    Some(PttNotice {
        text,
        buttons,
        card,
        hyprland,
    })
}

// ---------------------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------------------

/// `.customTitle { font-size: 0.9375rem; line-height: 1.25rem }`.
const TITLE_SIZE: f32 = 15.0;
const TITLE_LINE_HEIGHT: f32 = 20.0;
/// `.customSubtitle`, `.customHint`: 0.75rem.
const SMALL_SIZE: f32 = 12.0;
const SMALL_LINE_HEIGHT: f32 = 16.0;
/// `.permissionSectionHelper`, `WarningAlert`'s `.text`: 0.8125rem, line height 1.4.
const HELPER_SIZE: f32 = 13.0;
const HELPER_LINE_HEIGHT: f32 = 18.2;
/// `.defaultLabel { font-size: 0.875rem }`.
const LABEL_SIZE: f32 = 14.0;
/// `.defaultChip { height: 1.375rem; padding: 0 0.375rem }`.
const CHIP_HEIGHT: f32 = 22.0;
const CHIP_PADDING: f32 = 6.0;
/// `.defaultRow { min-height: 2.75rem }`.
const ROW_MIN_HEIGHT: f32 = 44.0;
/// The small buttons (`Button small`): 32 px high.
const SMALL_BUTTON_HEIGHT: f32 = 32.0;
/// `Spinner size="small"`: three dots.
const SPINNER_DOT: f32 = 6.0;

fn muted(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary_muted),
    }
}

fn primary_text(theme: &Theme) -> text::Style {
    text::Style {
        color: Some(theme.colors().text_primary),
    }
}

/// `.permissionSectionHelper`: a muted paragraph.
fn helper<'a, M: 'a>(content: &str) -> Element<'a, M> {
    text(content.to_owned())
        .size(HELPER_SIZE)
        .line_height(Pixels(HELPER_LINE_HEIGHT))
        .style(muted)
        .into()
}

/// A line of `.customHint`.
fn hint_line<'a, M: 'a>(content: &str) -> Element<'a, M> {
    text(content.to_owned())
        .size(SMALL_SIZE)
        .line_height(Pixels(SMALL_LINE_HEIGHT))
        .style(muted)
        .into()
}

/// A small button (`Button small`): "Set up" is the primary one, the others secondary.
fn small_button<'a>(button: PanelButton) -> Element<'a, Message> {
    let label = button.label();
    let widget = match button {
        PanelButton::SetUp | PanelButton::TryAgain => form_button::primary(label),
        PanelButton::CheckAgain | PanelButton::ChangeInSystemSettings => {
            form_button::secondary(label)
        }
    };
    widget
        .width(Length::Shrink)
        .height(SMALL_BUTTON_HEIGHT)
        .padding([0, 12])
        .on_press(Message::Button(button))
        .into()
}

fn buttons_row<'a>(buttons: &[PanelButton]) -> Option<Element<'a, Message>> {
    if buttons.is_empty() {
        return None;
    }
    let mut actions = Row::new().spacing(8).align_y(Center);
    for button in buttons {
        actions = actions.push(small_button(*button));
    }
    Some(actions.into())
}

/// `Spinner size="small"`: three dots, drawn still.
fn spinner<'a, M: 'a>() -> Element<'a, M> {
    let dot = || {
        container(space())
            .width(SPINNER_DOT)
            .height(SPINNER_DOT)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().text_primary_muted.into()),
                border: Border {
                    radius: (SPINNER_DOT / 2.0).into(),
                    ..Border::default()
                },
                ..container::Style::default()
            })
    };
    row![dot(), dot(), dot()].spacing(4).into()
}

/// `WarningAlert`: the bar and the icon in `--alert-warning-color`, the optional title, the
/// text, the actions. Also the Account page's "Save a recovery kit" (Settings plan, Task 15).
pub(crate) fn warning_alert<'a, M: 'a>(
    title: Option<&str>,
    body: &str,
    actions: Option<Element<'a, M>>,
) -> Element<'a, M> {
    let mut content = Column::new().spacing(2).width(Fill);
    if let Some(title) = title {
        content = content.push(
            text(title.to_owned())
                .size(HELPER_SIZE)
                .line_height(Pixels(HELPER_LINE_HEIGHT))
                .font(FONT_SANS_SEMIBOLD)
                .style(primary_text),
        );
    }
    content = content.push(
        text(body.to_owned())
            .size(HELPER_SIZE)
            .line_height(Pixels(HELPER_LINE_HEIGHT))
            .style(primary_text),
    );
    if let Some(actions) = actions {
        // `.actions { margin-top: 0.25rem }`
        content = content.push(container(actions).padding(Padding {
            top: 4.0,
            ..Padding::ZERO
        }));
    }
    let bar = container(space())
        .width(4)
        .height(Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().alert_warning_color.into()),
            border: Border {
                radius: 4.0.into(),
                ..Border::default()
            },
            ..container::Style::default()
        });
    let icon = container(
        svg(icons::svg(IconName::Warning))
            .width(16)
            .height(16)
            .style(|theme: &Theme, _status| svg::Style {
                color: Some(theme.colors().alert_warning_color),
            }),
    )
    .padding(Padding {
        top: 2.0,
        ..Padding::ZERO
    });
    // `.alert { gap: 0.5rem; padding-block: 0.375rem; padding-inline: 1rem 0.75rem }`
    row![
        bar,
        container(row![icon, content].spacing(8))
            .padding(Padding {
                top: 6.0,
                bottom: 6.0,
                left: 12.0,
                right: 12.0,
            })
            .width(Fill),
    ]
    .height(Length::Shrink)
    .width(Fill)
    .into()
}

/// The header of a `.customSection`: the title, its subtitle, the optional reconnecting
/// hint, and on the right a spinner or the buttons.
fn header<'a>(section: &PortalSection) -> Element<'a, Message> {
    let mut words = column![
        text(section.title)
            .size(TITLE_SIZE)
            .line_height(Pixels(TITLE_LINE_HEIGHT))
            .font(FONT_SANS_SEMIBOLD),
        text(section.body.clone())
            .size(SMALL_SIZE)
            .line_height(Pixels(SMALL_LINE_HEIGHT))
            .style(muted),
    ]
    .spacing(2)
    .width(Fill);
    if let Some(reconnecting) = section.reconnecting {
        words = words.push(hint_line(reconnecting));
    }
    let mut line = row![words].spacing(DARK.spacing.s3).align_y(Center);
    if section.busy {
        line = line.push(spinner());
    } else if let Some(actions) = buttons_row(&section.buttons) {
        line = line.push(actions);
    }
    line.into()
}

/// A trigger the desktop assigned, as a key cap (`.defaultChip`).
fn chip<'a, M: 'a>(trigger: &str) -> Element<'a, M> {
    container(
        text(trigger.to_owned())
            .size(SMALL_SIZE)
            .font(FONT_SANS_MEDIUM)
            .wrapping(text::Wrapping::None),
    )
    .center_y(CHIP_HEIGHT)
    .padding(Padding {
        left: CHIP_PADDING,
        right: CHIP_PADDING,
        ..Padding::ZERO
    })
    .width(Length::Shrink)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_primary.into()),
            border: Border {
                color: colors.background_modifier_accent,
                width: 1.0,
                radius: 4.0.into(),
            },
            text_color: Some(colors.text_primary),
            ..container::Style::default()
        }
    })
    .into()
}

/// A bordered card (`.defaultsSectionRows`, `.shortcutOptions`).
fn card_style(background: fn(&Theme) -> Color) -> impl Fn(&Theme) -> container::Style {
    move |theme: &Theme| container::Style {
        background: Some(background(theme).into()),
        border: Border {
            color: theme.colors().background_modifier_accent,
            width: 1.0,
            radius: DARK.radii.lg.into(),
        },
        ..container::Style::default()
    }
}

/// The bound shortcuts: a row per global-capable action, its label (with the GNOME hold
/// warning) and the desktop's trigger or "Not assigned".
fn rows_card<'a>(rows: &[PortalRow]) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let mut list = Column::new().width(Fill);
    for (index, portal_row) in rows.iter().enumerate() {
        if index > 0 {
            list = list.push(super::border());
        }
        let mut label = column![text(portal_row.label).size(LABEL_SIZE)].width(Fill);
        if let Some(warning) = portal_row.gnome_hold {
            label = label.push(hint_line(warning));
        }
        let trigger: Element<'a, Message> = match &portal_row.trigger {
            Some(trigger) => chip(trigger),
            // `.defaultChipsEmpty`: muted, italic.
            None => text(t(core::NOT_ASSIGNED))
                .size(SMALL_SIZE)
                .font(FONT_SANS_ITALIC)
                .style(muted)
                .into(),
        };
        list = list.push(
            container(row![label, trigger].spacing(spacing.s3).align_y(Center))
                .padding([0.0, spacing.s3])
                .center_y(ROW_MIN_HEIGHT)
                .width(Fill),
        );
    }
    container(list)
        .width(Fill)
        .style(card_style(|theme| theme.colors().background_textarea))
        .into()
}

/// A Hyprland block (`HyprlandBindBlock`): its label, the lines in the mono font, "Copy
/// lines".
fn hyprland_block<'a>(label: &str, lines: &str, copy: &str) -> Element<'a, Message> {
    let copy = form_button::secondary(copy)
        .width(Length::Shrink)
        .height(SMALL_BUTTON_HEIGHT)
        .padding([0, 12])
        .on_press(Message::Copy(lines.to_owned()));
    container(
        column![
            helper(label),
            text(lines.to_owned())
                .size(SMALL_SIZE)
                .line_height(Pixels(SMALL_SIZE * 1.4))
                .font(FONT_MONO)
                .wrapping(text::Wrapping::None)
                .style(primary_text),
            copy,
        ]
        .spacing(DARK.spacing.s2),
    )
    // `.shortcutOptions { padding: 0.625rem 0.75rem }`
    .padding([10, 12])
    .width(Fill)
    .style(card_style(|theme| theme.colors().background_secondary))
    .into()
}

fn hyprland_view<'a>(lines: &HyprlandLines) -> Element<'a, Message> {
    column![
        hyprland_block(lines.lua_label, &lines.lua, lines.copy),
        hyprland_block(lines.conf_label, &lines.conf, lines.copy),
    ]
    .spacing(DARK.spacing.s3)
    .into()
}

/// The portal's part (`PortalStateSection`).
fn portal_view<'a>(section: &PortalSection) -> Element<'a, Message> {
    if section.style == PanelStyle::Alert {
        return warning_alert(
            Some(section.title),
            &section.body,
            buttons_row(&section.buttons),
        );
    }
    let mut content = Column::new()
        .spacing(DARK.spacing.s3)
        .width(Fill)
        .push(header(section));
    if !section.rows.is_empty() {
        content = content.push(rows_card(&section.rows));
    }
    for note in &section.notes {
        content = content.push(helper(note));
    }
    if let Some(lines) = &section.hyprland {
        content = content.push(hyprland_view(lines));
    }
    content.into()
}

/// "Use direct input device access", after its push-to-talk warning.
fn direct_input_view<'a>(switch: &DirectInputSwitch) -> Element<'a, Message> {
    let mut content = Column::new().spacing(DARK.spacing.s3).width(Fill);
    if let Some(warning) = &switch.push_to_talk_warning {
        content = content.push(warning_alert(None, warning, None));
    }
    content
        .push(super::voice_video::switch(
            switch.label,
            Some(&switch.description),
            switch.on,
            Message::DirectInput,
        ))
        .into()
}

/// Windows: the title, the hook's state and the elevated-window note.
fn windows_view<'a>(line: &WindowsLine) -> Element<'a, Message> {
    column![
        text(t(core::TITLE))
            .size(TITLE_SIZE)
            .line_height(Pixels(TITLE_LINE_HEIGHT))
            .font(FONT_SANS_SEMIBOLD),
        text(line.state)
            .size(SMALL_SIZE)
            .line_height(Pixels(SMALL_LINE_HEIGHT))
            .style(muted),
        helper(line.note),
    ]
    .spacing(2)
    .width(Fill)
    .into()
}

/// Draws the section (`SystemShortcutsSection`).
pub fn view<'a>(panel: &SystemShortcutsPanel) -> Element<'a, Message> {
    let mut content = Column::new().spacing(DARK.spacing.s3).width(Fill);
    if let Some(line) = &panel.windows {
        content = content.push(windows_view(line));
    }
    if let Some(section) = &panel.portal {
        content = content.push(portal_view(section));
    }
    if let Some(switch) = &panel.direct_input {
        content = content.push(direct_input_view(switch));
    }
    if let Some(error) = &panel.direct_input_error {
        content = content.push(warning_alert(None, error, None));
    }
    content.into()
}

/// The hint under a row (`SystemShortcutRowHint`, `.customHint`): one muted line each.
pub fn hint_view<'a, M: 'a>(hint: &RowHint) -> Element<'a, M> {
    let mut lines = column![hint_line(&hint.focused)].spacing(2);
    for line in [
        hint.trigger.as_deref(),
        hint.extra_modifiers,
        hint.gnome_hold,
    ]
    .into_iter()
    .flatten()
    {
        lines = lines.push(hint_line(line));
    }
    // `.customHint { padding-inline-start: 0.125rem }`
    container(lines)
        .padding(Padding {
            left: 2.0,
            ..Padding::ZERO
        })
        .into()
}

/// Draws the push-to-talk notice: a `WarningAlert` with its button; on Hyprland the text
/// over the push-to-talk line (`HyprlandPushToTalkCard`).
pub fn ptt_notice_view<'a>(notice: &PttNotice) -> Element<'a, Message> {
    if !notice.card {
        return warning_alert(None, &notice.text, buttons_row(&notice.buttons));
    }
    let mut content = column![helper(&notice.text)]
        .spacing(DARK.spacing.s3)
        .width(Fill);
    if let Some(lines) = &notice.hyprland {
        content = content.push(hyprland_view(lines));
    }
    content.into()
}
