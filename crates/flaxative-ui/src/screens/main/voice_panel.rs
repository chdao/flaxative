//! The voice connection panel above the user area
//! (`fork:fluxer_app/src/features/voice/components/voice_connection_status/VoiceConnectionStatusInner.tsx`,
//! `VoiceConnectionStatus.module.css` and `SignalStrengthIcon.{tsx,module.css}`).
//!
//! While the client is in voice, or on its way there, the panel says how the connection is
//! ("Connecting...", "In voice chat"), shows the ping as a signal-strength icon whose tooltip
//! is "Ping: {n}ms", names the channel and offers the disconnect button. A failed attempt
//! shows "Connection failed" with "Try again" and "Dismiss" instead, and under it what the
//! user can do about it when there is something (a channel that requires end-to-end
//! encryption names the setting). Clicking the status line opens the connection details
//! ([`voice_details`](super::voice_details)); clicking the channel line ("Jump to …", the
//! original's `channelSourceLink`) opens the call's channel ([`Message::JumpToCall`], #1243).
//!
//! Under it, the media section (`LocalParticipantControls.tsx`, `.mediaSection`: a grid of
//! equal columns 4 px apart) has first the camera button (Camera spec §10.1, row 6): with
//! the camera off it opens "Camera preview", on (in `--status-online`) it turns it off, and
//! a right-click on the enabled button opens the [`camera_menu`](super::call::camera_menu);
//! unlike the control bar's, it has no participant check, and while connecting it says
//! "Waiting for connection...". Then the screen share button, which opens the picker, or while
//! sharing (in `--status-online`) the active-share menu of [`screenshare`](super::screenshare),
//! and, in a guild's voice channel once connected, the soundboard button, which opens the
//! [`soundboard`](super::soundboard) popout above it (`top-start`).
//!
//! While quick share offers it (Game activity spec §10), "Stream <game>" is a button of the
//! panel's whole width under the media section, so under the share button, which keeps its
//! place and look: the controller icon and the name, cut with an ellipsis where the panel
//! ends ([`stream_game_text`]); without an in-app picker its tooltip says that the system's
//! dialog opens. It emits [`Message::StreamGame`] (`UserAction::QuickShareGame`).
//!
//! With several accounts (multi-instance spec §8, plan Task 30) the panel shows whichever
//! account is in front. When the call is another account's, [`elsewhere`] gives that
//! account's panel with the owner's group label ([`CallOwner`]) under the channel line,
//! and the channel line is a button that brings the owner to the front
//! ([`Message::GoToCall`]). Its disconnect, "Try again" and "Dismiss" act on the owner
//! without bringing it forward; anything else on it (the details, the media buttons) brings
//! the owner forward and is done there ([`routed`]); the soundboard button's popout opens
//! once the owner is shown, anchored where the button was (the owner's own panel, without
//! the label, keeps its media buttons where they were: the panel grows upwards).
//!
//! [`model`] is the testable half; [`view`] draws it.

use std::fmt::Write as _;
use std::time::Duration;

use flaxative_core::voice::VoiceConnection;
use flaxative_core::voice::camera::limits::{CameraSurface, camera_button_on};
use flaxative_core::voice::camera::{CameraButton, CameraButtonState};
use flaxative_core::{AccountKey, App, ClientSnapshot, UserAction};
use flaxative_i18n::{msg, t, tc, tf};
use iced::widget::text::Wrapping;
use iced::widget::tooltip::Position;
use iced::widget::{Column, Row, button, container, hover, responsive, row, svg, text};
use iced::{Center, Color, Fill, Padding, Pixels, Rectangle, border};

use super::call::SOUNDBOARD;
use super::call::camera_menu;
use super::model::channel_name;
use super::screenshare::{self, MenuOrigin, QuickShareButton, ShareButton};
use super::status_popout;
use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::widgets::popout;
use crate::widgets::tooltip::tooltip_for;

/// The status line while joining, and while a dropped room is being restored.
pub const CONNECTING: &str = msg!(ctx: "voice-connection-status", "Connecting...");
/// The status line in a room (`VOICE_IN_CHAT_DESCRIPTOR`).
pub const CONNECTED: &str = msg!("In voice chat");
/// The status line after the last attempt failed.
pub const CONNECTION_FAILED: &str = msg!(ctx: "voice-connection-status", "Connection failed");
pub const TRY_AGAIN: &str = msg!(ctx: "voice-connection-status", "Try again");
pub const DISMISS: &str = msg!(ctx: "voice-connection-status", "Dismiss");
/// The disconnect button's tooltip (`VOICE_DISCONNECT_DESCRIPTOR`).
pub const DISCONNECT: &str = msg!("Disconnect");
/// The signal icon's tooltip before the first round trip was measured.
pub const MEASURING_LATENCY: &str = msg!("Measuring latency...");

/// How many of the last round trips the signal icon compares the current one with
/// (`LATENCY_SIGNAL_BASELINE_SAMPLE_COUNT`, and the `slice(-30)` of the history it is given).
pub const SIGNAL_BASELINE_SAMPLES: usize = 30;
/// How far above the baseline a round trip may be, in ms, for 4, 3 and 2 arcs
/// (`DEFAULT_LATENCY_SIGNAL_DEVIATION_THRESHOLDS`).
pub const SIGNAL_THRESHOLDS_MS: [u32; 3] = [70, 160, 300];

