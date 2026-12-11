//! The camera's controls and its menu (Camera spec §10.1, inventory rows 1–8;
//! `fork:fluxer_app/src/features/voice/components/{VoiceControlBar.tsx:311-342,510-530,813-855,VoiceSettingsMenus.tsx:503-620}`,
//! `voice_connection_status/LocalParticipantControls.tsx:93-133`).
//!
//! The camera buttons of the control bar and of the voice panel send [`Message::OpenPreview`]
//! with the camera off (a click always opens "Camera preview", spec §19 Q3) and
//! [`Message::TurnOff`] with it on; a disabled button sends nothing. The control bar's caret
//! (always enabled, as the original's) and a right-click on an enabled button open the
//! camera menu:
//!
//! ```text
//! Camera ▸            Default (radio) · each camera by name (radio)
//!   <camera in use>
//! Mirror camera  [x]
//! ─────────────
//! Preview camera
//! ─────────────
//! Video settings
//! ```
//!
//! "Default" is the system's camera; its hint names the first camera listed, as the
//! original's synthetic `default` entry (`VoiceDeviceManager.ts`, row 13). A stored camera
//! that is not listed is shown as "Default", which is what is used, and the choice is kept
//! (spec §16 D6). Choosing a camera stores it, and the store restarts a running capture on
//! it. [`devices`] is the list the preview's device box shows too. The menu is view state
//! ([`State`]); what is picked in it is a [`UserAction`].

use flaxative_core::voice::camera::CameraNotice;
use flaxative_core::voice::{DeviceId, VoiceSettingChange};
use flaxative_core::{App, SettingsTab, UserAction};
use flaxative_i18n::{msg, t, tc};
use iced::Point;

use iced::Pixels;
use iced::widget::text;
use iced::widget::text::Wrapping;

use crate::Element;
use crate::screens::main::screenshare;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::icons::IconName;
use crate::widgets::context_menu::{self, Item, Menu};

/// `CAMERA_DESCRIPTOR`: the device submenu, and the preview's device box.
pub const CAMERA: &str = msg!("Camera");
/// `DEFAULT_3_DESCRIPTOR` (`device-option`): the system's camera.
pub const DEFAULT: &str = msg!(ctx: "device-option", "Default");
/// `MIRROR_CAMERA_DESCRIPTOR`.
pub const MIRROR_CAMERA: &str = msg!("Mirror camera");
/// `PREVIEW_CAMERA` (`VoiceSettingsMenus.tsx:604`).
pub const PREVIEW_CAMERA: &str = msg!("Preview camera");
/// `VIDEO_SETTINGS_DESCRIPTOR`.
pub const VIDEO_SETTINGS: &str = msg!("Video settings");
/// `VOICE_CAMERA_SETTINGS_DESCRIPTOR`: the caret's tooltip.
pub const CAMERA_SETTINGS: &str = msg!("Camera settings");

/// A radio row's label: the context menu's `.item` text (`0.8125rem`, `1.125rem` high).
const RADIO_LABEL_SIZE: f32 = 13.0;
/// The radio's leading camera (`.icon { width: 1rem }`) and its gap (`.labelContent { gap:
/// 0.5rem }`, `MenuItemRadio.module.css`).
const RADIO_ICON: f32 = 16.0;
const RADIO_ICON_GAP: f32 = 8.0;
const RADIO_LINE_HEIGHT: f32 = 18.0;

/// Where the camera menu was opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuOrigin {
    /// The control bar's caret, or a right-click on its camera button.
    ControlBar,
    /// A right-click on the voice panel's camera button.
    Panel,
}

/// View state of the camera controls.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// The camera menu, while it is open.
    pub menu: Option<MenuState>,
    /// The camera notice last shown as a toast ([`super::super::camera_preview::take_toast`]):
    /// a toast shows once per notice.
    pub(crate) toasted: Option<CameraNotice>,
}

/// The open camera menu.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuState {
    pub origin: MenuOrigin,
    /// Where it opened, in window coordinates.
    pub anchor: Point,
    /// The index of the open submenu among the menu's rows ("Camera" is 0).
    pub submenu: Option<usize>,
}

/// What the user did on a camera button or in the camera menu.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The button with the camera off, or "Preview camera": open "Camera preview".
    OpenPreview,
    /// The button with the camera on.
    TurnOff,
    /// The caret, or a right-click on the button.
    OpenMenu { origin: MenuOrigin, anchor: Point },
    /// A click outside the menu.
    CloseMenu,
    /// Open the submenu at this row index, or close it.
    Submenu(Option<usize>),
    /// A camera's radio.
    SelectDevice(DeviceId),
    /// "Mirror camera".
    SetMirror(bool),
    /// "Video settings": Settings → Voice & video.
    OpenSettings,
}

/// One camera to choose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceOption {
    pub id: DeviceId,
    pub label: String,
    /// It is the camera used now.
    pub selected: bool,
}

/// The cameras to choose from: "Default" first, then each listed camera by name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Devices {
    pub options: Vec<DeviceOption>,
    /// The camera used now, by name: the device submenu's hint.
    pub hint: String,
}

