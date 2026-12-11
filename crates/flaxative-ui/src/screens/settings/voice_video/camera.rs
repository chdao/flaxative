//! Settings → Voice & video, the camera group of the video section (Camera plan, Task 15;
//! spec §10.4): `fork:fluxer_app/src/features/user/components/modals/tabs/UserVideoTab.tsx:
//! 233-318` (dimensions from `UserVideoTab.module.css`), above the screen sharing group
//! ([`super::screenshare`]).
//!
//! - "Camera": the cameras the backend listed, "Default" first (the system's camera, which
//!   is the first one; `SettingsDeviceOptions.ts` `buildVideoDeviceOptions`), the others by
//!   name, "Camera" for one without a name. While the stored camera is not listed the
//!   dropdown shows what is used instead, "Default", and the store keeps the choice (spec
//!   §16 D6).
//! - "Mirror camera" and "Start camera test and configure effects": the button opens Camera
//!   14's "Camera preview" modal ([`camera_preview`], drawn by `settings::view_with_media`)
//!   over the settings without "Turn on camera" (`CameraPreviewModalStandalone
//!   showEnableCameraButton={false}`, #991); its capture ends when the modal closes (Cancel,
//!   Escape, the backdrop) or the page does ([`TestState`]).
//! - "Camera quality": 480p, 720p, and 1080p where the instance has premium or the user the
//!   entitlement, disabled without the entitlement (`VideoQualityEntitlement.ts`); the
//!   premium card and notes of the screen sharing group under it say why. A stored 1080p
//!   the account cannot send shows what is used, 720p.
//! - Without a camera, the "No camera found" notice ("Connect a camera and try again.") in
//!   place of the dropdown and the test button.
//!
//! The list is asked for each time the page opens (`CameraAction::ListDevices`, which opens
//! no camera; [`TestState::sync`]).

use flaxative_core::voice::camera::params::effective_resolution;
use flaxative_core::voice::camera::{CameraAction, CameraDeviceInfo};
use flaxative_core::voice::stream::entitlement;
use flaxative_core::voice::{CameraResolution, DeviceId, VoiceSettingChange};
use flaxative_core::{App, SettingsTab, UserAction};
use flaxative_i18n::{msg, t, tc};
use iced::widget::{Column, column, container, row, space, text, toggler};
use iced::{Border, Center, Fill, Padding, Pixels};

use super::control_row;
use super::devices::{DeviceOption, DevicePicker};
use crate::Element;
use crate::screens::main::camera_preview;
use crate::screens::settings::{BODY_LINE_HEIGHT, BODY_SIZE, Choice, dropdown};
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::{DARK, Theme};
use crate::widgets::button as buttons;

/// `CAMERA_DESCRIPTOR` (`CommonMessageDescriptors.ts:743`): the dropdown's label, and the
/// preview's device box.
pub const CAMERA_LABEL: &str = msg!("Camera");
/// The system's camera (`DEFAULT_3_DESCRIPTOR`, "Default" in the device-option context).
pub const DEFAULT_LABEL: &str = msg!(ctx: "device-option", "Default");
/// [`DEFAULT_LABEL`]'s context.
const DEVICE_OPTION: &str = "device-option";
/// A camera without a name (`CAMERA_DESCRIPTOR` as the fallback label).
pub const FALLBACK_NAME: &str = msg!("Camera");
/// `MIRROR_CAMERA_DESCRIPTOR`.
pub const MIRROR_LABEL: &str = msg!("Mirror camera");
/// The test button (`UserVideoTab.tsx:306`).
pub const TEST_LABEL: &str = msg!("Start camera test and configure effects");
/// `CAMERA_QUALITY_DESCRIPTOR` (`UserMessageDescriptors.ts:265`).
pub const QUALITY_LABEL: &str = msg!("Camera quality");
/// The notice without a camera (`UserVideoTab.tsx:241,256`).
pub const NO_CAMERA_TITLE: &str = msg!("No camera found");
pub const NO_CAMERA_DESCRIPTION: &str = msg!("Connect a camera and try again.");
/// `CAMERA_PREVIEW_DESCRIPTOR` (`CameraPreviewModal.tsx:70`): the test's modal is Camera
/// 14's (#991).
pub const PREVIEW_TITLE: &str = camera_preview::CAMERA_PREVIEW;
/// The preview's status until the first frame (`CameraPreviewModal.tsx:689`).
pub const INITIALIZING: &str = camera_preview::INITIALIZING;
/// The preview's close button (`CameraPreviewModal.tsx:825`).
pub const CANCEL: &str = camera_preview::CANCEL;

