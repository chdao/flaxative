//! The forum view and the forum post panel (Text chat 45, spec §18.2.1, §18.2.2): the gallery
//! columns, the cards, the "Sort & view" popout, the tag pills, the search card's Shift+Enter,
//! the list's states and "Load older posts", opening a post, the post's actions under its
//! starter and the cards reported on screen. Models only: no renderer, so these run on
//! Windows too.

mod common;

use common::{GALLERY, IDEAS, forum_app, forum_app_filtered, user};
use flaxative_core::chat::forums::{ListState, UnreadLabel};
use flaxative_core::chat::{ArchivedFilter, ForumAction};
use flaxative_core::selectors::{forum_view, post_card};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::screens::main::forum::{
    self, Message, State, Viewport, post_actions, post_card as card, post_list, sort_popout,
    toolbar,
};
use flaxative_ui::screens::main::threads::panel;
use flaxative_ui::theme::Theme;
use fluxer_proto::{ForumLayout, ForumSortOrder, Snowflake};

/// "Keyboard shortcut to jump to unread": active, one tag, an image, the user is in it.
const SHORTCUT: Snowflake = Snowflake(1_553_959_083_072_028_683);
/// "Read this first: how to post ideas": the pinned post.
const PINNED: Snowflake = Snowflake(1_553_808_088_128_028_682);
/// "Drag and drop between channels": active, the user is not in it.
const DRAG: Snowflake = Snowflake(1_553_355_103_296_028_686);
/// The tags of "ideas".
const BUG: Snowflake = Snowflake(1_554_245_923_565_994_001);
const FEATURE: Snowflake = Snowflake(1_554_245_923_565_994_002);
const DESIGN: Snowflake = Snowflake(1_554_245_923_565_994_003);
const ANNOUNCEMENT: Snowflake = Snowflake(1_554_245_923_565_994_004);

/// `UserAction` has no `PartialEq`: compare what `Debug` prints.
fn same(actual: Vec<UserAction>, expected: Vec<UserAction>) {
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
}

fn apply(app: &mut App, actions: Vec<UserAction>) {
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
}

#[test]
fn gallery_columns_from_width() {
    // `repeat(auto-fill, minmax(14rem, 1fr))` with a 0.75 rem gap: as many 224 px columns as
    // fit with their gaps, at least one.
    assert_eq!(post_list::GALLERY_MIN, 224.0);
    assert_eq!(post_list::GALLERY_GAP, 12.0);
    assert_eq!(post_list::LIST_GAP, 8.0);
    assert_eq!(post_list::gallery_columns(100.0), 1);
    assert_eq!(post_list::gallery_columns(224.0), 1);
    assert_eq!(post_list::gallery_columns(459.0), 1);
    assert_eq!(post_list::gallery_columns(460.0), 2);
    assert_eq!(post_list::gallery_columns(931.0), 3);
    assert_eq!(post_list::gallery_columns(932.0), 4);
    // The cards share what is left after the gaps (`1fr`).
    let width = post_list::gallery_card_width(960.0, 4);
    assert!((width - 231.0).abs() < 0.01, "{width}");
}

