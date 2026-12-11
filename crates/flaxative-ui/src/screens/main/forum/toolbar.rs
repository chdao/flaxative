//! The search card and the filter row (`ForumToolbar.tsx`).
//!
//! The search card (`ForumSearchCard`, `:145-235`): the magnifying glass, the search box
//! ("Search or create a post..." when the user may post, else "Search posts"; 100
//! characters), its clear X and "New post"; while something is typed, the footer with the
//! search's state, "Clear" and the Shift+Enter hint. Shift+Enter opens the composer with the
//! text as its title. When the instance has no post search, the box is a spacer.
//!
//! The filter row (`ForumFilterRow`, `:237-333`): the "Sort & view" pill that opens the
//! [`sort_popout`](super::sort_popout) (naming a non-default archived-post filter, #780), then, when the forum has tags, a divider, one pill per
//! tag and "Clear" while some are selected.

use flaxative_core::App;
use flaxative_core::UserAction;
use flaxative_core::chat::ForumAction;
use flaxative_core::chat::forums::SearchBoxState;
use flaxative_core::selectors::ForumViewModel;
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::Snowflake;
use iced::widget::{Row, button, column, container, row, rule, space, text, text_input};
use iced::{Center, Fill, Padding, Pixels, Rectangle, border};

use super::{State, glyph, small_button, tags};
use crate::Element;
use crate::screens::main::media;
use crate::theme::Theme;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::IconName;
use crate::widgets::popout;

/// `SEARCH_FOR_POSTS_DESCRIPTOR`: the placeholder when the user may post.
pub const SEARCH_OR_CREATE: &str = msg!("Search or create a post...");
/// `SEARCH_POSTS_DESCRIPTOR`: the placeholder otherwise.
pub const SEARCH_POSTS: &str = msg!("Search posts");
/// `NEW_POST_DESCRIPTOR`.
pub const NEW_POST: &str = msg!("New post");
/// `SEARCHING_POSTS_DESCRIPTOR`.
pub const SEARCHING: &str = msg!("Searching...");
/// `NO_MATCHING_POSTS_SHORT_DESCRIPTOR`.
pub const NO_MATCHING: &str = msg!("No matching posts");
/// `CLEAR_TAGS_DESCRIPTOR`: the footer's link and the tag row's button.
pub const CLEAR: &str = msg!("Clear");
/// `CREATE_POST_SHORTCUT_HINT_DESCRIPTOR`, after the Shift+Enter key caps.
pub const SHORTCUT_HINT: &str = msg!("to create a post");
/// `SORT_AND_VIEW_DESCRIPTOR`.
pub const SORT_AND_VIEW: &str = msg!("Sort & view");
/// `CANCEL_POST_DESCRIPTOR`: the composer's X.
pub const DISCARD_POST: &str = msg!("Discard post");
/// `THREAD_SEARCH_NAME_MAX_LENGTH`.
pub const QUERY_MAX: usize = 100;
/// The search box's widget id.
pub const SEARCH_ID: &str = "forum-search";

/// `.entryCard { border-radius: 0.5rem }`.
const CARD_RADIUS: f32 = 8.0;
/// `.entryRow { min-height: 3rem; padding-block: 0.375rem; padding-inline: 0.75rem 0.375rem }`.
const ROW_HEIGHT: f32 = 48.0;
const ROW_PADDING: Padding = Padding {
    top: 6.0,
    right: 6.0,
    bottom: 6.0,
    left: 12.0,
};
/// `.entryInput { height: 2.125rem; font-size: 0.9375rem; line-height: 1.25rem }`.
const INPUT_HEIGHT: f32 = 34.0;
const INPUT_SIZE: f32 = 15.0;
/// `.clearButton { width: 1.75rem; height: 1.75rem; border-radius: 0.375rem }`.
const CLEAR_BUTTON: f32 = 28.0;
/// `.entryFooter { padding: 0.5rem 0.75rem; font-size: 0.8125rem; line-height: 1rem }`.
const FOOTER_PADDING: Padding = Padding {
    top: 8.0,
    right: 12.0,
    bottom: 8.0,
    left: 12.0,
};
const FOOTER_SIZE: f32 = 13.0;
const FOOTER_LINE: f32 = 16.0;
/// `.filterRow { gap: 0.5rem }`.
const FILTER_GAP: f32 = 8.0;
/// `.filterPill { border-radius: 1rem }`.
const PILL_RADIUS: f32 = 16.0;

