//! Media channels (Text chat 47, spec §18.2.2): the forum view always as a gallery without
//! "View as", the placeholder and `Play` of the cards, and `HIDE_MEDIA_DOWNLOAD_OPTIONS`
//! hiding the download buttons of the posts' pictures and videos and the lightbox's
//! Download, Open in browser and Copy link. Models only: no renderer, so these run on
//! Windows too.

mod common;

use common::{GALLERY, IDEAS, forum_app, forum_app_filtered, user};
use flaxative_core::chat::{ArchivedFilter, ForumAction};
use flaxative_core::selectors::{forum_view, post_card};
use flaxative_core::{ApiResult, App, CoreEvent, UserAction};
use flaxative_ui::screens::main::forum::{media, post_card as card, sort_popout};
use flaxative_ui::screens::main::media_viewer;
use flaxative_ui::widgets::message_content::MediaPolicy;
use flaxative_ui::widgets::message_content::attachments::{self, Ctx, Item};
use fluxer_proto::models::ChannelFlags;
use fluxer_proto::{ForumLayout, Message as ProtoMessage, Snowflake};
use serde_json::Value;
use std::collections::HashSet;

/// "Sunset over the lake" of "gallery": a picture.
const SUNSET: Snowflake = Snowflake(1_554_110_078_016_028_732);
/// "Release party" of "gallery": a video.
const RELEASE: Snowflake = Snowflake(1_553_838_287_116_828_735);
/// "Keyboard shortcut to jump to unread" of the forum "ideas": a picture.
const SHORTCUT: Snowflake = Snowflake(1_553_959_083_072_028_683);

/// The messages of `post` from the devserver's fixture, loaded as the post's history.
fn load_post(app: &mut App, post: Snowflake) {
    let text = if app
        .chat
        .threads
        .by_id
        .get(&post)
        .and_then(|thread| thread.parent_id)
        == Some(GALLERY)
    {
        include_str!("../../../fixtures/textchat/media_posts.json")
    } else {
        include_str!("../../../fixtures/textchat/forum_posts.json")
    };
    let posts: Value = serde_json::from_str(text).expect("the posts fixture");
    let mut items: Vec<ProtoMessage> =
        serde_json::from_value(posts["messages"].clone()).expect("messages");
    items.retain(|message| message.channel_id == post);
    items.sort_by_key(|message| std::cmp::Reverse(message.id));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: post,
        before: None,
        items,
    }));
}

/// The starter message of `post` (its id is the post's).
fn starter(app: &App, post: Snowflake) -> ProtoMessage {
    app.messages
        .by_channel
        .get(&post)
        .and_then(|channel| channel.items.get(&post))
        .expect("the starter")
        .message
        .clone()
}

/// The attachments model of `message` as a message row builds it.
fn attachments_of(app: &App, message: &ProtoMessage) -> attachments::Model {
    let revealed = HashSet::new();
    attachments::model(
        app,
        message,
        &Ctx {
            revealed: &revealed,
            now_unix: 0,
            policy: MediaPolicy::default(),
        },
    )
}

/// Whether any picture or video of `model` has its download button.
fn media_downloads(model: &attachments::Model) -> bool {
    model.mosaic.iter().any(|media| media.download.is_some())
        || model
            .items
            .iter()
            .any(|item| matches!(item, Item::Media(media) if media.download.is_some()))
}

/// `app` with "gallery"'s `HIDE_MEDIA_DOWNLOAD_OPTIONS` taken away.
fn without_flag(app: &mut App) {
    let channel = app.channels.by_id.get_mut(&GALLERY).expect("gallery");
    channel.flags &= !ChannelFlags::HIDE_MEDIA_DOWNLOAD_OPTIONS.bits();
}

#[test]
fn media_view_always_gallery() {
    // Every post, archived ones too (#780).
    let mut app = forum_app_filtered(GALLERY, ArchivedFilter::All);
    assert!(media::is_media_channel(&app, GALLERY));
    assert!(!media::is_media_channel(&app, IDEAS));
    // The server sends no `default_forum_layout` for media channels: a gallery all the same.
    let model = forum_view(&app, GALLERY);
    assert_eq!(model.layout, ForumLayout::Grid);
    assert!(!model.layout_choice_visible);
    // "Sort & view" has no "View as"; it has the archived-post filter (#780).
    let headings: Vec<&str> = sort_popout::sections(&model)
        .iter()
        .map(|(heading, _)| *heading)
        .collect();
    assert_eq!(headings, ["Sort by", "Show"]);
    // A layout chosen anyway changes nothing.
    user(
        &mut app,
        UserAction::Forum(ForumAction::SetLayout(ForumLayout::List)),
    );
    assert_eq!(forum_view(&app, GALLERY).layout, ForumLayout::Grid);
    // Every post has its card; a card without media gets the `ChatCircle` placeholder.
    let posts: Vec<Snowflake> = model
        .sections
        .iter()
        .flat_map(|section| section.posts.iter().copied())
        .collect();
    assert_eq!(posts.len(), 8);
    for post in posts {
        let card_model = post_card(&app, post);
        assert!(!card::media_placeholder(&card_model));
    }
    let mut no_media = post_card(&app, SUNSET);
    no_media.media = None;
    assert!(card::media_placeholder(&no_media));
}

