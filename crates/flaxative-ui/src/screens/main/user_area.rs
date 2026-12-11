//! The bottom of the channel sidebar: the voice connection panel while the client is in
//! voice, then who is logged in with the microphone, speaker and settings buttons
//! (`fork:fluxer_app/src/features/app/components/layout/{UserArea.tsx,UserAreaState.ts,UserArea.module.css}`).
//!
//! The microphone button shows the effective mute: muted by the user, by deafening, by a
//! moderator or for lack of permission. What a moderator or a permission imposes locks the
//! button and says why in its tooltip; a moderator's deafen locks both. A right-click on
//! either opens Settings → Voice & video (the original's context menus there lead to the
//! same settings).
//!
//! A click on the avatar and name opens the status popout above them
//! ([`status_popout`](super::status_popout), Daily use 32); while the user has a custom
//! status it is the line under their name (`UserArea.tsx:296-318`). While a game is
//! detected, the own activity line takes that place (Game activity spec §9.3): the game, the
//! time played, why others do not see it when they do not, and a menu on a click.
//!
//! [`controls`] is the testable half; [`view`] draws the area.

use flaxative_core::App;
use flaxative_core::games::rules::Why;
use flaxative_core::presence::CustomStatusView;
use flaxative_core::voice::effective_mute;
use flaxative_i18n::{msg, t};
use fluxer_proto::Endpoints;
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{Column, button, container, mouse_area, row, svg, text};
use iced::{Center, Color, Fill, Padding, Pixels, border};

use super::Message;
use super::media::{self, Animate, Hovered};
use super::model::UserAreaModel;
use super::sidebar::divider;
use super::status_popout;
use super::voice_panel::{self, VoicePanelModel};
use crate::Element;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};
use crate::widgets::tag_chip::{self, ChipSize};
use crate::widgets::tooltip::tooltip_for;
use crate::widgets::{avatar, popout};

pub const MUTE_MICROPHONE: &str = msg!("Mute microphone");
pub const UNMUTE_MICROPHONE: &str = msg!("Unmute microphone");
pub const DEAFEN: &str = msg!("Deafen yourself");
pub const UNDEAFEN: &str = msg!("Undeafen yourself");
pub const MUTED_BY_MODERATORS: &str = msg!("Muted by moderators");
pub const DEAFENED_BY_MODERATORS: &str = msg!("You were deafened by moderators");
pub const NO_SPEAK_PERMISSION: &str = msg!("You can't speak in this channel");
pub const USER_SETTINGS: &str = msg!("User Settings");
/// Why the own game is not shown to others (Game activity spec §9.3): sharing is off, or the
/// game is hidden.
pub const ONLY_YOU: &str = msg!("Only you can see this");
/// The user is invisible.
pub const NOT_WHILE_INVISIBLE: &str = msg!("Not shown while you are invisible");
/// The server does not take `activities`.
pub const UNSUPPORTED_SERVER: &str =
    msg!("Only you can see this — this server does not support game activity");

/// `.controlButton { height: 2rem; width: 2rem }`, `.controlIcon { 1.25rem }`.
const CONTROL_BUTTON: f32 = 32.0;
const CONTROL_GLYPH: f32 = 20.0;
/// `.controlsContainer { gap: var(--spacing-1) }`.
const CONTROLS_GAP: f32 = 4.0;
/// The user's avatar: `StatusAwareAvatar size={32}` (`UserArea.tsx:282`).
const AVATAR: f32 = 32.0;
const NAME_SIZE: f32 = 14.0;
const NAME_LINE_HEIGHT: f32 = 20.0;
/// `.userName { line-height: 1.125rem }` over the status line (`.userInfoText { gap:
/// 0.0625rem }`), when there is one.
const NAME_OVER_STATUS_LINE_HEIGHT: f32 = 18.0;
const NAME_STATUS_GAP: f32 = 1.0;

/// One of the switches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlModel {
    pub icon: IconName,
    /// Drawn in the danger colour: muted, or deafened.
    pub active: bool,
    /// A moderator or a permission decides; the button does nothing and is dimmed.
    pub locked: bool,
    pub tooltip: &'static str,
}