/// `--voice-connection-padding-y: var(--spacing-2)`,
/// `--voice-connection-padding-x: var(--footer-box-inner-inset)` (0.5rem).
const PADDING: Padding = Padding {
    top: 8.0,
    right: 8.0,
    bottom: 8.0,
    left: 8.0,
};
/// `.voiceConnectionContainer { gap: var(--spacing-3) }`.
const SECTION_GAP: f32 = 12.0;
/// `.statusRow`, `.controls { gap: var(--spacing-2) }`.
const ROW_GAP: f32 = 8.0;
/// `.statusButton { font-size: 0.875rem; line-height: 1.125rem }`.
const STATUS_SIZE: f32 = 14.0;
const STATUS_LINE_HEIGHT: f32 = 18.0;
/// `.signalIcon { height: 1.5rem; width: 1.5rem }` around a 16 px icon.
const SIGNAL_BOX: f32 = 24.0;
const SIGNAL_SIZE: f32 = 16.0;
/// `.controlButton { height: 2rem; width: 2rem }` with a 1.25rem `.icon`.
const CONTROL_BUTTON: f32 = 32.0;
const CONTROL_GLYPH: f32 = 20.0;
/// `.channelSourceLink { font-size: 0.75rem; line-height: 1rem }`.
const SOURCE_SIZE: f32 = 12.0;
const SOURCE_LINE_HEIGHT: f32 = 16.0;
/// The owner's group label under the channel line of a call on another account
/// (multi-instance spec §8): the rail's group label caption, 11 px (`guild_rail`).
const OWNER_LABEL_SIZE: f32 = 11.0;
const OWNER_LABEL_LINE: f32 = 14.0;
/// `.mediaButton { height: 2rem; width: 100%; border: 0.0625rem; border-radius:
/// var(--radius-md) }` with a 1.25rem `.mediaIcon`.
const MEDIA_BUTTON_HEIGHT: f32 = 32.0;
const MEDIA_ICON: f32 = 20.0;
/// `.mediaButton:disabled { opacity: 0.5 }`.
const MEDIA_DISABLED_ALPHA: f32 = 0.5;
/// `.mediaSection { gap: var(--spacing-1) }`.
const MEDIA_GAP: f32 = 4.0;
/// "Stream <game>": the media buttons' height, its label in the size of the menus' rows
/// (0.8125rem), the controller icon 1.125rem, 0.5rem from the label.
const STREAM_LABEL_SIZE: f32 = 13.0;
const STREAM_LABEL_LINE_HEIGHT: f32 = 18.0;
const STREAM_ICON: f32 = 18.0;
const STREAM_GAP: f32 = 8.0;
const STREAM_PADDING: f32 = 8.0;

/// What the user did on the panel or in its details popout.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The disconnect button.
    Disconnect,
    /// "Try again" (the button, or the "Connection failed" line).
    Retry,
    /// "Dismiss".
    Dismiss,
    /// The status line: open the connection details, or close them again.
    ToggleDetails,
    /// The endpoint of the details popout was clicked: copy it.
    CopyEndpoint(String),
    /// The screen share button (see [`screenshare`](super::screenshare)).
    ScreenShare(screenshare::Message),
    /// The camera button (see [`camera_menu`]).
    Camera(camera_menu::Message),
    /// The soundboard button, at these bounds (window coordinates): open the soundboard
    /// popout above it, or close it, as the control bar's button does.
    OpenSoundboard(Rectangle),
    /// "Stream <game>" (Game activity spec §10).
    StreamGame,
    /// The channel line of a call on another account (multi-instance spec §8): bring that
    /// account to the front. Nothing more is done there.
    GoToCall,
    /// The channel line of this account's call ("Jump to …", `channelSourceLink`): open
    /// the call's channel, as "Go to current call" does (#1243).
    JumpToCall,
}

impl Message {
    /// The store's word for this message; `None` for what only the window acts on (the
    /// details popout and the clipboard) and for the screen share button, whose menu is
    /// view state ([`screenshare::update`]). The soundboard button says what the control
    /// bar's says (the main screen's update toggles the popout first).
    #[must_use]
    pub fn into_action(self) -> Option<UserAction> {
        match self {
            Self::Disconnect => Some(UserAction::LeaveVoice),
            Self::Retry => Some(UserAction::RetryVoice),
            Self::Dismiss => Some(UserAction::DismissVoiceError),
            Self::OpenSoundboard(_) => Some(UserAction::OpenSoundboard),
            Self::StreamGame => Some(UserAction::QuickShareGame),
            Self::JumpToCall => Some(UserAction::Navigate(flaxative_core::NavAction::CurrentCall)),
            Self::ToggleDetails
            | Self::GoToCall
            | Self::CopyEndpoint(_)
            | Self::ScreenShare(_)
            | Self::Camera(_) => None,
        }
    }
}

/// Where the connection is, as the panel tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelStatus {
    /// Waiting for the server, joining the room, or restoring a dropped one.
    Connecting,
    /// In the room.
    Connected,
    /// The last attempt failed.
    Failed,
}

impl PanelStatus {
    /// The status line, in the original's words.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Connecting => tc("voice-connection-status", CONNECTING),
            Self::Connected => t(CONNECTED),
            Self::Failed => tc("voice-connection-status", CONNECTION_FAILED),
        }
    }

    /// `.statusConnecting`, `.statusConnected`, `.statusDisconnected`.
    fn color(self, theme: &Theme) -> Color {
        let colors = theme.colors();
        match self {
            Self::Connecting => colors.status_idle,
            Self::Connected => colors.status_online,
            Self::Failed => colors.status_danger,
        }
    }
}

