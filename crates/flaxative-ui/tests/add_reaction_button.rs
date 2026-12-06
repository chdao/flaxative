//! The add-reaction button at the end of a message's reaction row (#1514: "the reaction
//! button under the images doesn't do anything"): clicked, it opens the emoji picker for that
//! message, anchored to it (`MessageReactions.tsx`, `handleOpenReactionPicker`), and the
//! emoji picked there is added to that message. Under a sticker, under a picture and under
//! text alike; a click on a pill still toggles it. The widgets run through iced's widget
//! protocol with the software renderer: no window, no GPU.

use flaxative_core::chat::PickTarget;
use flaxative_core::{ApiRequest, App, CoreEvent, Effect, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::expressions::{self, emoji_grid};
use flaxative_ui::screens::main::{self, Message, messages};
use flaxative_ui::widgets::message_content::reactions;
use fluxer_proto::{Message as ProtoMessage, Snowflake};
use iced::{Event, Point, mouse};
use serde_json::{Value, json};

mod common;
use common::{ADA, GENERAL, app_with_history};

mod headless;
use headless::Harness;

const MESSAGE: u64 = 1_554_260_000_000_000_100;

/// ada's message with `content` and one 👍 from someone else.
fn reacted(content: Value) -> ProtoMessage {
    let mut message = json!({
        "id": MESSAGE.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "",
        "timestamp": "2026-11-11T14:00:00.000Z",
        "reactions": [{"emoji": {"id": null, "name": "👍"}, "count": 1}]
    });
    for (key, value) in content.as_object().expect("an object") {
        message[key] = value.clone();
    }
    serde_json::from_value(message).expect("a message")
}

/// The kinds of message Charles saw it under, and plain text.
fn messages() -> Vec<(&'static str, ProtoMessage)> {
    vec![
        (
            "a sticker",
            reacted(json!({
                "stickers": [{"id": "1554247100000000002", "name": "dance", "animated": true}]
            })),
        ),
        (
            "a picture",
            reacted(json!({
                "attachments": [{
                    "id": "1554260000000000101",
                    "filename": "photo.jpg",
                    "content_type": "image/jpeg",
                    "size": 364_500,
                    "url": "https://fluxer.forked.io/media/attachments/1/2/photo.jpg",
                    "proxy_url": "https://fluxer.forked.io/media/attachments/1/2/photo.jpg",
                    "width": 1080,
                    "height": 1350,
                    "flags": 0
                }]
            })),
        ),
        ("text", reacted(json!({"content": "ship it"}))),
    ]
}

fn is_reaction_event(message: &Message, wanted: fn(&reactions::Message) -> bool) -> bool {
    matches!(
        message,
        Message::Messages(messages::Message::Reactions { message: id, event })
            if *id == Snowflake(MESSAGE) && wanted(event)
    )
}

/// What the row's widgets published for a click at `at`, after the pointer moved there.
fn click(harness: &mut Harness, app: &App, local: &Local, at: Point) -> Vec<Message> {
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    let _ = harness.event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::CursorMoved { position: at }),
    );
    harness.click(&mut frame, at, mouse::Button::Left)
}

/// Where the 👍 pill is: the pointer swept until the pill says it is hovered.
fn pill(harness: &mut Harness, app: &App, local: &Local) -> Point {
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    for y in (40u16..590).rev().step_by(3) {
        for x in (60u16..700).step_by(3) {
            let at = Point::new(f32::from(x), f32::from(y));
            let published = harness.event(
                &mut frame,
                at,
                &Event::Mouse(mouse::Event::CursorMoved { position: at }),
            );
            if published.iter().any(|message| {
                is_reaction_event(message, |event| {
                    matches!(event, reactions::Message::Hover { hovering: true, .. })
                })
            }) {
                return at;
            }
        }
    }
    panic!("the 👍 pill is on screen");
}

#[test]
fn the_add_reaction_button_opens_the_picker_and_reacts() {
    for (kind, message) in messages() {
        let mut app = app_with_history(vec![message]);
        let mut local = Local::default();
        let mut harness = Harness::new();
        let pill = pill(&mut harness, &app, &local);

        // A click on the pill toggles it, as before.
        let published = click(&mut harness, &app, &local, pill);
        assert!(
            published
                .iter()
                .any(|message| is_reaction_event(message, |event| {
                    matches!(event, reactions::Message::Toggle(_))
                })),
            "under {kind}: the pill toggles: {published:?}"
        );

        // The button is the first thing right of the pill that is neither the pill nor empty.
        let button = (0u16..8)
            .flat_map(|dy| (1u16..60).map(move |dx| (dx * 2, dy * 2)))
            .map(|(dx, dy)| Point::new(pill.x + f32::from(dx), pill.y - f32::from(dy)))
            .find_map(|at| {
                let published = click(&mut harness, &app, &local, at);
                let other = published.iter().any(|message| {
                    is_reaction_event(message, |event| {
                        !matches!(
                            event,
                            reactions::Message::Toggle(_)
                                | reactions::Message::Hover { .. }
                                | reactions::Message::TooltipOpened(_)
                                | reactions::Message::OpenReactors(_)
                        )
                    })
                });
                other.then_some((at, published))
            });
        let (at, published) = button.unwrap_or_else(|| panic!("under {kind}: the add button"));

        let mut actions = Vec::new();
        for message in published {
            actions.extend(main::update(&mut local, message, &app));
        }
        for action in actions {
            let _ = app.apply(CoreEvent::User(action));
        }
        let open = local
            .expressions
            .open
            .unwrap_or_else(|| panic!("under {kind}: the button opens the emoji picker"));
        assert_eq!(
            open.target,
            PickTarget::Reaction {
                channel_id: GENERAL,
                message_id: Snowflake(MESSAGE),
            },
            "under {kind}"
        );
        let anchor = open
            .anchor
            .unwrap_or_else(|| panic!("under {kind}: anchored"));
        assert!(
            anchor.contains(at),
            "under {kind}: anchored to the button: {anchor:?} vs {at:?}"
        );

        // The first emoji picked there is added to the message.
        let model = expressions::emoji_model(&app, &local.expressions);
        let section = model
            .sections
            .iter()
            .position(|section| !section.items.is_empty())
            .expect("a section of emoji");
        let actions = main::update(
            &mut local,
            Message::Expressions(expressions::Message::Emoji(emoji_grid::Message::Pick(
                section, 0,
            ))),
            &app,
        );
        let mut added = false;
        for action in actions {
            assert!(
                matches!(
                    &action,
                    UserAction::PickEmoji {
                        target: PickTarget::Reaction { message_id, .. },
                        ..
                    } if *message_id == Snowflake(MESSAGE)
                ),
                "under {kind}: {action:?}"
            );
            for effect in app.apply(CoreEvent::User(action)) {
                if let Effect::Api {
                    req: ApiRequest::AddReaction { message_id, .. },
                    ..
                } = effect
                {
                    added |= message_id == Snowflake(MESSAGE);
                }
            }
        }
        assert!(added, "under {kind}: the picked emoji is added");
    }
}
