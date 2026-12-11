//! The Deny / Neutral / Allow buttons of a permission: the original's
//! `PermissionStateButtons`
//! (`fork:fluxer_app/src/features/app/components/dialogs/shared/PermissionComponents.{tsx,module.css}`),
//! with the disabled reason as the tooltip of `PermissionOverwriteToggle`.
//!
//! ```text
//! +----+----+----+
//! | ×  | −  | ✓  |   three 32 px buttons in a bordered 8 px-radius group
//! +----+----+----+
//! ```
//!
//! The active state's button is filled: Deny in `--status-danger`, Neutral in the settings'
//! selected background, Allow in `--status-online`. A click sends the clicked state, also
//! the active one, as the original's `onStateChange`.

use flaxative_i18n::{msg, t};
use iced::widget::tooltip::Position;
use iced::widget::{button, container, row, space, svg};
use iced::{Color, Fill, border};

use crate::Element;
use crate::theme::Theme;
use crate::theme::icons::{self, IconName};
use crate::theme::palette::mix;
use crate::widgets::tooltip::tooltip_for;

/// `DENY_DESCRIPTOR`.
pub const DENY: &str = msg!("Deny");
/// `NEUTRAL_INHERIT_DESCRIPTOR`.
pub const NEUTRAL: &str = msg!("Neutral (inherit)");
/// `ALLOW_DESCRIPTOR`.
pub const ALLOW: &str = msg!("Allow");

/// `.stateButton { height: 2rem; width: 2rem }`.
pub const BUTTON: f32 = 32.0;
/// The icons' `size={16}`.
const ICON: f32 = 16.0;
/// `.stateButtonsContainer { border-radius: 0.5rem }`.
const RADIUS: f32 = 8.0;

/// A permission's state in an override (`PermissionState`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TriState {
    /// The permission is denied.
    Deny,
    /// Neither: inherited.
    #[default]
    Neutral,
    /// The permission is allowed.
    Allow,
}

impl TriState {
    /// `getPermissionState`: the state of the bits `permission` in an override's `allow` and
    /// `deny` (deny wins).
    #[must_use]
    pub fn of(permission: u64, allow: u64, deny: u64) -> Self {
        if deny & permission == permission {
            Self::Deny
        } else if allow & permission == permission {
            Self::Allow
        } else {
            Self::Neutral
        }
    }

    /// The button's accessible name, in the interface language.
    #[must_use]
    pub fn label(self) -> &'static str {
        t(match self {
            Self::Deny => DENY,
            Self::Neutral => NEUTRAL,
            Self::Allow => ALLOW,
        })
    }

    fn icon(self) -> IconName {
        match self {
            Self::Deny => IconName::X,
            Self::Neutral => IconName::MinusBold,
            Self::Allow => IconName::Check,
        }
    }
}

/// The three buttons with `state` active. `disabled` is `Some(reason)` when the permission
/// cannot be changed: the buttons do nothing, are drawn at half opacity, and `reason`
/// (when not empty) is their tooltip. A click on an enabled button sends `on_change`.
pub fn view<'a, M: Clone + 'a>(
    state: TriState,
    disabled: Option<&str>,
    on_change: impl Fn(TriState) -> M + 'a,
) -> Element<'a, M> {
    view_any(Some(state), disabled, on_change)
}

