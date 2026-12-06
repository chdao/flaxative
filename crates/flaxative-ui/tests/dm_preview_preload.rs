//! The DM list's previews of DMs not opened this session, and the channel rows' hover
//! preload (#1259), through iced's widget protocol with the software renderer: the pointer
//! resting on a row, the store's requests, and the row once the answer is in.

use std::time::Duration;

use flaxative_core::settings::{PrefsChange, SettingsAction};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreEvent, Effect, GatewayState, TimerId, UserAction,
};
use flaxative_ui::Local;
use flaxative_ui::screens::main::{self, dms};
use fluxer_proto::models::PreloadedMessages;
use fluxer_proto::prefs::DmMessagePreviewMode;
use fluxer_proto::{GatewayEvent, Message, Snowflake};
use iced::advanced::widget::Tree;
use iced::{Event, Point, Rectangle, mouse};
use serde_json::json;

mod common;
use common::{DM_ADA, DM_HEDY, GRACE};

mod headless;
use headless::Harness;

/// A DM with grace, made for these tests: its last message is not loaded.
const DM_GRACE: Snowflake = Snowflake(1_554_246_065_299_914_780);
const GRACE_LAST: u64 = 1_554_262_000_000_000_000;

/// The gateway session is live: a rest on a row loads only then.
fn connect(app: &mut App) {
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "a-session".to_owned(),
    }));
}

/// The DM list of `dm_previews_app` with a DM with grace whose history nobody loaded: its
/// last message is newer than the others, so its row is the first. Connected.
fn app() -> App {
    let mut app = common::dm_previews_app();
    connect(&mut app);
    let channel = json!({
        "id": DM_GRACE.to_string(),
        "type": 1,
        "recipients": [grace_user()],
        "last_message_id": GRACE_LAST.to_string(),
    });
    let create = GatewayEvent::from_dispatch("CHANNEL_CREATE", channel).expect("a DM");
    app.apply(CoreEvent::Gateway(create));
    app
}

/// Grace as the `textchat` READY has her.
fn grace_user() -> serde_json::Value {
    let ready: serde_json::Value =
        serde_json::from_str(common::TEXTCHAT_READY).expect("textchat READY");
    ready["d"]["users"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|user| user["id"] == json!(GRACE.to_string()))
        .cloned()
        .expect("grace in the READY")
}

fn grace_message() -> Message {
    serde_json::from_value(common::dm_message(
        DM_GRACE,
        GRACE_LAST,
        GRACE,
        "Lunch on **Friday**?",
    ))
    .expect("a message")
}

fn center(rect: Rectangle) -> Point {
    Point::new(rect.x + rect.width / 2.0, rect.y + rect.height / 2.0)
}

/// Where each text is drawn in a frame of the main screen.
fn placed(harness: &mut Harness, local: &Local, app: &App) -> Vec<(String, Rectangle)> {
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.placed(&mut frame)
}

fn text_at(harness: &mut Harness, local: &Local, app: &App, text: &str) -> Rectangle {
    placed(harness, local, app)
        .into_iter()
        .find(|(shown, _)| shown == text)
        .map(|(_, bounds)| bounds)
        .unwrap_or_else(|| panic!("{text:?} is not drawn"))
}

/// Moves the pointer to `at`, hands what the widgets published to `main::update`, applies
/// the actions to the store and returns its effects and the tree for the next frame.
fn move_to(
    harness: &mut Harness,
    local: &mut Local,
    app: &mut App,
    tree: Option<Tree>,
    at: Point,
) -> (Vec<Effect>, Tree) {
    let model = main::model(app);
    let mut frame = match tree {
        Some(tree) => harness.frame_after(
            main::view(&model, &main::RailModel::solo(app), local, app),
            tree,
        ),
        None => harness.frame(main::view(&model, &main::RailModel::solo(app), local, app)),
    };
    let published: Vec<main::Message> = harness.event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::CursorMoved { position: at }),
    );
    let tree = frame.into_tree();
    let mut effects = Vec::new();
    for message in published {
        let actions = match message.clone().into_action() {
            Some(action) => vec![action],
            None => main::update(local, message, app),
        };
        for action in actions {
            effects.extend(app.apply(CoreEvent::User(action)));
        }
    }
    (effects, tree)
}

