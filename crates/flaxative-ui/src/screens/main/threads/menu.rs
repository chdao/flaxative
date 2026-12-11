//! The thread menu (`fork:fluxer_app/src/features/threads/components/ThreadContextMenu.tsx`,
//! `hooks/useThreadMenuData.tsx`), opened by a right click on a sidebar thread row, by the
//! side panel's "..." and by a right click on the full view's title: the items of
//! [`thread_menu`] with the original's labels, groups and danger colour; "Notification
//! settings" is a submenu of "Use channel default", "All messages", "Only @mentions" and
//! "Nothing". The full view's bell opens the short form (`ThreadNotificationDropdown`):
//! "Mute thread"/"Unmute thread" and the levels.
//!
//! The confirms of the store's thread actions are here too: "Delete thread" and leaving a
//! private thread (`ThreadContextMenu.tsx`, `ConfirmModal`).

use flaxative_core::chat::thread_admin::{ThreadMenuAction, thread_link};
use flaxative_core::chat::{Confirm, ThreadEdit, ThreadNotifyLevel};
use flaxative_core::selectors::thread_menu;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::Snowflake;
use iced::Point;

use crate::Element;
use crate::widgets::context_menu::{self, Item, Menu};
use crate::widgets::{button as buttons, modal};

/// `MARK_AS_READ_DESCRIPTOR`.
pub const MARK_AS_READ: &str = msg!("Mark as read");
pub const OPEN_THREAD: &str = msg!("Open thread");
pub const OPEN_FULL_VIEW: &str = msg!("Open in full view");
pub const MUTE_THREAD: &str = msg!("Mute thread");
pub const UNMUTE_THREAD: &str = msg!("Unmute thread");
pub const NOTIFICATION_SETTINGS: &str = msg!("Notification settings");
pub const NOTIFY_DEFAULT: &str = msg!("Use channel default");
pub const NOTIFY_ALL: &str = msg!("All messages");
pub const NOTIFY_MENTIONS: &str = msg!("Only @mentions");
pub const NOTIFY_NOTHING: &str = msg!("Nothing");
pub const EDIT_THREAD: &str = msg!("Edit thread");
pub const CLOSE_THREAD: &str = msg!("Close thread");
pub const REOPEN_THREAD: &str = msg!("Open thread again");
pub const LOCK_THREAD: &str = msg!("Lock thread");
pub const UNLOCK_THREAD: &str = msg!("Unlock thread");
pub const JOIN_THREAD: &str = msg!("Join thread");
pub const LEAVE_THREAD: &str = msg!("Leave thread");
pub const DELETE_THREAD: &str = msg!("Delete thread");
pub const COPY_LINK: &str = msg!("Copy link");
pub const COPY_THREAD_ID: &str = msg!("Copy thread ID");
/// `LEAVE_PRIVATE_THREAD_TITLE_DESCRIPTOR`.
pub const LEAVE_PRIVATE_TITLE: &str = msg!("Leave private thread");
/// `CANCEL_DESCRIPTOR`.
pub const CANCEL: &str = msg!("Cancel");

/// The label of a menu item.
#[must_use]
pub const fn label(action: ThreadMenuAction) -> &'static str {
    match action {
        ThreadMenuAction::MarkAsRead => MARK_AS_READ,
        ThreadMenuAction::Open => OPEN_THREAD,
        ThreadMenuAction::OpenFullView => OPEN_FULL_VIEW,
        ThreadMenuAction::Mute => MUTE_THREAD,
        ThreadMenuAction::Unmute => UNMUTE_THREAD,
        ThreadMenuAction::Notifications(_) => NOTIFICATION_SETTINGS,
        ThreadMenuAction::Edit => EDIT_THREAD,
        ThreadMenuAction::Close => CLOSE_THREAD,
        ThreadMenuAction::Reopen => REOPEN_THREAD,
        ThreadMenuAction::Lock => LOCK_THREAD,
        ThreadMenuAction::Unlock => UNLOCK_THREAD,
        ThreadMenuAction::Join => JOIN_THREAD,
        ThreadMenuAction::Leave => LEAVE_THREAD,
        ThreadMenuAction::Delete => DELETE_THREAD,
        ThreadMenuAction::CopyLink => COPY_LINK,
        ThreadMenuAction::CopyId => COPY_THREAD_ID,
    }
}