/// The microphone and the speaker buttons, and the custom status line under the name.
#[derive(Clone, Debug, PartialEq)]
pub struct ControlsModel {
    pub mic: ControlModel,
    pub deafen: ControlModel,
    /// The user's custom status (Daily use 32), and the instance's endpoints for its emoji.
    pub custom_status: Option<CustomStatusView>,
    /// The name of the user's status ("Online", "Idle", …), shown under the name when there
    /// is no custom status (`getStatusTypeLabel`, `UserArea.tsx:309-314`, #599); `None` while
    /// logged out.
    pub status_label: Option<&'static str>,
    pub endpoints: Option<Endpoints>,
    /// The own activity line, while a game is detected (Game activity spec §9.3): it takes
    /// the custom status's place under the name.
    pub own_line: Option<OwnLineModel>,
    /// "Keyboard hints": the settings button's tooltip shows its shortcut (Settings plan
    /// Task 20).
    pub keyboard_hints: bool,
}

/// The settings button's shortcut (`system_toggle_settings`, `UserArea.tsx:433-436`).
pub const SETTINGS_KEYS: &[&str] = &[super::header::CTRL, ","];

/// The own activity line (Game activity spec §9.3): the game the client detects (never what
/// the server says), the time played, and why others do not see it, when they do not. Its
/// `Debug` names no game.
#[derive(Clone, PartialEq, Eq)]
pub struct OwnLineModel {
    pub name: String,
    /// `0:42`, `25:07`, `1:25:07`.
    pub counter: String,
    /// The muted explanation under the line; `None` while others see the game.
    pub note: Option<&'static str>,
}

impl std::fmt::Debug for OwnLineModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OwnLineModel")
            .field("counter", &self.counter)
            .field("note", &self.note)
            .finish_non_exhaustive()
    }
}

/// The line under the user's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShownLine {
    /// The name alone (logged out).
    None,
    /// The status's name, without a custom status (#599).
    Status,
    /// The custom status (Daily use 32).
    CustomStatus,
    /// The own activity line: while a game is detected it takes the custom status's place.
    Game,
}

/// Which line the user area shows under the name.
#[must_use]
pub fn shown_line(controls: &ControlsModel) -> ShownLine {
    if controls.own_line.is_some() {
        ShownLine::Game
    } else if controls.custom_status.is_some() {
        ShownLine::CustomStatus
    } else if controls.status_label.is_some() {
        ShownLine::Status
    } else {
        ShownLine::None
    }
}

/// The muted explanation of why the own game is not shown.
#[must_use]
pub fn why_note(why: Why) -> &'static str {
    match why {
        Why::Unsupported => UNSUPPORTED_SERVER,
        Why::Invisible => NOT_WHILE_INVISIBLE,
        // Streaming privacy (Settings plan Task 21): the game is still shown to the user.
        Why::Off | Why::ShareOff | Why::NoGame | Why::Hidden | Why::Streaming => ONLY_YOU,
    }
}

/// The own activity line at the store's clock; `None` while no game is detected.
#[must_use]
pub fn own_line(app: &App) -> Option<OwnLineModel> {
    let now = app.notif_settings.now();
    let own = flaxative_core::presence::own_activity(app, now)?;
    let played_ms = i64::try_from(own.played_secs.saturating_mul(1000)).unwrap_or(i64::MAX);
    let started =
        fluxer_proto::Timestamp::from_unix_millis(now.unix_millis().saturating_sub(played_ms))
            .unwrap_or(now);
    Some(OwnLineModel {
        counter: flaxative_core::presence::elapsed_label(started, now),
        note: own.shown.err().map(why_note),
        name: own.name,
    })
}

/// Whether a time that counts is on screen: the own activity line (on the main screen), or
/// a profile popout or modal whose "Playing" card has a start. The shell redraws once a
/// second only while it is, or while an Activity card's clock is (`super::ticks_every_second`).
#[must_use]
pub fn counter_shown(app: &App) -> bool {
    use flaxative_core::selectors::profile;
    let card_counts = |user_id| {
        status_popout::activity(app, user_id).is_some_and(|game| game.started_at.is_some())
    };
    (app.ui.settings.is_none() && own_line(app).is_some())
        || profile::popout(app).is_some_and(|popout| card_counts(popout.user_id))
        || profile::profile_modal(app).is_some_and(|modal| card_counts(modal.user_id))
}

