//! The new-post composer (Text chat spec §18.2.1 "Create", §18.2.2;
//! `fork:fluxer_app/src/features/forum/components/ForumPostComposer.tsx`, `Forum.module.css`
//! `.composer*`): while it is open it takes the search card's place.
//!
//! From top to bottom: the title ("Give your post a title", 1.25 rem semibold, 100
//! characters; Enter moves to the body) with the X ("Discard post"); the body, the channel
//! composer's text box ([`ComposerOptions`]: Enter does not send, no slash commands, no
//! typing, the draft of the forum) with the upload tray above it, or the preview in its
//! place; the cooldown hint and the error; then the bar: "Add images or files", "Add
//! emoji", the [`composer_tags`](super::composer_tags), and at the end "Preview" / "Edit"
//! and "Post". While the post's files go up, their progress cards replace the tray.
//!
//! Everything it shows is the store's (`ForumViewModel::composer` and the forum's draft);
//! the body's text box is the screen's composer state (`messages::State::composer`), which
//! follows the selected channel's draft, and so the forum's. What is open (the tag popout)
//! and where the keyboard goes next are view state ([`State`]).

use std::time::Instant;

use flaxative_core::chat::{FileDialog, ForumAction};
use flaxative_core::selectors::{ForumComposerModel, forum_view};
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t};
use fluxer_proto::Snowflake;
use iced::widget::tooltip::Position;
use iced::widget::{Row, button, column, container, row, space, text, text_input};
use iced::{Center, Fill, Padding, Pixels, Rectangle, border};

use super::{composer_tags, glyph, toolbar};
use crate::Element;
use crate::screens::main::composer::{self as body, ComposerOptions, ComposerView, DraftKey};
use crate::screens::main::media;
use crate::theme::Theme;
use crate::theme::fonts::FONT_SANS_SEMIBOLD;
use crate::theme::icons::IconName;
use crate::widgets::composer::{self as text_area, EDITOR_ID, Key};
use crate::widgets::message_content::file_card::format_size;
use crate::widgets::rich_text;
use crate::widgets::tooltip::tooltip_for;

/// `POST_TITLE_PLACEHOLDER_DESCRIPTOR`.
pub const TITLE_PLACEHOLDER: &str = msg!("Give your post a title");
/// `THREAD_NAME_MAX_LENGTH`.
pub const TITLE_MAX: usize = 100;
/// The title's widget id.
pub const TITLE_ID: &str = "forum-post-title";
/// The body's widget id: the composer's, so the keys typed with nothing focused land in it.
pub const BODY_ID: &str = EDITOR_ID;
/// `ATTACH_MEDIA_DESCRIPTOR`.
pub const ATTACH: &str = msg!("Add images or files");
/// `ADD_EMOJI_DESCRIPTOR`.
pub const ADD_EMOJI: &str = msg!("Add emoji");
/// `PREVIEW_DESCRIPTOR`.
pub const PREVIEW: &str = msg!("Preview");
/// `EDIT_DESCRIPTOR`.
pub const EDIT: &str = msg!("Edit");
/// `PREVIEW_EMPTY_DESCRIPTOR`.
pub const PREVIEW_EMPTY: &str = msg!("Nothing to preview yet.");
/// `POST_DESCRIPTOR`.
pub const POST: &str = msg!("Post");

/// `.composerCard { border-radius: 0.5rem; gap: 0.5rem }`.
const CARD_RADIUS: f32 = 8.0;
const CARD_GAP: f32 = 8.0;
/// `.composerCard { padding-block: 0.75rem 0.5rem; padding-inline: 1rem 0.75rem }`.
const CARD_PADDING: Padding = Padding {
    top: 12.0,
    right: 12.0,
    bottom: 8.0,
    left: 16.0,
};
/// `.composerTitle { font-size: 1.25rem; line-height: 1.75rem; padding: 0.25rem 0 }`.
const TITLE_SIZE: f32 = 20.0;
const TITLE_LINE: f32 = 28.0;
/// `.composerBody`, `.composerPreview { min-height: 3rem }`.
const BODY_MIN_HEIGHT: f32 = 48.0;
/// `.composerPreview { padding: 0.5rem 0.75rem; gap: 0.375rem; border-radius: 0.375rem }`.
const PREVIEW_PADDING: Padding = Padding {
    top: 8.0,
    right: 12.0,
    bottom: 8.0,
    left: 12.0,
};
/// `.composerIconButton { width: 2rem; height: 2rem; border-radius: 0.375rem }`.
const ICON_BUTTON: f32 = 32.0;
const ICON_RADIUS: f32 = 6.0;
/// `.composerBar { gap: 0.5rem; padding-top: 0.5rem; margin-inline: -0.5rem -0.25rem }`;
/// `.composerBarStart`, `.composerBarEnd { gap: 0.25rem }`.
const BAR_GAP: f32 = 8.0;
const BAR_ITEM_GAP: f32 = 4.0;
/// The body text of the preview (`STANDARD_WITHOUT_JUMBO`: the message size).
const PREVIEW_SIZE: f32 = 16.0;
const PREVIEW_LINE: f32 = 22.0;