/// The notification levels of the submenu, in the original's order; `None` is "Use channel
/// default".
pub const LEVELS: [(Option<ThreadNotifyLevel>, &str); 4] = [
    (None, NOTIFY_DEFAULT),
    (Some(ThreadNotifyLevel::AllMessages), NOTIFY_ALL),
    (Some(ThreadNotifyLevel::OnlyMentions), NOTIFY_MENTIONS),
    (Some(ThreadNotifyLevel::NoMessages), NOTIFY_NOTHING),
];

/// Which menu is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The whole thread menu.
    Thread,
    /// The full view's bell: mute and the levels.
    Notifications,
}

/// The open menu.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct State {
    pub thread: Snowflake,
    pub kind: Kind,
    /// Where it opens, in window coordinates.
    pub position: Point,
    pub submenu: Option<usize>,
}

/// What the user did in the menu or in a thread confirm.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// An item was clicked.
    Item(ThreadMenuAction),
    /// A level of the notification submenu; `None` is "Use channel default".
    Level(Option<ThreadNotifyLevel>),
    /// "Copy link" or "Copy thread ID": the shell puts the text on the clipboard.
    Copy(String),
    Submenu(Option<usize>),
    Close,
    /// The confirm's main button.
    Confirm,
    /// The confirm's "Cancel", its X or the backdrop.
    CancelConfirm,
}

/// One row of the menu as plain data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    Action {
        label: &'static str,
        danger: bool,
        action: ThreadMenuAction,
    },
    /// The notification submenu, with the selected level.
    Levels(Option<ThreadNotifyLevel>),
    Separator,
}

/// The rows of the menu `kind` of `thread`, separators between the groups.
#[must_use]
pub fn rows(app: &App, thread: Snowflake, kind: Kind) -> Vec<Row> {
    let items = thread_menu(app, thread);
    let mut rows = Vec::new();
    let mut group = None;
    for item in items {
        let keep = match kind {
            Kind::Thread => true,
            Kind::Notifications => matches!(
                item.action,
                ThreadMenuAction::Mute
                    | ThreadMenuAction::Unmute
                    | ThreadMenuAction::Notifications(_)
            ),
        };
        if !keep {
            continue;
        }
        if group.is_some_and(|group| group != item.group) {
            rows.push(Row::Separator);
        }
        group = Some(item.group);
        match item.action {
            ThreadMenuAction::Notifications(level) if kind == Kind::Thread => {
                rows.push(Row::Levels(level));
            }
            // The bell's dropdown lists the levels as its second group.
            ThreadMenuAction::Notifications(_) => {
                rows.push(Row::Separator);
                rows.extend(LEVELS.iter().map(|(option, label)| Row::Action {
                    label,
                    danger: false,
                    action: ThreadMenuAction::Notifications(*option),
                }));
            }
            action => rows.push(Row::Action {
                label: label(action),
                danger: item.danger,
                action,
            }),
        }
    }
    rows
}

/// The level selected in the menu of `thread` (from the store's flags).
fn current_level(app: &App, thread: Snowflake) -> Option<ThreadNotifyLevel> {
    thread_menu(app, thread)
        .into_iter()
        .find_map(|item| match item.action {
            ThreadMenuAction::Notifications(level) => Some(level),
            _ => None,
        })
        .flatten()
}

/// What happens when `message` is sent while `state` is open: the store's actions, and
/// whether the settings modal opens for the thread.
pub struct Outcome {
    pub actions: Vec<UserAction>,
    pub edit: Option<Snowflake>,
}