/// The colour of the filled arcs (`SignalStrengthIcon.module.css`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalTone {
    Green,
    Yellow,
    Orange,
    Red,
}

impl SignalTone {
    fn color(self) -> Color {
        let theme = crate::theme::view_theme();
        let colors = theme.colors();
        match self {
            Self::Green => colors.status_online,
            // `.yellow` and `.orange` are both `--status-idle`.
            Self::Yellow | Self::Orange => colors.status_idle,
            Self::Red => colors.status_danger,
        }
    }
}

/// The signal-strength icon (`getLatencySignalState`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalState {
    /// No round trip measured yet.
    Loading,
    /// `filled` of the four arcs in `tone`.
    Value { filled: u8, tone: SignalTone },
}

/// The signal icon and its tooltip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignalModel {
    pub state: SignalState,
    /// "Ping: {n}ms", or [`MEASURING_LATENCY`].
    pub tooltip: String,
}

/// The channel line: "Hangout / Forked", or the DM's name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelSource {
    pub channel: String,
    /// `None` for a DM call.
    pub guild: Option<String>,
}

/// What the panel shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoicePanelModel {
    pub status: PanelStatus,
    /// The channel the connection is in or heading for; `None` on a failed connection (the
    /// original shows only the status line and its buttons then) and for a channel the
    /// store does not know.
    pub channel: Option<ChannelSource>,
    /// Shown only while connected.
    pub signal: Option<SignalModel>,
    /// The disconnect button.
    pub can_disconnect: bool,
    /// "Try again".
    pub can_retry: bool,
    /// "Dismiss".
    pub can_dismiss: bool,
    /// Under a failed status line: why, when the user can do something about it
    /// ([`VoiceFailure::message`](flaxative_core::voice::VoiceFailure::message)).
    pub failure_message: Option<&'static str>,
    /// The camera button of the media section, first in it; `None` on a failed connection.
    pub camera: Option<CameraButton>,
    /// The screen share button of the media section; `None` on a failed connection.
    pub share: Option<ShareButton>,
    /// The soundboard button of the media section; shown only once connected to a guild's
    /// voice channel (`isConnected && guildId && channelId`).
    pub soundboard: Option<SoundboardButton>,
    /// "Stream <game>" under the media section, while quick share offers it (Game activity
    /// spec §10); never while a share of the user's is open, starting or live.
    pub stream_game: Option<QuickShareButton>,
    /// The account whose call this is, when it is not the account in front (multi-instance
    /// spec §8); `None` for the front account's own call and with one account.
    pub owner: Option<CallOwner>,
    /// "Muted while recording" under the connection line: a voice message records and holds
    /// this call muted (voice messages spec §6.1).
    pub muted_while_recording: bool,
}

/// "Muted while recording" (voice messages spec §6.1; the original never mutes, so it has
/// no such text).
pub const MUTED_WHILE_RECORDING: &str = msg!("Muted while recording");

/// The account a call shown on another account's screen belongs to (multi-instance spec
/// §8): its key, and its group label as the rail shows it ([`super::account_label`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallOwner {
    pub key: AccountKey,
    pub label: String,
}

/// The media section's soundboard button (`SoundboardPopoutTrigger` with `anchor="sidebar"`).
/// It has no disabled state: it is there or it is not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundboardButton {
    /// "Soundboard" (`VOICE_SOUNDBOARD_DESCRIPTOR`; the original adds the keybind, which
    /// waits on the keybind sub-project).
    pub tooltip: &'static str,
    /// The popout is open from this button (`aria-expanded`: drawn as hovered).
    pub open: bool,
}

impl VoicePanelModel {
    /// The model with the soundboard button drawn open or not (the popout's state is the
    /// view's, not the store's).
    #[must_use]
    pub fn with_soundboard_open(mut self, open: bool) -> Self {
        if let Some(button) = &mut self.soundboard {
            button.open = open;
        }
        self
    }
}

/// A round trip in whole milliseconds.
pub(super) fn millis(rtt: Duration) -> u32 {
    u32::try_from(rtt.as_millis()).unwrap_or(u32::MAX)
}

/// The signal icon for the current round trip `latency_ms`, compared with the median of the
/// last [`SIGNAL_BASELINE_SAMPLES`] of `history_ms` (the original's `getLatencySignalState`).
#[must_use]
pub fn signal_state(latency_ms: Option<u32>, history_ms: &[u32]) -> SignalState {
    let Some(latency) = latency_ms else {
        return SignalState::Loading;
    };
    let recent = &history_ms[history_ms.len().saturating_sub(SIGNAL_BASELINE_SAMPLES)..];
    let mut values: Vec<u32> = recent.iter().copied().filter(|ms| *ms > 0).collect();
    values.sort_unstable();
    let baseline = median(&values).unwrap_or(latency);
    let excess = latency.saturating_sub(baseline);
    let [good, ok, meh] = SIGNAL_THRESHOLDS_MS;
    let (filled, tone) = if excess < good {
        (4, SignalTone::Green)
    } else if excess < ok {
        (3, SignalTone::Yellow)
    } else if excess < meh {
        (2, SignalTone::Orange)
    } else {
        (1, SignalTone::Red)
    };
    SignalState::Value { filled, tone }
}