/// The two switches for `app` (`selectUserAreaMicrophoneState` and the tooltips of
/// `UserArea.tsx`). The server's flags are those of this client's own connection.
#[must_use]
pub fn controls(app: &App) -> ControlsModel {
    let own = app.voice.own_state();
    let server_mute = own.is_some_and(|state| state.mute);
    let server_deaf = own.is_some_and(|state| state.deaf);
    let suppressed = own.is_some_and(|state| state.suppress);
    // The button shows the user's own choice, not a voice message's hold (voice messages
    // spec §6.1: "Muted while recording" says that one).
    let muted = if app.machine.voice.recording_hold {
        let mut own = app.machine.voice.clone();
        own.recording_hold = false;
        app.voice.effective_mute(&own)
    } else {
        effective_mute(app)
    };
    let deafened = app.machine.voice.local.self_deaf || server_deaf;

    let mic_tooltip = if server_deaf {
        DEAFENED_BY_MODERATORS
    } else if server_mute {
        MUTED_BY_MODERATORS
    } else if suppressed {
        NO_SPEAK_PERMISSION
    } else if muted {
        UNMUTE_MICROPHONE
    } else {
        MUTE_MICROPHONE
    };
    let deafen_tooltip = if server_deaf {
        DEAFENED_BY_MODERATORS
    } else if deafened {
        UNDEAFEN
    } else {
        DEAFEN
    };
    ControlsModel {
        mic: ControlModel {
            icon: if muted {
                IconName::MicrophoneSlash
            } else {
                IconName::Microphone
            },
            active: muted,
            locked: server_mute || server_deaf || suppressed,
            tooltip: mic_tooltip,
        },
        deafen: ControlModel {
            icon: if deafened {
                IconName::SpeakerSlash
            } else {
                IconName::SpeakerHigh
            },
            active: deafened,
            locked: server_deaf,
            tooltip: deafen_tooltip,
        },
        custom_status: app
            .session
            .user()
            .and_then(|me| status_popout::line(app, me.id)),
        status_label: app.session.user().map(|me| {
            flaxative_core::presence::status_label(&flaxative_core::selectors::members::status_of(
                app, me.id,
            ))
        }),
        endpoints: status_popout::endpoints(app).cloned(),
        own_line: own_line(app),
        keyboard_hints: !flaxative_core::selectors::settings_pages::accessibility(app)
            .hide_keyboard_hints,
    }
}