/// Applies a menu message; the menu closes after any item.
pub fn update(state: &mut Option<State>, message: Message, app: &App) -> Outcome {
    let mut outcome = Outcome {
        actions: Vec::new(),
        edit: None,
    };
    match message {
        Message::Submenu(index) => {
            if let Some(open) = state.as_mut() {
                open.submenu = index;
            }
        }
        Message::Close | Message::Copy(_) => *state = None,
        Message::Confirm => outcome.actions = confirm_action(app).into_iter().collect(),
        Message::CancelConfirm => outcome.actions.push(UserAction::CloseConfirm),
        Message::Level(level) => {
            if let (Some(open), Some(level)) = (state.take(), level) {
                outcome.actions.push(UserAction::SetThreadNotifications {
                    thread_id: open.thread,
                    level,
                });
            }
        }
        Message::Item(ThreadMenuAction::Notifications(level)) => {
            return update(state, Message::Level(level), app);
        }
        Message::Item(action) => {
            let Some(open) = state.take() else {
                return outcome;
            };
            let thread_id = open.thread;
            let edit = |edit| UserAction::EditThread { thread_id, edit };
            match action {
                ThreadMenuAction::MarkAsRead => {
                    outcome.actions.push(UserAction::MarkRead(thread_id))
                }
                ThreadMenuAction::Open => outcome.actions.extend(open_in_panel(app, thread_id)),
                ThreadMenuAction::OpenFullView => {
                    outcome.actions.push(UserAction::OpenThreadFull(thread_id));
                }
                ThreadMenuAction::Mute | ThreadMenuAction::Unmute => {
                    outcome.actions.push(UserAction::MuteThread {
                        thread_id,
                        muted: action == ThreadMenuAction::Mute,
                    });
                }
                ThreadMenuAction::Edit => outcome.edit = Some(thread_id),
                ThreadMenuAction::Close => outcome.actions.push(edit(ThreadEdit::Close)),
                ThreadMenuAction::Reopen => outcome.actions.push(edit(ThreadEdit::Reopen)),
                ThreadMenuAction::Lock => outcome.actions.push(edit(ThreadEdit::Lock)),
                ThreadMenuAction::Unlock => outcome.actions.push(edit(ThreadEdit::Unlock)),
                ThreadMenuAction::Join => outcome.actions.push(UserAction::JoinThread(thread_id)),
                ThreadMenuAction::Leave => outcome.actions.push(UserAction::LeaveThread {
                    thread_id,
                    confirmed: false,
                }),
                ThreadMenuAction::Delete => outcome.actions.push(UserAction::DeleteThread {
                    thread_id,
                    confirmed: false,
                }),
                // The view sends `Copy` with the text instead.
                ThreadMenuAction::CopyLink
                | ThreadMenuAction::CopyId
                | ThreadMenuAction::Notifications(_) => {}
            }
        }
    }
    outcome
}

/// `openThread`: the thread in the side panel next to its parent.
#[must_use]
pub fn open_in_panel(app: &App, thread: Snowflake) -> Vec<UserAction> {
    let parent = app
        .chat
        .threads
        .by_id
        .get(&thread)
        .and_then(|thread| thread.parent_id);
    let mut actions = Vec::new();
    if let Some(parent) = parent.filter(|parent| app.ui.selected_channel != Some(*parent)) {
        actions.push(UserAction::SelectChannel(parent));
    }
    actions.push(UserAction::OpenThread(thread));
    actions
}

