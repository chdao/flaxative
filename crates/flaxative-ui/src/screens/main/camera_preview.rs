//! The "Camera preview" modal and the camera's notices (Camera spec §10.1, §11, inventory
//! rows 9, 11, 45–46; `fork:fluxer_app/src/features/voice/components/modals/{CameraPreviewModal.tsx,CameraPreviewModal.module.css}`,
//! `feat/permissions/system/components/MediaPermissionBlockedModal.tsx`).
//!
//! ```text
//! +-- Camera preview --------------------------- x -+
//! | Camera                                          |
//! | [ Default                                  v ]  |
//! | +---------------------------------------------+ |
//! | |        the picture (16:9, contain),          | |
//! | |   "Initializing camera..." or "Camera error"  | |
//! | +---------------------------------------------+ |
//! | Mirror camera (o)          [Cancel] [Turn on camera]
//! +-------------------------------------------------+
//! ```
//!
//! The modal shows while the store's preview is open (`CameraState::preview_open`): the
//! store opened the capture for it, and closes it when the modal goes. The picture is the
//! [`video`](crate::widgets::video) widget on `VideoKey::LocalCamera`, fitted whole and
//! mirrored as "Mirror camera" says (only on screen: what is sent is never mirrored);
//! "Initializing camera..." under the spinner covers it until the first frame, and an error
//! replaces it. The original's background row (blur and backgrounds) is left out (spec §15),
//! and so are the "Optimizing" / "Finalizing" statuses of its resolution fix (row 12).
//! "Turn on camera" publishes the running capture and closes the modal; it is not there
//! while the camera is on, nor when the settings' camera test opened the modal (`turn_on`
//! false), and is disabled, saying why, where the camera may not be turned on (the voice
//! panel's rules: no participant check). "Cancel", the X, Escape and the backdrop close it
//! and release the camera.
//!
//! The notices of spec §11 the store keeps in `CameraState::notice`: the permission modal
//! and "Something went wrong" are [`notice_modal`], dismissed with
//! `UserAction::DismissVoiceError`; the toasts ("in use" from the shortcut, the camera
//! disconnected, the camera limit) are shown once each by [`take_toast`].

use flaxative_core::voice::camera::limits::{CameraSurface, TURN_ON_CAMERA, camera_block};
use flaxative_core::voice::camera::own::{CAMERA_ERROR, preview_error_text};
use flaxative_core::voice::camera::{NoticeView, OwnCamera, OwnCapture};
use flaxative_core::voice::{DeviceId, VoiceSettingChange};
use flaxative_core::{App, UserAction};
use flaxative_video::{FrameBus, VideoKey};
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{Space, button, column, container, row, stack, svg, text, toggler};
use iced::{Center, Color, Fill, Length, Padding, Pixels, border};

use super::call::camera_menu::{self, CAMERA, Devices, MIRROR_CAMERA};
use super::modals::upload_errors::ErrorModal;
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{Theme, palette};
use crate::widgets::form::{self, Choice};
use crate::widgets::modal;
use crate::widgets::tooltip::tooltip_for;
use crate::widgets::video::{Fit, video};

/// `CAMERA_PREVIEW_DESCRIPTOR`: the modal's title.
pub const CAMERA_PREVIEW: &str = "Camera preview";
/// The status over the picture until the first frame.
pub const INITIALIZING: &str = "Initializing camera...";
/// `.overlayText { margin-top: 0.75rem }`: between the spinner and the status.
const SPINNER_GAP: f32 = 12.0;
/// The footer's secondary button.
pub const CANCEL: &str = "Cancel";

/// `.root.medium { width: 37.5rem }`.
const WIDTH: f32 = 600.0;
/// The modal's content padding (`.content { padding: 0 1rem 1rem }`).
const CONTENT_PADDING: f32 = 16.0;
/// `.content { gap: 1rem }`.
const GAP: f32 = 16.0;
/// `.videoContainer { aspect-ratio: 16 / 9; max-height: 24rem; border-radius: 0.5rem }`, in
/// the content's width.
const PICTURE_WIDTH: f32 = WIDTH - 2.0 * CONTENT_PADDING;
const PICTURE_HEIGHT: f32 = (PICTURE_WIDTH * 9.0 / 16.0).min(384.0);
const PICTURE_RADIUS: f32 = 8.0;
/// `.overlay`, `.errorOverlay { background-color: rgba(0, 0, 0, 0.7) }`.
const OVERLAY: Color = palette::scrim(0.7);
/// `.overlayTextMedium { font-weight: 500; font-size: 0.875rem }`.
const STATUS_SIZE: f32 = 14.0;
/// `.errorText { color: rgb(248 113 113) }`; `.errorDetail { font-size: 0.75rem; color: 75 % }`.
const ERROR: Color = palette::RED_400;
const ERROR_TITLE_SIZE: f32 = 14.0;
const ERROR_DETAIL_SIZE: f32 = 12.0;
/// The device box's label (`Combobox` `label`: `0.875rem`, medium).
const LABEL_SIZE: f32 = 14.0;
/// The `Button`'s 16 px left icon and its gap; its 36 px height and padding.
const BUTTON_ICON: f32 = 16.0;
const BUTTON_GAP: f32 = 8.0;
const BUTTON_HEIGHT: f32 = 36.0;

