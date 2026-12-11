//! The bar under the call: soundboard, mute, deafen, camera, screen share, disconnect
//! (`fork:fluxer_app/src/features/voice/components/{VoiceControlBar.tsx:655-994,VoiceControlBar.module.css}`).
//!
//! The camera button (Camera spec §10.1, rows 1–5) opens "Camera preview" with the camera
//! off and turns it off while it is on (`CameraIcon` in `--vc-success`, `.buttonCameraOn`);
//! disabled (45 %), its tooltip says why. Its caret ("Camera settings", always enabled as
//! the original's) and a right-click on the enabled button open the
//! [`camera_menu`](super::camera_menu). The screen share button opens the picker or ends the share, in
//! `--vc-success` while sharing; its caret (`.settingsButton`) and a right-click open the
//! [`screenshare`] menu (Screen share spec §10). In a guild call, "More options"
//! (`DotsThreeIcon`) before disconnect opens the [`more_options`](super::more_options) menu
//! with "Grid view" (#935). The input and output settings carets are left out; a
//! right-click on mute or deafen opens Settings → Voice & video, as in the user area. While
//! a stream someone else shares is focused, "Stop watching stream" (`EyeSlashIcon` on
//! `--vc-danger-bg`) follows disconnect.
//!
//! The bar's colours are the `--vc-*` values `VoiceControlBar.module.css` writes out; they
//! are not theme tokens.

use flaxative_core::App;
use flaxative_i18n::{msg, t};
use fluxer_proto::stream::StreamKey;
use iced::widget::tooltip::Position;
use iced::widget::{Row, button, container, hover, mouse_area, stack, svg};
use iced::{Center, Color, Fill, Shadow, Vector, border};

use super::camera_menu::{self, CAMERA_SETTINGS};
use super::{DISCONNECT, Message, SOUNDBOARD};

/// `STOP_WATCHING_STREAM_DESCRIPTOR`.
pub const STOP_WATCHING_STREAM: &str = msg!("Stop watching stream");
use crate::Element;
use crate::screens::main::screenshare::{self, MenuOrigin, SCREEN_SHARE_SETTINGS, ShareButton};
/// `MORE_OPTIONS_DESCRIPTOR`.
pub use crate::screens::main::stream_menu::MORE_OPTIONS;
use crate::screens::main::user_area::{self, ControlModel};
use crate::theme::Theme;
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::popout;
use crate::widgets::tooltip::tooltip_for;
use flaxative_core::voice::camera::{CameraButton, CameraButtonState, camera_button};

/// `--vc-button-size: 2.75rem`, `--vc-button-radius: 1rem`, `--vc-button-gap: 0.25rem`,
/// `--vc-container-padding: 0.375rem`, `--vc-icon-size: 1.375rem`.
const BUTTON: f32 = 44.0;
const BUTTON_RADIUS: f32 = 16.0;
const GAP: f32 = 4.0;
const PADDING: f32 = 6.0;
const ICON: f32 = 22.0;
/// `calc(var(--vc-button-radius) + var(--vc-container-padding) + 0.125rem)`.
const BAR_RADIUS: f32 = BUTTON_RADIUS + PADDING + 2.0;

/// `--vc-surface-border`.
const SURFACE_BORDER: Color = palette::on_dark(0.1);
/// `--vc-neutral-bg`, `--vc-neutral-bg-hover`, `--vc-neutral-color`.
const NEUTRAL_BG: Color = palette::on_dark(0.05);
const NEUTRAL_BG_HOVER: Color = palette::on_dark(0.12);
const NEUTRAL: Color = palette::on_dark(0.9);
/// `--vc-danger: #ff453a`, `--vc-danger-bg`, `--vc-danger-bg-hover`.
const DANGER: Color = palette::voice_call::DANGER;
const DANGER_BG: Color = palette::voice_call::DANGER_BG;
const DANGER_BG_HOVER: Color = palette::voice_call::DANGER_BG_HOVER;
/// `--vc-danger-solid: #ff3b30`, `--vc-danger-solid-hover: #ff453a`.
const DANGER_SOLID: Color = palette::voice_call::DANGER_SOLID;
/// `--vc-success: #30d158`, `--vc-success-bg`, `--vc-success-bg-hover`.
const SUCCESS: Color = palette::voice_call::SUCCESS;
const SUCCESS_BG: Color = palette::voice_call::SUCCESS_BG;
const SUCCESS_BG_HOVER: Color = palette::voice_call::SUCCESS_BG_HOVER;
/// `.button:disabled { opacity: 0.45 }`.
const DISABLED_ALPHA: f32 = 0.45;
/// `.settingsButton { width: 1.0625rem; height: 1.0625rem; border-radius: 0.4375rem;
/// border: 0.0625rem solid rgba(255, 255, 255, 0.14); color: rgba(255, 255, 255, 0.88);
/// background: var(--vc-settings-material-bg) }` (`#000`), with a `--vc-icon-small-size`
/// (0.625rem) caret. The original hangs it 0.125rem outside the button's corner; here it
/// sits in the corner.
const CARET: f32 = 17.0;
const CARET_RADIUS: f32 = 7.0;
const CARET_ICON: f32 = 10.0;
const CARET_BORDER: Color = palette::on_dark(0.14);
const CARET_COLOR: Color = palette::on_dark(0.88);

