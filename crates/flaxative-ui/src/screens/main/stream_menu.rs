//! The context menu of a screen share (spec §10 "Stream context menu";
//! `fork:fluxer_app/src/features/ui/action_menu/items/VoiceParticipantStreamMenuBuilder.tsx:72-272`),
//! opened by a right-click on a stream tile, and the stream section of the voice
//! participant menu ([`participant_menu`](super::participant_menu)) while the participant
//! shares.
//!
//! ```text
//! own stream               watched, with sound         not watched
//! +--------------------+   +--------------------+      +--------------------+
//! | Stop streaming     |   | Show large         |      | Watch stream       |
//! | Change stream      |   | Stop watching      |      +--------------------+
//! |--------------------|   |--------------------|
//! | More options     > |   | Mute           [ ] |
//! +--------------------+   | Stream volume 100% |
//!                          | ------o-------     |
//!                          +--------------------+
//! ```
//!
//! [`model`] is the testable half: which rows show, in the original's groups, from the
//! store; [`model_in_call`] adds "Show large" (not the original's) for the tile's menu while
//! the stream is watched and the call view draws something else large. "More options"
//! exists for the own stream only: "Show my screen share" and "Pause preview when Fluxer
//! isn't focused". Left out (spec §1): "Pop out stream" and "Copy stats
//! JSON"; the own stream's "Screen share privacy" row of DM calls is left out too (the
//! previews switch lives in the settings). [`items`] turns a model into
//! [`context_menu`](crate::widgets::context_menu) rows for either menu; [`view`] draws the
//! menu of its own. The menu is built on the general widget: nothing about streams is in
//! the widget (#129).

use flaxative_core::selectors::{stream_of, streams_in_channel};
use flaxative_core::voice::VoiceSettingChange;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tc};
use fluxer_proto::stream::StreamKey;
use iced::Point;

use super::Message as MainMessage;
use super::participant_menu::{SLIDER_ROW_HEIGHT, slider_row};
use crate::Element;
use crate::widgets::context_menu::{self, Item, Menu};

/// `STOP_STREAMING_DESCRIPTOR`.
pub const STOP_STREAMING: &str = msg!("Stop streaming");
/// `CHANGE_STREAM_DESCRIPTOR`.
pub const CHANGE_STREAM: &str = msg!("Change stream");
/// `WATCH_STREAM_DESCRIPTOR`.
pub const WATCH_STREAM: &str = msg!("Watch stream");
/// `VOICE_STOP_WATCHING_DESCRIPTOR`.
pub const STOP_WATCHING: &str = msg!("Stop watching");
/// A watched stream drawn small: make it the large one (the tile's click,
/// [`stream_tile::SHOW_LARGE`](super::call::stream_tile::SHOW_LARGE)).
pub const SHOW_LARGE: &str = super::call::stream_tile::SHOW_LARGE;
/// `MUTE_PLAYBACK_DESCRIPTOR`.
pub const MUTE: &str = msg!(ctx: "playback-control-action", "Mute");
/// `STREAM_VOLUME_DESCRIPTOR`.
pub const STREAM_VOLUME: &str = msg!("Stream volume");
/// `MORE_OPTIONS_DESCRIPTOR`.
pub const MORE_OPTIONS: &str = msg!("More options");
/// `SHOW_MY_SCREEN_SHARE_DESCRIPTOR`.
pub const SHOW_MY_SCREEN_SHARE: &str = msg!("Show my screen share");
/// `PAUSE_OWN_STREAM_PREVIEW_DESCRIPTOR` with the product name.
pub const PAUSE_PREVIEW: &str = msg!("Pause preview when Fluxer isn\u{2019}t focused");
/// The rows of "More options", in order.
pub const MORE_OPTIONS_ITEMS: [&str; 2] = [SHOW_MY_SCREEN_SHARE, PAUSE_PREVIEW];

/// The stream volume slider's top: `maxValue: 200`.
const MAX_VOLUME: u8 = 200;

/// An open stream menu: whose stream, where, and which submenu is open.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub key: StreamKey,
    /// Where it opened, in window coordinates.
    pub position: Point,
    /// The index of the open submenu among the menu's rows.
    pub submenu: Option<usize>,
}

/// What the user did in the menu (or in the participant menu's stream section).
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// A click outside the menu, or Escape.
    Close,
    /// Open the submenu at this row index, or close it.
    Submenu(Option<usize>),
    /// "Stop streaming": the own share.
    StopStreaming,
    /// "Change stream": the picker in switch mode.
    ChangeStream,
    /// "Watch stream".
    Watch,
    /// "Stop watching".
    StopWatching,
    /// "Show large": the stream drawn large in the call view (view state).
    ShowLarge,
    /// "Mute": the stream's sound, for this listener.
    SetMuted(bool),
    /// The stream volume slider moved to this percentage.
    SetVolume(u8),
    /// "Show my screen share".
    ShowMyOwnScreenShare(bool),
    /// "Pause preview when Fluxer isn't focused".
    PauseOnUnfocus(bool),
}