/// The voice panel (when there is one) over the user's row.
pub fn view<'a>(
    user: &UserAreaModel,
    controls: &ControlsModel,
    panel: Option<&VoicePanelModel>,
    media: &media::State,
    names: Option<&crate::widgets::emoji::EmojiImages<'_>>,
) -> Element<'a, Message> {
    let layout = DARK.layout;
    let spacing = DARK.spacing;

    let shown = shown_line(controls);
    let line_height = if shown == ShownLine::None {
        NAME_LINE_HEIGHT
    } else {
        NAME_OVER_STATUS_LINE_HEIGHT
    };
    let images = controls
        .endpoints
        .as_ref()
        .map(|endpoints| crate::widgets::emoji::EmojiImages {
            images: &media.images,
            endpoints,
            elapsed: media.elapsed,
            animate: false,
        });
    let name_line = move |shown: String| {
        text(shown)
            .size(NAME_SIZE)
            .line_height(Pixels(line_height))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
    };
    // The own community tag after the name (#1530): the name cut first, the chip dropped
    // when it cannot fit.
    let name_text: Element<'a, Message> = match &user.tag {
        Some(chip) => tag_chip::name_line(
            user.name.clone(),
            FONT_SANS_SEMIBOLD,
            NAME_SIZE,
            line_height,
            Some(tag_chip::art(chip, ChipSize::Dense, images.as_ref())),
            ChipSize::Dense,
            |theme: &Theme| theme.colors().background_secondary,
            |guild_id, bounds| Message::OpenTagCard { guild_id, bounds },
            move |shown, _| name_line(shown).into(),
        ),
        None => name_line(user.name.clone()).into(),
    };
    let status_line = match (&controls.own_line, &controls.custom_status) {
        (Some(line), _) => Some(own_line_view(line)),
        (None, Some(status)) => Some(status_popout::user_area_line(status, images)),
        (None, None) => controls.status_label.map(status_label_view),
    };
    let note = controls
        .own_line
        .as_ref()
        .and_then(|line| line.note)
        .map(t)
        .map(|note| {
            // Cut where the area ends; the whole reason in its tooltip.
            let line = iced::widget::responsive(move |bounds| {
                text(status_popout::ellipsize(
                    note,
                    bounds.width,
                    status_popout::LINE_SIZE,
                ))
                .size(status_popout::LINE_SIZE)
                .line_height(Pixels(status_popout::LINE_HEIGHT))
                .font(crate::theme::fonts::FONT_SANS_MEDIUM)
                .wrapping(Wrapping::None)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_tertiary),
                })
                .into()
            });
            tooltip_for(
                container(line)
                    .width(Fill)
                    .height(status_popout::LINE_HEIGHT),
                note,
                Position::Top,
            )
        });
    let name = container(
        iced::widget::column![name_text]
            .push(status_line)
            .push(note)
            .spacing(NAME_STATUS_GAP),
    )
    .width(Fill)
    .clip(true);
    let gear = button(
        container(
            svg(icons::svg(IconName::Gear))
                .width(CONTROL_GLYPH)
                .height(CONTROL_GLYPH)
                .style(palette::svg::icon),
        )
        .center(Fill),
    )
    .width(CONTROL_BUTTON)
    .height(CONTROL_BUTTON)
    .padding(0)
    .on_press(Message::OpenSettings)
    .style(palette::button::ghost);

    let settings_keys = super::header::key_caps(SETTINGS_KEYS);
    let buttons = row![
        switch(&controls.mic, Message::ToggleSelfMute),
        switch(&controls.deafen, Message::ToggleSelfDeaf),
        crate::widgets::tooltip::tooltip_with_keybind(
            gear,
            t(USER_SETTINGS),
            crate::widgets::tooltip::shown_keys(&settings_keys, controls.keyboard_hints),
            Position::Top,
        ),
    ]
    .spacing(CONTROLS_GAP)
    .align_y(Center);

    // The avatar and the name open the status popout above them (`UserArea.tsx:262-270`).
    let info = popout::trigger(
        row![face(user, media), name]
            .spacing(spacing.s2)
            .align_y(Center),
        |bounds| Message::StatusPopout(status_popout::Message::Open(bounds)),
    );
    let user_row = container(row![info, buttons].spacing(spacing.s2).align_y(Center))
        .height(layout.header_height)
        .center_y(layout.header_height)
        .padding(Padding {
            left: spacing.s4,
            right: spacing.s2,
            ..Padding::ZERO
        });

    Column::new()
        .push(panel.map(|panel| {
            // A call on another account says its messages to that account (plan Task 30).
            let owner = panel.owner.clone();
            voice_panel::view_with(panel, names)
                .map(move |message| voice_panel::routed(owner.as_ref(), message))
        }))
        .push(panel.map(|_| divider()))
        .push(user_row)
        .into()
}

/// The status's name in the custom status line's place (`.userStatusLabel`, which composes
/// `.userStatus`: 11 px, medium, `--text-primary-muted` at 85 %).
fn status_label_view<'a>(label: &'static str) -> Element<'a, Message> {
    text(label)
        .size(status_popout::LINE_SIZE)
        .line_height(Pixels(status_popout::LINE_HEIGHT))
        .font(crate::theme::fonts::FONT_SANS_MEDIUM)
        .wrapping(Wrapping::None)
        .style(|theme: &Theme| text::Style {
            color: Some(
                theme
                    .colors()
                    .text_primary_muted
                    .scale_alpha(status_popout::LINE_ALPHA),
            ),
        })
        .into()
}