/// What the bar shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlBarModel {
    /// The soundboard button: there on an instance that has the soundboard (#1407).
    pub soundboard: bool,
    /// As the user area's microphone button.
    pub mute: ControlModel,
    /// As the user area's speaker button.
    pub deafen: ControlModel,
    /// The camera button: on, off or disabled, with its tooltip (rows 1–3).
    pub camera: CameraButton,
    /// The screen share button and its caret.
    pub screen_share: ShareButton,
    /// The focused stream, which "Stop watching stream" stops watching; `None` while no
    /// stream (or the own) is focused. The call view sets it ([`super::controls`]).
    pub stop_watching: Option<StreamKey>,
    /// "More options", with whether "Grid view" is on; `None` where the bar has no such
    /// menu (the voice panel's). The call view and a DM call's header set it; a DM call's
    /// menu has no "Grid view" row (`MoreOptions::dm`).
    pub grid_view: Option<bool>,
}

/// The bar for `app`. The soundboard button is there whenever the instance has the
/// soundboard (#1407); the popout says why sounds cannot be played when they cannot.
#[must_use]
pub fn model(app: &App) -> ControlBarModel {
    let controls = user_area::controls(app);
    ControlBarModel {
        soundboard: app.session.soundboard.is_supported(),
        mute: controls.mic,
        deafen: controls.deafen,
        camera: camera_button(app),
        screen_share: screenshare::share_button(app, MenuOrigin::ControlBar),
        stop_watching: None,
        grid_view: None,
    }
}

/// How wide the bar is: its buttons, the gaps between them, its padding and border.
#[must_use]
#[expect(clippy::cast_precision_loss, reason = "a handful of buttons")]
pub fn width(bar: &ControlBarModel) -> f32 {
    // Mute, deafen, camera, screen share, disconnect; soundboard, more options, stop
    // watching.
    let buttons = 5
        + usize::from(bar.soundboard)
        + usize::from(bar.grid_view.is_some())
        + usize::from(bar.stop_watching.is_some());
    buttons as f32 * BUTTON + (buttons - 1) as f32 * GAP + 2.0 * (PADDING + 1.0)
}

/// How a button looks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Neutral,
    /// `.buttonMuted`, `.buttonDeafened`.
    Danger,
    /// `.buttonDisconnect`.
    Solid,
    /// `.buttonScreenShareOn`, `.buttonCameraOn`.
    Success,
}

/// The bar, centred in whatever it is put in.
pub fn view<'a>(bar: &ControlBarModel) -> Element<'a, Message> {
    let buttons = Row::new()
        .spacing(GAP)
        .align_y(Center)
        .push(bar.soundboard.then(|| {
            control(
                IconName::MusicNotes,
                Look::Neutral,
                Some(Message::OpenSoundboard),
                t(SOUNDBOARD),
            )
        }))
        .push(switch(&bar.mute, Message::ToggleSelfMute))
        .push(switch(&bar.deafen, Message::ToggleSelfDeaf))
        .push(camera(&bar.camera))
        .push(share(&bar.screen_share))
        .push(bar.grid_view.map(|_| more_options()))
        .push(control(
            IconName::PhoneX,
            Look::Solid,
            Some(Message::Disconnect),
            t(DISCONNECT),
        ))
        .push(bar.stop_watching.as_ref().map(|key| {
            control(
                IconName::EyeSlash,
                Look::Danger,
                Some(Message::StopWatching(key.clone())),
                t(STOP_WATCHING_STREAM),
            )
        }));
    container(buttons)
        .padding(PADDING)
        .style(|_theme: &Theme| container::Style {
            background: Some(Color::BLACK.into()),
            border: border::rounded(BAR_RADIUS).width(1.0).color(SURFACE_BORDER),
            shadow: Shadow {
                color: palette::shadow(0.45),
                offset: Vector::new(0.0, 8.0),
                blur_radius: 24.0,
            },
            ..container::Style::default()
        })
        .into()
}