/// `controlWidth="wide"` and `"small"` of `CompactComboboxRow`.
const WIDE: f32 = 280.0;
const SMALL: f32 = 160.0;
/// `.deviceNoticeDescription { font-size: 0.8125rem }`.
const NOTICE_DESCRIPTION_SIZE: f32 = 13.0;

/// What the user did in the camera group or the camera test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    /// A camera of the dropdown (the system default for "Default").
    Device(DeviceId),
    /// "Mirror camera".
    Mirror(bool),
    /// A quality of "Camera quality".
    Quality(CameraResolution),
    /// "Start camera test and configure effects".
    StartTest,
    /// The camera test closes: Cancel, Escape, the backdrop.
    CloseTest,
    /// The camera test's "Change background": the gallery opens over it.
    ChangeBackground,
    /// The camera test's "Blur strength" slider, or its reset.
    BlurStrength(u8),
}

/// What the camera group shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CameraModel {
    /// The "Camera" dropdown; `None` without a camera, where the "No camera found" notice
    /// takes its place and the test button's.
    pub devices: Option<DevicePicker>,
    /// "Mirror camera".
    pub mirror: bool,
    /// "Camera quality", smallest first.
    pub qualities: Vec<Choice<CameraResolution>>,
    /// The quality the camera runs at.
    pub quality: CameraResolution,
}

/// The "Camera" dropdown of the listed `devices`, with `stored` the user's choice: "Default"
/// first, then by name; the choice, or "Default" while it is not listed.
#[must_use]
pub fn device_picker(devices: &[CameraDeviceInfo], stored: &DeviceId) -> DevicePicker {
    let mut options: Vec<DeviceOption> = devices
        .iter()
        .filter(|device| !device.id.is_system_default())
        .map(|device| DeviceOption {
            id: device.id.clone(),
            label: if device.name.trim().is_empty() {
                t(FALLBACK_NAME).to_owned()
            } else {
                device.name.clone()
            },
        })
        .collect();
    options.sort_by(|a, b| {
        a.label
            .to_lowercase()
            .cmp(&b.label.to_lowercase())
            .then_with(|| a.label.cmp(&b.label))
    });
    options.insert(
        0,
        DeviceOption {
            id: DeviceId::system_default(),
            label: tc(DEVICE_OPTION, DEFAULT_LABEL).to_owned(),
        },
    );
    let selected = if options.iter().any(|option| option.id == *stored) {
        stored.clone()
    } else {
        DeviceId::system_default()
    };
    DevicePicker { options, selected }
}

/// Computes the camera group from the store.
#[must_use]
pub fn model(app: &App) -> CameraModel {
    let video = &app.machine.voice.settings.video;
    let devices = &app.machine.voice.camera_devices;
    let quality = entitlement(app);
    let mut qualities = vec![
        Choice::new(CameraResolution::Low, "480p"),
        Choice::new(CameraResolution::Medium, "720p"),
    ];
    if quality.higher_quality || quality.premium_exists {
        qualities
            .push(Choice::new(CameraResolution::High, "1080p").disabled(!quality.higher_quality));
    }
    CameraModel {
        devices: (!devices.is_empty())
            .then(|| device_picker(devices, &app.machine.voice.settings.video_device)),
        mirror: video.mirror_camera,
        qualities,
        quality: effective_resolution(video.camera_resolution, quality),
    }
}

