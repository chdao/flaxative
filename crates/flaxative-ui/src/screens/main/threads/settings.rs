//! The thread settings modal
//! (`fork:fluxer_app/src/features/threads/components/ThreadSettingsModal.tsx`): "Thread
//! settings" with the name (editable by who may rename the thread), "Hide after inactivity"
//! (1 hour, 24 hours, 3 days, 1 week; with the name), "Slowmode" (moderators; the stops of
//! `SlowmodeControl.tsx`) and, for a private thread, "Allow anyone to invite". "Save" sends
//! only the fields that changed (`PATCH /channels/{thread}` through
//! `UserAction::EditThread`), and nothing when none did.

use flaxative_core::chat::ThreadEdit;
use flaxative_core::chat::thread_admin::ThreadMenuAction;
use flaxative_core::chat::threads::THREAD_NAME_MAX_LENGTH;
use flaxative_core::format::{self, FormatLocale, ListKind};
use flaxative_core::selectors::thread_menu;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::EditThreadRequest;
use fluxer_proto::{ChannelType, Snowflake};
use iced::widget::{Column, column, radio, row, slider, text, toggler};
use iced::{Center, Fill, Pixels};

use crate::Element;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_MEDIUM;
use crate::widgets::{button as buttons, modal, text_input};

/// `THREAD_SETTINGS_DESCRIPTOR`.
pub const TITLE: &str = msg!("Thread settings");
/// `THREAD_NAME_DESCRIPTOR`.
pub const NAME: &str = msg!("Thread name");
/// `HIDE_AFTER_INACTIVITY_DESCRIPTOR`.
pub const HIDE_AFTER_INACTIVITY: &str = msg!("Hide after inactivity");
/// `SLOWMODE_DESCRIPTOR`.
pub const SLOWMODE: &str = msg!("Slowmode");
/// `INVITABLE_DESCRIPTOR`.
pub const INVITABLE: &str = msg!("Allow anyone to invite");
pub const SAVE: &str = msg!("Save");
pub const CANCEL: &str = msg!("Cancel");

/// `getAutoArchiveOptions`: minutes and labels.
pub const AUTO_ARCHIVE: [(u32, &str); 4] = [
    (60, msg!("1 hour")),
    (1440, msg!("24 hours")),
    (4320, msg!("3 days")),
    (10080, msg!("1 week")),
];
/// `DEFAULT_THREAD_AUTO_ARCHIVE_DURATION`.
const AUTO_ARCHIVE_DEFAULT: u32 = 4320;
/// `SLOWMODE_STOP_SECONDS`.
pub const SLOWMODE_STOPS: [u32; 14] = [
    0, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 21600,
];

const SECTION_GAP: f32 = 20.0;
const LABEL_SIZE: f32 = 14.0;
const LABEL_LINE: f32 = 20.0;

/// `formatSlowmodeDuration`: "Off", "5 seconds", "1 minute", "6 hours": the hours, minutes
/// and seconds as plural messages, joined as a list with "and" (in `en-US` as written here,
/// else as the interface language joins a list).
#[must_use]
pub fn slowmode_label(seconds: u32) -> String {
    if seconds == 0 {
        return t(msg!("Off")).to_owned();
    }
    let (hours, minutes, rest) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    let mut parts: Vec<String> = Vec::new();
    if hours > 0 {
        parts.push(tf!(
            msg!("{hours, plural, one {# hour} other {# hours}}"),
            hours = hours
        ));
    }
    if minutes > 0 {
        parts.push(tf!(
            msg!("{minutes, plural, one {# minute} other {# minutes}}"),
            minutes = minutes
        ));
    }
    if rest > 0 {
        parts.push(tf!(
            msg!("{seconds, plural, one {# second} other {# seconds}}"),
            seconds = rest
        ));
    }
    let locale = FormatLocale::from_tag(flaxative_i18n::language());
    if !locale.is_en_us() {
        return format::list(&parts, ListKind::And, &locale);
    }
    match parts.as_slice() {
        [one] => one.clone(),
        [first, second] => format!("{first} and {second}"),
        [init @ .., last] => format!("{}, and {last}", init.join(", ")),
        [] => String::new(),
    }
}

/// The form while the modal is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Form {
    pub thread: Snowflake,
    pub name: String,
    pub auto_archive: u32,
    pub slowmode: u32,
    pub invitable: bool,
    /// What the thread had when the modal opened.
    initial: (String, u32, u32, bool),
    /// The name and the auto-archive are editable.
    pub can_rename: bool,
    /// Slowmode shows.
    pub moderator: bool,
    /// "Allow anyone to invite" shows.
    pub private: bool,
}

impl Form {
    /// The form of `thread` as the store has it; `None` when it does not know the thread.
    #[must_use]
    pub fn open(app: &App, thread: Snowflake) -> Option<Self> {
        let channel = app.chat.threads.by_id.get(&thread)?;
        let menu: Vec<ThreadMenuAction> = thread_menu(app, thread)
            .into_iter()
            .map(|item| item.action)
            .collect();
        let metadata = channel.thread_metadata.as_ref();
        let name = channel.name.clone().unwrap_or_default();
        let auto_archive = metadata.map_or(AUTO_ARCHIVE_DEFAULT, |m| m.auto_archive_duration);
        let slowmode = channel.rate_limit_per_user.unwrap_or(0);
        let invitable = metadata.and_then(|m| m.invitable).unwrap_or(true);
        let can_rename = menu.contains(&ThreadMenuAction::Edit);
        Some(Self {
            thread,
            initial: (name.clone(), auto_archive, slowmode, invitable),
            name,
            auto_archive,
            slowmode,
            invitable,
            can_rename,
            moderator: menu
                .iter()
                .any(|action| matches!(action, ThreadMenuAction::Lock | ThreadMenuAction::Unlock)),
            private: channel.r#type == ChannelType::PrivateThread && can_rename,
        })
    }

