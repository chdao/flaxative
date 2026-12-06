//! A forum post card's reactions (#620): the starter's reactions other than the forum's
//! default one, as the message's reaction pills on one line above the footer, "+N" for
//! those that do not fit; a click on a pill toggles the user's reaction on the starter, as
//! under the message, except on a locked or archived post. Both layouts. The widgets run
//! through iced's widget protocol with the software renderer.

use flaxative_core::selectors::post_card;
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::screens::main::forum::{self, Message, State, post_card as card, post_list};
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::{ReactionEmoji, Snowflake};
use iced::{Point, Rectangle, mouse};
use serde_json::json;
use time::UtcOffset;

mod common;
mod headless;
use common::{COMPACT_POST, IDEAS, SOUNDS_POST, forum_app_with_reactions};
use headless::{Frame, Harness};

/// A list card's width: the forum's content column in a wide window.
const LIST_WIDTH: f32 = 700.0;

fn unicode(name: &str) -> ReactionEmoji {
    ReactionEmoji {
        id: None,
        name: name.to_owned(),
        animated: false,
    }
}

/// The card of `post`, a list card `LIST_WIDTH` wide or a gallery card `grid` wide.
fn card_frame<'a>(
    ui: &mut Harness,
    app: &'a App,
    post: Snowflake,
    grid: Option<f32>,
) -> Frame<'a, Message> {
    let model = post_card(app, post);
    ui.frame(card::view(
        app,
        post,
        &model,
        (grid, grid.unwrap_or(LIST_WIDTH)),
        None,
        (1_763_000_000, UtcOffset::UTC),
    ))
}

fn center(bounds: Rectangle) -> Point {
    Point::new(
        bounds.x + bounds.width / 2.0,
        bounds.y + bounds.height / 2.0,
    )
}

/// The bounds of the text `label`, the first (`nth` 0) or a later one.
fn text_at(placed: &[(String, Rectangle)], label: &str, nth: usize) -> Rectangle {
    placed
        .iter()
        .filter(|(text, _)| text == label)
        .nth(nth)
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("{label:?} #{nth} in {placed:?}"))
}

#[test]
fn list_card_shows_the_starters_reactions_and_a_click_toggles_one() {
    let mut app = forum_app_with_reactions(IDEAS);
    let mut ui = Harness::new();
    let mut frame = card_frame(&mut ui, &app, SOUNDS_POST, None);
    let placed = ui.placed(&mut frame);
    let texts: Vec<&str> = placed.iter().map(|(text, _)| text.as_str()).collect();
    // The pills: 🎉 5, the custom emoji (drawn as its picture: no text) 3, 🚀 1; 👍 only once,
    // in the footer's default reaction with its count.
    for label in ["🎉", "5", "3", "🚀", "1", "4"] {
        assert!(texts.contains(&label), "{label:?} in {texts:?}");
    }
    assert_eq!(texts.iter().filter(|text| **text == "👍").count(), 1);
    // One line, above the footer.
    let party = text_at(&placed, "🎉", 0);
    let rocket = text_at(&placed, "🚀", 0);
    assert!((party.y - rocket.y).abs() < 1.0, "{party:?} {rocket:?}");
    let footer = text_at(&placed, "👍", 0);
    assert!(party.y < footer.y, "the pills are above the footer");
    assert!(!texts.iter().any(|text| text.starts_with('+')), "{texts:?}");

    // A click on 🎉 (the user's): takes it back on the starter, at once.
    let published = ui.click(&mut frame, center(party), mouse::Button::Left);
    assert_eq!(
        published,
        vec![Message::ReactWith(SOUNDS_POST, unicode("🎉"))]
    );
    drop(frame);
    let mut state = State::default();
    let actions = forum::update(&mut state, published[0].clone(), &app);
    assert_eq!(
        format!("{actions:?}"),
        format!(
            "{:?}",
            vec![UserAction::Forum(
                flaxative_core::chat::ForumAction::ToggleReaction {
                    post: SOUNDS_POST,
                    emoji: unicode("🎉"),
                }
            )]
        )
    );
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
    let model = post_card(&app, SOUNDS_POST);
    let party = model
        .reactions
        .iter()
        .find(|pill| pill.emoji.reaction_emoji() == unicode("🎉"))
        .expect("🎉");
    assert_eq!((party.count, party.me), (4, false));
}

