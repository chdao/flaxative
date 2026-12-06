//! Server text that made the renderer panic (#1363): a bidi paragraph separator that is not a
//! line break (U+2029, U+001C to U+001E, U+0085) between left-to-right and right-to-left text,
//! `"Ada\u{2029}עדה"`, made cosmic-text 0.15 assert (`shape.rs:960`) while iced held its
//! global font system lock, so every later text of the process panicked too. The fix is in the
//! shaper every iced text goes through (`third_party/cosmic-text/PATCHES.md`); these tests put
//! such strings in every place the server's text is drawn and lay out and draw the window
//! with the real text stack (iced's software renderer, cosmic-text): message content with
//! every markdown span, code blocks with and without highlighting, embeds, channel and
//! community names and topics, custom statuses, the profile modal's bio and pronouns, search
//! results and the search box, the edit box of a message, the channel settings' text inputs,
//! a tooltip, and plain iced `text`, `rich_text`, `text_input` and `text_editor`. Each test
//! panics at `shape.rs:960` with the published cosmic-text (run on its own: after the first
//! panic the lock is poisoned for the whole binary). A test stops at the first of its paths
//! that panics, so this shows each test reaches the shaper, not each path one by one.

use flaxative_core::admin::AdminAction;
use flaxative_core::admin::channel::ChannelTab;
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, ProfileTab, UserAction};
use flaxative_ui::screens::entity_settings::channel;
use flaxative_ui::screens::main::{media, search};
use flaxative_ui::widgets::tooltip::tooltip_for;
use flaxative_ui::{Local, view};
use fluxer_proto::{GatewayEvent, Message, Snowflake, UserProfileResponse};
use iced::widget::text::Span;
use iced::widget::tooltip::Position;
use iced::widget::{column, rich_text, span, text, text_editor, text_input};
use iced::{Font, Point, Size};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

mod common;
mod headless;

use common::{ADA, CHARLIE, GENERAL, GRACE, GUILD, LOGIN_OK, WELL_KNOWN};
use headless::Harness;

const DAILYUSE_READY: &str = include_str!("../../../fixtures/gateway/dailyuse_ready.json");
const SERVERADMIN_READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
const GRACE_PROFILE: &str = include_str!("../../../fixtures/dailyuse/profile_grace.json");
const SEARCH_RESULTS: &str = include_str!("../../../fixtures/rest/search_results.json");

/// The bidi paragraph separators `LineIter` does not split lines on.
const SEPARATORS: [char; 5] = ['\u{2029}', '\u{1C}', '\u{1D}', '\u{1E}', '\u{85}'];

/// Text whose paragraphs (split at `sep`) change direction: left to right, right to left,
/// left to right.
fn ltr_first(sep: char) -> String {
    format!("Ada{sep}עדה עדה{sep}Ada")
}

/// The same starting right to left.
fn rtl_first(sep: char) -> String {
    format!("עדה{sep}Ada")
}

/// The renderer still draws after the window: the font system lock is not poisoned.
fn assert_font_system_healthy() {
    assert!(
        iced::advanced::graphics::text::font_system()
            .write()
            .is_ok(),
        "the font system lock is poisoned"
    );
}

/// Lays `app`'s window out and draws it; returns every text drawn.
fn draw_window(app: &App, local: &Local, name: &str) -> Vec<String> {
    let mut harness = Harness::sized(Size::new(1280.0, 800.0));
    let mut frame = harness.frame(view(app, local));
    let _ = harness.draw(&frame, Point::new(5.0, 5.0), name);
    let texts = harness.texts(&mut frame);
    assert_font_system_healthy();
    texts
}

fn shows(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|t| t.contains(wanted))
}

fn local_for(app: &App) -> Local {
    // What the view measures while it is built needs the bundled fonts (#1511).
    flaxative_ui::testing::load_fonts();
    let mut local = Local::default();
    local.login.sync(app);
    local.account.messages.sync(app);
    local.account.threads.sync(app, &local.account.messages);
    local
}

fn dispatch(name: &str, data: Value) -> GatewayEvent {
    GatewayEvent::from_dispatch(name, data).expect("typed dispatch")
}

/// Logged in to `ready` (a READY frame), #general of the first community open, `history`
/// (oldest first) its last page.
fn logged_in(ready: &Value, history: Vec<Message>) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "demo".to_owned(),
        password: SecretString::from("demo"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    app.apply(CoreEvent::Gateway(dispatch("READY", ready["d"].clone())));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: history.into_iter().rev().collect(),
    }));
    app
}