/// The own activity line (Game activity spec §9.3): the controller icon, the game and the
/// time played; a click opens its menu above it.
fn own_line_view<'a>(line: &OwnLineModel) -> Element<'a, Message> {
    let muted = line.note.is_some();
    let color = move |theme: &Theme| {
        let color = theme.colors().text_primary_muted;
        color.scale_alpha(if muted {
            status_popout::LINE_ALPHA * 0.7
        } else {
            status_popout::LINE_ALPHA
        })
    };
    let counter = text(line.counter.clone())
        .size(status_popout::LINE_SIZE)
        .line_height(Pixels(status_popout::LINE_HEIGHT))
        .wrapping(Wrapping::None)
        .style(move |theme: &Theme| text::Style {
            color: Some(color(theme)),
        });
    let content = row![
        container(status_popout::playing_line_view(
            line.name.clone(),
            status_popout::LINE_SIZE,
            status_popout::LINE_HEIGHT,
            color,
        ))
        .width(Fill),
        counter,
    ]
    .spacing(4.0)
    .align_y(Center);
    popout::trigger(content, |bounds| {
        Message::StatusPopout(status_popout::Message::ActivityMenu(bounds))
    })
}

/// A microphone or speaker button: `message` on a click unless locked, the voice settings
/// on a right-click.
fn switch<'a>(control: &ControlModel, message: Message) -> Element<'a, Message> {
    let active = control.active;
    let locked = control.locked;
    let glyph = svg(icons::svg(control.icon))
        .width(CONTROL_GLYPH)
        .height(CONTROL_GLYPH)
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(glyph_color(theme, active, locked)),
        });
    let button = button(container(glyph).center(Fill))
        .width(CONTROL_BUTTON)
        .height(CONTROL_BUTTON)
        .padding(0)
        .on_press_maybe((!locked).then_some(message))
        .style(move |theme: &Theme, status| switch_style(theme, status, active));
    let button = mouse_area(button).on_right_press(Message::OpenVoiceSettings);
    tooltip_for(button, t(control.tooltip), Position::Top).into()
}

/// `.controlButton`; `.active` is in `--control-button-danger-text`, `.disabled` at half
/// opacity.
fn glyph_color(theme: &Theme, active: bool, locked: bool) -> Color {
    let colors = theme.colors();
    let color = if active {
        colors.control_button_danger_text
    } else {
        colors.control_button_normal_text
    };
    if locked {
        Color {
            a: color.a * 0.5,
            ..color
        }
    } else {
        color
    }
}

fn switch_style(theme: &Theme, status: button::Status, active: bool) -> button::Style {
    let colors = theme.colors();
    let radius = theme.tokens().radii.md;
    let tint = |color: Color, alpha: f32| Some(Color { a: alpha, ..color }.into());
    let background = match (status, active) {
        // `.controlButton.disabled:hover`.
        (button::Status::Disabled, _) => None,
        (button::Status::Hovered | button::Status::Pressed, true) => {
            tint(colors.control_button_danger_text, 0.2)
        }
        (button::Status::Active, true) => tint(colors.control_button_danger_text, 0.1),
        (button::Status::Hovered | button::Status::Pressed, false) => {
            tint(colors.control_button_normal_text, 0.1)
        }
        (button::Status::Active, false) => None,
    };
    button::Style {
        background,
        border: border::rounded(radius),
        ..button::Style::default()
    }
}

/// The user's avatar with their presence; it plays while hovered (`Avatar.tsx:124`).
fn face<'a>(user: &UserAreaModel, media: &media::State) -> Element<'a, Message> {
    let animate = Animate::hovered_if(media.is_hovered(Hovered::UserArea));
    let source = media.avatar(&user.avatar, animate);
    iced::widget::mouse_area(avatar::view(source, AVATAR, Some(user.status.clone())))
        .on_enter(Message::Hover(Hovered::UserArea))
        .on_exit(Message::Unhover(Hovered::UserArea))
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locked_glyph_is_dimmed() {
        let theme = Theme::DARK;
        let open = glyph_color(&theme, true, false);
        let locked = glyph_color(&theme, true, true);
        assert!((locked.a - open.a * 0.5).abs() < f32::EPSILON);
        assert_eq!(
            glyph_color(&theme, false, false),
            theme.colors().control_button_normal_text
        );
    }
}