/// One row of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    StopStreaming,
    ChangeStream,
    WatchStream,
    StopWatching,
    /// "Show large": a watched stream the call view draws small.
    ShowLarge,
    /// The stream's sound muted for this listener.
    Mute(bool),
    /// The stream volume slider at this percentage.
    Volume(u8),
    /// The own stream's submenu with its two checkboxes.
    MoreOptions {
        show_my_own: bool,
        pause_on_unfocus: bool,
    },
}

impl Entry {
    /// What the row says.
    #[must_use]
    pub fn label(&self) -> &'static str {
        match self {
            Self::StopStreaming => t(STOP_STREAMING),
            Self::ChangeStream => t(CHANGE_STREAM),
            Self::WatchStream => t(WATCH_STREAM),
            Self::StopWatching => t(STOP_WATCHING),
            Self::ShowLarge => t(SHOW_LARGE),
            Self::Mute(_) => tc("playback-control-action", MUTE),
            Self::Volume(_) => t(STREAM_VOLUME),
            Self::MoreOptions { .. } => t(MORE_OPTIONS),
        }
    }
}

/// The menu of one stream.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamMenuModel {
    pub key: StreamKey,
    /// This client's own share.
    pub own: bool,
    /// The rows, in groups separated by a line.
    pub groups: Vec<Vec<Entry>>,
}

impl StreamMenuModel {
    /// The label of every row, in order.
    #[must_use]
    pub fn labels(&self) -> Vec<&'static str> {
        self.groups.iter().flatten().map(Entry::label).collect()
    }
}

/// What the menu of the stream `key` shows; `None` when nobody shares it any more and it is
/// not watched (an ended stream that is still watched has "Stop watching").
#[must_use]
pub fn model(app: &App, key: &StreamKey) -> Option<StreamMenuModel> {
    let streams = &app.voice.streams;
    let row = key.channel_id.and_then(|channel_id| {
        streams_in_channel(app, channel_id)
            .into_iter()
            .find(|row| row.key == *key)
    });
    let Some(row) = row else {
        return streams.is_watching(key).then(|| StreamMenuModel {
            key: key.clone(),
            own: false,
            groups: vec![vec![Entry::StopWatching]],
        });
    };
    let mut groups = Vec::new();
    if row.own {
        let settings = &app.machine.voice.settings.video;
        groups.push(vec![Entry::StopStreaming, Entry::ChangeStream]);
        groups.push(vec![Entry::MoreOptions {
            show_my_own: settings.show_my_own_screen_share,
            pause_on_unfocus: settings.pause_own_preview_on_unfocus,
        }]);
    } else if !row.watching {
        groups.push(vec![Entry::WatchStream]);
    } else {
        groups.push(vec![Entry::StopWatching]);
        // `buildStreamAudioActions`: a watched stream with sound.
        if row.has_audio {
            groups.push(vec![
                Entry::Mute(streams.audio_prefs.is_muted(key)),
                Entry::Volume(streams.audio_prefs.volume(key)),
            ]);
        }
    }
    Some(StreamMenuModel {
        key: row.key,
        own: row.own,
        groups,
    })
}

/// [`model`] for the menu a stream tile of the call view opens: with "Show large" first
/// when the stream is watched and the call view draws another one large.
#[must_use]
pub fn model_in_call(
    app: &App,
    key: &StreamKey,
    call: &super::call::State,
) -> Option<StreamMenuModel> {
    let mut menu = model(app, key)?;
    let small = app.voice.streams.is_watching(key)
        && super::call::model(app).is_some_and(|view| match view {
            super::call::CallViewModel::Call(view) => {
                super::call::main_target(&view, call).is_some_and(|target| {
                    !matches!(target, super::call::focus::Target::Stream(large) if large.key == *key)
                })
            }
            super::call::CallViewModel::Join(_) => false,
        });
    if small && let Some(first) = menu.groups.first_mut() {
        first.insert(0, Entry::ShowLarge);
    }
    Some(menu)
}

/// The stream menu of the participant `user_id`'s `connection_id`, when it shares.
#[must_use]
pub fn of_participant(
    app: &App,
    user_id: fluxer_proto::Snowflake,
    connection_id: &str,
) -> Option<StreamMenuModel> {
    stream_of(app, user_id, connection_id).and_then(|key| model(app, &key))
}

