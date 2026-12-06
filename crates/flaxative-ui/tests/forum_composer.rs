//! The new forum post composer (Text chat 46, spec §18.2.1 "Create", §18.2.2): the title's
//! Enter, when "Post" is enabled, the tag picker's limit and "Required", the preview toggle,
//! the media channel's placeholder and error, "Post" and "Discard post". Models only: no
//! renderer, so these run on Windows too.

mod common;

use std::time::Instant;

use common::{GALLERY, IDEAS, forum_app, user};
use flaxative_core::chat::{FileDialog, FileRef, FileSource, ForumAction};
use flaxative_core::selectors::forum_view;
use flaxative_core::{ApiRequest, App, CoreEvent, Effect, UserAction};
use flaxative_ui::screens::main::composer as body;
use flaxative_ui::screens::main::forum::composer::{self, Message, State};
use flaxative_ui::screens::main::forum::{self, composer_tags};
use flaxative_ui::widgets::composer::{EDITOR_ID, Key};
use fluxer_proto::Snowflake;
use fluxer_proto::models::ForumTag;

/// The tags of "ideas".
const BUG: Snowflake = Snowflake(1_554_245_923_565_994_001);
const FEATURE: Snowflake = Snowflake(1_554_245_923_565_994_002);
const DESIGN: Snowflake = Snowflake(1_554_245_923_565_994_003);
const ANNOUNCEMENT: Snowflake = Snowflake(1_554_245_923_565_994_004);

/// `UserAction` has no `PartialEq`: compare what `Debug` prints.
fn same(actual: Vec<UserAction>, expected: Vec<UserAction>) {
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
}

fn apply(app: &mut App, actions: Vec<UserAction>) -> Vec<Effect> {
    actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect()
}

/// `forum` with its composer open.
fn composing(forum: Snowflake) -> App {
    let mut app = forum_app(forum);
    user(
        &mut app,
        UserAction::Forum(ForumAction::OpenComposer { title: None }),
    );
    app
}

fn model(app: &App, forum: Snowflake) -> flaxative_core::selectors::ForumComposerModel {
    forum_view(app, forum)
        .composer
        .expect("the composer is open")
}

fn send(state: &mut State, body: &mut body::State, message: Message, app: &App) -> Vec<UserAction> {
    composer::update(state, Some(body), message, app, Instant::now())
}

fn file(id: u64, name: &str, content_type: &str) -> FileRef {
    FileRef {
        id,
        source: FileSource::Text(String::new()),
        name: name.to_owned(),
        size: 1024,
        content_type: content_type.to_owned(),
    }
}

#[test]
fn title_enter_moves_to_body() {
    let mut app = forum_app(IDEAS);
    let mut state = State::default();
    let mut body = body::State::default();
    // The composer opening takes the focus into its title.
    state.sync(&app);
    assert_eq!(state.take_focus(), None);
    user(
        &mut app,
        UserAction::Forum(ForumAction::OpenComposer { title: None }),
    );
    state.sync(&app);
    assert_eq!(state.take_focus(), Some(composer::TITLE_ID));
    state.sync(&app);
    assert_eq!(state.take_focus(), None);
    // Typing in the title tells the store, cut to 100 characters.
    let long = "x".repeat(150);
    let actions = send(&mut state, &mut body, Message::Title(long), &app);
    same(
        actions.clone(),
        vec![UserAction::Forum(ForumAction::ComposerTitle(
            "x".repeat(100),
        ))],
    );
    apply(&mut app, actions);
    assert_eq!(model(&app, IDEAS).title.len(), 100);
    // Enter in the title sends nothing and moves to the body.
    assert!(send(&mut state, &mut body, Message::TitleSubmit, &app).is_empty());
    assert_eq!(state.take_focus(), Some(EDITOR_ID));
    assert_eq!(composer::TITLE_PLACEHOLDER, "Give your post a title");
    assert_eq!(composer::TITLE_MAX, 100);
}