/// The compact `Switch`'s height; it is twice as wide.
const SWITCH: f32 = 20.0;

/// What the picture area shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picture {
    /// "Initializing camera..." until the capture's first frame.
    Initializing,
    /// The capture's picture, flipped left to right when `mirrored`.
    Video { mirrored: bool },
    /// "Camera error" with this line.
    Error(&'static str),
}

/// "Turn on camera".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnOnButton {
    pub enabled: bool,
    /// Why it is disabled (`None` while enabled).
    pub tooltip: Option<String>,
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewModel {
    /// The device box: "Default" and each camera, the one in use selected.
    pub devices: Devices,
    pub picture: Picture,
    /// The footer's "Mirror camera" switch.
    pub mirror: bool,
    /// `None` where the modal has no "Turn on camera".
    pub turn_on: Option<TurnOnButton>,
}

/// The modal while the store's preview is open; `turn_on` is whether it offers "Turn on
/// camera" (not from the settings' camera test).
#[must_use]
pub fn model(app: &App, turn_on: bool) -> Option<PreviewModel> {
    let camera = &app.voice.camera;
    if !camera.preview_open() {
        return None;
    }
    let mirror = app.machine.voice.settings.video.mirror_camera;
    let picture = match (&camera.own, camera.capture()) {
        (
            OwnCamera::Previewing {
                error: Some(failure),
            },
            _,
        ) => Picture::Error(preview_error_text(failure)),
        (_, OwnCapture::Open { .. }) => Picture::Video { mirrored: mirror },
        _ => Picture::Initializing,
    };
    let turn_on = (turn_on && !camera.is_on()).then(|| {
        let block = camera_block(app, CameraSurface::VoicePanel);
        TurnOnButton {
            enabled: block.is_none(),
            tooltip: block.map(|reason| reason.tooltip()),
        }
    });
    Some(PreviewModel {
        devices: camera_menu::devices(app),
        picture,
        mirror,
        turn_on,
    })
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A camera of the device box.
    SelectDevice(DeviceId),
    /// The "Mirror camera" switch.
    SetMirror(bool),
    /// "Cancel", the X, Escape or the backdrop.
    Cancel,
    /// "Turn on camera".
    TurnOn,
}

/// What the store has to hear of `message`.
#[must_use]
pub fn update(message: Message) -> Vec<UserAction> {
    use flaxative_core::voice::camera::CameraAction;
    match message {
        Message::SelectDevice(device) => {
            vec![UserAction::Camera(CameraAction::SelectDevice(device))]
        }
        Message::SetMirror(on) => vec![UserAction::SetVoiceSetting(
            VoiceSettingChange::MirrorCamera(on),
        )],
        Message::Cancel => vec![UserAction::Camera(CameraAction::ClosePreview)],
        // The camera keeps the preview's capture (spec §16 D1); the modal closes.
        Message::TurnOn => vec![
            UserAction::Camera(CameraAction::TurnOn),
            UserAction::Camera(CameraAction::ClosePreview),
        ],
    }
}

/// `base` with the modal of `model` over it, the picture read from `frames` (black without
/// them); the messages go through `wrap`. Also the settings' camera test (#991).
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &PreviewModel,
    frames: Option<&FrameBus>,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let choices: Vec<Choice<DeviceId>> = model
        .devices
        .options
        .iter()
        .map(|option| Choice::new(option.id.clone(), option.label.clone()))
        .collect();
    let selected = model
        .devices
        .options
        .iter()
        .find(|option| option.selected)
        .map_or_else(DeviceId::system_default, |option| option.id.clone());
    let on_pick = wrap.clone();
    let device_box = column![
        text(CAMERA)
            .size(LABEL_SIZE)
            .font(FONT_SANS_MEDIUM)
            .style(palette::text::secondary),
        form::dropdown(&choices, &selected, PICTURE_WIDTH, move |device| {
            on_pick(Message::SelectDevice(device))
        }),
    ]
    .spacing(8);

    let content = column![device_box, picture(model.picture, frames)].spacing(GAP);

    let mirror = model.mirror;
    let on_mirror = wrap.clone();
    let switch = row![
        text(MIRROR_CAMERA)
            .size(LABEL_SIZE)
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None),
        // Its own width: a toggler without a label takes the whole row.
        container(
            toggler(mirror)
                .size(SWITCH)
                .on_toggle(move |on| on_mirror(Message::SetMirror(on)))
        )
        .width(2.0 * SWITCH),
    ]
    .spacing(8)
    .align_y(Center);
    let mut footer: Vec<Element<'a, M>> = vec![
        container(switch).width(Fill).center_y(BUTTON_HEIGHT).into(),
        crate::widgets::button::secondary(CANCEL)
            .on_press(wrap(Message::Cancel))
            .into(),
    ];
    if let Some(turn_on) = &model.turn_on {
        footer.push(turn_on_button(turn_on, wrap(Message::TurnOn)));
    }
    let card = modal::card(
        CAMERA_PREVIEW,
        Some(wrap(Message::Cancel)),
        content.into(),
        footer,
        WIDTH,
    );
    modal::over(base, card, wrap(Message::Cancel))
}