#[test]
fn card_elements_and_tag_overflow() {
    let mut app = forum_app(IDEAS);
    // The pinned post: the pin, its tag, the title, ada's starter as the preview.
    let model = post_card(&app, PINNED);
    assert!(model.pinned);
    assert_eq!(model.name, "Read this first: how to post ideas");
    assert_eq!(model.tags.len(), 1);
    assert_eq!(card::extra_label(model.extra_tags), None);
    let (author, preview) = card::preview_parts(&model).expect("a preview");
    assert!(author.is_some_and(|author| author.ends_with(": ")));
    assert!(preview.starts_with("One idea per post"));
    assert_eq!(card::count_label(1), "1 message");
    assert_eq!(card::count_label(5), "5 messages");

    // Four tags on a post: three pills, then "+1".
    let mut post = app.chat.threads.by_id.get(&DRAG).expect("the post").clone();
    post.applied_tags = vec![BUG, FEATURE, DESIGN, ANNOUNCEMENT];
    app.chat.threads.by_id.insert(DRAG, post);
    let model = post_card(&app, DRAG);
    assert_eq!(model.tags.len(), 3);
    assert_eq!(card::extra_label(model.extra_tags).as_deref(), Some("+1"));

    // The starter's image is the card's media: a 6 rem thumbnail in the list, the 4:3
    // area in the gallery, both through the proxy fitted inside the original's sizes.
    let model = post_card(&app, SHORTCUT);
    let list = card::media_url(&model, false).expect("a list thumbnail");
    let gallery = card::media_url(&model, true).expect("a gallery picture");
    assert_ne!(list, gallery);
    let snap = flaxative_core::media_urls::snap_media_size;
    assert!(
        list.as_str().contains(&format!("width={}", snap(96))),
        "{list}"
    );
    assert!(
        gallery.as_str().contains(&format!("width={}", snap(480))),
        "{gallery}"
    );

    // A deleted starter.
    let mut gone = app.clone();
    gone.chat.forums.first_messages.insert(DRAG, None);
    let model = post_card(&gone, DRAG);
    assert_eq!(
        card::preview_parts(&model),
        Some((None, card::DELETED.to_owned()))
    );
    assert_eq!(card::DELETED, "Original message was deleted");
    assert_eq!(card::NEW_BADGE, "New");
}

#[test]
fn card_unread_title_colour() {
    let theme = Theme::DARK;
    let colors = theme.colors();
    assert_eq!(card::title_color(&theme, false), colors.text_secondary);
    assert_eq!(card::title_color(&theme, true), colors.text_primary);
    assert_eq!(card::unread_text(UnreadLabel::Count(1)), "1 new message");
    assert_eq!(card::unread_text(UnreadLabel::Count(3)), "3 new messages");
    assert_eq!(card::unread_text(UnreadLabel::Some), "New messages");
}

#[test]
fn sort_view_popout_emits_and_hides_view_for_media() {
    let app = forum_app(IDEAS);
    let model = forum_view(&app, IDEAS);
    let sections = sort_popout::sections(&model);
    let headings: Vec<&str> = sections.iter().map(|(heading, _)| *heading).collect();
    assert_eq!(headings, ["Sort by", "View as", "Show"]);
    let labels: Vec<(&str, bool)> = sections
        .iter()
        .flat_map(|(_, options)| options.iter().map(|(label, chosen, _)| (*label, *chosen)))
        .collect();
    // "ideas": recently active, list, active posts.
    assert_eq!(
        labels,
        [
            ("Recently active", true),
            ("Date posted", false),
            ("List", true),
            ("Gallery", false),
            ("Active", true),
            ("Archived", false),
            ("All", false)
        ]
    );
    let mut state = State::default();
    same(
        sort_popout::update(
            &mut state,
            sort_popout::Message::SetLayout(ForumLayout::Grid),
        ),
        vec![UserAction::Forum(ForumAction::SetLayout(ForumLayout::Grid))],
    );
    same(
        sort_popout::update(
            &mut state,
            sort_popout::Message::SetSort(ForumSortOrder::CreationTime),
        ),
        vec![UserAction::Forum(ForumAction::SetSort(
            ForumSortOrder::CreationTime,
        ))],
    );
    // The pill opens it; a click outside closes it.
    let bounds = iced::Rectangle::new(iced::Point::new(10.0, 20.0), iced::Size::new(100.0, 34.0));
    forum::update(
        &mut state,
        Message::Toolbar(toolbar::Message::OpenSort(bounds)),
        &app,
    );
    assert_eq!(state.sort_open, Some(bounds));
    sort_popout::update(&mut state, sort_popout::Message::Close);
    assert_eq!(state.sort_open, None);

    // A media channel has no "View as".
    let media = forum_app(GALLERY);
    let model = forum_view(&media, GALLERY);
    let headings: Vec<&str> = sort_popout::sections(&model)
        .iter()
        .map(|(heading, _)| *heading)
        .collect();
    // It keeps the archived-post filter (#780).
    assert_eq!(headings, ["Sort by", "Show"]);
}