/// Mute or deafen: red while on, locked when a moderator or a permission decides; a
/// right-click opens the voice settings.
fn switch<'a>(control_model: &ControlModel, message: Message) -> Element<'a, Message> {
    let look = if control_model.active {
        Look::Danger
    } else {
        Look::Neutral
    };
    let message = (!control_model.locked).then_some(message);
    let button = mouse_area(control_button(control_model.icon, look, message))
        .on_right_press(Message::OpenVoiceSettings);
    tooltip_for(button, control_model.tooltip, Position::Top).into()
}

/// The screen share button with its caret: a click opens the picker or ends the share; the
/// caret and a right-click open the menu. Disabled, neither does anything.
fn share<'a>(share: &ShareButton) -> Element<'a, Message> {
    let look = if share.sharing {
        Look::Success
    } else {
        Look::Neutral
    };
    let click = share
        .enabled
        .then_some(Message::ScreenShare(if share.sharing {
            screenshare::Message::Stop
        } else {
            screenshare::Message::OpenPicker
        }));
    let button = control_button(IconName::MonitorPlay, look, click);
    let button: Element<'a, Message> = if share.enabled {
        screenshare::on_right_press(button, |anchor| {
            Message::ScreenShare(screenshare::Message::OpenMenu {
                origin: MenuOrigin::ControlBar,
                anchor,
            })
        })
    } else {
        button
    };
    let button = tooltip_for(button, share.tooltip, Position::Top);
    stack![
        button,
        container(caret(share.enabled))
            .width(Fill)
            .height(Fill)
            .align_right(Fill)
            .align_top(Fill),
    ]
    .width(BUTTON)
    .height(BUTTON)
    .into()
}

/// The camera button with its caret: a click opens the preview (off) or turns the camera
/// off (on); a right-click on the enabled button and the caret open the camera menu.
fn camera<'a>(camera: &CameraButton) -> Element<'a, Message> {
    let (icon, look, click) = match camera.state {
        CameraButtonState::On => (
            IconName::Camera,
            Look::Success,
            Some(camera_menu::Message::TurnOff),
        ),
        CameraButtonState::Off => (
            IconName::CameraSlash,
            Look::Neutral,
            Some(camera_menu::Message::OpenPreview),
        ),
        CameraButtonState::Disabled(_) => (IconName::CameraSlash, Look::Neutral, None),
    };
    let enabled = click.is_some();
    let button = control_button(icon, look, click.map(Message::Camera));
    let button: Element<'a, Message> = if enabled {
        screenshare::on_right_press(button, |anchor| {
            Message::Camera(camera_menu::Message::OpenMenu {
                origin: camera_menu::MenuOrigin::ControlBar,
                anchor,
            })
        })
    } else {
        button
    };
    let button = tooltip_for(button, &camera.tooltip, Position::Top);
    let caret = caret_face(true, |bounds| {
        Message::Camera(camera_menu::Message::OpenMenu {
            origin: camera_menu::MenuOrigin::ControlBar,
            anchor: iced::Point::new(bounds.x, bounds.y + bounds.height),
        })
    });
    stack![
        button,
        container(tooltip_for(caret, t(CAMERA_SETTINGS), Position::Top))
            .width(Fill)
            .height(Fill)
            .align_right(Fill)
            .align_top(Fill),
    ]
    .width(BUTTON)
    .height(BUTTON)
    .into()
}

/// "More options": the menu opens at the button's bottom-left, moved up over the bar when
/// there is no room under it.
fn more_options<'a>() -> Element<'a, Message> {
    let face = |background: Color| -> Element<'a, Message> {
        let glyph = svg(icons::svg(IconName::DotsThree))
            .width(ICON)
            .height(ICON)
            .style(|_theme: &Theme, _| svg::Style {
                color: Some(NEUTRAL),
            });
        container(glyph)
            .center(BUTTON)
            .style(move |_theme: &Theme| container::Style {
                background: Some(background.into()),
                border: border::rounded(BUTTON_RADIUS),
                ..container::Style::default()
            })
            .into()
    };
    // The popout trigger reports where the button is; a button widget would take the press.
    let button = popout::trigger(hover(face(NEUTRAL_BG), face(NEUTRAL_BG_HOVER)), |bounds| {
        Message::OpenMoreOptions(iced::Point::new(bounds.x, bounds.y + bounds.height))
    });
    tooltip_for(button, t(MORE_OPTIONS), Position::Top).into()
}

