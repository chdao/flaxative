//! The create pane: the side panel while a thread is being started
//! (`fork:fluxer_app/src/features/threads/components/ThreadCreatePane.{tsx,module.css}`),
//! from a message ("Create thread" of its hover bar and menu, Text chat 29) or in the
//! channel. It has the `Chats` disc, the "Thread name" field (the message's text is the
//! suggested name and the placeholder), and the message it starts from. In a text channel,
//! not from a message, where the user may start both kinds, the "Private thread" switch
//! follows the name (#478); where only private threads may be started, the thread is private.
//!
//! The thread gets the server's default auto-archive duration ([`AUTO_ARCHIVE_DEFAULT`]:
//! the original's create pane does not ask, and the store sends none). Under the pane is the
//! starter composer ("Enter a message to start the conversation!"): Enter there, Enter in
//! the name field or the "Create thread" button start the thread, and what the composer
//! holds is sent into it as its first message once it is created
//! (`UserAction::CreateThread { starter }`, `sendThreadStarter`, #392); the thread then
//! opens in the panel. The plus button at the composer's start picks files for it
//! (`FileDialog::ThreadStarter`): the store keeps them (`Threads::starter_files`, the
//! original's `thread-create:{parent}` draft) and the tray above the text shows them, each
//! with "Remove attachment", in an order the tiles are dragged to; they go up with the first
//! message (#392). Stickers and saved media are not offered here.

use flaxative_core::chat::FileDialog;
use flaxative_core::chat::threads::{
    ThreadStarter, can_create_private_thread, can_create_public_thread, suggested_name,
};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use iced::widget::text::LineHeight;
use iced::widget::{Column, column, container, row, space, svg, text, toggler};
use iced::{Center, Fill, Padding, Pixels, border};

use crate::Element;
use crate::screens::main::composer::{attachments, buttons};
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::theme::icons::{self, IconName};
use crate::widgets::button::{primary, secondary};
use crate::widgets::text_input::{field, input};

/// `NEW_THREAD_DESCRIPTOR`: the panel's title, and the name's placeholder without a
/// suggestion.
pub const NEW_THREAD: &str = msg!("New thread");
/// `THREAD_NAME_DESCRIPTOR`.
pub const THREAD_NAME: &str = msg!("Thread name");
/// `THREAD_NAME_REQUIRED_DESCRIPTOR`.
pub const NAME_REQUIRED: &str = msg!("Give the thread a name before you send.");
/// The button that starts the thread (the hover bar's "Create thread").
pub const CREATE_THREAD: &str = msg!("Create thread");
/// Closes the pane.
pub const CANCEL: &str = msg!("Cancel");
/// `PRIVATE_THREAD_DESCRIPTOR`: the switch that makes the new thread private.
pub const PRIVATE_THREAD: &str = msg!("Private thread");
/// `PRIVATE_THREAD_HINT_DESCRIPTOR`: under it.
pub const PRIVATE_THREAD_HINT: &str =
    msg!("Only people you invite and moderators can see this thread.");
/// The widget id of the name field, for the keyboard focus.
pub const NAME_ID: &str = "thread-create-name";
/// `START_CONVERSATION_PLACEHOLDER_DESCRIPTOR`: the starter composer's placeholder.
pub const STARTER_PLACEHOLDER: &str = msg!("Enter a message to start the conversation!");
/// The widget id of the starter composer.
pub const STARTER_ID: &str = "thread-create-starter";
/// `DEFAULT_THREAD_AUTO_ARCHIVE_DURATION` in minutes (`packages/constants/src/ThreadConstants.ts:120`):
/// three days, what the server applies when the request has none.
pub const AUTO_ARCHIVE_DEFAULT: u32 = 4320;