/// The composer's view state.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// The tag popout, open over "Add tags" at these bounds (window coordinates).
    pub tags_open: Option<Rectangle>,
    /// The widget the keyboard goes to next, once the shell has moved it there.
    focus: Option<&'static str>,
    /// The forum whose composer was open at the last [`sync`](Self::sync).
    open: Option<Snowflake>,
}

impl State {
    /// Follows the store: a composer that opens takes the keyboard into its title
    /// (`titleRef.current?.focus()`); one that closes takes its popout with it.
    pub fn sync(&mut self, app: &App) {
        let open = super::selected_forum(app).filter(|forum| {
            app.chat
                .forums
                .composer
                .as_ref()
                .is_some_and(|composer| composer.forum_id == *forum)
        });
        if open.is_some() && open != self.open {
            self.focus = Some(TITLE_ID);
        }
        if open.is_none() {
            self.tags_open = None;
            self.focus = None;
        }
        self.open = open;
    }

    /// The widget to focus, once.
    pub fn take_focus(&mut self) -> Option<&'static str> {
        self.focus.take()
    }
}

/// What the user did in the composer.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The title's text changed.
    Title(String),
    /// Enter in the title.
    TitleSubmit,
    /// The X ("Discard post").
    Discard,
    /// In the body's text box or its upload tray.
    Body(body::Message),
    /// "Add images or files".
    Attach,
    /// "Add emoji", at these bounds (window coordinates): the main screen opens the picker.
    Emoji(Rectangle),
    /// "Add tags", at these bounds (window coordinates).
    OpenTags(Rectangle),
    /// A click outside the tag popout.
    CloseTags,
    /// A tag of the popout or of the bar.
    Tags(composer_tags::Message),
    /// "Preview" / "Edit".
    Preview,
    /// "Post".
    Post,
    /// "Cancel upload" of the post's files on their way.
    CancelUpload(String),
    /// A link in the preview.
    Link(String),
    /// A spoiler in the preview (it keeps none revealed).
    Spoiler,
}

/// The body's composer set up for the forum post from the core's `composer_context` (#602;
/// `LexicalChannelTextareaContent` with `submitOnEnter={false}`,
/// `enableSlashCommands={false}`, `typingEnabled={false}`, `draftChannelId={draftKey}`): the
/// forum's placeholder, or "You can't send messages in this channel." while the user may
/// not write there, in the forum's own draft.
#[must_use]
pub fn options(app: &App, forum: Snowflake, model: &ForumComposerModel) -> ComposerOptions {
    let context = flaxative_core::selectors::composer::composer_context(app, forum);
    ComposerOptions {
        placeholder: Some(
            context
                .placeholder
                .clone()
                .unwrap_or_else(|| model.placeholder.clone()),
        ),
        draft_key: DraftKey::Other(forum),
        ..ComposerOptions::from_context(&context)
    }
}

/// What the body shows; read-only during a cooldown (`disabled={cooldownSeconds > 0}`).
#[must_use]
pub fn body_view(app: &App, forum: Snowflake, model: &ForumComposerModel) -> ComposerView {
    let mut view = body::model(app, forum, &options(app, forum, model));
    view.can_send &= model.cooldown == 0 && !model.submitting;
    view
}

/// The preview toggle's tooltip: what a click does.
#[must_use]
pub fn preview_label(preview: bool) -> &'static str {
    t(if preview { EDIT } else { PREVIEW })
}

/// The body's text for the preview; `None` when it has nothing to show ("Nothing to
/// preview yet.").
#[must_use]
pub fn preview_text(app: &App, forum: Snowflake) -> Option<String> {
    app.chat
        .composer
        .by_channel
        .get(&forum)
        .map(|draft| draft.text.clone())
        .filter(|text| !text.trim().is_empty())
}

/// `SLOWMODE_COOLDOWN_DESCRIPTOR` while the forum's cooldown runs.
#[must_use]
pub fn cooldown_hint(model: &ForumComposerModel) -> Option<String> {
    (model.cooldown > 0)
        .then(|| flaxative_core::chat::forums::ForumComposerError::Cooldown(model.cooldown).text())
}