/// [`view`] where no button may be active (`currentState` undefined): the overrides
/// editor's set-all row while the rows shown do not share one state.
pub fn view_any<'a, M: Clone + 'a>(
    state: Option<TriState>,
    disabled: Option<&str>,
    on_change: impl Fn(TriState) -> M + 'a,
) -> Element<'a, M> {
    let enabled = disabled.is_none();
    let divider = || {
        container(space())
            .width(1)
            .height(BUTTON)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_modifier_accent.into()),
                ..container::Style::default()
            })
    };
    let state_button = |which: TriState| {
        let active = Some(which) == state;
        let corners = match which {
            TriState::Deny => border::Radius {
                top_left: RADIUS - 1.0,
                bottom_left: RADIUS - 1.0,
                ..border::Radius::default()
            },
            TriState::Neutral => border::Radius::default(),
            TriState::Allow => border::Radius {
                top_right: RADIUS - 1.0,
                bottom_right: RADIUS - 1.0,
                ..border::Radius::default()
            },
        };
        let mut button = button(
            container(
                svg(icons::svg(which.icon()))
                    .width(ICON)
                    .height(ICON)
                    .style(move |theme: &Theme, _status| {
                        let color = colours(theme, which, active).1;
                        // `.stateButtonDisabled { opacity: 0.5 }` covers the icon too; an
                        // icon's tint keeps no alpha, so it is mixed with the group's
                        // surface instead.
                        svg::Style {
                            color: Some(if enabled {
                                color
                            } else {
                                mix(color, theme.colors().background_tertiary, 50.0)
                            }),
                        }
                    }),
            )
            .center(Fill),
        )
        .width(BUTTON)
        .height(BUTTON)
        .padding(0)
        .style(move |theme: &Theme, status| {
            let (fill, foreground) = colours(theme, which, active);
            let fill = match status {
                button::Status::Hovered | button::Status::Pressed if !active => {
                    // `.stateButtonInactive:hover`: `--settings-hover-background`.
                    Some(theme.colors().background_modifier_hover)
                }
                _ => fill,
            };
            let fade = |color: Color| {
                if matches!(status, button::Status::Disabled) {
                    Color {
                        a: color.a * 0.5,
                        ..color
                    }
                } else {
                    color
                }
            };
            button::Style {
                background: fill.map(|fill| fade(fill).into()),
                text_color: fade(foreground),
                border: border::rounded(corners),
                ..button::Style::default()
            }
        });
        if enabled {
            button = button.on_press(on_change(which));
        }
        button
    };
    let group = container(row![
        state_button(TriState::Deny),
        divider(),
        state_button(TriState::Neutral),
        divider(),
        state_button(TriState::Allow),
    ])
    .padding(1)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            // `--settings-surface-background` (`--form-surface-background`).
            background: Some(crate::theme::palette::form_surface(theme).into()),
            border: border::rounded(RADIUS)
                .width(1)
                .color(colors.background_modifier_accent),
            ..container::Style::default()
        }
    });
    match disabled {
        Some(reason) if !reason.is_empty() => tooltip_for(group, reason, Position::Top).into(),
        _ => group.into(),
    }
}

/// The fill (none when inactive) and the icon colour of `which`'s button.
fn colours(theme: &Theme, which: TriState, active: bool) -> (Option<Color>, Color) {
    let colors = theme.colors();
    if !active {
        return (None, colors.text_primary);
    }
    let surface = colors.background_tertiary;
    match which {
        // `color-mix(in srgb, var(--status-danger) 88%, surface)`, `--button-danger-text`.
        TriState::Deny => (
            Some(mix(colors.status_danger, surface, 12.0)),
            colors.button_danger_text,
        ),
        // `--settings-selected-background`.
        TriState::Neutral => (
            Some(colors.background_modifier_selected),
            colors.text_primary,
        ),
        // `color-mix(in srgb, var(--status-online) 88%, surface)`, white.
        TriState::Allow => (Some(mix(colors.status_online, surface, 12.0)), Color::WHITE),
    }
}

#[cfg(test)]
mod tests {
    use super::TriState;

    #[test]
    fn deny_wins_then_allow_then_neutral() {
        assert_eq!(TriState::of(0b100, 0b100, 0b100), TriState::Deny);
        assert_eq!(TriState::of(0b100, 0b110, 0b001), TriState::Allow);
        assert_eq!(TriState::of(0b100, 0b010, 0b001), TriState::Neutral);
        // Several bits: all of them must be set.
        assert_eq!(TriState::of(0b110, 0b100, 0), TriState::Neutral);
    }
}
