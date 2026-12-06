//! Relative `<t:…:R>` timestamps outside message text count from the store's clock, as
//! message content does from the shell's: in a profile bio, a forum's guidelines and the
//! forum composer's preview (#1003).
//!
//! The markup is drawn by iced's `rich_text`, which reports no text to an operation, so the
//! tests compare drawn frames: the same distance from now draws the same at any clock, and
//! another distance draws something else.

mod common;
mod headless;

use common::{ADA, GUILD, IDEAS, forum_app, user};
use flaxative_core::chat::ForumAction;
use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::{forum_view, profile};
use flaxative_core::{ApiResult, App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::{self, composer as body, forum, media, profile_popout};
use fluxer_proto::{Snowflake, Timestamp, UserProfileResponse};
use iced::{Point, Rectangle};

/// 2026-11-14T18:00:00Z.
const NOW: i64 = 1_794_679_200;
/// Ten years (of 365 days) before [`NOW`].
const EARLIER: i64 = NOW - 10 * 365 * 86_400;
const HOURS_2: i64 = 2 * 3_600;
const DAYS_3: i64 = 3 * 86_400;

fn at(app: &mut App, now: i64) {
    let now = Timestamp::from_unix_millis(now * 1000).expect("a time");
    app.notif_settings.set_clock(Clock::Fixed(now));
}

fn markup(then: i64) -> String {
    format!("Next meetup <t:{then}:R>")
}

fn pixels<M>(view: flaxative_ui::Element<'_, M>) -> Vec<u8> {
    let mut harness = headless::Harness::new();
    let frame = harness.frame(view);
    harness.draw(&frame, Point::ORIGIN, "markup_relative_time")
}

/// `draw(now, then)` draws the markup for a time `then` with the store's clock at `now`.
fn counts_from_now(mut draw: impl FnMut(i64, i64) -> Vec<u8>) {
    let in_two_hours = draw(NOW, NOW + HOURS_2);
    // Two hours ahead of the clock draws the same at any clock ("in 2 hours")…
    assert!(
        in_two_hours == draw(EARLIER, EARLIER + HOURS_2),
        "the timestamp does not count from the store's clock"
    );
    // …and something else three days ahead (so the markup is drawn at all).
    assert!(
        in_two_hours != draw(NOW, NOW + DAYS_3),
        "the timestamp is not drawn"
    );
}

#[test]
fn forum_guidelines_count_from_now() {
    counts_from_now(|now, then| {
        let mut app = forum_app(IDEAS);
        at(&mut app, now);
        pixels(forum::guidelines::view(&app, &markup(then), true))
    });
}

#[test]
fn forum_composer_preview_counts_from_now() {
    counts_from_now(|now, then| {
        let mut app = forum_app(IDEAS);
        at(&mut app, now);
        user(
            &mut app,
            UserAction::Forum(ForumAction::OpenComposer { title: None }),
        );
        user(
            &mut app,
            UserAction::Forum(ForumAction::ComposerPreview(true)),
        );
        let text = markup(then);
        user(
            &mut app,
            UserAction::ComposerEdited {
                channel_id: IDEAS,
                cursor: text.len(),
                text,
            },
        );
        let model = forum_view(&app, IDEAS).composer.expect("composing");
        assert!(model.preview);
        let text_box = body::State::default();
        pixels(forum::composer::view(&app, &model, &text_box, None, IDEAS))
    });
}

#[test]
fn profile_bio_counts_from_now() {
    counts_from_now(|now, then| {
        let mut app = common::app_with_history(Vec::new());
        at(&mut app, now);
        let mut local = Local::default();
        for action in main::update(
            &mut local,
            main::Message::OpenProfile {
                user_id: Snowflake(ADA),
                guild_id: Some(GUILD),
                bounds: Rectangle::default(),
            },
            &app,
        ) {
            app.apply(CoreEvent::User(action));
        }
        let mut json: serde_json::Value =
            serde_json::from_str(include_str!("../../../fixtures/rest/user_profile.json"))
                .expect("profile");
        json["user_profile"]["bio"] = markup(then).into();
        json["guild_member_profile"]["bio"] = markup(then).into();
        let answered: UserProfileResponse = serde_json::from_value(json).expect("profile");
        app.apply(CoreEvent::Api(ApiResult::Profile {
            user_id: Snowflake(ADA),
            guild_id: Some(GUILD),
            profile: Box::new(answered),
        }));
        let popout = profile::popout(&app).expect("open");
        let media = media::State::default();
        pixels(profile_popout::card(&popout, &app, &media))
    });
}