/// The progress cards of the post's files while they go up, and the job's nonce for
/// "Cancel upload".
#[must_use]
pub fn upload(
    app: &App,
    forum: Snowflake,
) -> Option<(String, Vec<body::attachments::ProgressRow>)> {
    let job = app
        .chat
        .uploads
        .forum_posts
        .values()
        .filter(|job| job.forum_id == forum)
        .max_by(|a, b| a.nonce.cmp(&b.nonce))?;
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "a fraction for a progress bar"
    )]
    let progress = if job.total == 0 {
        0.0
    } else {
        ((job.sent as f64 / job.total as f64) as f32).clamp(0.0, 1.0)
    };
    let rows = job
        .spec
        .files
        .iter()
        .enumerate()
        .map(|(index, file)| body::attachments::ProgressRow {
            name: job
                .draft
                .attachments
                .get(index)
                .map_or_else(|| file.name.clone(), |sent| sent.filename.clone()),
            size: format_size(file.size),
            progress,
            failed: false,
        })
        .collect();
    Some((job.nonce.clone(), rows))
}

/// Applies `message` and says what the store has to be told. `body` is the text box's
/// state (the screen's composer); without it, what happens in the body is dropped. `now`
/// times the tray's double clicks.
pub fn update(
    state: &mut State,
    body: Option<&mut body::State>,
    message: Message,
    app: &App,
    now: Instant,
) -> Vec<UserAction> {
    let Some(forum) = super::selected_forum(app) else {
        return Vec::new();
    };
    let Some(model) = forum_view(app, forum).composer else {
        return Vec::new();
    };
    let store = |action: ForumAction| vec![UserAction::Forum(action)];
    match message {
        Message::Title(title) => store(ForumAction::ComposerTitle(
            title.chars().take(TITLE_MAX).collect(),
        )),
        // `onKeyDown`: Enter moves to the body.
        Message::TitleSubmit => {
            state.focus = Some(BODY_ID);
            Vec::new()
        }
        Message::Discard => {
            state.tags_open = None;
            store(ForumAction::CloseComposer)
        }
        // `submitOnEnter={false}`, `enableEditLast={false}`.
        Message::Body(body::Message::TextArea(text_area::Message::Key(
            Key::Send | Key::EditLast,
        ))) => Vec::new(),
        Message::Body(message) => body
            .map(|body| body::update(body, message, app, forum, now))
            .unwrap_or_default(),
        Message::Attach => vec![UserAction::OpenFileDialog(FileDialog::Attach {
            channel_id: forum,
        })],
        // The expression picker is the main screen's (`main::update`).
        Message::Emoji(_) | Message::Spoiler => Vec::new(),
        Message::OpenTags(anchor) => {
            state.tags_open = match state.tags_open {
                Some(_) => None,
                None => Some(anchor),
            };
            Vec::new()
        }
        Message::CloseTags => {
            state.tags_open = None;
            Vec::new()
        }
        Message::Tags(message) => composer_tags::update(&model, message),
        Message::Preview => store(ForumAction::ComposerPreview(!model.preview)),
        Message::Post if model.can_submit => store(ForumAction::SubmitPost),
        Message::Post => Vec::new(),
        Message::CancelUpload(nonce) => vec![UserAction::CancelUpload { nonce }],
        Message::Link(url) => url::Url::parse(&url)
            .map(|url| vec![UserAction::OpenUrl(url)])
            .unwrap_or_default(),
    }
}

