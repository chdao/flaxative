//! Message search (Text chat spec §3.7, §9.7): the [`bar`] in the header with its
//! [`suggestions`] popout, and the [`results`] panel that replaces the member list while a
//! search is open (`fork:fluxer_app/src/features/channel/components/message_search_bar/`,
//! `ChannelSearchResults.tsx`).
//!
//! The query, the results and the indexing poll are the store's (`app.chat.search`); what
//! is only on screen (the suggestions popout, the open sort or scope menu) is [`State`].

pub mod bar;
pub mod results;
pub mod suggestions;

use flaxative_core::chat::search::Suggestion;
use flaxative_core::chat::{SearchAction, SearchScope};
use flaxative_core::{App, UserAction};
use fluxer_proto::Snowflake;

/// The view-local state of the search bar and the results panel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The suggestions popout is open under the bar.
    pub suggesting: bool,
    /// The row of the popout the arrow keys are on (its place in `suggestions::flat`),
    /// `None` until they are pressed (`selectedIndex`, `hasNavigated`; #395).
    pub selected: Option<usize>,
    /// The results panel's sort or scope menu is open.
    pub menu: Option<Menu>,
    /// The pagination's "…" that became a page-number field (`activeEllipsis`, #395).
    pub jump: Option<PageJump>,
    /// The page-number field is to take the keyboard focus, once.
    focus_jump: bool,
}

/// An open page-number field of the results' pagination: its place among the bar's slots,
/// and the page and page count it opened on (another page or count closes it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageJump {
    pub slot: usize,
    pub page: u32,
    pub pages: u32,
}

impl State {
    /// Whether the page-number field is to take the keyboard focus now; once
    /// ([`results::JUMP_ID`]).
    pub fn take_focus(&mut self) -> bool {
        std::mem::take(&mut self.focus_jump)
    }
}

/// The menus of the results panel's header, and the search bar's scope menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Menu {
    Sort,
    Scope,
    /// The search bar's magnifying glass (`handleScopeMenuOpen`, #395).
    BarScope,
}

/// What the user did in the search bar, its popout or the results panel.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The query text changed.
    Edit(String),
    /// Enter: the row the arrow keys are on, else the search.
    Submit,
    /// ↓ (`true`) or ↑ while the popout is open (#395).
    Step(bool),
    /// The bar's X: clear the query and close the results.
    Clear,
    /// A row of the suggestions popout was chosen.
    Pick(Suggestion),
    /// "Clear" of the recent searches (#395).
    ClearRecent,
    /// Escape, or a click outside the popout.
    Dismiss,
    /// A page of the pagination bar.
    Page(u32),
    /// A "…" of the pagination bar, by its slot: the page-number field in its place.
    OpenJump(usize),
    /// The page-number field's Enter (the page typed) or its closing (`None`).
    JumpTo(Option<u32>),
    /// The sort or scope button of the panel's header (again: close it).
    OpenMenu(Menu),
    CloseMenu,
    Sort(results::SortMode),
    Scope(SearchScope),
    /// "Jump" on a result.
    Jump {
        channel_id: Snowflake,
        message_id: Snowflake,
    },
    /// The results panel closes (Escape in the bar with an empty query).
    Close,
    /// Something happened in a result's message (a link, a mention, a picture): what
    /// happens in its row in the channel (`main::update` takes it, #849).
    Row {
        channel_id: Snowflake,
        message_id: Snowflake,
        event: crate::widgets::message_row::Message,
    },
    /// A result was right-clicked at `position` (window coordinates): the message's menu
    /// (`main::update` takes it).
    Menu {
        channel_id: Snowflake,
        message_id: Snowflake,
        position: iced::Point,
    },
}