/// The store's actions for `message`: none when it changes nothing or is not allowed.
#[must_use]
pub fn update(message: Message, app: &App) -> Vec<UserAction> {
    let page = model(app);
    match message {
        Message::Device(device) => {
            let Some(picker) = &page.devices else {
                return Vec::new();
            };
            if app.machine.voice.settings.video_device == device
                || !picker.options.iter().any(|option| option.id == device)
            {
                return Vec::new();
            }
            vec![UserAction::Camera(CameraAction::SelectDevice(device))]
        }
        Message::Mirror(on) => {
            if app.machine.voice.settings.video.mirror_camera == on {
                return Vec::new();
            }
            vec![UserAction::SetVoiceSetting(
                VoiceSettingChange::MirrorCamera(on),
            )]
        }
        Message::Quality(resolution) => {
            let allowed = page
                .qualities
                .iter()
                .any(|choice| choice.value == resolution && !choice.disabled);
            if !allowed || page.quality == resolution {
                return Vec::new();
            }
            vec![UserAction::SetVoiceSetting(
                VoiceSettingChange::CameraResolution(resolution),
            )]
        }
        // The button is not there without a camera.
        Message::StartTest if page.devices.is_none() => Vec::new(),
        Message::StartTest => vec![UserAction::Camera(CameraAction::OpenPreview)],
        Message::CloseTest if !app.voice.camera.preview_open() => Vec::new(),
        Message::CloseTest => vec![UserAction::Camera(CameraAction::ClosePreview)],
        Message::ChangeBackground => {
            camera_preview::update(camera_preview::Message::ChangeBackground)
        }
        Message::BlurStrength(strength) => {
            camera_preview::update(camera_preview::Message::BlurStrength(strength))
        }
    }
}

/// Draws the group: the notice without a camera, then (`.controlGroup`, a line under it)
/// the dropdown, the mirror switch beside the test button, the quality.
pub fn view<'a>(model: &CameraModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    // `.controlGroup { gap: 0.375rem }`
    let mut group = Column::new().spacing(6.0);
    if let Some(picker) = &model.devices {
        group = group.push(control_row(t(CAMERA_LABEL), None, device_dropdown(picker)));
    }
    // `.cameraControlGroup { min-height: 2.75rem; padding: 0.25rem 0; gap: 1rem }`
    let mut controls = row![mirror_switch(model.mirror)]
        .spacing(spacing.s4)
        .align_y(Center);
    if model.devices.is_some() {
        controls = controls.push(space().width(Fill)).push(test_button());
    }
    group = group.push(
        container(controls)
            .padding(Padding {
                top: 4.0,
                bottom: 4.0,
                ..Padding::ZERO
            })
            .height(44.0)
            .center_y(44.0),
    );
    group = group.push(control_row(
        t(QUALITY_LABEL),
        None,
        dropdown(&model.qualities, &model.quality, SMALL, Message::Quality),
    ));
    let mut content = Column::new().spacing(spacing.s3);
    if model.devices.is_none() {
        content = content.push(no_camera_notice());
    }
    content
        .push(
            // `.controlGroup { padding-bottom: 0.75rem; border-bottom }`
            container(group).padding(Padding {
                bottom: spacing.s3,
                ..Padding::ZERO
            }),
        )
        .push(crate::screens::settings::border())
        .into()
}

/// "Start camera test and configure effects": a primary `Button` as wide as its label
/// (`fitContent`), with the `widgets::button` metrics (13 px semibold, 7 × 12 px padding,
/// 36 px high).
fn test_button<'a>() -> Element<'a, Message> {
    iced::widget::button(
        text(t(TEST_LABEL))
            .size(13.0)
            .line_height(Pixels(18.0))
            .font(FONT_SANS_SEMIBOLD)
            .align_y(Center),
    )
    .height(buttons::HEIGHT)
    .padding(Padding {
        top: 7.0,
        right: 12.0,
        bottom: 7.0,
        left: 12.0,
    })
    .style(crate::theme::palette::button::primary)
    .on_press(Message::StartTest)
    .into()
}