fn rest_timer(effects: &[Effect]) -> TimerId {
    let timers: Vec<TimerId> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } if *after == Duration::from_millis(220) => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(timers.len(), 1, "one 220 ms rest: {effects:?}");
    timers[0]
}

fn fetches(effects: &[Effect]) -> Vec<Snowflake> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req:
                    ApiRequest::FetchMessages {
                        channel_id,
                        before: None,
                        around: None,
                        ..
                    },
                ..
            } => Some(*channel_id),
            _ => None,
        })
        .collect()
}

/// The serial of the one preload request among `effects`, which its answer carries.
fn serial(effects: &[Effect]) -> u64 {
    let serials: Vec<u64> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::PreloadMessages { serial, .. },
                ..
            } => Some(*serial),
            _ => None,
        })
        .collect();
    assert_eq!(serials.len(), 1, "{effects:?}");
    serials[0]
}

fn preloads(effects: &[Effect]) -> Vec<Vec<Snowflake>> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::PreloadMessages { channels, .. },
                ..
            } => Some(channels.clone()),
            _ => None,
        })
        .collect()
}

/// With "All messages", the store asks for the DM nobody loaded, and its row gets its
/// preview once the answer is in. The rows keep their order and height: the other rows'
/// names do not move.
#[test]
fn a_dm_row_gets_its_preview_after_the_answer() {
    let mut app = app();
    let local = Local::default();
    let mut harness = Harness::new();
    let row = |app: &App| {
        dms::rows(app)
            .into_iter()
            .find(|row| row.channel_id == DM_GRACE)
            .expect("grace's row")
    };
    let effects = app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::WritePrefs(vec![PrefsChange::DmMessagePreviewMode(
            DmMessagePreviewMode::All,
        )]),
    )));
    // Only the DM whose newest message is not known; ada's and hedy's are loaded.
    assert_eq!(preloads(&effects), vec![vec![DM_GRACE]]);
    assert_eq!(dms::preview(&app, &row(&app)), None);
    let order: Vec<Snowflake> = dms::rows(&app).iter().map(|row| row.channel_id).collect();
    let before = placed(&mut harness, &local, &app);

    app.apply(CoreEvent::Api(ApiResult::PreloadedMessages {
        serial: serial(&effects),
        messages: PreloadedMessages([(DM_GRACE, Some(grace_message()))].into_iter().collect()),
    }));
    let preview = dms::preview(&app, &row(&app)).expect("grace's preview");
    assert_eq!(preview.prefix, "Grace H.: ");
    assert_eq!(preview.text, "Lunch on **Friday**?");
    assert_eq!(
        dms::rows(&app)
            .iter()
            .map(|row| row.channel_id)
            .collect::<Vec<_>>(),
        order
    );
    let after = placed(&mut harness, &local, &app);
    assert!(
        after.iter().any(|(text, _)| text == "Grace H.: "),
        "the preview is drawn: {after:?}"
    );
    for name in ["Ada L.", "Hedy"] {
        let at = |placed: &[(String, Rectangle)]| {
            placed
                .iter()
                .find(|(text, _)| text == name)
                .map(|(_, bounds)| *bounds)
                .unwrap_or_else(|| panic!("{name} is drawn"))
        };
        assert_eq!(at(&before), at(&after), "{name}'s row moved");
    }
}

/// With "Never" (the default), nothing is asked and no row shows a preview.
#[test]
fn no_preview_preload_while_previews_are_never() {
    let mut app = app();
    let effects = app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::WritePrefs(vec![PrefsChange::DmMessagePreviewMode(
            DmMessagePreviewMode::Never,
        )]),
    )));
    assert!(preloads(&effects).is_empty(), "{effects:?}");
    for row in dms::rows(&app) {
        assert_eq!(dms::preview(&app, &row), None, "{row:?}");
    }
}