/// `.body { gap: 1rem; padding: 1rem }`.
const GAP: f32 = 16.0;
const PADDING: f32 = 16.0;
/// `.icon { width: 4rem; height: 4rem }`, `.iconGlyph { 2rem }`.
const DISC: f32 = 64.0;
const GLYPH: f32 = 32.0;
/// `.sourcePreview { border-inline-start: 0.25rem; border-radius: 0.25rem; padding: 0.25rem 0 }`.
const SOURCE_BAR: f32 = 4.0;
const SOURCE_RADIUS: f32 = 4.0;
const SOURCE_PADDING: f32 = 4.0;
/// The source message's text: the message text size.
const SOURCE_SIZE: f32 = 16.0;
const SOURCE_LINE: f32 = 22.0;
/// The source message is cut after this many lines in the preview.
const SOURCE_MAX_LINES: usize = 4;
/// The form `Switch`: the label 0.875 rem medium over the 0.8125 rem description, 0.25 rem
/// apart, 1 rem from the switch.
const SWITCH_LABEL_SIZE: f32 = 14.0;
const SWITCH_DESCRIPTION_SIZE: f32 = 13.0;
const SWITCH_LINE: f32 = 20.0;
const SWITCH_TEXT_GAP: f32 = 4.0;
const SWITCH_GAP: f32 = 16.0;
/// The plus button's inset from the composer box's start (the composer's `.buttons`).
const STARTER_BUTTON_INSET: f32 = 4.0;

/// The pane's view state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    /// The channel the thread is started in.
    pub parent: Snowflake,
    /// The message it is started from; `None` in the channel.
    pub message_id: Option<Snowflake>,
    /// What is typed into the name field.
    pub name: String,
    /// The name field's error.
    pub error: Option<String>,
    /// The "Private thread" switch is on.
    pub private: bool,
    /// What is typed into the starter composer: the thread's first message (#392).
    pub starter: String,
    /// The starter's file tray: a tile being dragged.
    pub tray: attachments::State,
}

impl State {
    /// A pane for a thread in `parent`, from `message_id` when there is one.
    #[must_use]
    pub fn new(parent: Snowflake, message_id: Option<Snowflake>) -> Self {
        Self {
            parent,
            message_id,
            name: String::new(),
            error: None,
            private: false,
            starter: String::new(),
            tray: attachments::State::default(),
        }
    }
}

/// What the user did in the pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    NameChanged(String),
    /// The "Private thread" switch.
    PrivateChanged(bool),
    /// The starter composer's text changed.
    StarterChanged(String),
    /// The starter composer's plus button: pick files for the first message.
    Attach,
    /// Something done on the starter's file tray.
    Tray(attachments::Message),
    /// Enter in the name field or the starter composer, or "Create thread".
    Submit,
    Cancel,
}

/// The text of the message the thread starts from, when it is loaded.
fn source_content<'a>(app: &'a App, state: &State) -> Option<&'a str> {
    let id = state.message_id?;
    let record = app.messages.by_channel.get(&state.parent)?.items.get(&id)?;
    Some(record.message.content.as_str())
}

/// Whether the "Private thread" switch shows: in a text channel, not from a message, where
/// the user may start both a public and a private thread (`canPrivate && canPublic`).
#[must_use]
pub fn shows_private_switch(app: &App, state: &State) -> bool {
    state.message_id.is_none()
        && can_create_private_thread(app, state.parent)
        && can_create_public_thread(app, state.parent)
}

/// Whether the thread is started private (`privateSelected`): the switch is on, or only a
/// private thread may be started here.
#[must_use]
pub fn private_selected(app: &App, state: &State) -> bool {
    state.message_id.is_none()
        && can_create_private_thread(app, state.parent)
        && (state.private || !can_create_public_thread(app, state.parent))
}

/// The name field's placeholder: the name the thread gets when none is typed (the
/// message's text, one line, cut to the longest name), else "New thread".
#[must_use]
pub fn placeholder(app: &App, state: &State) -> String {
    source_content(app, state)
        .map(suggested_name)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| t(NEW_THREAD).to_owned())
}