/// The median of sorted values, the mean of the middle two rounded half up.
fn median(sorted: &[u32]) -> Option<u32> {
    let middle = sorted.len() / 2;
    if sorted.is_empty() {
        None
    } else if sorted.len() % 2 == 1 {
        Some(sorted[middle])
    } else {
        let sum = u64::from(sorted[middle - 1]) + u64::from(sorted[middle]);
        u32::try_from(sum.div_ceil(2)).ok()
    }
}

/// The panel for `app`; `None` while the client is not in voice.
#[must_use]
pub fn model(app: &App) -> Option<VoicePanelModel> {
    let connection = &app.voice.connection;
    let status = match connection {
        VoiceConnection::Idle => return None,
        VoiceConnection::AwaitingServer { .. }
        | VoiceConnection::Connecting { .. }
        | VoiceConnection::Reconnecting { .. } => PanelStatus::Connecting,
        VoiceConnection::Connected { .. } => PanelStatus::Connected,
        VoiceConnection::Failed { .. } => PanelStatus::Failed,
    };
    let failed = status == PanelStatus::Failed;
    let channel = connection.target().filter(|_| !failed).and_then(|target| {
        let channel = app.channels.by_id.get(&target.channel_id)?;
        let guild = match target.guild_id {
            Some(guild) => Some(app.guilds.by_id.get(&guild)?.guild.name.clone()),
            None => None,
        };
        Some(ChannelSource {
            channel: channel_name(app, channel),
            guild,
        })
    });
    let signal = (status == PanelStatus::Connected).then(|| {
        let latency = app.voice.live.rtt().map(millis);
        let history: Vec<u32> = app.voice.live.rtt_history().map(millis).collect();
        SignalModel {
            state: signal_state(latency, &history),
            tooltip: latency.map_or_else(
                || t(MEASURING_LATENCY).to_owned(),
                |ms| tf!(msg!("Ping: {currentLatency}ms"), currentLatency = ms),
            ),
        }
    });
    Some(VoicePanelModel {
        status,
        channel,
        signal,
        can_disconnect: !failed,
        can_retry: failed,
        can_dismiss: failed,
        failure_message: match connection {
            VoiceConnection::Failed { reason, .. } => reason.message(),
            _ => None,
        },
        camera: (!failed).then(|| camera_button_on(app, CameraSurface::VoicePanel)),
        share: (!failed).then(|| screenshare::share_button(app, MenuOrigin::Panel)),
        soundboard: (app.session.soundboard.is_supported()
            && matches!(
                connection.target(),
                Some(target) if status == PanelStatus::Connected && target.guild_id.is_some()
            ))
        .then_some(SoundboardButton {
            tooltip: t(SOUNDBOARD),
            open: false,
        }),
        stream_game: screenshare::quick_share_button(app).filter(|_| !failed),
        owner: None,
        muted_while_recording: flaxative_core::selectors::voice_note::muted_while_recording(app),
    })
}

/// The panel of a call that is not the front account's (multi-instance spec §8, plan Task
/// 30): with several accounts, when the front account is not in voice, the panel of the
/// account that is (the call's owner first, else the first in rail order whose connection is
/// anywhere but idle), carrying the owner's group label. `None` when the front account has a
/// panel of its own (the sidebar draws that one, as with one account), with one account, and
/// when no account is in voice.
#[must_use]
pub fn elsewhere(snapshot: &ClientSnapshot) -> Option<VoicePanelModel> {
    if snapshot.accounts.len() < 2 {
        return None;
    }
    let front = snapshot.front;
    let front_app = snapshot.front_app();
    if front_app.is_some_and(|app| model(app).is_some()) {
        return None;
    }
    let owner = snapshot.machine.voice.owner;
    let candidates = owner
        .and_then(|owner| snapshot.accounts.iter().find(|(key, _)| *key == owner))
        .into_iter()
        .chain(snapshot.accounts.iter());
    candidates
        .filter(|(key, _)| Some(*key) != front)
        .find_map(|(key, app)| {
            let mut panel = model(app)?;
            panel.owner = Some(CallOwner {
                key: *key,
                label: super::account_label(snapshot, *key)?,
            });
            Some(panel)
        })
}

/// `message` of the panel `owner` is drawn for, as the main screen's: the shown account's
/// own panel says it as before; a call on another account sends its disconnect, "Try again"
/// and "Dismiss" to that account without bringing it forward
/// ([`super::Message::ForAccount`]), and the rest brings it to the front, where it is done
/// ([`super::Message::InAccount`]): the channel line, the details, the media buttons.
#[must_use]
pub fn routed(owner: Option<&CallOwner>, message: Message) -> super::Message {
    let Some(owner) = owner else {
        return super::Message::Voice(message);
    };
    let inner = Box::new(super::Message::Voice(message.clone()));
    match message {
        Message::Disconnect | Message::Retry | Message::Dismiss => {
            super::Message::ForAccount(owner.key, inner)
        }
        _ => super::Message::InAccount(owner.key, inner),
    }
}

/// "Stream <game>" as it fits in `room` px on the button's one line: whole, or cut and
/// ended with an ellipsis.
#[must_use]
pub fn stream_game_text(label: &str, room: f32) -> String {
    status_popout::ellipsize(label, room, STREAM_LABEL_SIZE)
}