/// The screen share button's caret in its top-right corner; the menu opens at its
/// bottom-left.
fn caret<'a>(enabled: bool) -> Element<'a, Message> {
    let face = caret_face(enabled, |bounds| {
        Message::ScreenShare(screenshare::Message::OpenMenu {
            origin: MenuOrigin::ControlBar,
            anchor: iced::Point::new(bounds.x, bounds.y + bounds.height),
        })
    });
    tooltip_for(face, t(SCREEN_SHARE_SETTINGS), Position::Top).into()
}

/// A caret (`.settingsButton`): enabled, a press sends `open` with its bounds.
fn caret_face<'a>(
    enabled: bool,
    open: impl Fn(iced::Rectangle) -> Message + 'a,
) -> Element<'a, Message> {
    let glyph = svg(icons::svg(IconName::CaretDown))
        .width(CARET_ICON)
        .height(CARET_ICON)
        .style(move |_theme: &Theme, _| svg::Style {
            color: Some(dim(CARET_COLOR, enabled)),
        });
    let face = container(glyph)
        .center(CARET)
        .style(move |_theme: &Theme| container::Style {
            background: Some(Color::BLACK.into()),
            border: border::rounded(CARET_RADIUS)
                .width(1.0)
                .color(dim(CARET_BORDER, enabled)),
            ..container::Style::default()
        });
    if enabled {
        popout::trigger(face, open)
    } else {
        face.into()
    }
}

fn control<'a>(
    icon: IconName,
    look: Look,
    message: Option<Message>,
    tooltip: &str,
) -> Element<'a, Message> {
    tooltip_for(control_button(icon, look, message), tooltip, Position::Top).into()
}

fn control_button<'a>(
    icon: IconName,
    look: Look,
    message: Option<Message>,
) -> Element<'a, Message> {
    let enabled = message.is_some();
    let glyph = svg(icons::svg(icon))
        .width(ICON)
        .height(ICON)
        .style(move |_theme: &Theme, _| svg::Style {
            color: Some(dim(glyph_color(look), enabled)),
        });
    button(container(glyph).center(Fill))
        .width(BUTTON)
        .height(BUTTON)
        .padding(0)
        .on_press_maybe(message)
        .style(move |_theme: &Theme, status| button::Style {
            background: Some(dim(background(look, status), enabled).into()),
            border: border::rounded(BUTTON_RADIUS),
            shadow: Shadow::default(),
            ..button::Style::default()
        })
        .into()
}

fn glyph_color(look: Look) -> Color {
    match look {
        Look::Neutral => NEUTRAL,
        Look::Danger => DANGER,
        Look::Solid => Color::WHITE,
        Look::Success => SUCCESS,
    }
}

fn background(look: Look, status: button::Status) -> Color {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    match (look, hovered) {
        (Look::Neutral, false) => NEUTRAL_BG,
        (Look::Neutral, true) => NEUTRAL_BG_HOVER,
        (Look::Danger, false) => DANGER_BG,
        (Look::Danger, true) => DANGER_BG_HOVER,
        (Look::Solid, false) => DANGER_SOLID,
        (Look::Solid, true) => DANGER,
        (Look::Success, false) => SUCCESS_BG,
        (Look::Success, true) => SUCCESS_BG_HOVER,
    }
}

/// A disabled button is drawn at 45 % opacity.
fn dim(color: Color, enabled: bool) -> Color {
    if enabled {
        color
    } else {
        Color {
            a: color.a * DISABLED_ALPHA,
            ..color
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_buttons_are_dimmed() {
        assert!((dim(NEUTRAL, false).a - 0.9 * DISABLED_ALPHA).abs() < 1e-6);
        assert_eq!(dim(DANGER, true), DANGER);
        assert_eq!(
            background(Look::Solid, button::Status::Active),
            DANGER_SOLID
        );
        assert_eq!(
            background(Look::Danger, button::Status::Hovered),
            DANGER_BG_HOVER
        );
        assert_eq!(glyph_color(Look::Success), SUCCESS);
        assert_eq!(
            background(Look::Success, button::Status::Hovered),
            SUCCESS_BG_HOVER
        );
    }
}