/// The pointer resting on a DM row: after 220 ms (the test clock's timer) the DM's newest
/// page loads; leaving the row before that loads nothing.
#[test]
fn resting_on_a_dm_row_for_220_ms_loads_the_dm() {
    let mut app = app();
    let mut local = Local::default();
    let mut harness = Harness::new();
    let grace = text_at(&mut harness, &local, &app, "Grace H.");
    let hedy = text_at(&mut harness, &local, &app, "Hedy");

    // Onto grace's row and off it before the timer fires.
    let (effects, tree) = move_to(&mut harness, &mut local, &mut app, None, center(grace));
    let early = rest_timer(&effects);
    let (_, tree) = move_to(&mut harness, &mut local, &mut app, Some(tree), center(hedy));
    assert!(fetches(&app.apply(CoreEvent::Timer(early))).is_empty());

    // Back on grace's row, resting.
    let (effects, _) = move_to(
        &mut harness,
        &mut local,
        &mut app,
        Some(tree),
        center(grace),
    );
    let rest = rest_timer(&effects);
    assert!(fetches(&effects).is_empty(), "nothing before 220 ms");
    assert_eq!(fetches(&app.apply(CoreEvent::Timer(rest))), vec![DM_GRACE]);
}

/// The pointer resting on a channel row of the sidebar loads the channel as well; an
/// already loaded one (hedy's and ada's DMs here) asks for nothing.
#[test]
fn resting_on_a_sidebar_channel_row_loads_the_channel() {
    let mut app = common::app_with_history(Vec::new());
    connect(&mut app);
    let mut local = Local::default();
    let mut harness = Harness::new();
    let staff = text_at(&mut harness, &local, &app, "staff");
    let (effects, _) = move_to(&mut harness, &mut local, &mut app, None, center(staff));
    let rest = rest_timer(&effects);
    assert_eq!(
        fetches(&app.apply(CoreEvent::Timer(rest))),
        vec![Snowflake(1_554_245_927_860_961_281)]
    );

    let mut app = self::app();
    let mut local = Local::default();
    let hedy = text_at(&mut harness, &local, &app, "Hedy");
    let (effects, _) = move_to(&mut harness, &mut local, &mut app, None, center(hedy));
    let rest = rest_timer(&effects);
    assert!(fetches(&app.apply(CoreEvent::Timer(rest))).is_empty());
    assert!(app.messages.by_channel[&DM_HEDY].is_loaded());
    assert!(app.messages.by_channel[&DM_ADA].is_loaded());
}

/// A preloaded preview goes through the same masking as a loaded one (#1244,
/// `dm_preview_invite_masked`): while streaming privacy hides invite links, the invite in
/// grace's preloaded message reads "Invite link masked while sharing", never the link.
#[test]
fn a_preloaded_preview_masks_invite_links_while_streaming() {
    use flaxative_core::settings::{LocalChange, StreamerKey};
    use flaxative_core::{LocalSettings, PersistResult};
    let mut app = app();
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(uuid::Uuid::nil(), "a-token".to_owned()),
        cached_ready: None,
    }));
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Local(LocalChange::Streamer(StreamerKey::Enabled, true)),
    )));
    let effects = app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::WritePrefs(vec![PrefsChange::DmMessagePreviewMode(
            DmMessagePreviewMode::All,
        )]),
    )));
    assert_eq!(preloads(&effects), vec![vec![DM_GRACE]]);
    let invite: Message = serde_json::from_value(common::dm_message(
        DM_GRACE,
        GRACE_LAST,
        GRACE,
        "Join https://fluxer.forked.io/invite/lounge tonight",
    ))
    .expect("a message");
    app.apply(CoreEvent::Api(ApiResult::PreloadedMessages {
        serial: serial(&effects),
        messages: PreloadedMessages([(DM_GRACE, Some(invite))].into_iter().collect()),
    }));

    let row = dms::rows(&app)
        .into_iter()
        .find(|row| row.channel_id == DM_GRACE)
        .expect("grace's row");
    let preview = dms::preview(&app, &row).expect("grace's preview");
    let parse = flaxative_ui::widgets::rich_text::parse_message;
    assert_eq!(
        dms::preview_content(&app, &preview.text),
        parse("Join Invite link masked while sharing tonight")
    );
}