/// `.videoContainer`: the picture on black, 16:9, with its status or error over it.
fn picture<'a, M: 'a>(picture: Picture, frames: Option<&FrameBus>) -> Element<'a, M> {
    let frame = |content: Element<'a, M>, background: Color| -> Element<'a, M> {
        container(content)
            .width(Fill)
            .height(PICTURE_HEIGHT)
            .center_x(Fill)
            .center_y(PICTURE_HEIGHT)
            .clip(true)
            .style(move |_theme: &Theme| container::Style {
                background: Some(background.into()),
                border: border::rounded(PICTURE_RADIUS),
                ..container::Style::default()
            })
            .into()
    };
    let black = frame(Space::new().into(), Color::BLACK);
    match (picture, frames) {
        (Picture::Video { .. }, None) => black,
        (Picture::Video { mirrored }, Some(frames)) => stack![
            black,
            frame(
                video(frames, VideoKey::LocalCamera, Fit::Contain)
                    .mirrored(mirrored)
                    .into(),
                Color::TRANSPARENT,
            ),
        ]
        .into(),
        (Picture::Initializing, _) => stack![
            black,
            // `<Spinner />` over the status (`.overlayText { margin-top: 0.75rem }`, #998).
            frame(
                column![
                    crate::screens::entity_settings::invite_list::spinner(),
                    text(INITIALIZING)
                        .size(STATUS_SIZE)
                        .font(FONT_SANS_MEDIUM)
                        .color(Color::WHITE),
                ]
                .spacing(SPINNER_GAP)
                .align_x(Center)
                .into(),
                OVERLAY,
            ),
        ]
        .into(),
        (Picture::Error(detail), _) => stack![
            black,
            frame(
                column![
                    text(CAMERA_ERROR)
                        .size(ERROR_TITLE_SIZE)
                        .font(FONT_SANS_MEDIUM)
                        .color(ERROR),
                    text(detail)
                        .size(ERROR_DETAIL_SIZE)
                        .color(ERROR.scale_alpha(0.75)),
                ]
                .align_x(Center)
                .into(),
                OVERLAY,
            ),
        ]
        .into(),
    }
}

/// "Turn on camera" with the camera icon (`Button` with `leftIcon`); disabled, it does
/// nothing and its tooltip says why.
fn turn_on_button<'a, M: Clone + 'a>(turn_on: &TurnOnButton, press: M) -> Element<'a, M> {
    let label = row![
        svg(icons::svg(IconName::Camera))
            .width(BUTTON_ICON)
            .height(BUTTON_ICON)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(palette::button::primary(theme, button::Status::Active).text_color),
            }),
        text(TURN_ON_CAMERA)
            .size(13)
            .line_height(Pixels(18.0))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None),
    ]
    .spacing(BUTTON_GAP)
    .align_y(Center);
    let face = button(container(label).center_y(Fill))
        .height(BUTTON_HEIGHT)
        .width(Length::Shrink)
        .padding(Padding {
            top: 0.0,
            right: 12.0,
            bottom: 0.0,
            left: 12.0,
        })
        .on_press_maybe(turn_on.enabled.then_some(press))
        .style(palette::button::primary);
    match &turn_on.tooltip {
        Some(reason) => tooltip_for(face, reason, Position::Top).into(),
        None => face.into(),
    }
}

/// The modal the store's camera notice asks for, if it is one (spec §11): "Camera
/// permission required", or "Something went wrong" — "Failed to enable camera.".
#[must_use]
pub fn notice_modal(app: &App) -> Option<ErrorModal> {
    match app.voice.camera.notice?.view() {
        NoticeView::Modal { title, body } => Some(ErrorModal {
            title: title.to_owned(),
            description: body,
        }),
        NoticeView::Toast(_) => None,
    }
}

/// The toast of the store's camera notice when it is one that was not shown yet (spec §11:
/// the camera in use from the shortcut, disconnected, the camera limit); `None` otherwise.
/// Remembers it in `state`, so each notice shows once.
pub fn take_toast(state: &mut camera_menu::State, app: &App) -> Option<String> {
    let notice = app.voice.camera.notice;
    if notice == state.toasted {
        return None;
    }
    state.toasted = notice;
    match notice?.view() {
        NoticeView::Toast(toast) => Some(toast),
        NoticeView::Modal { .. } => None,
    }
}