/// Applies `message` to the pane (`None` closes it) and says what the store has to be told.
pub fn update(pane: &mut Option<State>, message: Message, app: &App) -> Vec<UserAction> {
    let Some(state) = pane.as_mut() else {
        return Vec::new();
    };
    match message {
        Message::NameChanged(name) => {
            state.name = name;
            state.error = None;
            Vec::new()
        }
        Message::PrivateChanged(private) => {
            state.private = private;
            Vec::new()
        }
        Message::StarterChanged(starter) => {
            state.starter = starter;
            Vec::new()
        }
        Message::Attach => vec![UserAction::OpenFileDialog(FileDialog::ThreadStarter {
            parent: state.parent,
        })],
        Message::Tray(message) => {
            let mut files = app.chat.threads.starter_files(state.parent).to_vec();
            let tiles = starter_tiles(app, state);
            match attachments::apply(&mut state.tray, message, &tiles) {
                Some(attachments::TrayChange::Remove(index)) if index < files.len() => {
                    files.remove(index);
                }
                Some(attachments::TrayChange::Move { from, to })
                    if from < files.len() && to < files.len() =>
                {
                    let file = files.remove(from);
                    files.insert(to, file);
                }
                _ => return Vec::new(),
            }
            vec![UserAction::SetThreadStarterFiles {
                parent: state.parent,
                files,
            }]
        }
        // The files stay for the next pane in this channel, as the original's draft does.
        Message::Cancel => {
            *pane = None;
            Vec::new()
        }
        Message::Submit => {
            let name = state.name.trim();
            // A thread from a message falls back to the suggested name, which the store
            // fills in; in the channel there is none (`ThreadCreatePane.tsx`, `handleSubmit`).
            let suggested = source_content(app, state)
                .map(suggested_name)
                .is_some_and(|name| !name.is_empty());
            if name.is_empty() && !suggested {
                state.error = Some(t(NAME_REQUIRED).to_owned());
                return Vec::new();
            }
            vec![UserAction::CreateThread {
                channel_id: state.parent,
                message_id: state.message_id,
                name: name.to_owned(),
                private: private_selected(app, state),
                starter: ThreadStarter {
                    content: state.starter.trim().to_owned(),
                    files: app.chat.threads.starter_files(state.parent).to_vec(),
                },
            }]
        }
    }
}

/// The tiles of the starter's files, in the order they are sent.
#[must_use]
pub fn starter_tiles(app: &App, state: &State) -> Vec<attachments::TileView> {
    app.chat
        .threads
        .starter_files(state.parent)
        .iter()
        .map(attachments::file_tile)
        .collect()
}

/// Draws the pane: the disc, the name field and the message the thread starts from at the
/// bottom of the panel (`.body { justify-content: flex-end }`), the buttons under them.
pub fn view<'a>(app: &App, state: &State) -> Element<'a, Message> {
    view_with(app, state, None)
}