/// Draws the panel.
pub fn view<'a>(model: &VoicePanelModel) -> Element<'a, Message> {
    view_with(model, None)
}

/// [`view`] with the emoji of the channel and community names drawn as images from
/// `images` (#655).
pub fn view_with<'a>(
    model: &VoicePanelModel,
    images: Option<&crate::widgets::emoji::EmojiImages<'_>>,
) -> Element<'a, Message> {
    let status = model.status;
    let status_line = button(
        text(status.text())
            .size(STATUS_SIZE)
            .line_height(Pixels(STATUS_LINE_HEIGHT))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None),
    )
    .width(Fill)
    .padding(0)
    // The failed line retries, as the original's; the others open the details.
    .on_press(if status == PanelStatus::Failed {
        Message::Retry
    } else {
        Message::ToggleDetails
    })
    .style(move |theme: &Theme, _status| button::Style {
        text_color: status.color(theme),
        ..button::Style::default()
    });

    let mut controls = row![].spacing(ROW_GAP).align_y(Center);
    if model.can_retry {
        controls = controls.push(control(
            IconName::ArrowClockwise,
            tc("voice-connection-status", TRY_AGAIN),
            Message::Retry,
        ));
    }
    if model.can_dismiss {
        controls = controls.push(control(
            IconName::X,
            tc("voice-connection-status", DISMISS),
            Message::Dismiss,
        ));
    }
    if model.can_disconnect {
        controls = controls.push(control(
            IconName::PhoneX,
            t(DISCONNECT),
            Message::Disconnect,
        ));
    }

    let status_row = row![]
        .push(model.signal.as_ref().map(signal))
        .push(status_line)
        .push(controls)
        .spacing(ROW_GAP)
        .align_y(Center);

    let content = Column::new()
        .push(status_row)
        .push(model.failure_message.map(failure_line))
        .push(
            model
                .channel
                .as_ref()
                .map(|source| channel_line(source, model.owner.as_ref(), images)),
        )
        .push(model.muted_while_recording.then(recording_line))
        .push(media_section(model))
        .push(model.stream_game.as_ref().map(stream_game_button))
        .spacing(SECTION_GAP);
    container(content).width(Fill).padding(PADDING).into()
}

/// `.mediaSection`: the media buttons side by side, equally wide, 4 px apart (`grid-auto-flow:
/// column; grid-auto-columns: 1fr`): the camera, the screen share, the soundboard. `None`
/// when there is no button (a failed connection).
fn media_section<'a>(model: &VoicePanelModel) -> Option<Element<'a, Message>> {
    let cells: Vec<Element<'a, Message>> = [
        model.camera.as_ref().map(camera_button),
        model.share.as_ref().map(share_button),
        model.soundboard.as_ref().map(soundboard_button),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!cells.is_empty()).then(|| Row::with_children(cells).spacing(MEDIA_GAP).into())
}

/// "Stream <game>": a media button of the panel's width with the controller icon and the
/// name, ellipsised; its tooltip, where there is one, says the system's dialog opens.
fn stream_game_button<'a>(stream: &QuickShareButton) -> Element<'a, Message> {
    let label = stream.label.clone();
    let look = |status: button::Status| MediaLook {
        enabled: true,
        active: false,
        hovered: matches!(status, button::Status::Hovered | button::Status::Pressed),
    };
    let glyph = svg(icons::svg(IconName::GameController))
        .width(STREAM_ICON)
        .height(STREAM_ICON)
        .style(move |theme: &Theme, status| svg::Style {
            color: Some(
                MediaLook {
                    enabled: true,
                    active: false,
                    hovered: matches!(status, svg::Status::Hovered),
                }
                .glyph(theme),
            ),
        });
    let text_line = responsive(move |bounds| {
        text(stream_game_text(&label, bounds.width))
            .size(STREAM_LABEL_SIZE)
            .line_height(Pixels(STREAM_LABEL_LINE_HEIGHT))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            })
            .into()
    });
    let content = row![
        glyph,
        container(text_line)
            .width(Fill)
            .height(STREAM_LABEL_LINE_HEIGHT)
    ]
    .spacing(STREAM_GAP)
    .align_y(Center);
    let face = button(container(content).center_y(Fill).width(Fill).clip(true))
        .width(Fill)
        .height(MEDIA_BUTTON_HEIGHT)
        .padding(Padding {
            top: 0.0,
            right: STREAM_PADDING,
            bottom: 0.0,
            left: STREAM_PADDING,
        })
        .on_press(Message::StreamGame)
        .style(move |theme: &Theme, status| look(status).style(theme));
    match stream.tooltip {
        Some(tooltip) => tooltip_for(face, tooltip, Position::Top).into(),
        None => face.into(),
    }
}

/// The media section's soundboard button: opens the soundboard popout above it, or closes
/// it; hovered or open, it looks hovered.
fn soundboard_button<'a>(soundboard: &SoundboardButton) -> Element<'a, Message> {
    let open = soundboard.open;
    let face = move |hovered: bool| -> Element<'a, Message> {
        let look = MediaLook {
            enabled: true,
            active: false,
            hovered: hovered || open,
        };
        let glyph = svg(icons::svg(IconName::MusicNotes))
            .width(MEDIA_ICON)
            .height(MEDIA_ICON)
            .style(move |theme: &Theme, _| svg::Style {
                color: Some(look.glyph(theme)),
            });
        container(glyph)
            .center(Fill)
            .width(Fill)
            .height(MEDIA_BUTTON_HEIGHT)
            .style(move |theme: &Theme| {
                let style = look.style(theme);
                container::Style {
                    background: style.background,
                    border: style.border,
                    ..container::Style::default()
                }
            })
            .into()
    };
    // A plain face under the trigger, so the press reaches it; `hover` draws the hovered one.
    let face = popout::trigger(hover(face(false), face(true)), Message::OpenSoundboard);
    tooltip_for(face, soundboard.tooltip, Position::Top).into()
}