#[test]
fn tag_pills_toggle_and_clear() {
    let mut app = forum_app(IDEAS);
    let mut state = State::default();
    let actions = forum::update(
        &mut state,
        Message::Toolbar(toolbar::Message::ToggleTag(BUG)),
        &app,
    );
    same(
        actions.clone(),
        vec![UserAction::Forum(ForumAction::ToggleTag(BUG))],
    );
    apply(&mut app, actions);
    let model = forum_view(&app, IDEAS);
    let selected: Vec<Snowflake> = model
        .tags
        .iter()
        .filter(|pill| pill.selected)
        .map(|pill| pill.tag.id)
        .collect();
    assert_eq!(selected, [BUG]);
    let actions = forum::update(
        &mut state,
        Message::Toolbar(toolbar::Message::ClearTags),
        &app,
    );
    same(
        actions.clone(),
        vec![UserAction::Forum(ForumAction::ClearTags)],
    );
    apply(&mut app, actions);
    assert!(
        forum_view(&app, IDEAS)
            .tags
            .iter()
            .all(|pill| !pill.selected)
    );
}

#[test]
fn shift_enter_opens_composer_with_title() {
    let mut app = forum_app(IDEAS);
    let mut state = State::default();
    let model = forum_view(&app, IDEAS);
    assert!(model.can_post);
    assert_eq!(toolbar::placeholder(true), "Search or create a post...");
    assert_eq!(toolbar::placeholder(false), "Search posts");
    let actions = forum::update(
        &mut state,
        Message::Toolbar(toolbar::Message::Search("  Dark mode ".to_owned())),
        &app,
    );
    apply(&mut app, actions);
    // Enter alone does nothing; Shift+Enter opens the composer titled with the query.
    assert!(forum::update(&mut state, Message::Toolbar(toolbar::Message::Submit), &app).is_empty());
    state.shift = true;
    same(
        forum::update(&mut state, Message::Toolbar(toolbar::Message::Submit), &app),
        vec![UserAction::Forum(ForumAction::OpenComposer {
            title: Some("Dark mode".to_owned()),
        })],
    );
    // "New post" too.
    state.shift = false;
    same(
        forum::update(
            &mut state,
            Message::Toolbar(toolbar::Message::NewPost),
            &app,
        ),
        vec![UserAction::Forum(ForumAction::OpenComposer {
            title: Some("Dark mode".to_owned()),
        })],
    );
}

#[test]
fn empty_error_indexing_strings() {
    assert_eq!(
        post_list::state_strings(ListState::Empty),
        [
            "There are no posts yet",
            "Be the first to start a conversation here."
        ]
    );
    assert_eq!(
        post_list::state_strings(ListState::EmptySearch),
        [
            "No posts match your search",
            "Try different words or clear the tag filter."
        ]
    );
    assert_eq!(
        post_list::state_strings(ListState::Failed),
        ["Couldn't load posts. Try again later.", "Retry"]
    );
    assert_eq!(
        post_list::state_strings(ListState::Indexing),
        ["Search is getting ready for this community. Trying again shortly..."]
    );
    assert!(post_list::state_strings(ListState::Ready).is_empty());
    assert!(post_list::state_strings(ListState::Loading).is_empty());
    assert_eq!(post_list::OLDER_POSTS, "Older posts");

    // "Retry" asks the store again.
    let app = forum_app(IDEAS);
    let mut state = State::default();
    same(
        forum::update(&mut state, Message::Retry, &app),
        vec![UserAction::Forum(ForumAction::Retry)],
    );
    // The fixture forum under "All": the pinned and active posts, then "Older posts".
    let app = forum_app_filtered(IDEAS, ArchivedFilter::All);
    let model = forum_view(&app, IDEAS);
    assert_eq!(model.state, ListState::Ready);
    assert_eq!(model.sections.len(), 2);
    assert_eq!(model.sections[0].posts[0], PINNED);
    assert_eq!(model.sections[1].title.as_deref(), Some("Older posts"));
}