/// [`view`] with the pictures of the starter's image files that `previews` has decoded.
pub fn view_with<'a>(
    app: &App,
    state: &State,
    previews: Option<&attachments::Previews>,
) -> Element<'a, Message> {
    let disc = container(
        svg(icons::svg(IconName::Chats))
            .width(GLYPH)
            .height(GLYPH)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_primary),
            }),
    )
    .center(DISC)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_modifier_accent.into()),
        border: border::rounded(DISC / 2.0),
        ..container::Style::default()
    });
    let name = field(
        t(THREAD_NAME),
        input(&placeholder(app, state), &state.name)
            .id(NAME_ID)
            .on_input(Message::NameChanged)
            .on_submit(Message::Submit),
        state.error.clone(),
    );
    let private = shows_private_switch(app, state).then(|| private_switch(state.private));
    let source = source_content(app, state).map(|content| {
        // While streaming privacy masks invite links, the quote's read "Invite link masked
        // while sharing", as the original's message renderer draws them (#1267).
        let masked = crate::widgets::rich_text::mask_invite_urls(app, content);
        let content = masked.as_deref().unwrap_or(content);
        let shown: Vec<&str> = content.lines().take(SOURCE_MAX_LINES).collect();
        let quote = container(
            text(shown.join("\n"))
                .size(SOURCE_SIZE)
                .line_height(LineHeight::Absolute(Pixels(SOURCE_LINE)))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().text_chat),
                }),
        )
        .width(Fill)
        .padding(Padding {
            top: SOURCE_PADDING,
            bottom: SOURCE_PADDING,
            left: SOURCE_PADDING * 3.0,
            right: 0.0,
        });
        let bar = container(space())
            .width(SOURCE_BAR)
            .height(Fill)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().background_modifier_accent.into()),
                border: border::rounded(SOURCE_RADIUS),
                ..container::Style::default()
            });
        iced::widget::stack![quote, bar].width(Fill)
    });
    let body = Column::new()
        .push(space().height(Fill))
        .push(disc)
        .push(name)
        .push(private)
        .push(source)
        .spacing(GAP)
        .padding(PADDING)
        .width(Fill)
        .height(Fill);
    // The starter composer: the channel composer's box (`--background-textarea`, `radius-xl`),
    // the tray of its files over the plus button and the text.
    let tray = attachments::view_removable(&starter_tiles(app, state), &state.tray, previews)
        .map(|tray| tray.map(Message::Tray));
    let text_row = row![
        buttons::upload(Message::Attach),
        input(t(STARTER_PLACEHOLDER), &state.starter)
            .id(STARTER_ID)
            .on_input(Message::StarterChanged)
            .on_submit(Message::Submit)
            .style(|theme: &Theme, _status| {
                let colors = theme.colors();
                iced::widget::text_input::Style {
                    background: iced::Color::TRANSPARENT.into(),
                    border: iced::Border::default(),
                    icon: colors.text_tertiary,
                    placeholder: colors.text_tertiary,
                    value: colors.text_primary,
                    selection: colors.text_selection,
                }
            }),
    ]
    .align_y(Center)
    .padding(Padding {
        left: STARTER_BUTTON_INSET,
        ..Padding::ZERO
    });
    let starter = container(Column::new().push(tray).push(text_row))
        .width(Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_textarea.into()),
            border: border::rounded(theme.tokens().radii.xl),
            ..container::Style::default()
        });
    let starter = container(starter).padding(Padding {
        top: 0.0,
        right: PADDING,
        bottom: PADDING,
        left: PADDING,
    });
    let buttons = row![
        space().width(Fill),
        secondary(t(CANCEL)).on_press(Message::Cancel),
        primary(t(CREATE_THREAD)).on_press(Message::Submit),
    ]
    .spacing(8)
    .align_y(Center)
    .padding(Padding {
        top: 0.0,
        right: PADDING,
        bottom: PADDING,
        left: PADDING,
    });
    container(column![body, starter, buttons])
        .width(Fill)
        .height(Fill)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_secondary_lighter.into()),
            ..container::Style::default()
        })
        .into()
}

/// The form `Switch` "Private thread": its label and description on the left, the switch
/// on the right (`ThreadCreatePane.tsx` `.privateToggle`).
fn private_switch<'a>(value: bool) -> Element<'a, Message> {
    let label = column![
        text(t(PRIVATE_THREAD))
            .size(SWITCH_LABEL_SIZE)
            .line_height(Pixels(SWITCH_LINE))
            .font(FONT_SANS_MEDIUM)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary),
            }),
        text(t(PRIVATE_THREAD_HINT))
            .size(SWITCH_DESCRIPTION_SIZE)
            .line_height(Pixels(SWITCH_LINE))
            .style(crate::theme::palette::text::muted),
    ]
    .spacing(SWITCH_TEXT_GAP)
    .width(Fill);
    row![
        label,
        toggler(value).size(20).on_toggle(Message::PrivateChanged)
    ]
    .spacing(SWITCH_GAP)
    .align_y(Center)
    .into()
}