/// The READY frame `ready`, with `hostile` (when given) as the community's name, every
/// channel's name and topic, every role's name and every custom status.
fn hostile_ready(ready: &str, hostile: Option<&str>) -> Value {
    let mut ready: Value = serde_json::from_str(ready).expect("READY fixture");
    let Some(hostile) = hostile else {
        return ready;
    };
    let d = &mut ready["d"];
    for guild in d["guilds"].as_array_mut().expect("guilds") {
        guild["properties"]["name"] = json!(hostile);
        for channel in guild["channels"].as_array_mut().expect("channels") {
            channel["name"] = json!(hostile);
            channel["topic"] = json!(hostile);
        }
        if let Some(roles) = guild["roles"].as_array_mut() {
            for role in roles {
                role["name"] = json!(hostile);
            }
        }
    }
    if let Some(presences) = d["presences"].as_array_mut() {
        for presence in presences {
            presence["custom_status"] = json!({
                "text": hostile, "expires_at": null, "emoji_id": null, "emoji_name": null
            });
        }
    }
    ready
}

fn message(id: u64, author: u64, content: &str, embeds: Value) -> Message {
    serde_json::from_value(json!({
        "id": id.to_string(),
        "channel_id": GENERAL.to_string(),
        "author": {
            "id": author.to_string(),
            "username": format!("user{author}"),
            "discriminator": "0000",
        },
        "type": 0,
        "content": content,
        "timestamp": format!("2026-11-20T10:{:02}:00.000Z", id % 60),
        "embeds": embeds,
    }))
    .expect("message")
}

const NEW: u64 = 1_554_260_000_000_000_000;

/// Messages carrying `h` in plain text, every markdown span, block quotes, headings, lists,
/// inline code, code blocks (plain and highlighted) and every text field of an embed.
fn hostile_history(h: &str) -> Vec<Message> {
    let embed = json!([{
        "type": "rich",
        "url": "https://example.test/page",
        "title": h,
        "description": format!("{h}\n**{h}** [{h}](https://example.test/x)"),
        "author": {"name": h, "url": "https://example.test/a"},
        "provider": {"name": h},
        "footer": {"text": h},
        "fields": [
            {"name": h, "value": h, "inline": true},
            {"name": h, "value": format!("`{h}`"), "inline": false},
        ],
        "color": 3_447_003,
    }]);
    [
        h.to_owned(),
        format!("**{h}** *{h}* __{h}__ ~~{h}~~ ||{h}|| `{h}` [{h}](https://example.test/l)"),
        format!("> {h}\n# {h}\n## {h}\n-# {h}\n- {h}\n1. {h}"),
        format!("```\n{h}\n{h}\n```"),
        format!("```rust\nlet s = \"{h}\"; // {h}\n```"),
        format!("before {h} https://example.test/{h} after"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, content)| message(NEW + i as u64, ADA, &content, json!([])))
    .chain([message(NEW + 10, ADA, "", embed)])
    .collect()
}

#[test]
fn message_content_markdown_code_and_embeds_draw() {
    for sep in SEPARATORS {
        for h in [ltr_first(sep), rtl_first(sep)] {
            let ready = hostile_ready(DAILYUSE_READY, None);
            let app = logged_in(&ready, hostile_history(&h));
            let local = local_for(&app);
            let texts = draw_window(&app, &local, "bidi_messages");
            assert!(
                shows(&texts, "Ada") && shows(&texts, "עדה"),
                "{h:?}: {texts:?}"
            );
        }
    }
}

#[test]
fn names_topics_and_custom_statuses_draw() {
    for sep in SEPARATORS {
        for h in [ltr_first(sep), rtl_first(sep)] {
            let ready = hostile_ready(DAILYUSE_READY, Some(&h));
            let mut app = logged_in(&ready, Vec::new());
            // A custom status the gateway sends later, for a member of the list.
            app.apply(CoreEvent::Gateway(dispatch(
                "PRESENCE_UPDATE",
                json!({
                    "user": {"id": GRACE.to_string(), "username": "grace", "discriminator": "0000"},
                    "status": "online",
                    "mobile": false,
                    "afk": false,
                    "custom_status": {"text": h, "expires_at": null, "emoji_id": null, "emoji_name": null},
                    "activities": [{"type": 0, "name": h}],
                    "guild_id": GUILD.to_string(),
                }),
            )));
            let local = local_for(&app);
            let texts = draw_window(&app, &local, "bidi_names");
            assert!(shows(&texts, "עדה"), "{h:?}: {texts:?}");
        }
    }
}

#[test]
fn profile_bio_and_pronouns_draw() {
    for sep in SEPARATORS {
        for h in [ltr_first(sep), rtl_first(sep)] {
            let ready = hostile_ready(DAILYUSE_READY, None);
            let mut app = logged_in(&ready, Vec::new());
            app.apply(CoreEvent::User(UserAction::OpenProfileModal {
                user_id: Snowflake(GRACE),
                guild_id: Some(GUILD),
                tab: ProfileTab::Overview,
            }));
            let mut profile: Value = serde_json::from_str(GRACE_PROFILE).expect("profile");
            profile["user_profile"]["bio"] = json!(format!("{h}\n**{h}**"));
            profile["user_profile"]["pronouns"] = json!(h);
            profile["user"]["global_name"] = json!(h);
            for badge in profile["profile_badges"].as_array_mut().expect("badges") {
                badge["label"] = json!(h);
            }
            let profile: UserProfileResponse = serde_json::from_value(profile).expect("profile");
            app.apply(CoreEvent::Api(ApiResult::Profile {
                user_id: Snowflake(GRACE),
                guild_id: Some(GUILD),
                profile: Box::new(profile),
            }));
            let local = local_for(&app);
            let texts = draw_window(&app, &local, "bidi_profile");
            assert!(shows(&texts, "עדה"), "{h:?}: {texts:?}");
        }
    }
}