/// Applies `message` to the view-local state and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let search = |action| vec![UserAction::Search(action)];
    match message {
        Message::Edit(text) => {
            state.suggesting = true;
            state.selected = None;
            search(SearchAction::Edit(text))
        }
        Message::Step(down) => {
            if state.suggesting {
                let sections = suggestions::model(app, &app.chat.search.text);
                state.selected =
                    suggestions::step(state.selected, suggestions::flat(&sections).len(), down);
            }
            Vec::new()
        }
        Message::Submit => {
            // A row chosen with the arrow keys is picked (`shouldAutoSelect`).
            if state.suggesting
                && let Some(at) = state.selected.take()
            {
                let sections = suggestions::model(app, &app.chat.search.text);
                if let Some(suggestion) = suggestions::flat(&sections).get(at) {
                    let suggestion = (*suggestion).clone();
                    return update(state, Message::Pick(suggestion), app);
                }
            }
            state.suggesting = false;
            if app.chat.search.text.trim().is_empty() {
                return Vec::new();
            }
            state.menu = None;
            search(SearchAction::Submit)
        }
        Message::Clear => {
            state.suggesting = false;
            state.menu = None;
            vec![
                UserAction::Search(SearchAction::Edit(String::new())),
                UserAction::Search(SearchAction::Close),
            ]
        }
        Message::Pick(suggestion) => {
            state.selected = None;
            let text = picked(&app.chat.search.text, &suggestion);
            // A filter key keeps the popout open for its value.
            state.suggesting = suggestion.insert.ends_with(':');
            search(SearchAction::Edit(text))
        }
        Message::ClearRecent => {
            state.selected = None;
            search(SearchAction::ClearRecent)
        }
        Message::Dismiss => {
            state.suggesting = false;
            state.selected = None;
            Vec::new()
        }
        Message::OpenJump(slot) => {
            let model = flaxative_core::selectors::search_results(app);
            let items = results::page_items(model.page, model.pages);
            if items.get(slot) == Some(&results::PageItem::Ellipsis) {
                state.jump = Some(PageJump {
                    slot,
                    page: model.page,
                    pages: model.pages,
                });
                state.focus_jump = true;
            }
            Vec::new()
        }
        Message::JumpTo(page) => {
            state.jump = None;
            match page {
                Some(page) => update(state, Message::Page(page), app),
                None => Vec::new(),
            }
        }
        Message::Page(page) => {
            state.jump = None;
            let model = flaxative_core::selectors::search_results(app);
            if model.page == page || page == 0 || page > model.pages {
                return Vec::new();
            }
            search(SearchAction::Page(page))
        }
        Message::OpenMenu(menu) => {
            if menu == Menu::BarScope {
                state.suggesting = false;
                state.selected = None;
            }
            state.menu = if state.menu == Some(menu) {
                None
            } else {
                Some(menu)
            };
            Vec::new()
        }
        // `Row` and `Menu` are the message view's (`main::update` takes them first).
        Message::CloseMenu | Message::Row { .. } | Message::Menu { .. } => {
            state.menu = None;
            Vec::new()
        }
        Message::Sort(mode) => {
            state.menu = None;
            let (by, order) = mode.params();
            search(SearchAction::Sort(by, order))
        }
        Message::Scope(scope) => {
            state.menu = None;
            search(SearchAction::Scope(scope))
        }
        Message::Jump {
            channel_id,
            message_id,
        } => jump(app, channel_id, message_id),
        Message::Close => {
            state.suggesting = false;
            state.menu = None;
            search(SearchAction::Close)
        }
    }
}

/// The query with `suggestion` put in place of the range it replaces (clamped to the text
/// and to character boundaries).
fn picked(text: &str, suggestion: &Suggestion) -> String {
    let boundary = |mut at: usize| {
        at = at.min(text.len());
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        at
    };
    let start = boundary(suggestion.replace.start);
    let end = boundary(suggestion.replace.end).max(start);
    format!("{}{}{}", &text[..start], suggestion.insert, &text[end..])
}

/// What "Jump" to `message_id` of `channel_id` tells the store: open the channel (and its
/// guild, or the DM list) when it is not the one shown, then jump (`goToMessage`). A thread
/// is opened like any channel; the store opens it where threads go. A thread open in the
/// side panel jumps there (`Navigation.threadId === channelId`, #848).
#[must_use]
pub fn jump(app: &App, channel_id: Snowflake, message_id: Snowflake) -> Vec<UserAction> {
    let mut actions = Vec::new();
    let shown = app.ui.selected_channel == Some(channel_id)
        || app.chat.threads.open_panel == Some(channel_id);
    if !shown {
        let guild = app
            .channels
            .by_id
            .get(&channel_id)
            .and_then(|channel| channel.guild_id);
        if app.channels.by_id.contains_key(&channel_id) && app.ui.selected_guild != guild {
            actions.push(UserAction::SelectGuild(guild));
        }
        actions.push(UserAction::SelectChannel(channel_id));
    }
    actions.push(UserAction::JumpToMessage {
        channel_id,
        message_id,
    });
    actions
}