/// The media section's screen share button: the picker, or while sharing the active-share
/// menu (a click or a right-click); disabled, it only says why.
fn share_button<'a>(share: &ShareButton) -> Element<'a, Message> {
    let share = *share;
    let glyph = svg(icons::svg(IconName::MonitorPlay))
        .width(MEDIA_ICON)
        .height(MEDIA_ICON)
        .style(move |theme: &Theme, status| svg::Style {
            color: Some(
                MediaLook {
                    enabled: share.enabled,
                    active: share.sharing,
                    hovered: matches!(status, svg::Status::Hovered),
                }
                .glyph(theme),
            ),
        });
    let face = button(container(glyph).center(Fill))
        .width(Fill)
        .height(MEDIA_BUTTON_HEIGHT)
        .padding(0)
        .on_press_maybe(
            (share.enabled && !share.sharing)
                .then_some(Message::ScreenShare(screenshare::Message::OpenPicker)),
        )
        .style(move |theme: &Theme, status| {
            MediaLook {
                enabled: share.enabled,
                active: share.sharing,
                hovered: matches!(status, button::Status::Hovered | button::Status::Pressed),
            }
            .style(theme)
        });
    let menu = |anchor| {
        Message::ScreenShare(screenshare::Message::OpenMenu {
            origin: MenuOrigin::Panel,
            anchor,
        })
    };
    let face: Element<'a, Message> = if share.enabled && share.sharing {
        let opened = popout::trigger(face, move |bounds| {
            menu(iced::Point::new(bounds.x, bounds.y + bounds.height))
        });
        screenshare::on_right_press(opened, menu)
    } else {
        face.into()
    };
    tooltip_for(face, share.tooltip, Position::Top).into()
}

/// The media section's camera button (`LocalParticipantControls.tsx:198-232`): a click opens
/// the preview (off) or turns the camera off (on); a right-click on the enabled button opens
/// the camera menu; disabled, it only says why.
fn camera_button<'a>(camera: &CameraButton) -> Element<'a, Message> {
    let (icon, click) = match camera.state {
        CameraButtonState::On => (IconName::Camera, Some(camera_menu::Message::TurnOff)),
        CameraButtonState::Off => (
            IconName::CameraSlash,
            Some(camera_menu::Message::OpenPreview),
        ),
        CameraButtonState::Disabled(_) => (IconName::CameraSlash, None),
    };
    let enabled = click.is_some();
    let active = camera.state == CameraButtonState::On;
    let glyph = svg(icons::svg(icon))
        .width(MEDIA_ICON)
        .height(MEDIA_ICON)
        .style(move |theme: &Theme, status| svg::Style {
            color: Some(
                MediaLook {
                    enabled,
                    active,
                    hovered: matches!(status, svg::Status::Hovered),
                }
                .glyph(theme),
            ),
        });
    let face = button(container(glyph).center(Fill))
        .width(Fill)
        .height(MEDIA_BUTTON_HEIGHT)
        .padding(0)
        .on_press_maybe(click.map(Message::Camera))
        .style(move |theme: &Theme, status| {
            MediaLook {
                enabled,
                active,
                hovered: matches!(status, button::Status::Hovered | button::Status::Pressed),
            }
            .style(theme)
        });
    let face: Element<'a, Message> = if enabled {
        screenshare::on_right_press(face, |anchor| {
            Message::Camera(camera_menu::Message::OpenMenu {
                origin: camera_menu::MenuOrigin::Panel,
                anchor,
            })
        })
    } else {
        face.into()
    };
    tooltip_for(face, &camera.tooltip, Position::Top).into()
}

/// How a media button looks: `.mediaButton`, `:hover` (also `[aria-expanded='true']`),
/// `.screenShareActive` / `.cameraActive`, `:disabled`.
#[derive(Clone, Copy)]
struct MediaLook {
    enabled: bool,
    /// Sharing, or the camera on: `--status-online`.
    active: bool,
    hovered: bool,
}

impl MediaLook {
    /// The icon's colour.
    fn glyph(self, theme: &Theme) -> Color {
        let colors = theme.colors();
        let color = if self.active {
            colors.status_online
        } else if self.enabled && self.hovered {
            colors.control_button_hover_text
        } else {
            colors.control_button_normal_text
        };
        media_alpha(color, self.enabled)
    }