/// The form `Switch`: "Mirror camera" and the switch after it.
fn mirror_switch<'a>(on: bool) -> Element<'a, Message> {
    row![
        text(t(MIRROR_LABEL))
            .size(BODY_SIZE)
            .line_height(Pixels(BODY_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM),
        toggler(on).size(20).on_toggle(Message::Mirror),
    ]
    .spacing(DARK.spacing.s3)
    .align_y(Center)
    .into()
}

fn device_dropdown<'a>(picker: &DevicePicker) -> Element<'a, Message> {
    iced::widget::pick_list(
        picker.options.clone(),
        picker.selected_option().cloned(),
        |option: DeviceOption| Message::Device(option.id),
    )
    .text_size(BODY_SIZE)
    .width(WIDE)
    .into()
}

/// `.deviceNotice`: "No camera found" over "Connect a camera and try again." in a
/// `--panel-control-bg` card.
fn no_camera_notice<'a>() -> Element<'a, Message> {
    let spacing = DARK.spacing;
    container(
        column![
            text(t(NO_CAMERA_TITLE))
                .size(BODY_SIZE)
                .line_height(Pixels(BODY_LINE_HEIGHT))
                .font(FONT_SANS_SEMIBOLD),
            text(t(NO_CAMERA_DESCRIPTION))
                .size(NOTICE_DESCRIPTION_SIZE)
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_primary_muted),
                }),
        ]
        .spacing(spacing.s1),
    )
    .padding(spacing.s3)
    .width(Fill)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.panel_control_bg.into()),
            border: Border {
                color: colors.panel_control_border,
                width: 1.0,
                // `--radius-lg`
                radius: 8.0.into(),
            },
            text_color: Some(colors.text_primary),
            ..container::Style::default()
        }
    })
    .into()
}

// --- The camera test ----------------------------------------------------------------------

/// What the settings screen keeps about the camera: whether the page asked for the camera
/// list since it opened, and whether its camera test runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TestState {
    /// `CameraAction::ListDevices` was sent since the page opened.
    listed: bool,
    /// The test button was pressed and the preview it opened has not closed.
    testing: bool,
    /// The store showed the test's preview open.
    seen_open: bool,
}

impl TestState {
    /// The test button was pressed.
    pub fn started(&mut self) {
        self.testing = true;
        self.seen_open = false;
    }

    /// Whether the settings' camera test runs.
    #[must_use]
    pub const fn testing(&self) -> bool {
        self.testing
    }

    /// Takes in a new snapshot: the camera list is asked for once each time the page opens;
    /// the test's preview is closed when the page is left, however it was left (the
    /// settings' close button, Escape, a shortcut, another tab).
    pub fn sync(&mut self, app: &App) -> Vec<UserAction> {
        let on_page = app.ui.settings == Some(SettingsTab::VoiceVideo);
        let preview = app.voice.camera.preview_open();
        let mut actions = Vec::new();
        if !on_page {
            self.listed = false;
        } else if !self.listed {
            self.listed = true;
            actions.push(UserAction::Camera(CameraAction::ListDevices));
        }
        if self.testing {
            if preview {
                self.seen_open = true;
            }
            if !on_page {
                if preview {
                    actions.push(UserAction::Camera(CameraAction::ClosePreview));
                }
                self.testing = false;
                self.seen_open = false;
            } else if self.seen_open && !preview {
                // Closed by the store (the window hidden, the session locked).
                self.testing = false;
                self.seen_open = false;
            }
        }
        actions
    }
}

/// What a message of Camera 14's "Camera preview" modal, drawn for the camera test
/// (`camera_preview::model(app, false)`, #991), is on this page: the device box's camera,
/// "Mirror camera", the Background row ("Change background", "Blur strength"), and Cancel
/// (the X, Escape, the backdrop). The test's modal has no "Turn on camera"; were one pressed,
/// the test closes.
#[must_use]
pub fn from_preview(message: camera_preview::Message) -> Message {
    use camera_preview::Message as Preview;
    match message {
        Preview::SelectDevice(device) => Message::Device(device),
        Preview::SetMirror(on) => Message::Mirror(on),
        Preview::Cancel | Preview::TurnOn => Message::CloseTest,
        Preview::ChangeBackground => Message::ChangeBackground,
        Preview::BlurStrength(strength) => Message::BlurStrength(strength),
    }
}