#[test]
fn post_enabled_rules() {
    let mut app = composing(IDEAS);
    let mut state = State::default();
    let mut body = body::State::default();
    body.sync(&app, IDEAS);
    // Nothing yet.
    assert!(!model(&app, IDEAS).can_submit);
    // A title alone: no content.
    let actions = send(
        &mut state,
        &mut body,
        Message::Title("Dark mode".to_owned()),
        &app,
    );
    apply(&mut app, actions);
    assert!(!model(&app, IDEAS).can_submit);
    // Text in the body (as the text box tells the store).
    user(
        &mut app,
        UserAction::ComposerEdited {
            channel_id: IDEAS,
            text: "Please add a dark theme".to_owned(),
            cursor: 23,
        },
    );
    body.sync(&app, IDEAS);
    // "ideas" has REQUIRE_TAG: not without a tag.
    assert!(model(&app, IDEAS).tag_required);
    assert!(!model(&app, IDEAS).can_submit);
    let actions = send(
        &mut state,
        &mut body,
        Message::Tags(composer_tags::Message::Toggle(FEATURE)),
        &app,
    );
    apply(&mut app, actions);
    assert!(model(&app, IDEAS).can_submit);
    // "Post" sends only while enabled.
    same(
        send(&mut state, &mut body, Message::Post, &app),
        vec![UserAction::Forum(ForumAction::SubmitPost)],
    );
    // A cooldown disables it and says how long.
    app.chat.forums.cooldowns.insert(IDEAS, 7);
    let cooling = model(&app, IDEAS);
    assert!(!cooling.can_submit);
    assert!(send(&mut state, &mut body, Message::Post, &app).is_empty());
    assert_eq!(
        composer::cooldown_hint(&cooling).as_deref(),
        Some("You can start another thread in 7 seconds.")
    );
    // The body is read-only while it lasts.
    assert!(!composer::body_view(&app, IDEAS, &cooling).can_send);
    app.chat.forums.cooldowns.remove(&IDEAS);
    // An attachment alone is content too.
    user(
        &mut app,
        UserAction::ComposerEdited {
            channel_id: IDEAS,
            text: String::new(),
            cursor: 0,
        },
    );
    assert!(!model(&app, IDEAS).can_submit);
    user(
        &mut app,
        UserAction::AddFiles {
            channel_id: IDEAS,
            files: vec![file(1, "notes.txt", "text/plain")],
        },
    );
    assert!(model(&app, IDEAS).can_submit);
    // "Add images or files" asks for the dialog on the forum's draft.
    same(
        send(&mut state, &mut body, Message::Attach, &app),
        vec![UserAction::OpenFileDialog(FileDialog::Attach {
            channel_id: IDEAS,
        })],
    );
    assert_eq!(composer::ATTACH, "Add images or files");
    assert_eq!(composer::ADD_EMOJI, "Add emoji");
    assert_eq!(composer::POST, "Post");
}

#[test]
fn tag_picker_limit_and_required() {
    let mut app = composing(IDEAS);
    let mut state = State::default();
    let mut body = body::State::default();
    // "ideas" requires a tag: "Required" while none is chosen.
    let picked = model(&app, IDEAS);
    assert!(composer_tags::show_required(&picked));
    assert_eq!(composer_tags::REQUIRED, "Required");
    assert_eq!(composer_tags::ADD_TAGS, "Add tags");
    assert_eq!(composer_tags::limit_hint(5), "You can pick up to 5 tags.");
    // "Announcement" is moderated: only moderators may pick it.
    let me = app.session.user().expect("logged in").id;
    let forum = app.channels.by_id.get(&IDEAS).expect("ideas").clone();
    let moderator = app
        .guilds
        .permissions_in(me, &forum)
        .contains(fluxer_proto::Permissions::MANAGE_THREADS);
    let announcement = composer_tags::picker(&picked)
        .into_iter()
        .find(|tag| tag.tag.id == ANNOUNCEMENT)
        .expect("the tag");
    assert_eq!(announcement.disabled, !moderator);
    // "Add tags" opens the picker over the bar.
    let anchor = iced::Rectangle::new(iced::Point::new(40.0, 300.0), iced::Size::new(90.0, 34.0));
    assert!(send(&mut state, &mut body, Message::OpenTags(anchor), &app).is_empty());
    assert_eq!(state.tags_open, Some(anchor));

    // Five tags in all, more on the forum: the sixth is disabled.
    let mut forum = forum;
    for n in 0..4_u64 {
        forum.available_tags.push(ForumTag {
            id: Snowflake(1_554_245_923_565_995_000 + n),
            name: format!("Extra {n}"),
            moderated: false,
            emoji_id: None,
            emoji_name: None,
        });
    }
    app.channels.by_id.insert(IDEAS, forum.clone());
    let wanted = [
        BUG,
        FEATURE,
        DESIGN,
        Snowflake(1_554_245_923_565_995_000),
        Snowflake(1_554_245_923_565_995_001),
    ];
    for tag in wanted {
        let actions = send(
            &mut state,
            &mut body,
            Message::Tags(composer_tags::Message::Toggle(tag)),
            &app,
        );
        apply(&mut app, actions);
    }
    let full = model(&app, IDEAS);
    assert_eq!(
        full.tags.iter().filter(|tag| tag.selected).count(),
        5,
        "{full:?}"
    );
    assert!(!composer_tags::show_required(&full));
    let picker = composer_tags::picker(&full);
    let sixth = picker
        .iter()
        .find(|tag| tag.tag.id == Snowflake(1_554_245_923_565_995_002))
        .expect("an extra tag");
    assert!(sixth.disabled);
    assert!(
        picker
            .iter()
            .filter(|tag| tag.selected)
            .all(|tag| !tag.disabled)
    );
    // A sixth click changes nothing.
    assert!(
        send(
            &mut state,
            &mut body,
            Message::Tags(composer_tags::Message::Toggle(Snowflake(
                1_554_245_923_565_995_002
            ))),
            &app,
        )
        .is_empty()
    );
    // The chosen pills in the bar remove their tag.
    assert_eq!(composer_tags::chosen(&full).len(), 5);
    let actions = send(
        &mut state,
        &mut body,
        Message::Tags(composer_tags::Message::Toggle(BUG)),
        &app,
    );
    apply(&mut app, actions);
    assert!(
        model(&app, IDEAS)
            .tags
            .iter()
            .all(|tag| tag.tag.id != BUG || !tag.selected)
    );
    // A click outside closes the picker.
    send(&mut state, &mut body, Message::CloseTags, &app);
    assert_eq!(state.tags_open, None);
}