/// What the user did in the search card or the filter row.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The search box's text changed.
    Search(String),
    /// The X in the box or "Clear" in the footer.
    ClearSearch,
    /// Enter in the box: with Shift, the composer opens.
    Submit,
    /// "New post".
    NewPost,
    /// The "Sort & view" pill, at these bounds (window coordinates).
    OpenSort(Rectangle),
    /// A tag pill of the filter row.
    ToggleTag(Snowflake),
    /// "Clear" after the tag pills.
    ClearTags,
}

/// What the search card's footer says, `None` while nothing is typed.
#[must_use]
pub fn status_text(model: &ForumViewModel) -> Option<String> {
    match model.search.state {
        SearchBoxState::Idle | SearchBoxState::Unavailable => None,
        SearchBoxState::Searching => Some(t(SEARCHING).to_owned()),
        SearchBoxState::Done if model.search.count == 0 => Some(t(NO_MATCHING).to_owned()),
        // `SEARCH_RESULT_COUNT_DESCRIPTOR`.
        SearchBoxState::Done => Some(tf!(
            msg!("{count, plural, one {# matching post} other {# matching posts}}"),
            count = model.search.count
        )),
    }
}

/// The search box's placeholder.
#[must_use]
pub fn placeholder(can_post: bool) -> &'static str {
    t(if can_post {
        SEARCH_OR_CREATE
    } else {
        SEARCH_POSTS
    })
}

/// Applies `message` and says what the store has to be told.
pub fn update(state: &mut State, message: Message, app: &App) -> Vec<UserAction> {
    let forum = |action: ForumAction| vec![UserAction::Forum(action)];
    match message {
        Message::Search(query) => {
            forum(ForumAction::Search(query.chars().take(QUERY_MAX).collect()))
        }
        Message::ClearSearch => forum(ForumAction::ClearSearch),
        Message::Submit => {
            let can_post = super::selected_forum(app)
                .is_some_and(|id| flaxative_core::selectors::forum_view(app, id).can_post);
            if state.shift && can_post {
                new_post(app)
            } else {
                Vec::new()
            }
        }
        Message::NewPost => new_post(app),
        Message::OpenSort(bounds) => {
            state.menu = None;
            state.sort_open = Some(bounds);
            Vec::new()
        }
        Message::ToggleTag(tag) => forum(ForumAction::ToggleTag(tag)),
        Message::ClearTags => forum(ForumAction::ClearTags),
    }
}

/// `onNewPost(query)`: the composer, titled with the search's text when there is one.
fn new_post(app: &App) -> Vec<UserAction> {
    let query = super::selected_forum(app)
        .map(|id| flaxative_core::selectors::forum_view(app, id).search.query)
        .unwrap_or_default();
    let title = query.trim();
    vec![UserAction::Forum(ForumAction::OpenComposer {
        title: (!title.is_empty()).then(|| title.to_owned()),
    })]
}

/// The search card.
pub fn search_card<'a>(model: &ForumViewModel) -> Element<'a, Message> {
    let tertiary = |theme: &Theme| theme.colors().text_tertiary;
    let searching = !model.search.query.trim().is_empty();
    let mut entry = row![].spacing(8).align_y(Center).height(ROW_HEIGHT - 12.0);
    if model.search.state == SearchBoxState::Unavailable {
        entry = entry.push(space().width(Fill));
    } else {
        entry = entry
            .push(glyph(IconName::MagnifyingGlass, 18.0, tertiary))
            .push(
                crate::widgets::text_input::synced_plain(
                    placeholder(model.can_post),
                    &model.search.query,
                )
                .id(SEARCH_ID)
                .on_input(Message::Search)
                .on_submit(Message::Submit)
                .size(INPUT_SIZE)
                .line_height(Pixels(20.0))
                .padding(Padding::from([(INPUT_HEIGHT - 20.0) / 2.0, 0.0]))
                .width(Fill)
                .style(|theme: &Theme, _| text_input::Style {
                    background: iced::Color::TRANSPARENT.into(),
                    border: iced::Border::default(),
                    icon: theme.colors().text_tertiary,
                    placeholder: theme.colors().text_tertiary,
                    value: theme.colors().text_primary,
                    selection: theme.colors().text_selection,
                }),
            );
    }
    if searching {
        entry = entry.push(
            button(container(glyph(IconName::X, 14.0, tertiary)).center(Fill))
                .width(CLEAR_BUTTON)
                .height(CLEAR_BUTTON)
                .padding(0)
                .on_press(Message::ClearSearch)
                .style(crate::theme::palette::button::ghost),
        );
    }
    if model.can_post {
        entry = entry.push(small_button(
            Some(IconName::Plus),
            t(NEW_POST),
            None,
            Some(Message::NewPost),
            true,
            4.0,
        ));
    }
    let mut card = column![container(entry).padding(ROW_PADDING).width(Fill)];
    if searching && let Some(status) = status_text(model) {
        card = card.push(divider()).push(footer(status, model.can_post));
    }
    container(card)
        .width(Fill)
        .style(|theme: &Theme| container::Style {
            // `--form-surface-background`: `--background-tertiary` in the dark theme.
            background: Some(crate::theme::palette::form_surface(theme).into()),
            border: border::rounded(CARD_RADIUS)
                .width(1)
                .color(theme.colors().background_modifier_accent),
            ..container::Style::default()
        })
        .into()
}