/// The composer card of `forum`.
pub fn view<'a>(
    app: &'a App,
    model: &ForumComposerModel,
    text_box: &'a body::State,
    media: Option<&'a media::State>,
    forum: Snowflake,
) -> Element<'a, Message> {
    let head = row![
        crate::widgets::text_input::synced_plain(t(TITLE_PLACEHOLDER), &model.title)
            .id(TITLE_ID)
            .on_input(Message::Title)
            .on_submit(Message::TitleSubmit)
            .size(TITLE_SIZE)
            .line_height(Pixels(TITLE_LINE))
            .font(FONT_SANS_SEMIBOLD)
            .padding(Padding::from([4.0, 0.0]))
            .width(Fill)
            .style(|theme: &Theme, _| text_input::Style {
                background: iced::Color::TRANSPARENT.into(),
                border: iced::Border::default(),
                icon: theme.colors().text_tertiary,
                placeholder: theme.colors().text_tertiary,
                value: theme.colors().text_primary,
                selection: theme.colors().text_selection,
            }),
        icon_button(
            IconName::X,
            18.0,
            t(toolbar::DISCARD_POST),
            Some(Message::Discard),
            false
        ),
    ]
    .spacing(8)
    .align_y(iced::alignment::Vertical::Top);

    let mut card = column![head].spacing(CARD_GAP);
    if let Some((nonce, rows)) = upload(app, forum) {
        card = card.push(body::attachments::progress_view(
            &rows,
            &Message::CancelUpload(nonce),
        ));
    }
    if model.preview {
        card = card.push(preview(app, forum));
    } else {
        let view = body_view(app, forum, model);
        // The popup and the tray go into a column of their own that is always there, so the
        // body's editor keeps its place in the widget tree (and the keyboard) when they
        // come and go (#664, as the message composer's #661).
        let mut above = column![].spacing(CARD_GAP);
        let mut any = false;
        if let Some(popup) = body::popup(app, &view, media) {
            above = above.push(popup.map(Message::Body));
            any = true;
        }
        let previews = media.map(|media| &media.previews);
        if let Some(tray) =
            body::attachments::view_with(&view.attachments, text_box.tray(), previews)
        {
            above = above.push(tray.map(|message| Message::Body(body::Message::Tray(message))));
            any = true;
        }
        let gap = if any { CARD_GAP } else { 0.0 };
        // `.composerBody { min-height: 3rem }`.
        card = card.push(column![
            above.padding(Padding {
                bottom: gap,
                ..Padding::ZERO
            }),
            iced::widget::stack![
                space().width(Fill).height(BODY_MIN_HEIGHT),
                body::editor(app, text_box, &view, BODY_ID).map(Message::Body),
            ]
        ]);
    }
    if let Some(hint) = cooldown_hint(model) {
        card = card.push(composer_tags::hint(hint));
    }
    if let Some(error) = &model.error {
        card = card.push(
            text(error.clone())
                .size(13)
                .line_height(Pixels(18.0))
                .style(|theme: &Theme| text::Style {
                    color: Some(theme.colors().status_danger),
                }),
        );
    }
    card = card.push(bar(app, model, media));
    container(card)
        .width(Fill)
        .padding(CARD_PADDING)
        .style(|theme: &Theme| container::Style {
            // `--form-surface-background`: `--background-tertiary` in the dark theme.
            background: Some(crate::theme::palette::form_surface(theme).into()),
            text_color: Some(theme.colors().text_primary),
            border: border::rounded(CARD_RADIUS)
                .width(1)
                .color(theme.colors().background_modifier_accent_focus),
            ..container::Style::default()
        })
        .into()
}

/// `.composerPreview`: "Preview" over the body as Markdown, or "Nothing to preview yet."
fn preview<'a>(app: &'a App, forum: Snowflake) -> Element<'a, Message> {
    let label = text(t(PREVIEW))
        .size(12)
        .line_height(Pixels(16.0))
        .font(FONT_SANS_SEMIBOLD)
        .style(|theme: &Theme| text::Style {
            color: Some(theme.colors().text_primary_muted),
        });
    let content: Element<'a, Message> = match preview_text(app, forum) {
        Some(source) => markdown(app, &source),
        None => composer_tags::hint(t(PREVIEW_EMPTY).to_owned()),
    };
    let inner = column![label, content].spacing(6);
    // `.composerPreview { min-height: 3rem }`, its padding included.
    let inner = iced::widget::stack![
        space()
            .width(Fill)
            .height(BODY_MIN_HEIGHT - PREVIEW_PADDING.top - PREVIEW_PADDING.bottom),
        inner
    ];
    container(inner)
        .width(Fill)
        .padding(PREVIEW_PADDING)
        .style(|theme: &Theme| container::Style {
            text_color: Some(theme.colors().text_primary),
            // A dashed border in the original; iced draws it solid.
            border: border::rounded(ICON_RADIUS)
                .width(1)
                .color(theme.colors().background_modifier_accent),
            ..container::Style::default()
        })
        .into()
}