#[test]
fn preview_toggle() {
    let mut app = composing(IDEAS);
    let mut state = State::default();
    let mut body = body::State::default();
    assert_eq!(composer::preview_label(false), "Preview");
    assert_eq!(composer::preview_label(true), "Edit");
    let actions = send(&mut state, &mut body, Message::Preview, &app);
    same(
        actions.clone(),
        vec![UserAction::Forum(ForumAction::ComposerPreview(true))],
    );
    apply(&mut app, actions);
    assert!(model(&app, IDEAS).preview);
    // An empty body: "Nothing to preview yet."
    assert_eq!(composer::preview_text(&app, IDEAS), None);
    assert_eq!(composer::PREVIEW_EMPTY, "Nothing to preview yet.");
    user(
        &mut app,
        UserAction::ComposerEdited {
            channel_id: IDEAS,
            text: "**Bold** idea".to_owned(),
            cursor: 13,
        },
    );
    assert_eq!(
        composer::preview_text(&app, IDEAS).as_deref(),
        Some("**Bold** idea")
    );
    // Back to the editor.
    same(
        send(&mut state, &mut body, Message::Preview, &app),
        vec![UserAction::Forum(ForumAction::ComposerPreview(false))],
    );
}

#[test]
fn media_placeholder_and_error() {
    let mut app = composing(GALLERY);
    let mut state = State::default();
    let mut body = body::State::default();
    let media = model(&app, GALLERY);
    assert!(media.media);
    assert_eq!(media.placeholder, "Add a description (optional)");
    assert_eq!(
        composer::body_view(&app, GALLERY, &media).placeholder,
        "Add a description (optional)"
    );
    // The forum's is "Enter a message".
    let ideas = composing(IDEAS);
    assert_eq!(
        composer::body_view(&ideas, IDEAS, &model(&ideas, IDEAS)).placeholder,
        "Enter a message"
    );
    // A title and text, no picture: "Post" stays disabled, and the store refuses it.
    let actions = send(
        &mut state,
        &mut body,
        Message::Title("Sunset".to_owned()),
        &app,
    );
    apply(&mut app, actions);
    user(
        &mut app,
        UserAction::ComposerEdited {
            channel_id: GALLERY,
            text: "From the roof".to_owned(),
            cursor: 13,
        },
    );
    assert!(!model(&app, GALLERY).can_submit);
    user(&mut app, UserAction::Forum(ForumAction::SubmitPost));
    assert_eq!(
        model(&app, GALLERY).error.as_deref(),
        Some("Attach an image or a video to post in a media channel.")
    );
    // A text file is not media either; a picture is.
    user(
        &mut app,
        UserAction::AddFiles {
            channel_id: GALLERY,
            files: vec![file(2, "notes.txt", "text/plain")],
        },
    );
    assert!(!model(&app, GALLERY).can_submit);
    user(
        &mut app,
        UserAction::AddFiles {
            channel_id: GALLERY,
            files: vec![file(3, "sunset.png", "image/png")],
        },
    );
    assert!(model(&app, GALLERY).can_submit);
}