/// What `message` asks of the store about the stream `key`, and whether it closes the menu.
/// Actions close it; the slider and the checkboxes leave it open, as the original's.
#[must_use]
pub fn action(key: &StreamKey, message: Message) -> (Option<UserAction>, bool) {
    match message {
        Message::Close => (None, true),
        Message::Submenu(_) => (None, false),
        Message::StopStreaming => (Some(UserAction::StopScreenShare), true),
        Message::ChangeStream => (
            Some(UserAction::OpenScreenSharePicker { switch: true }),
            true,
        ),
        Message::Watch => (Some(UserAction::WatchStream(key.clone())), true),
        Message::StopWatching => (Some(UserAction::StopWatching(key.clone())), true),
        // The call view's own state: its caller applies it ([`super::update`]).
        Message::ShowLarge => (None, true),
        Message::SetMuted(muted) => (
            Some(UserAction::SetStreamMuted {
                key: key.clone(),
                muted,
            }),
            false,
        ),
        Message::SetVolume(percent) => (
            Some(UserAction::SetStreamVolume {
                key: key.clone(),
                percent,
            }),
            false,
        ),
        Message::ShowMyOwnScreenShare(on) => (
            Some(UserAction::SetVoiceSetting(
                VoiceSettingChange::ShowMyOwnScreenShare(on),
            )),
            false,
        ),
        Message::PauseOnUnfocus(on) => (
            Some(UserAction::SetVoiceSetting(
                VoiceSettingChange::PauseOwnPreviewOnUnfocus(on),
            )),
            false,
        ),
    }
}

/// Applies `message` to the open menu and says what the store has to be told.
pub fn update(menu: &mut Option<State>, message: Message) -> Vec<UserAction> {
    let Some(state) = menu.as_mut() else {
        return Vec::new();
    };
    if let Message::Submenu(index) = message {
        state.submenu = index;
        return Vec::new();
    }
    let (told, closes) = action(&state.key, message);
    if closes {
        *menu = None;
    }
    told.into_iter().collect()
}

/// The rows of `model` for a [`context_menu`](crate::widgets::context_menu), its groups
/// separated by a line; `message` wraps what they emit.
pub fn items<'a, M: Clone + 'a>(
    model: &StreamMenuModel,
    message: impl Fn(Message) -> M + Clone + 'a,
) -> Vec<Item<'a, M>> {
    let mut items = Vec::new();
    for (index, group) in model.groups.iter().enumerate() {
        if index > 0 {
            items.push(Item::Separator);
        }
        for entry in group {
            items.push(item(entry, message.clone()));
        }
    }
    items
}

/// The row of `entry`; `message` wraps what it emits.
pub fn item<'a, M: Clone + 'a>(entry: &Entry, message: impl Fn(Message) -> M + 'a) -> Item<'a, M> {
    let label = entry.label().to_owned();
    match *entry {
        Entry::StopStreaming => Item::Action {
            label,
            on_press: message(Message::StopStreaming),
            danger: true,
            hint: None,
            disabled: false,
            icon: None,
        },
        Entry::ChangeStream => Item::Action {
            label,
            on_press: message(Message::ChangeStream),
            danger: false,
            hint: None,
            disabled: false,
            icon: None,
        },
        Entry::WatchStream => Item::Action {
            label,
            on_press: message(Message::Watch),
            danger: false,
            hint: None,
            disabled: false,
            icon: None,
        },
        Entry::StopWatching => Item::Action {
            label,
            on_press: message(Message::StopWatching),
            danger: false,
            hint: None,
            disabled: false,
            icon: None,
        },
        Entry::ShowLarge => Item::Action {
            label,
            on_press: message(Message::ShowLarge),
            danger: false,
            hint: None,
            disabled: false,
            icon: None,
        },
        Entry::Mute(muted) => Item::Toggle {
            label,
            checked: muted,
            on_toggle: message(Message::SetMuted(!muted)),
        },
        Entry::Volume(percent) => Item::Custom {
            content: slider_row(STREAM_VOLUME, percent, MAX_VOLUME, move |percent| {
                message(Message::SetVolume(percent))
            }),
            height: SLIDER_ROW_HEIGHT,
        },
        Entry::MoreOptions {
            show_my_own,
            pause_on_unfocus,
        } => Item::Submenu {
            label,
            on_press: None,
            items: vec![
                Item::Toggle {
                    label: t(SHOW_MY_SCREEN_SHARE).to_owned(),
                    checked: show_my_own,
                    on_toggle: message(Message::ShowMyOwnScreenShare(!show_my_own)),
                },
                Item::Toggle {
                    label: t(PAUSE_PREVIEW).to_owned(),
                    checked: pause_on_unfocus,
                    on_toggle: message(Message::PauseOnUnfocus(!pause_on_unfocus)),
                },
            ],
        },
    }
}

/// `base` with the menu of `model` open over it, where `state` says.
pub fn view<'a>(
    base: Element<'a, MainMessage>,
    model: &StreamMenuModel,
    state: &State,
) -> Element<'a, MainMessage> {
    let message = MainMessage::StreamMenu;
    context_menu::view(
        base,
        Menu {
            items: items(model, message),
            anchor: state.position,
            open_submenu: state.submenu,
            on_submenu: Box::new(move |index| message(Message::Submenu(index))),
            on_close: message(Message::Close),
        },
    )
}