/// The body as `SafeMarkdown` draws it, mentions and channels resolved from the store.
fn markdown<'a>(app: &'a App, source: &str) -> Element<'a, Message> {
    let nodes = rich_text::parse_message(source);
    let resolve_user =
        |id: Snowflake| flaxative_core::selectors::members::display_name(app, id, None);
    let resolve_channel = |id: Snowflake| {
        app.channels
            .by_id
            .get(&id)
            .and_then(|channel| channel.name.clone())
            .unwrap_or_else(|| "unknown".to_owned())
    };
    let resolve_role = |_: Snowflake| String::new();
    let resolve_role_color = |_: Snowflake| None;
    let revealed = std::collections::BTreeSet::new();
    let ctx = rich_text::RenderCtx {
        resolve_user: &resolve_user,
        resolve_channel: &resolve_channel,
        resolve_role: &resolve_role,
        resolve_role_color: &resolve_role_color,
        revealed_spoilers: &revealed,
        utc_offset: app.utc_offset(),
        // The store's clock, for relative `<t:…:R>` timestamps.
        now_unix: app.notif_settings.now().unix_millis() / 1000,
        // Emoji are drawn as the system font's glyphs, as in the guidelines.
        emoji: None,
        animate_emoji: false,
        // Not message text: the default size, the account's time formats and Visual
        // switches.
        display: rich_text::TextDisplay::markup(app),
    };
    rich_text::rich_text_sized(&nodes, &ctx, PREVIEW_SIZE, PREVIEW_LINE).map(
        |message| match message {
            rich_text::Message::LinkClicked(url) => Message::Link(url),
            rich_text::Message::SpoilerToggled(_)
            | rich_text::Message::UserMenu { .. }
            | rich_text::Message::UserPopout { .. }
            | rich_text::Message::Select(_) => Message::Spoiler,
        },
    )
}

/// `.composerBar`: attach, emoji and the tags at the start; preview and "Post" at the end;
/// a line above.
fn bar<'a>(
    app: &'a App,
    model: &ForumComposerModel,
    media: Option<&'a media::State>,
) -> Element<'a, Message> {
    let mut start = Row::new()
        .spacing(BAR_ITEM_GAP)
        .align_y(Center)
        .push(icon_button(
            IconName::ImageSquareBold,
            20.0,
            t(ATTACH),
            Some(Message::Attach),
            false,
        ))
        .push(crate::widgets::popout::trigger(
            icon_button(IconName::SmileyBold, 20.0, t(ADD_EMOJI), None, false),
            Message::Emoji,
        ));
    if !model.tags.is_empty() {
        start = start.push(composer_tags::bar(
            model,
            super::emoji_images(app, media),
            Message::OpenTags,
            Message::Tags,
        ));
    }
    let end = row![
        icon_button(
            IconName::EyeBold,
            20.0,
            preview_label(model.preview),
            Some(Message::Preview),
            model.preview,
        ),
        post_button(model.can_submit),
    ]
    .spacing(BAR_ITEM_GAP)
    .align_y(Center);
    let content = row![container(start.wrap()).width(Fill), end]
        .spacing(BAR_GAP)
        .align_y(Center);
    let line = container(space())
        .width(Fill)
        .height(1)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        });
    column![
        line,
        container(content).padding(Padding {
            top: 8.0,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        })
    ]
    .into()
}

/// `.composerIconButton`: a 2 rem square, the icon in `--text-tertiary` (`--text-primary`
/// on hover, and on `--background-modifier-selected` while `active`), its tooltip above.
/// Without `on_press` it is drawn enabled: a popout trigger around it takes the click.
fn icon_button<'a>(
    icon: IconName,
    size: f32,
    label: &str,
    on_press: Option<Message>,
    active: bool,
) -> Element<'a, Message> {
    let inert = on_press.is_none();
    let button = button(
        container(glyph(icon, size, |theme: &Theme| {
            theme.colors().text_tertiary
        }))
        .center(Fill),
    )
    .width(ICON_BUTTON)
    .height(ICON_BUTTON)
    .padding(0)
    .style(move |theme: &Theme, status| {
        let colors = theme.colors();
        let hovered = !inert && matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if active {
                Some(colors.background_modifier_selected.into())
            } else if hovered {
                Some(colors.background_modifier_hover.into())
            } else {
                None
            },
            text_color: if active || hovered {
                colors.text_primary
            } else {
                colors.text_tertiary
            },
            border: border::rounded(ICON_RADIUS),
            ..button::Style::default()
        }
    });
    let button: Element<'a, Message> = match on_press {
        Some(message) => button.on_press(message).into(),
        None => button.into(),
    };
    tooltip_for(button, label, Position::Top).into()
}

/// "Post": `Button small fitContent`, disabled until the post is ready.
fn post_button<'a>(enabled: bool) -> Element<'a, Message> {
    button(
        container(
            text(t(POST))
                .size(13)
                .line_height(Pixels(18.0))
                .font(FONT_SANS_SEMIBOLD),
        )
        .center_y(Fill),
    )
    .height(34)
    .padding(Padding::from([6, 12]))
    .style(crate::theme::palette::button::primary)
    .on_press_maybe(enabled.then_some(Message::Post))
    .into()
}