#[test]
fn load_older_button() {
    let mut app = forum_app_filtered(IDEAS, ArchivedFilter::All);
    assert_eq!(post_list::LOAD_OLDER, "Load older posts");
    // The fixture's archived page was the last.
    assert!(!forum_view(&app, IDEAS).can_load_older);
    // A page that says there is more.
    let more = app
        .chat
        .forums
        .by_forum
        .get(&IDEAS)
        .cloned()
        .expect("the forum's state");
    let mut more = more;
    more.archived.has_more = true;
    app.chat.forums.by_forum.insert(IDEAS, more);
    assert!(forum_view(&app, IDEAS).can_load_older);
    let mut state = State::default();
    same(
        forum::update(&mut state, Message::LoadOlder, &app),
        vec![UserAction::Forum(ForumAction::LoadOlder)],
    );
}

#[test]
fn click_opens_panel_shift_click_full_view() {
    let mut app = forum_app(IDEAS);
    let mut state = State::default();
    let actions = forum::update(&mut state, Message::Open(SHORTCUT), &app);
    same(actions.clone(), vec![UserAction::OpenThread(SHORTCUT)]);
    apply(&mut app, actions);
    assert_eq!(app.chat.threads.open_panel, Some(SHORTCUT));
    // The forum list stays; the post opens in the side panel with the post header.
    assert_eq!(forum::selected_forum(&app), Some(IDEAS));
    let model = panel::model(&app).expect("the side panel");
    assert_eq!(model.header, panel::PanelHeader::ForumPost);
    assert_eq!(model.title, "Keyboard shortcut to jump to unread");
    assert!(post_card(&app, SHORTCUT).open);

    state.shift = true;
    same(
        forum::update(&mut state, Message::Open(DRAG), &app),
        vec![UserAction::OpenThreadFull(DRAG)],
    );
}

#[test]
fn post_actions_under_starter() {
    let mut app = forum_app(IDEAS);
    // A thread that is not a forum post has none.
    assert!(post_actions::model(&app, Snowflake(1_554_256_794_769_948_672)).is_none());
    user(&mut app, UserAction::OpenThread(SHORTCUT));
    let model = post_actions::model(&app, SHORTCUT).expect("the post's actions");
    assert_eq!(model.post, SHORTCUT);
    // They follow the starter, whose id is the post's.
    assert_eq!(model.starter, SHORTCUT);
    assert!(model.react);
    // The user is in "Keyboard shortcut…": "Following".
    assert_eq!(model.follow, Some(true));
    assert_eq!(post_actions::follow_label(true), "Following");
    assert_eq!(post_actions::follow_label(false), "Follow");
    assert_eq!(post_actions::REACT_TO_POST, "React to post");
    assert_eq!(post_actions::COPY_POST_LINK, "Copy post link");
    same(
        post_actions::update(post_actions::Message::Follow {
            post: SHORTCUT,
            follow: false,
        }),
        vec![UserAction::Forum(ForumAction::FollowPost(SHORTCUT, false))],
    );
    let actions = post_actions::update(post_actions::Message::CopyLink(SHORTCUT));
    same(
        actions.clone(),
        vec![UserAction::Forum(ForumAction::CopyPostLink(SHORTCUT))],
    );
    // The toast says so.
    apply(&mut app, actions);
    let mut state = State::default();
    state.sync(&app, 100);
    assert_eq!(state.toast(101), Some("Post link copied"));
    assert_eq!(state.toast(104), None);

    // A post the user is not in: "Follow".
    user(&mut app, UserAction::OpenThread(DRAG));
    let model = post_actions::model(&app, DRAG).expect("the post's actions");
    assert_eq!(model.follow, Some(false));
}