/// `.entryFooter`: the status and "Clear", and the Shift+Enter hint when the user may post.
fn footer<'a>(status: String, can_post: bool) -> Element<'a, Message> {
    let muted = |theme: &Theme| text::Style {
        color: Some(theme.colors().text_primary_muted),
    };
    let clear = button(
        text(t(CLEAR))
            .size(FOOTER_SIZE)
            .line_height(Pixels(FOOTER_LINE))
            .font(FONT_SANS_MEDIUM)
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_link),
            }),
    )
    .padding(0)
    .on_press(Message::ClearSearch)
    .style(|_: &Theme, _| button::Style::default());
    let status = row![
        text(status)
            .size(FOOTER_SIZE)
            .line_height(Pixels(FOOTER_LINE))
            .style(muted),
        clear
    ]
    .spacing(8)
    .align_y(Center);
    let mut bar = row![container(status).width(Fill)].align_y(Center);
    if can_post {
        bar = bar.push(
            row![
                key_cap(t(msg!("Shift"))),
                key_cap(t(msg!("Enter"))),
                text(t(SHORTCUT_HINT))
                    .size(FOOTER_SIZE)
                    .line_height(Pixels(FOOTER_LINE))
                    .style(muted),
            ]
            .spacing(6)
            .align_y(Center),
        );
    }
    container(bar).padding(FOOTER_PADDING).width(Fill).into()
}

/// A key of `KeybindHint`.
fn key_cap<'a>(key: &str) -> Element<'a, Message> {
    container(
        text(key.to_owned())
            .size(11)
            .line_height(Pixels(14.0))
            .font(FONT_SANS_SEMIBOLD),
    )
    .padding(Padding::from([1, 5]))
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary_alt.into()),
        text_color: Some(theme.colors().text_primary_muted),
        border: border::rounded(4)
            .width(1)
            .color(theme.colors().background_modifier_accent),
        ..container::Style::default()
    })
    .into()
}

/// The 1 px `--background-modifier-accent` line over the footer.
fn divider<'a>() -> Element<'a, Message> {
    rule::horizontal(1)
        .style(|theme: &Theme| rule::Style {
            color: theme.colors().background_modifier_accent,
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
        .into()
}

/// The filter row.
pub fn filter_row<'a>(
    app: &'a App,
    model: &ForumViewModel,
    media: Option<&'a media::State>,
) -> Element<'a, Message> {
    let sort = popout::trigger(
        small_button(
            Some(IconName::SortAscending),
            &super::sort_popout::pill_label(model),
            Some(IconName::CaretDown),
            None,
            false,
            PILL_RADIUS,
        ),
        Message::OpenSort,
    );
    let mut row = Row::new().spacing(FILTER_GAP).align_y(Center).push(sort);
    if !model.tags.is_empty() {
        // `.filterDivider { width: 0.0625rem; margin: 0.25rem 0.125rem }`.
        row = row.push(
            container(
                container(space())
                    .width(1)
                    .height(26)
                    .style(|theme: &Theme| container::Style {
                        background: Some(theme.colors().background_modifier_accent.into()),
                        ..container::Style::default()
                    }),
            )
            .padding(Padding::from([4, 2])),
        );
        let emoji = super::emoji_images(app, media);
        for pill in &model.tags {
            row = row.push(tags::pill(
                &pill.tag,
                pill.selected,
                Some(Message::ToggleTag(pill.tag.id)),
                emoji,
            ));
        }
        if model.tags.iter().any(|pill| pill.selected) {
            row = row.push(tags::clear_button(Message::ClearTags));
        }
    }
    row.wrap().vertical_spacing(FILTER_GAP).into()
}