/// `base` with the menu of `state` open over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    state: &State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let thread = state.thread;
    let selected = current_level(app, thread);
    let link = thread_link(app, thread);
    let items = rows(app, thread, state.kind)
        .into_iter()
        .map(|row| match row {
            Row::Separator => Item::Separator,
            Row::Levels(level) => Item::Submenu {
                label: t(NOTIFICATION_SETTINGS).to_owned(),
                on_press: None,
                items: LEVELS
                    .iter()
                    .map(|(option, label)| Item::Toggle {
                        label: t(label).to_owned(),
                        checked: *option == level,
                        on_toggle: wrap(Message::Level(*option)),
                    })
                    .collect(),
            },
            Row::Action {
                label,
                danger,
                action,
            } => {
                let message = match action {
                    ThreadMenuAction::CopyLink => Message::Copy(link.clone().unwrap_or_default()),
                    ThreadMenuAction::CopyId => Message::Copy(thread.to_string()),
                    other => Message::Item(other),
                };
                match action {
                    ThreadMenuAction::Notifications(option) => Item::Toggle {
                        label: t(label).to_owned(),
                        checked: option == selected,
                        on_toggle: wrap(message),
                    },
                    _ => Item::Action {
                        label: t(label).to_owned(),
                        on_press: wrap(message),
                        danger,
                        hint: None,
                        disabled: false,
                        icon: None,
                    },
                }
            }
        })
        .collect();
    let on_submenu = wrap.clone();
    context_menu::view(
        base,
        Menu {
            items,
            anchor: state.position,
            open_submenu: state.submenu,
            on_submenu: Box::new(move |index| on_submenu(Message::Submenu(index))),
            on_close: wrap(Message::Close),
        },
    )
}

/// A thread confirm of the store, as plain data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmModel {
    pub thread_id: Snowflake,
    pub title: String,
    pub body: String,
    pub button: &'static str,
}

fn thread_name(app: &App, thread: Snowflake) -> String {
    app.chat
        .threads
        .by_id
        .get(&thread)
        .and_then(|thread| thread.name.clone())
        .unwrap_or_default()
}

/// The thread confirm the store waits on, if any.
#[must_use]
pub fn confirm(app: &App) -> Option<ConfirmModel> {
    match app.chat.confirm.as_ref()? {
        Confirm::DeleteThread { thread_id } => Some(ConfirmModel {
            thread_id: *thread_id,
            title: t(DELETE_THREAD).to_owned(),
            body: tf!(
                msg!("Are you sure you want to delete {threadName}? This cannot be undone."),
                threadName = thread_name(app, *thread_id)
            ),
            button: DELETE_THREAD,
        }),
        Confirm::LeaveThread { thread_id } => Some(ConfirmModel {
            thread_id: *thread_id,
            title: t(LEAVE_PRIVATE_TITLE).to_owned(),
            body: tf!(
                msg!(
                    "Leave {threadName}? It's private, so you can only come back if someone adds \
                     you again."
                ),
                threadName = thread_name(app, *thread_id)
            ),
            button: LEAVE_THREAD,
        }),
        _ => None,
    }
}

/// What the confirm's main button asks of the store.
fn confirm_action(app: &App) -> Option<UserAction> {
    match app.chat.confirm.as_ref()? {
        Confirm::DeleteThread { thread_id } => Some(UserAction::DeleteThread {
            thread_id: *thread_id,
            confirmed: true,
        }),
        Confirm::LeaveThread { thread_id } => Some(UserAction::LeaveThread {
            thread_id: *thread_id,
            confirmed: true,
        }),
        _ => None,
    }
}

/// `base` with the confirm over it.
pub fn confirm_over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: &ConfirmModel,
    wrap: impl Fn(Message) -> M + 'a,
) -> Element<'a, M> {
    let card = modal::card(
        &model.title,
        Some(wrap(Message::CancelConfirm)),
        modal::description(model.body.clone()),
        vec![
            buttons::secondary(t(CANCEL))
                .on_press(wrap(Message::CancelConfirm))
                .into(),
            buttons::primary(t(model.button))
                .style(crate::theme::palette::button::danger)
                .width(iced::Shrink)
                .on_press(wrap(Message::Confirm))
                .into(),
        ],
        modal::SMALL,
    );
    modal::over(base, card, wrap(Message::CancelConfirm))
}