/// The body's options come from the core's `composer_context` (#602): a new post (Enter is a
/// new line, no slash commands, no typing) in the forum's own draft, with the forum's
/// placeholder, or "You can't send messages in this channel." while timed out.
#[test]
fn body_options_from_composer_context() {
    use flaxative_core::notif_settings::Clock;
    use flaxative_core::selectors::composer::CANNOT_SEND_PLACEHOLDER;
    let mut app = composing(IDEAS);
    let ideas = model(&app, IDEAS);
    let options = composer::options(&app, IDEAS, &ideas);
    assert_eq!(options.placeholder.as_deref(), Some("Enter a message"));
    assert!(!options.send_on_enter && !options.slash_commands && !options.typing);
    assert_eq!(options.draft_key, body::DraftKey::Other(IDEAS));

    let now: fluxer_proto::Timestamp = "2026-11-14T18:00:00.000Z".parse().expect("time");
    app.notif_settings.set_clock(Clock::Fixed(now));
    let me = app.session.user().expect("logged in").id;
    app.guilds
        .by_id
        .get_mut(&common::GUILD)
        .expect("the guild")
        .members
        .get_mut(&me)
        .expect("my member")
        .communication_disabled_until = Some("2026-11-14T18:02:05.000Z".parse().expect("time"));
    let options = composer::options(&app, IDEAS, &ideas);
    assert_eq!(
        options.placeholder.as_deref(),
        Some(CANNOT_SEND_PLACEHOLDER)
    );
    assert_eq!(
        composer::body_view(&app, IDEAS, &ideas).placeholder,
        "You can't send messages in this channel."
    );
}

#[test]
fn submit_emits_submit_post() {
    let mut app = composing(IDEAS);
    let mut state = State::default();
    let mut body = body::State::default();
    body.sync(&app, IDEAS);
    let actions = send(
        &mut state,
        &mut body,
        Message::Title("Dark mode".to_owned()),
        &app,
    );
    apply(&mut app, actions);
    let actions = send(
        &mut state,
        &mut body,
        Message::Tags(composer_tags::Message::Toggle(FEATURE)),
        &app,
    );
    apply(&mut app, actions);
    user(
        &mut app,
        UserAction::ComposerEdited {
            channel_id: IDEAS,
            text: "Please add a dark theme".to_owned(),
            cursor: 23,
        },
    );
    body.sync(&app, IDEAS);
    // Enter and Ctrl+Enter in the body never send (`submitOnEnter={false}`), nor does Up
    // edit a message (`enableEditLast={false}`).
    for key in [Key::Send, Key::EditLast] {
        assert!(
            send(
                &mut state,
                &mut body,
                Message::Body(body::Message::TextArea(
                    flaxative_ui::widgets::composer::Message::Key(key)
                )),
                &app,
            )
            .is_empty()
        );
    }
    let actions = send(&mut state, &mut body, Message::Post, &app);
    same(
        actions.clone(),
        vec![UserAction::Forum(ForumAction::SubmitPost)],
    );
    let effects = apply(&mut app, actions);
    let request = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::CreateForumPost { forum_id, request },
                ..
            } => Some((*forum_id, request.clone())),
            _ => None,
        })
        .expect("the post is created");
    assert_eq!(request.0, IDEAS);
    assert_eq!(request.1.name, "Dark mode");
    assert_eq!(request.1.applied_tags, vec![FEATURE]);
    assert_eq!(request.1.message.content, "Please add a dark theme");
    // On its way: "Post" waits.
    let waiting = model(&app, IDEAS);
    assert!(waiting.submitting);
    assert!(!waiting.can_submit);
}

#[test]
fn discard_closes() {
    let mut app = composing(IDEAS);
    let mut state = State::default();
    let mut body = body::State::default();
    state.sync(&app);
    let anchor = iced::Rectangle::new(iced::Point::new(40.0, 300.0), iced::Size::new(90.0, 34.0));
    send(&mut state, &mut body, Message::OpenTags(anchor), &app);
    let actions = send(&mut state, &mut body, Message::Discard, &app);
    same(
        actions.clone(),
        vec![UserAction::Forum(ForumAction::CloseComposer)],
    );
    assert_eq!(state.tags_open, None);
    apply(&mut app, actions);
    assert!(forum_view(&app, IDEAS).composer.is_none());
    // The search card is back.
    state.sync(&app);
    assert_eq!(state.take_focus(), None);
    // The forum view's own message does the same.
    let mut app = composing(IDEAS);
    let actions = forum::update(
        &mut forum::State::default(),
        forum::Message::Composer(Message::Discard),
        &app,
    );
    same(
        actions.clone(),
        vec![UserAction::Forum(ForumAction::CloseComposer)],
    );
    apply(&mut app, actions);
    assert!(forum_view(&app, IDEAS).composer.is_none());
}