#[test]
fn cards_keep_one_line_of_pills_with_a_count_of_the_rest() {
    let app = forum_app_with_reactions(IDEAS);
    let model = post_card(&app, COMPACT_POST);
    assert_eq!(model.reactions.len(), 20);
    let counts: Vec<u32> = model.reactions.iter().map(|pill| pill.count).collect();
    let mut ui = Harness::new();
    for grid in [None, Some(post_list::gallery_card_width(960.0, 4))] {
        let width = card::body_width(&model, grid.unwrap_or(LIST_WIDTH), grid.is_some());
        let shown = card::fitting_reactions(&counts, width);
        assert!(shown > 1 && shown < 20, "{grid:?}: {shown} fit");
        let mut frame = card_frame(&mut ui, &app, COMPACT_POST, grid);
        let placed = ui.placed(&mut frame);
        let more = format!("+{}", 20 - shown);
        let chip = text_at(&placed, &more, 0);
        // Every pill shown and the chip on the same line, inside the card.
        let first = text_at(&placed, "❤️", 0);
        assert!(
            (chip.center_y() - first.center_y()).abs() < 2.0,
            "{chip:?} {first:?}"
        );
        assert!(
            chip.x + chip.width <= grid.unwrap_or(LIST_WIDTH),
            "{chip:?}"
        );
        let others = [
            "😂", "👀", "🔥", "✅", "💯", "🙏", "🤔", "💡", "🐛", "⭐", "🙌", "👏", "🌈", "🍕",
            "🎯", "🧪", "📌", "🛠️", "🦀",
        ];
        let drawn = others
            .iter()
            .filter(|emoji| placed.iter().any(|(text, _)| text == *emoji))
            .count();
        assert_eq!(drawn + 1, shown, "{grid:?}: {placed:?}");
    }
    // The gallery card is narrower: fewer pills than the list card.
    let list = card::fitting_reactions(&counts, card::body_width(&model, LIST_WIDTH, false));
    let gallery = card::fitting_reactions(
        &counts,
        card::body_width(&model, post_list::gallery_card_width(960.0, 4), true),
    );
    assert!(gallery < list, "{gallery} < {list}");
}

#[test]
fn a_locked_posts_pills_do_not_toggle() {
    let mut app = forum_app_with_reactions(IDEAS);
    let mut post = app
        .chat
        .threads
        .by_id
        .get(&SOUNDS_POST)
        .expect("the post")
        .clone();
    post.thread_metadata.as_mut().expect("metadata").locked = true;
    let mut value = serde_json::to_value(&post).expect("a channel");
    value["newly_created"] = json!(false);
    let frame = json!({"op": 0, "t": "THREAD_UPDATE", "s": 2, "d": value});
    app.apply(CoreEvent::Gateway(common::dispatch(&frame.to_string())));
    assert!(!post_card(&app, SOUNDS_POST).reactions_enabled);

    let mut ui = Harness::new();
    let mut frame = card_frame(&mut ui, &app, SOUNDS_POST, None);
    let placed = ui.placed(&mut frame);
    let party = text_at(&placed, "🎉", 0);
    let published = ui.click(&mut frame, center(party), mouse::Button::Left);
    assert!(
        !published
            .iter()
            .any(|message| matches!(message, Message::ReactWith(..))),
        "{published:?}"
    );
}

#[test]
fn reactions_hidden_with_show_reactions_off() {
    let mut app = forum_app_with_reactions(IDEAS);
    let settings = app
        .session
        .user_settings
        .get_or_insert_with(Default::default);
    settings.apply(&UserSettingsPatch {
        render_reactions: Some(false),
        ..UserSettingsPatch::default()
    });
    let mut ui = Harness::new();
    let mut frame = card_frame(&mut ui, &app, SOUNDS_POST, None);
    let texts = ui.texts(&mut frame);
    assert!(!texts.iter().any(|text| text == "🎉"), "{texts:?}");
}