    /// The button's background and border.
    fn style(self, theme: &Theme) -> button::Style {
        let colors = theme.colors();
        let radius = theme.tokens().radii.md;
        let hovered = self.enabled && self.hovered;
        let with_alpha = |color: Color, a: f32| Color {
            a: color.a * a,
            ..color
        };
        let (background, border_color) = match (self.active, hovered) {
            (true, false) => (
                with_alpha(colors.status_online, 0.15),
                with_alpha(colors.status_online, 0.3),
            ),
            (true, true) => (
                with_alpha(colors.status_online, 0.2),
                with_alpha(colors.status_online, 0.3),
            ),
            (false, false) => (
                with_alpha(colors.background_modifier_hover, 0.7),
                colors.background_modifier_hover,
            ),
            (false, true) => (
                with_alpha(colors.control_button_normal_text, 0.1),
                colors.background_modifier_selected,
            ),
        };
        button::Style {
            background: Some(media_alpha(background, self.enabled).into()),
            border: border::rounded(radius)
                .width(1.0)
                .color(media_alpha(border_color, self.enabled)),
            ..button::Style::default()
        }
    }
}

/// A disabled media button is drawn at half opacity.
fn media_alpha(color: Color, enabled: bool) -> Color {
    if enabled {
        color
    } else {
        Color {
            a: color.a * MEDIA_DISABLED_ALPHA,
            ..color
        }
    }
}

/// The explanation under a failed status line, in the channel line's size.
/// "Muted while recording" with the microphone-off icon (voice messages spec §6.1).
fn recording_line<'a>() -> Element<'a, Message> {
    row![
        svg(icons::svg(IconName::MicrophoneSlash))
            .width(SOURCE_SIZE + 2.0)
            .height(SOURCE_SIZE + 2.0)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().status_danger),
            }),
        text(t(MUTED_WHILE_RECORDING))
            .size(SOURCE_SIZE)
            .line_height(Pixels(SOURCE_LINE_HEIGHT))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_secondary),
            }),
    ]
    .spacing(4)
    .align_y(Center)
    .into()
}

fn failure_line<'a>(message: &'static str) -> Element<'a, Message> {
    text(message)
        .size(SOURCE_SIZE)
        .line_height(Pixels(SOURCE_LINE_HEIGHT))
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_secondary),
        })
        .into()
}

/// A 32 px icon button of the panel with its tooltip (`.controlButton`).
fn control<'a>(icon: IconName, label: &'static str, message: Message) -> Element<'a, Message> {
    let glyph = svg(icons::svg(icon))
        .width(CONTROL_GLYPH)
        .height(CONTROL_GLYPH)
        .style(|theme: &Theme, _| svg::Style {
            color: Some(theme.colors().control_button_normal_text),
        });
    let button = button(container(glyph).center(Fill))
        .width(CONTROL_BUTTON)
        .height(CONTROL_BUTTON)
        .padding(0)
        .on_press(message)
        .style(control_style);
    tooltip_for(button, label, Position::Top).into()
}

/// `.controlButton`: transparent; hovered, `--control-button-normal-text` at 10 %.
fn control_style(theme: &Theme, status: button::Status) -> button::Style {
    let colors = theme.colors();
    let radius = theme.tokens().radii.md;
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: hovered.then(|| {
            Color {
                a: 0.1,
                ..colors.control_button_normal_text
            }
            .into()
        }),
        text_color: if hovered {
            colors.control_button_hover_text
        } else {
            colors.control_button_normal_text
        },
        border: border::rounded(radius),
        ..button::Style::default()
    }
}

/// The signal-strength icon in its 24 px box, with the ping as its tooltip.
fn signal<'a>(model: &SignalModel) -> Element<'a, Message> {
    let icon = svg(svg::Handle::from_memory(
        signal_svg(model.state).into_bytes(),
    ))
    .width(SIGNAL_SIZE)
    .height(SIGNAL_SIZE);
    let boxed = container(icon)
        .width(SIGNAL_BOX)
        .height(SIGNAL_BOX)
        .center(SIGNAL_BOX);
    tooltip_for(boxed, &model.tooltip, Position::Top).into()
}

/// The icon as SVG: a dot in the bottom-left corner and four quarter arcs around it
/// (`SignalStrengthIcon`, `size = 16`, `strokeWidth = 2`).
#[must_use]
pub fn signal_svg(state: SignalState) -> String {
    const SIZE: f32 = 16.0;
    const STROKE: f32 = 2.0;
    const ARCS: u8 = 4;
    let theme = crate::theme::view_theme();
    let colors = theme.colors();
    let (origin_x, origin_y) = (STROKE / 2.0, SIZE - STROKE / 2.0);
    let step = (SIZE - STROKE) / f32::from(ARCS);
    let dot_radius = (STROKE - 0.5).max(1.5);
    let (dot, filled, tone) = match state {
        SignalState::Loading => (colors.text_tertiary, 0, colors.text_tertiary_muted),
        SignalState::Value { filled, tone } => (tone.color(), filled, tone.color()),
    };
    let mut out = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {SIZE} {SIZE}"><circle cx="{origin_x}" cy="{origin_y}" r="{dot_radius}" {}/>"#,
        paint("fill", dot)
    );
    for arc in 1..=ARCS {
        let radius = step * f32::from(arc);
        let color = if arc <= filled {
            tone
        } else {
            colors.text_tertiary_muted
        };
        let _ = write!(
            out,
            r#"<path d="M {origin_x} {} A {radius} {radius} 0 0 1 {} {origin_y}" fill="none" stroke-width="{STROKE}" stroke-linecap="round" {}/>"#,
            origin_y - radius,
            origin_x + radius,
            paint("stroke", color),
        );
    }
    out.push_str("</svg>");
    out
}