#[test]
fn visible_ids_reported() {
    let app = forum_app_filtered(IDEAS, ArchivedFilter::All);
    let mut state = State::default();
    let action = state.sync(&app, 0).expect("the cards on screen");
    let UserAction::Forum(ForumAction::Visible { forum_id, post_ids }) = action else {
        panic!("{action:?}");
    };
    assert_eq!(forum_id, IDEAS);
    // The top of the list: the pinned post first, not the whole list.
    assert_eq!(post_ids.first(), Some(&PINNED));
    let model = forum_view(&app, IDEAS);
    let all: usize = model
        .sections
        .iter()
        .map(|section| section.posts.len())
        .sum();
    assert!(post_ids.len() < all, "{} of {all}", post_ids.len());
    // Nothing new: nothing reported.
    assert!(state.sync(&app, 1).is_none());
    // Scrolled to the end: the older posts.
    let actions = forum::update(
        &mut state,
        Message::Scrolled(Viewport {
            offset: 100_000.0,
            height: 720.0,
            width: 900.0,
        }),
        &app,
    );
    let [UserAction::Forum(ForumAction::Visible { post_ids, .. })] = actions.as_slice() else {
        panic!("{actions:?}");
    };
    let older = &model.sections[1].posts;
    assert!(post_ids.iter().all(|id| older.contains(id)), "{post_ids:?}");
}