/// The cameras of the store, with the one in use selected (`resolveEffectiveDeviceId`).
#[must_use]
pub fn devices(app: &App) -> Devices {
    let listed = &app.machine.voice.camera_devices;
    let stored = &app.machine.voice.settings.video_device;
    let effective = if listed.iter().any(|device| device.id == *stored) {
        stored.clone()
    } else {
        DeviceId::system_default()
    };
    let name = |name: &str| {
        if name.trim().is_empty() {
            t(CAMERA).to_owned()
        } else {
            name.to_owned()
        }
    };
    let hint = if effective.is_system_default() {
        listed.first().map_or_else(
            || tc("device-option", DEFAULT).to_owned(),
            |first| name(&first.name),
        )
    } else {
        listed
            .iter()
            .find(|device| device.id == effective)
            .map_or_else(
                || tc("device-option", DEFAULT).to_owned(),
                |device| name(&device.name),
            )
    };
    let options = std::iter::once(DeviceOption {
        id: DeviceId::system_default(),
        label: tc("device-option", DEFAULT).to_owned(),
        selected: effective.is_system_default(),
    })
    .chain(
        listed
            .iter()
            .filter(|device| !device.id.is_system_default())
            .map(|device| DeviceOption {
                id: device.id.clone(),
                label: name(&device.name),
                selected: device.id == effective,
            }),
    )
    .collect();
    Devices { options, hint }
}

/// What the open camera menu shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuModel {
    pub devices: Devices,
    /// "Mirror camera" is on.
    pub mirror: bool,
}

impl MenuModel {
    /// Every row's text in order, the "Camera" submenu's radios right after it.
    #[must_use]
    pub fn labels(&self) -> Vec<String> {
        std::iter::once(t(CAMERA).to_owned())
            .chain(
                self.devices
                    .options
                    .iter()
                    .map(|option| option.label.clone()),
            )
            .chain([MIRROR_CAMERA, PREVIEW_CAMERA, VIDEO_SETTINGS].map(|label| t(label).to_owned()))
            .collect()
    }
}

/// The camera menu, `None` while it is closed.
#[must_use]
pub fn menu(app: &App, state: &State) -> Option<MenuModel> {
    state.menu.as_ref()?;
    Some(MenuModel {
        devices: devices(app),
        mirror: app.machine.voice.settings.video.mirror_camera,
    })
}

/// Applies `message` to the view state and says what the store has to be told. The rows
/// that do something close the menu; the radios and the checkbox leave it open, as the
/// original's.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    use flaxative_core::voice::camera::CameraAction;
    match message {
        Message::OpenPreview => {
            state.menu = None;
            vec![UserAction::Camera(CameraAction::OpenPreview)]
        }
        Message::TurnOff => {
            state.menu = None;
            vec![UserAction::Camera(CameraAction::TurnOff)]
        }
        Message::OpenMenu { origin, anchor } => {
            state.menu = Some(MenuState {
                origin,
                anchor,
                submenu: None,
            });
            Vec::new()
        }
        Message::CloseMenu => {
            state.menu = None;
            Vec::new()
        }
        Message::Submenu(index) => {
            if let Some(menu) = state.menu.as_mut() {
                menu.submenu = index;
            }
            Vec::new()
        }
        Message::SelectDevice(device) => {
            // The stored choice already: nothing to write (a missing camera's radio is
            // never the selected one, so "Default" still stores itself over it).
            if app.machine.voice.settings.video_device == device {
                return Vec::new();
            }
            vec![UserAction::Camera(CameraAction::SelectDevice(device))]
        }
        Message::SetMirror(on) => vec![UserAction::SetVoiceSetting(
            VoiceSettingChange::MirrorCamera(on),
        )],
        Message::OpenSettings => {
            state.menu = None;
            vec![UserAction::OpenSettings(Some(SettingsTab::VoiceVideo))]
        }
    }
}

/// `base` with the camera menu of `model` open over it, where `state` says; the messages go
/// through `wrap`.
pub fn view<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &MenuModel,
    state: &MenuState,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let radios = model
        .devices
        .options
        .iter()
        .map(|option| Item::Custom {
            // `MenuItemRadio icon={<CameraIcon />}`: the camera before the name
            // (`.labelContent { gap: 0.5rem }`, `.icon { 1rem }`; #998).
            content: screenshare::radio_row(
                iced::widget::row![
                    iced::widget::svg(crate::theme::icons::svg(IconName::Camera))
                        .width(RADIO_ICON)
                        .height(RADIO_ICON)
                        .style(|theme: &crate::theme::Theme, _| iced::widget::svg::Style {
                            color: Some(theme.colors().text_primary),
                        }),
                    text(option.label.clone())
                        .size(RADIO_LABEL_SIZE)
                        .line_height(Pixels(RADIO_LINE_HEIGHT))
                        .font(FONT_SANS_MEDIUM)
                        .wrapping(Wrapping::None),
                ]
                .spacing(RADIO_ICON_GAP)
                .align_y(iced::Center)
                .into(),
                option.selected,
                false,
                wrap(Message::SelectDevice(option.id.clone())),
            ),
            height: context_menu::ITEM_HEIGHT,
        })
        .collect();
    let items = vec![
        Item::HintedSubmenu {
            label: t(CAMERA).to_owned(),
            hint: model.devices.hint.clone(),
            items: radios,
        },
        Item::Toggle {
            label: t(MIRROR_CAMERA).to_owned(),
            checked: model.mirror,
            on_toggle: wrap(Message::SetMirror(!model.mirror)),
        },
        Item::Separator,
        Item::Action {
            label: t(PREVIEW_CAMERA).to_owned(),
            on_press: wrap(Message::OpenPreview),
            danger: false,
            hint: None,
            disabled: false,
            icon: Some(IconName::Eye),
        },
        Item::Separator,
        Item::Action {
            label: t(VIDEO_SETTINGS).to_owned(),
            on_press: wrap(Message::OpenSettings),
            danger: false,
            hint: None,
            disabled: false,
            icon: Some(IconName::Gear),
        },
    ];
    let on_submenu = wrap.clone();
    context_menu::view(
        base,
        Menu {
            items,
            anchor: state.anchor,
            open_submenu: state.submenu,
            on_submenu: Box::new(move |index| on_submenu(Message::Submenu(index))),
            on_close: wrap(Message::CloseMenu),
        },
    )
}
