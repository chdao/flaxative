//! "Edit tags" (`ForumPostTagsModal.tsx` with `ForumTagPicker`): a small modal with the
//! forum's tag pills (moderated ones only for moderators, at most five chosen) and the hint
//! "You can pick up to 5 tags."; "Save" sends the post's new `applied_tags`, "Cancel" (or a
//! click beside it) closes it.

use flaxative_core::chat::ForumAction;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::ForumTag;
use fluxer_proto::{Permissions, Snowflake};
use iced::Pixels;
use iced::widget::{Row, column, text};

use super::{EDIT_TAGS, tags};
use crate::Element;
use crate::screens::main::media;
use crate::theme::Theme;
use crate::widgets::modal;

/// `MAX_APPLIED_TAGS_PER_THREAD`.
pub const MAX_TAGS: usize = 5;
/// `CANCEL_DESCRIPTOR`.
pub const CANCEL: &str = msg!("Cancel");
/// `SAVE_DESCRIPTOR`.
pub const SAVE: &str = msg!("Save");
/// `Modal.Root size="small"`.
const WIDTH: f32 = 440.0;

/// `TAG_LIMIT_DESCRIPTOR` with five.
#[must_use]
pub fn limit_hint() -> String {
    tf!(msg!("You can pick up to {count} tags."), count = MAX_TAGS)
}

/// The modal while it is open: the post and the tags chosen so far.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub post: Snowflake,
    pub selected: Vec<Snowflake>,
}

impl State {
    /// The modal for `post`, starting from its tags; `None` for a post the store does not
    /// know.
    #[must_use]
    pub fn open(app: &App, post: Snowflake) -> Option<Self> {
        let thread = app.chat.threads.by_id.get(&post)?;
        super::forum_of(app, post)?;
        Some(Self {
            post,
            selected: thread.applied_tags.clone(),
        })
    }
}

/// A tag of the picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagModel {
    pub tag: ForumTag,
    pub selected: bool,
    /// Moderated without MANAGE_THREADS, or five are chosen and it is not one of them.
    pub disabled: bool,
}

/// What the modal shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub tags: Vec<TagModel>,
}

/// The picker of `state`; `None` when the post or its forum is gone (the modal closes).
#[must_use]
pub fn model(app: &App, state: &State) -> Option<Model> {
    let forum = app.channels.by_id.get(&super::forum_of(app, state.post)?)?;
    let me = app.session.user()?.id;
    let moderator = app
        .guilds
        .permissions_in(me, forum)
        .contains(Permissions::MANAGE_THREADS);
    let full = state.selected.len() >= MAX_TAGS;
    Some(Model {
        tags: forum
            .available_tags
            .iter()
            .map(|tag| {
                let selected = state.selected.contains(&tag.id);
                TagModel {
                    tag: tag.clone(),
                    selected,
                    disabled: (tag.moderated && !moderator) || (!selected && full),
                }
            })
            .collect(),
    })
}

/// What the user did in the modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    Toggle(Snowflake),
    Save,
    Cancel,
}

/// Applies `message`; "Save" closes the modal and sends the tags.
pub fn update(state: &mut Option<State>, message: Message) -> Vec<UserAction> {
    match message {
        Message::Toggle(tag) => {
            if let Some(state) = state {
                if let Some(at) = state.selected.iter().position(|id| *id == tag) {
                    state.selected.remove(at);
                } else if state.selected.len() < MAX_TAGS {
                    state.selected.push(tag);
                }
            }
            Vec::new()
        }
        Message::Save => state
            .take()
            .map(|state| {
                vec![UserAction::Forum(ForumAction::EditPostTags {
                    post_id: state.post,
                    tags: state.selected,
                })]
            })
            .unwrap_or_default(),
        Message::Cancel => {
            *state = None;
            Vec::new()
        }
    }
}

/// `base` with the modal over it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    model: Model,
    app: &'a App,
    media: Option<&'a media::State>,
    on: impl Fn(Message) -> M + Copy + 'a,
) -> Element<'a, M> {
    let images = super::emoji_images(app, media);
    let mut pills = Row::new().spacing(6);
    for tag in &model.tags {
        pills = pills.push(tags::pill_with(
            &tag.tag,
            tag.selected,
            Some(on(Message::Toggle(tag.tag.id))),
            tag.disabled,
            images,
        ));
    }
    let content = column![
        pills.wrap().vertical_spacing(6),
        text(limit_hint())
            .size(12)
            .line_height(Pixels(16.0))
            .style(|theme: &Theme| text::Style {
                color: Some(theme.colors().text_primary_muted),
            }),
    ]
    .spacing(8);
    let footer = vec![
        crate::widgets::button::secondary(t(CANCEL))
            .on_press(on(Message::Cancel))
            .into(),
        crate::widgets::button::primary(t(SAVE))
            .on_press(on(Message::Save))
            .into(),
    ];
    let card = modal::card(
        t(EDIT_TAGS),
        Some(on(Message::Cancel)),
        content.into(),
        footer,
        WIDTH,
    );
    modal::over(base, card, on(Message::Cancel))
}