/// #616: the user's own forum post opens in the side panel (the forum stays the selected
/// channel); its starter and the user's replies offer "Edit" in the hover bar and the
/// context menu, the click opens the inline edit box of the post's composer, Enter saves it
/// to the post, and Escape cancels it there.
#[test]
fn own_post_edited_from_the_panel() {
    use flaxative_core::chat::MessageAction;
    use flaxative_core::selectors::message_actions;
    use flaxative_core::{ApiRequest, ApiResult, Effect};
    use flaxative_ui::screens::main::composer::{self, ComposerOptions};
    use flaxative_ui::screens::main::{message_actions as actions, messages};
    use flaxative_ui::widgets::composer::{self as text_area, Key};

    const REPLY: Snowflake = Snowflake(1_554_300_000_000_000_001);
    let mut app = forum_app(IDEAS);
    let me = app.session.user().expect("logged in").id;
    let message = |id: Snowflake, content: &str| -> fluxer_proto::Message {
        serde_json::from_value(serde_json::json!({
            "id": id.to_string(),
            "channel_id": SHORTCUT.to_string(),
            "author": {"id": me.to_string(), "username": "me", "discriminator": "0000"},
            "type": 0,
            "content": content,
            "timestamp": "2026-11-11T13:50:00Z",
        }))
        .expect("a message")
    };
    let open = forum::update(&mut State::default(), Message::Open(SHORTCUT), &app);
    apply(&mut app, open);
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: SHORTCUT,
        before: None,
        items: vec![
            message(REPLY, "a reply"),
            message(SHORTCUT, "ctrl backspace"),
        ],
    }));
    assert_eq!(app.chat.threads.open_panel, Some(SHORTCUT));
    assert_eq!(app.ui.selected_channel, Some(IDEAS));

    let mut panel_state = panel::State::default();
    let options = ComposerOptions::default();
    for (id, text) in [(SHORTCUT, "ctrl backspace"), (REPLY, "a reply")] {
        let offered = message_actions(&app, SHORTCUT, id, false);
        assert!(
            offered
                .bar
                .iter()
                .any(|item| item.action == MessageAction::Edit),
            "the hover bar of {id:?} offers Edit"
        );
        assert!(
            offered
                .menu
                .iter()
                .flat_map(|group| &group.items)
                .any(|item| item.action == MessageAction::Edit),
            "the menu of {id:?} offers Edit"
        );
        let mut chat = |app: &mut App, message: messages::Message| {
            let actions = panel::update(&mut panel_state, panel::Message::Chat(message), app);
            let mut effects = Vec::new();
            for action in actions {
                effects.extend(app.apply(CoreEvent::User(action)));
            }
            panel_state.chat.composer.sync(app, SHORTCUT);
            effects
        };
        chat(
            &mut app,
            messages::Message::Actions(actions::Message::Action {
                channel_id: SHORTCUT,
                message_id: id,
                action: MessageAction::Edit,
                anchor: None,
            }),
        );
        let editing = composer::model(&app, SHORTCUT, &options).editing;
        assert_eq!(
            editing.map(|editing| (editing.message_id, editing.text)),
            Some((id, text.to_owned())),
            "the post's composer edits {id:?}"
        );
        // The forum's own composer has nothing to do with it.
        assert!(composer::model(&app, IDEAS, &options).editing.is_none());

        let edit_area = |message| messages::Message::Composer(composer::Message::EditArea(message));
        chat(
            &mut app,
            edit_area(text_area::Message::Edit(
                iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Paste(
                    std::sync::Arc::new("!".to_owned()),
                )),
            )),
        );
        let effects = chat(&mut app, edit_area(text_area::Message::Key(Key::Send)));
        let saved: Vec<_> = effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Api {
                    req:
                        ApiRequest::PatchMessage {
                            channel_id,
                            message_id,
                            request,
                        },
                    ..
                } => Some((*channel_id, *message_id, request.content.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(saved, vec![(SHORTCUT, id, Some(format!("{text}!")))]);
        assert!(composer::model(&app, SHORTCUT, &options).editing.is_none());
    }

    // Escape in the edit box closes it in the post.
    let actions = panel::update(
        &mut panel_state,
        panel::Message::Chat(messages::Message::Actions(actions::Message::Action {
            channel_id: SHORTCUT,
            message_id: REPLY,
            action: MessageAction::Edit,
            anchor: None,
        })),
        &app,
    );
    apply(&mut app, actions);
    panel_state.chat.composer.sync(&app, SHORTCUT);
    assert!(composer::model(&app, SHORTCUT, &options).editing.is_some());
    let actions = panel::update(
        &mut panel_state,
        panel::Message::Chat(messages::Message::Composer(composer::Message::EditArea(
            text_area::Message::Key(Key::Escape),
        ))),
        &app,
    );
    apply(&mut app, actions);
    assert!(composer::model(&app, SHORTCUT, &options).editing.is_none());
}

#[test]
fn card_reaction_pills_fit_one_line() {
    use flaxative_ui::widgets::message_content::reactions::{PILL_SPACING, pill_width};

    // A pill: border, padding, the 20 px emoji, the gap and 10 px a digit.
    assert_eq!(pill_width(1), 50.0);
    assert_eq!(pill_width(12), 60.0);
    assert_eq!(PILL_SPACING, 4.0);
    assert_eq!(card::more_reactions_label(0), None);
    assert_eq!(card::more_reactions_label(3).as_deref(), Some("+3"));
    assert_eq!(card::more_reactions_width(3), 32.0);
    // All fit: no chip.
    assert_eq!(card::fitting_reactions(&[], 10.0), 0);
    assert_eq!(card::fitting_reactions(&[1, 1, 1], 162.0), 3);
    // Not all: as many as fit with "+N" after them.
    assert_eq!(card::fitting_reactions(&[1, 1, 1], 161.0), 2);
    assert_eq!(card::fitting_reactions(&[1, 1, 1], 100.0), 1);
    assert_eq!(card::fitting_reactions(&[1, 1, 1], 10.0), 0);
}