/// An SVG paint attribute for `color`, with its opacity.
pub(super) fn paint(attribute: &str, color: Color) -> String {
    let [r, g, b, _] = color.into_rgba8();
    format!(
        r##"{attribute}="#{r:02x}{g:02x}{b:02x}" {attribute}-opacity="{:.3}""##,
        color.a
    )
}

/// "Hangout / Forked" in `--text-secondary`, one line, cut at the panel's edge.
fn channel_line<'a>(
    source: &ChannelSource,
    owner: Option<&CallOwner>,
    images: Option<&crate::widgets::emoji::EmojiImages<'_>>,
) -> Element<'a, Message> {
    // The names' emoji as images (#655); only a guild channel's name may hold a custom
    // emoji (a DM's and the guild's show a token as text).
    let pieces = match &source.guild {
        Some(guild) => crate::widgets::emoji_text::joined(
            crate::widgets::emoji_text::channel_pieces(&source.channel, images),
            crate::widgets::emoji_text::pieces(&format!(" / {guild}"), images),
        ),
        None => crate::widgets::emoji_text::pieces(&source.channel, images),
    };
    let line = container(
        crate::widgets::emoji_text::EmojiText::new(pieces)
            .size(SOURCE_SIZE)
            .line_height(SOURCE_LINE_HEIGHT)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_secondary),
            }),
    )
    .width(Fill)
    .clip(true);
    let Some(owner) = owner else {
        // `<Link to={channelRoute}>`: the line opens the call's channel. The original
        // underlines it on hover; here the pointer shows it is a link.
        return button(line)
            .width(Fill)
            .padding(0)
            .on_press(Message::JumpToCall)
            .style(|_theme: &Theme, _status| button::Style::default())
            .into();
    };
    // A call on another account (multi-instance spec §8): the owner's group label in the
    // rail's small caption under the channel, and the channel brings the owner forward.
    let caption = container(
        text(owner.label.clone())
            .size(OWNER_LABEL_SIZE)
            .line_height(Pixels(OWNER_LABEL_LINE))
            .font(FONT_SANS_MEDIUM)
            .wrapping(Wrapping::None)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    )
    .width(Fill)
    .clip(true);
    let content = Column::new().push(line).push(caption);
    button(content)
        .width(Fill)
        .padding(0)
        .on_press(Message::GoToCall)
        .style(|_theme: &Theme, _status| button::Style::default())
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_follows_the_original_thresholds() {
        assert_eq!(signal_state(None, &[40, 40]), SignalState::Loading);
        // No history: the ping is its own baseline.
        assert_eq!(
            signal_state(Some(500), &[]),
            SignalState::Value {
                filled: 4,
                tone: SignalTone::Green
            }
        );
        let history = [40; 10];
        let at = |ms| signal_state(Some(ms), &history);
        assert_eq!(
            at(109),
            SignalState::Value {
                filled: 4,
                tone: SignalTone::Green
            }
        );
        assert_eq!(
            at(110),
            SignalState::Value {
                filled: 3,
                tone: SignalTone::Yellow
            }
        );
        assert_eq!(
            at(200),
            SignalState::Value {
                filled: 2,
                tone: SignalTone::Orange
            }
        );
        assert_eq!(
            at(340),
            SignalState::Value {
                filled: 1,
                tone: SignalTone::Red
            }
        );
        // Below the baseline is as good as it gets.
        assert_eq!(
            at(5),
            SignalState::Value {
                filled: 4,
                tone: SignalTone::Green
            }
        );
    }

    #[test]
    fn baseline_is_the_median_of_the_last_30() {
        assert_eq!(median(&[]), None);
        assert_eq!(median(&[1, 2, 9]), Some(2));
        assert_eq!(median(&[1, 2, 3, 4]), Some(3), "2.5 rounds up");
        // Old spikes beyond the last 30 samples are forgotten.
        let mut history = vec![1000; 30];
        history.extend([40; 30]);
        assert_eq!(
            signal_state(Some(120), &history),
            SignalState::Value {
                filled: 3,
                tone: SignalTone::Yellow
            }
        );
        // Zero samples do not count.
        assert_eq!(
            signal_state(Some(100), &[0, 0, 0, 90]),
            SignalState::Value {
                filled: 4,
                tone: SignalTone::Green
            }
        );
    }

    #[test]
    fn signal_svg_paints_the_filled_arcs() {
        let svg = signal_svg(SignalState::Value {
            filled: 2,
            tone: SignalTone::Red,
        });
        let red = paint("stroke", crate::theme::DARK.colors.status_danger);
        let muted = paint("stroke", crate::theme::DARK.colors.text_tertiary_muted);
        assert_eq!(svg.matches(&red).count(), 2);
        assert_eq!(svg.matches(&muted).count(), 2);
        assert_eq!(svg.matches("<path").count(), 4);
    }

    #[test]
    fn actions() {
        assert!(matches!(
            Message::Disconnect.into_action(),
            Some(UserAction::LeaveVoice)
        ));
        assert!(matches!(
            Message::Retry.into_action(),
            Some(UserAction::RetryVoice)
        ));
        assert!(matches!(
            Message::Dismiss.into_action(),
            Some(UserAction::DismissVoiceError)
        ));
        assert!(matches!(
            Message::OpenSoundboard(Rectangle::default()).into_action(),
            Some(UserAction::OpenSoundboard)
        ));
        assert!(Message::ToggleDetails.into_action().is_none());
        assert!(Message::CopyEndpoint(String::new()).into_action().is_none());
    }
}