    /// The fields that changed, as the request "Save" sends.
    #[must_use]
    pub fn request(&self) -> EditThreadRequest {
        let (name, auto_archive, slowmode, invitable) = &self.initial;
        EditThreadRequest {
            name: (self.name.trim() != name).then(|| self.name.trim().to_owned()),
            auto_archive_duration: (self.auto_archive != *auto_archive)
                .then_some(self.auto_archive),
            rate_limit_per_user: (self.slowmode != *slowmode).then_some(self.slowmode),
            invitable: (self.invitable != *invitable).then_some(self.invitable),
            ..EditThreadRequest::default()
        }
    }

    /// "Save" may be pressed: a name of 1 to 100 characters.
    #[must_use]
    pub fn valid(&self) -> bool {
        let length = self.name.trim().encode_utf16().count();
        (1..=THREAD_NAME_MAX_LENGTH).contains(&length)
    }
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Name(String),
    AutoArchive(u32),
    /// The slowmode slider moved to this stop.
    Slowmode(u8),
    Invitable(bool),
    Save,
    Cancel,
}

/// Applies `message`; "Save" and "Cancel" close the modal.
pub fn update(form: &mut Option<Form>, message: Message) -> Vec<UserAction> {
    let Some(open) = form.as_mut() else {
        return Vec::new();
    };
    match message {
        Message::Name(name) => open.name = name,
        Message::AutoArchive(minutes) => open.auto_archive = minutes,
        Message::Slowmode(stop) => {
            open.slowmode = SLOWMODE_STOPS.get(usize::from(stop)).copied().unwrap_or(0);
        }
        Message::Invitable(on) => open.invitable = on,
        Message::Cancel => *form = None,
        Message::Save => {
            if !open.valid() {
                return Vec::new();
            }
            let request = open.request();
            let thread_id = open.thread;
            *form = None;
            if request != EditThreadRequest::default() {
                return vec![UserAction::EditThread {
                    thread_id,
                    edit: ThreadEdit::Settings(request),
                }];
            }
        }
    }
    Vec::new()
}

fn label<'a>(content: &str) -> Element<'a, Message> {
    text(content.to_owned())
        .size(LABEL_SIZE)
        .line_height(Pixels(LABEL_LINE))
        .font(FONT_SANS_MEDIUM)
        .into()
}

/// The modal's card.
pub fn card<'a>(form: &Form) -> Element<'a, Message> {
    let mut input = text_input::input(NAME, &form.name);
    if form.can_rename {
        input = input.on_input(Message::Name).on_submit(Message::Save);
    }
    let mut content =
        Column::new()
            .spacing(SECTION_GAP)
            .push(text_input::field(t(NAME), input, None));
    if form.can_rename {
        let options = AUTO_ARCHIVE.iter().fold(
            column![label(t(HIDE_AFTER_INACTIVITY))].spacing(8),
            |options, (minutes, name)| {
                options.push(
                    radio(
                        t(name),
                        *minutes,
                        Some(form.auto_archive),
                        Message::AutoArchive,
                    )
                    .size(18)
                    .text_size(LABEL_SIZE),
                )
            },
        );
        content = content.push(options);
    }
    if form.moderator {
        let stop = SLOWMODE_STOPS
            .iter()
            .position(|stop| *stop >= form.slowmode)
            .unwrap_or(0);
        let max = u8::try_from(SLOWMODE_STOPS.len() - 1).unwrap_or(u8::MAX);
        content = content.push(
            column![
                row![
                    container_fill(label(t(SLOWMODE))),
                    text(slowmode_label(form.slowmode))
                        .size(LABEL_SIZE)
                        .style(|theme: &Theme| text::Style {
                            color: Some(theme.colors().text_primary_muted),
                        }),
                ]
                .align_y(Center),
                slider(0..=max, u8::try_from(stop).unwrap_or(0), Message::Slowmode),
            ]
            .spacing(8),
        );
    }
    if form.private {
        content = content.push(
            toggler(form.invitable)
                .label(t(INVITABLE))
                .text_size(LABEL_SIZE)
                .on_toggle(Message::Invitable),
        );
    }
    let mut save = buttons::primary(t(SAVE));
    if form.valid() {
        save = save.on_press(Message::Save);
    }
    modal::card(
        t(TITLE),
        Some(Message::Cancel),
        content.into(),
        vec![
            buttons::secondary(t(CANCEL))
                .on_press(Message::Cancel)
                .into(),
            save.into(),
        ],
        modal::SMALL,
    )
}

fn container_fill<'a>(content: Element<'a, Message>) -> Element<'a, Message> {
    iced::widget::container(content).width(Fill).into()
}

/// `base` with the modal of `form` over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    form: &Form,
    wrap: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    let close = wrap(Message::Cancel);
    modal::over(base, card(form).map(wrap), close)
}