#[test]
fn download_buttons_hidden_with_flag() {
    let mut app = forum_app(GALLERY);
    // "gallery" has `HIDE_MEDIA_DOWNLOAD_OPTIONS` (1 << 15).
    assert_eq!(
        media::policy(&app, SUNSET),
        MediaPolicy { downloads: false }
    );
    assert_eq!(
        media::policy(&app, GALLERY),
        MediaPolicy { downloads: false }
    );
    user(&mut app, UserAction::OpenThread(SUNSET));
    load_post(&mut app, SUNSET);
    let message = starter(&app, SUNSET);
    let model = attachments_of(&app, &message);
    assert_eq!(model.mosaic.len(), 1);
    assert!(!media_downloads(&model));

    // A file that is not a picture or a video keeps its button (`HIDEABLE_MEDIA_TYPES`).
    let mut with_file = message.clone();
    let mut file = with_file.attachments[0].clone();
    file.id = Snowflake(file.id.0 + 1);
    file.filename = "notes.txt".to_owned();
    file.content_type = Some("text/plain".to_owned());
    file.width = None;
    file.height = None;
    with_file.attachments.push(file);
    let model = attachments_of(&app, &with_file);
    assert!(!media_downloads(&model));
    assert!(
        model
            .items
            .iter()
            .any(|item| matches!(item, Item::File(card) if card.download.is_some()))
    );

    // Without the flag the buttons are back.
    without_flag(&mut app);
    assert_eq!(media::policy(&app, SUNSET), MediaPolicy::default());
    assert!(media_downloads(&attachments_of(&app, &message)));

    // A forum's posts always have them.
    let mut forum = forum_app(IDEAS);
    assert_eq!(media::policy(&forum, SHORTCUT), MediaPolicy::default());
    user(&mut forum, UserAction::OpenThread(SHORTCUT));
    load_post(&mut forum, SHORTCUT);
    let message = starter(&forum, SHORTCUT);
    assert!(media_downloads(&attachments_of(&forum, &message)));
    // An unknown channel hides nothing.
    assert_eq!(media::policy(&forum, Snowflake(42)), MediaPolicy::default());
}

#[test]
fn lightbox_respects_policy() {
    let mut app = forum_app(GALLERY);
    user(&mut app, UserAction::OpenThread(SUNSET));
    load_post(&mut app, SUNSET);
    // Nothing open: the default policy.
    assert_eq!(media_viewer::channel_policy(&app), MediaPolicy::default());
    user(
        &mut app,
        UserAction::OpenMedia {
            channel_id: SUNSET,
            message_id: SUNSET,
            index: 0,
        },
    );
    let policy = media_viewer::channel_policy(&app);
    assert_eq!(policy, MediaPolicy { downloads: false });
    let viewer = media_viewer::model(&app, policy).expect("the lightbox");
    assert!(!viewer.downloads);
    // Download, Open in browser and Copy link do nothing when hidden.
    let mut state = media_viewer::State::default();
    for message in [
        media_viewer::Message::Download,
        media_viewer::Message::OpenInBrowser,
    ] {
        assert!(media_viewer::update(&mut state, message, &app).is_empty());
    }

    // A forum post's picture: all three.
    let mut forum = forum_app(IDEAS);
    user(&mut forum, UserAction::OpenThread(SHORTCUT));
    load_post(&mut forum, SHORTCUT);
    user(
        &mut forum,
        UserAction::OpenMedia {
            channel_id: SHORTCUT,
            message_id: SHORTCUT,
            index: 0,
        },
    );
    let policy = media_viewer::channel_policy(&forum);
    assert_eq!(policy, MediaPolicy::default());
    assert!(
        media_viewer::model(&forum, policy)
            .expect("the lightbox")
            .downloads
    );
    let mut state = media_viewer::State::default();
    assert!(!media_viewer::update(&mut state, media_viewer::Message::Download, &forum).is_empty());
}

#[test]
fn video_card_play_overlay() {
    let app = forum_app(GALLERY);
    // "Release party": a video, `Play` 20 fill over the gallery card's media, 16 over a
    // list card's thumbnail.
    let video = post_card(&app, RELEASE);
    assert!(video.media.as_ref().is_some_and(|media| media.video));
    assert_eq!(card::play_icon(&video, true), Some(card::GALLERY_PLAY));
    assert_eq!(card::play_icon(&video, false), Some(card::LIST_PLAY));
    assert_eq!(card::GALLERY_PLAY, 20.0);
    assert_eq!(card::LIST_PLAY, 16.0);
    // Its poster comes through the proxy, fitted inside 480 px.
    assert!(card::media_url(&video, true).is_some());
    // "Sunset over the lake": a picture, no `Play`.
    let picture = post_card(&app, SUNSET);
    assert_eq!(card::play_icon(&picture, true), None);
    assert_eq!(card::play_icon(&picture, false), None);
}
