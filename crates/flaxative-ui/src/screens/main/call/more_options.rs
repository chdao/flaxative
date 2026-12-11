//! The call's "More options" menu, from the control bar's button
//! (`fork:fluxer_app/src/features/voice/components/VoiceSettingsMenus.tsx:717-819`,
//! `VoiceMoreOptionsMenu`).
//!
//! "Grid view" (#935): on, the call view keeps the grid while streams are watched or a
//! participant is pinned, every watched stream a tile as large as the others; off, a pinned
//! stream or participant is drawn large over the others (the focus layout). The choice is
//! stored (`VideoSettings::call_layout`). "Show my own camera" (Camera spec §10.3, row 41;
//! on by default, `VideoSettings::show_my_own_camera`): off, the own camera tile shows
//! "Camera hidden"; turning it off asks first with "Hide your own camera?"
//! ([`hide_own_camera`]) unless "Don't ask me again" was ticked. "Show non-video
//! participants" (on by default, `VideoSettings::show_non_video_participants`): off, the
//! grid leaves out the tiles of participants without a live camera, so in Grid view the
//! streams alone share the area ([`super::grid::shown`]). A DM call's menu has the two
//! camera rows only (no "Grid view"; the original's region submenu is left out). The
//! original's other rows, "Prioritize speakers" (stored, the grid does not reorder yet,
//! #142) and voice-engine debugging, are left out.

use flaxative_core::voice::VoiceSettingChange;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use iced::Point;

use super::{Message, State};
use crate::Element;
use crate::screens::main::modals::hide_own_camera;
use crate::widgets::context_menu::{self, Item, Menu};

/// The checkbox row (`<Trans>Grid view</Trans>`).
pub const GRID_VIEW: &str = msg!("Grid view");

/// The checkbox row (`<Trans>Show my own camera</Trans>`).
pub const SHOW_MY_OWN_CAMERA: &str = msg!("Show my own camera");

/// The checkbox row (`<Trans>Show non-video participants</Trans>`).
pub const SHOW_NON_VIDEO: &str = msg!("Show non-video participants");

/// What the menu shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MoreOptions {
    /// A DM call: no "Grid view" (`!isDmVoiceCall`).
    pub dm: bool,
    /// "Grid view" checked.
    pub grid: bool,
    /// "Show my own camera" checked.
    pub own_camera: bool,
    /// "Show non-video participants" checked.
    pub non_video: bool,
}

impl MoreOptions {
    /// The rows' labels, in order.
    #[must_use]
    pub fn labels(&self) -> Vec<&'static str> {
        let mut labels = Vec::with_capacity(3);
        if !self.dm {
            labels.push(t(GRID_VIEW));
        }
        labels.extend([t(SHOW_MY_OWN_CAMERA), t(SHOW_NON_VIDEO)]);
        labels
    }
}

/// The menu for the call the user is in: a DM call when its channel has no guild.
#[must_use]
pub fn model(app: &App) -> MoreOptions {
    let video = &app.machine.voice.settings.video;
    MoreOptions {
        dm: app
            .voice
            .connection
            .target()
            .is_some_and(|target| target.guild_id.is_none()),
        grid: video.call_layout == flaxative_core::voice::CallLayout::Grid,
        own_camera: video.show_my_own_camera,
        non_video: video.show_non_video_participants,
    }
}

/// Applies a message of the menu's camera row and of the "Hide your own camera?" modal to
/// the call view's state, and says what the store has to hear: "Show my own camera" off
/// opens the modal unless it is to be skipped; on is stored at once. The menu closes.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    match message {
        Message::SetShowOwnCamera(true) => {
            state.more_options = None;
            vec![UserAction::SetVoiceSetting(
                VoiceSettingChange::ShowMyOwnCamera(true),
            )]
        }
        Message::SetShowOwnCamera(false) => {
            state.more_options = None;
            if app
                .machine
                .voice
                .settings
                .video
                .skip_hide_own_camera_confirm
            {
                vec![UserAction::SetVoiceSetting(
                    VoiceSettingChange::ShowMyOwnCamera(false),
                )]
            } else {
                state.hide_own_camera = Some(hide_own_camera::State::default());
                Vec::new()
            }
        }
        Message::HideOwnCamera(message) => {
            hide_own_camera::update(&mut state.hide_own_camera, message)
        }
        _ => Vec::new(),
    }
}

/// `screen` with the menu of `menu` open at `anchor`.
pub fn over<'a, M: Clone + 'a>(
    screen: Element<'a, M>,
    anchor: Point,
    menu: &MoreOptions,
    map: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let mut items = Vec::with_capacity(3);
    if !menu.dm {
        items.push(Item::Toggle {
            label: t(GRID_VIEW).to_owned(),
            checked: menu.grid,
            on_toggle: map(Message::SetGridView(!menu.grid)),
        });
    }
    items.push(Item::Toggle {
        label: t(SHOW_MY_OWN_CAMERA).to_owned(),
        checked: menu.own_camera,
        on_toggle: map(Message::SetShowOwnCamera(!menu.own_camera)),
    });
    items.push(Item::Toggle {
        label: t(SHOW_NON_VIDEO).to_owned(),
        checked: menu.non_video,
        on_toggle: map(Message::SetShowNonVideo(!menu.non_video)),
    });
    context_menu::view(
        screen,
        Menu {
            items,
            anchor,
            open_submenu: None,
            on_submenu: Box::new({
                let map = map.clone();
                move |_| map(Message::CloseMoreOptions)
            }),
            on_close: map(Message::CloseMoreOptions),
        },
    )
}

/// `screen` with the "Hide your own camera?" modal of the call view's `state` over it,
/// while it is open.
pub fn modal_over<'a, M: Clone + 'a>(
    screen: Element<'a, M>,
    state: &State,
    map: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    match &state.hide_own_camera {
        Some(modal) => hide_own_camera::over(screen, modal, move |message| {
            map(Message::HideOwnCamera(message))
        }),
        None => crate::widgets::covered::alone(screen),
    }
}