#[test]
fn search_box_and_results_draw() {
    for sep in SEPARATORS {
        for h in [ltr_first(sep), rtl_first(sep)] {
            let ready = hostile_ready(DAILYUSE_READY, None);
            let mut app = logged_in(&ready, Vec::new());
            let mut local = local_for(&app);
            for message in [search::Message::Edit(h.clone()), search::Message::Submit] {
                for action in search::update(&mut local.account.search, message, &app) {
                    app.apply(CoreEvent::User(action));
                }
            }
            let mut results: Value = serde_json::from_str(SEARCH_RESULTS).expect("results");
            for message in results["messages"].as_array_mut().expect("messages") {
                message["content"] = json!(format!("{h} **{h}**"));
            }
            let results = serde_json::from_value(results).expect("search results");
            app.apply(CoreEvent::Api(ApiResult::SearchResults {
                id: app.chat.search.loading.expect("a search on its way"),
                response: Box::new(fluxer_proto::models::SearchResponse::Results(results)),
            }));
            local.account.messages.sync(&app);
            let texts = draw_window(&app, &local, "bidi_search");
            // The panel is open (the results' content is rich text, which `texts` does not
            // list; that it reached the shaper shows in this test failing without the patch).
            assert!(shows(&texts, "31 results"), "{h:?}: {texts:?}");
        }
    }
}

#[test]
fn edit_box_of_a_message_draws() {
    for sep in SEPARATORS {
        for h in [ltr_first(sep), rtl_first(sep)] {
            let ready = hostile_ready(DAILYUSE_READY, None);
            let mine = message(NEW, CHARLIE, &h, json!([]));
            let mut app = logged_in(&ready, vec![mine]);
            app.apply(CoreEvent::User(UserAction::StartEdit {
                channel_id: GENERAL,
                message_id: Snowflake(NEW),
            }));
            let local = local_for(&app);
            draw_window(&app, &local, "bidi_edit");
        }
    }
}

#[test]
fn channel_settings_text_inputs_draw() {
    for sep in SEPARATORS {
        for h in [ltr_first(sep), rtl_first(sep)] {
            let ready = hostile_ready(SERVERADMIN_READY, Some(&h));
            let mut app = logged_in(&ready, Vec::new());
            app.apply(CoreEvent::User(UserAction::Admin(
                AdminAction::OpenChannelSettings {
                    channel_id: GENERAL,
                    tab: Some(ChannelTab::Overview),
                },
            )));
            let model = channel::model(&app).expect("channel settings are open");
            let media = media::State::default();
            let mut harness = Harness::sized(Size::new(1280.0, 1600.0));
            let frame = harness.frame(channel::view(&app, &model, &media));
            let _ = harness.draw(&frame, Point::ORIGIN, "bidi_channel_settings");
            assert_font_system_healthy();
        }
    }
}

/// Any string of the server given to iced's own widgets: `text`, `rich_text`, `text_input`
/// (its value and its placeholder), `text_editor`, and the app's tooltip card, open.
#[test]
fn plain_iced_widgets_and_tooltips_draw() {
    for sep in SEPARATORS {
        for h in [ltr_first(sep), rtl_first(sep)] {
            let content = text_editor::Content::with_text(&format!("{h}\n{h}"));
            let spans: Vec<Span<'_, (), Font>> = vec![span(h.clone()), span(format!(" {h}"))];
            let mut harness = Harness::new();
            let element: flaxative_ui::Element<'_, ()> = column![
                text(h.clone()),
                rich_text(spans),
                text_input(&h, &h),
                text_input(&h, ""),
                text_editor(&content).height(80),
                tooltip_for(text("hover"), &h, Position::Bottom),
            ]
            .into();
            let mut frame = harness.frame(element);
            let _ = harness.draw(&frame, Point::ORIGIN, "bidi_widgets");
            // Hover the tooltip's target: its card opens and is laid out and drawn.
            let target = harness
                .placed(&mut frame)
                .into_iter()
                .find(|(t, _)| t == "hover")
                .map(|(_, bounds)| bounds.center())
                .expect("the tooltip's target");
            let _ = harness.event(
                &mut frame,
                target,
                &iced::Event::Mouse(iced::mouse::Event::CursorMoved { position: target }),
            );
            // (iced's tooltip overlay does not list its texts: it is drawn.)
            assert!(harness.overlay(&mut frame).is_some(), "the tooltip is open");
            assert!(harness.overlay_frame(&mut frame, target).is_some());
            assert_font_system_healthy();
        }
    }
}