/// #780: "Show" in the "Sort & view" popout sends the filter; the pill names a filter that
/// is not the default.
#[test]
fn archived_filter_group_and_pill_label() {
    let mut app = forum_app(IDEAS);
    let mut state = State::default();
    let model = forum_view(&app, IDEAS);
    assert_eq!(sort_popout::pill_label(&model), "Sort & view");
    let actions = forum::update(
        &mut state,
        Message::Sort(sort_popout::Message::SetArchivedFilter(
            ArchivedFilter::Archived,
        )),
        &app,
    );
    same(
        actions.clone(),
        vec![UserAction::Forum(ForumAction::SetArchivedFilter(
            ArchivedFilter::Archived,
        ))],
    );
    apply(&mut app, actions);
    let model = forum_view(&app, IDEAS);
    assert_eq!(sort_popout::pill_label(&model), "Sort & view (Archived)");
    let (heading, options) = sort_popout::sections(&model).pop().expect("the Show group");
    assert_eq!(heading, sort_popout::SHOW);
    let chosen: Vec<(&str, bool)> = options
        .iter()
        .map(|(label, chosen, _)| (*label, *chosen))
        .collect();
    assert_eq!(
        chosen,
        [("Active", false), ("Archived", true), ("All", false)]
    );
    apply(
        &mut app,
        vec![UserAction::Forum(ForumAction::SetArchivedFilter(
            ArchivedFilter::All,
        ))],
    );
    assert_eq!(
        sort_popout::pill_label(&forum_view(&app, IDEAS)),
        "Sort & view (All)"
    );
    // The media channel has the group too.
    let media = forum_app(GALLERY);
    let model = forum_view(&media, GALLERY);
    assert!(
        sort_popout::sections(&model)
            .iter()
            .any(|(heading, _)| *heading == sort_popout::SHOW)
    );
}

/// #780: the default "Active" list ends with "Show archived posts", which chooses "All";
/// archived cards are marked under "All".
#[test]
fn show_archived_posts_line() {
    let app = forum_app(IDEAS);
    let model = forum_view(&app, IDEAS);
    assert_eq!(model.archived_filter, ArchivedFilter::Active);
    assert!(model.show_archived);
    assert_eq!(model.sections.len(), 1, "no Older posts");
    assert!(model.sections.iter().all(|section| section.title.is_none()));
    assert!(!model.can_load_older);
    assert_eq!(post_list::SHOW_ARCHIVED, "Show archived posts");
    let mut state = State::default();
    same(
        forum::update(&mut state, Message::ShowArchived, &app),
        vec![UserAction::Forum(ForumAction::SetArchivedFilter(
            ArchivedFilter::All,
        ))],
    );
    assert_eq!(
        post_list::state_strings(ListState::EmptyActive),
        [post_list::NO_ACTIVE_POSTS, post_list::NO_ACTIVE_HINT]
    );
    assert_eq!(
        post_list::state_strings(ListState::EmptyArchived),
        [post_list::NO_ARCHIVED_POSTS, post_list::NO_ARCHIVED_HINT]
    );

    let all = forum_app_filtered(IDEAS, ArchivedFilter::All);
    let model = forum_view(&all, IDEAS);
    assert!(!model.show_archived);
    let older = &model.sections[1].posts;
    assert!(!older.is_empty());
    assert!(older.iter().all(|post| post_card(&all, *post).archived));
    assert!(
        model.sections[0]
            .posts
            .iter()
            .all(|post| !post_card(&all, *post).archived)
    );
    let theme = Theme::DARK;
    assert_eq!(
        card::title_color_of(&theme, false, true),
        theme.colors().text_primary_muted
    );
    assert_eq!(
        card::title_color_of(&theme, true, false),
        theme.colors().text_primary
    );
    assert_eq!(card::ARCHIVED, "Archived");
}
