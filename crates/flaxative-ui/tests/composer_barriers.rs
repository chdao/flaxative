//! Composer barriers and the composer's set-up (Daily use 37b, spec §3.9, #400): what
//! replaces the composer (`barriers/BarrierComponents.tsx`, `DMChannelView.tsx:476-495`,
//! `GuildChannelView.tsx:362-445`), the disabled composer without SEND_MESSAGES
//! (`ChannelTextarea.tsx`, "You can't send messages in this channel.") and the
//! `ComposerOptions` built from the core's `composer_context` instead of
//! `ComposerOptions::default()`.
//!
//! The store is the devserver `dailyuse` scenario's READY (`fixtures/gateway/dailyuse_ready.json`):
//! mallory blocked, `#announcements` denying SEND_MESSAGES to @everyone. Nothing here builds a
//! renderer.

use flaxative_core::notif_settings::Clock;
use flaxative_core::selectors::composer::{
    BarrierAction, CANNOT_SEND_PLACEHOLDER, composer_context,
};
use flaxative_core::{App, CoreEvent, FriendAction, FriendSurface, UserAction};
use flaxative_ui::screens::main::composer::{self, ComposerOptions, barrier};
use flaxative_ui::theme::icons::IconName;
use fluxer_proto::{Channel, GatewayEvent, Snowflake, Timestamp};
use serde_json::{Value, json};

mod common;
use common::{CHARLIE, GENERAL, GUILD, MALLORY, dailyuse_app, user};

/// `#announcements` of Forked: @everyone may not send (`deny: 34880`).
const ANNOUNCEMENTS: Snowflake = Snowflake(1_554_245_923_565_993_987);
/// `#ideas`, a forum.
const IDEAS: Snowflake = Snowflake(1_554_245_923_565_993_991);
/// The DM with mallory and the system user's DM, which the tests add.
const MALLORY_DM: Snowflake = Snowflake(1_554_246_065_299_914_900);
const SYSTEM_DM: Snowflake = Snowflake(1_554_246_065_299_914_901);
/// A post of `#ideas`, which the tests add.
const POST: Snowflake = Snowflake(1_554_250_000_000_000_011);

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

fn partial(id: u64, username: &str) -> Value {
    json!({
        "id": id.to_string(),
        "username": username,
        "discriminator": "0000",
        "global_name": null,
        "avatar": null,
        "avatar_color": null,
        "flags": 0
    })
}

fn create_channel(app: &mut App, value: Value) {
    let channel: Channel = serde_json::from_value(value).expect("channel");
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelCreate(Box::new(
        channel,
    ))));
}

/// The `dailyuse` store with a DM with mallory (blocked) and the system user's DM.
fn app() -> App {
    let mut app = dailyuse_app();
    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-14T18:00:00.000Z")));
    create_channel(
        &mut app,
        json!({
            "id": MALLORY_DM.to_string(),
            "type": 1,
            "last_message_id": null,
            "recipients": [partial(MALLORY, "mallory")],
        }),
    );
    let mut system = partial(0, "Fluxer");
    system["system"] = json!(true);
    create_channel(
        &mut app,
        json!({
            "id": SYSTEM_DM.to_string(),
            "type": 1,
            "last_message_id": null,
            "recipients": [system],
        }),
    );
    app
}

#[test]
fn barrier_variants() {
    let mut app = app();

    // Nothing over an ordinary channel; a channel without SEND_MESSAGES keeps its composer,
    // disabled (no bar).
    assert_eq!(barrier::model(&app, GENERAL), None);
    assert_eq!(barrier::model(&app, ANNOUNCEMENTS), None);

    // A DM with a blocked user: the Prohibit icon, the text and "Unblock", which unblocks at
    // once (`unblockUser`, no confirm).
    let blocked = barrier::model(&app, MALLORY_DM).expect("the blocked barrier");
    assert_eq!(blocked.icon, IconName::Prohibit);
    assert_eq!(
        blocked.message,
        "You have blocked mallory. Unblock them to send messages."
    );
    assert_eq!(
        blocked.action,
        Some(BarrierAction::Unblock {
            user_id: Snowflake(MALLORY)
        })
    );
    assert_eq!(blocked.action.map(BarrierAction::label), Some("Unblock"));
    assert_eq!(blocked.countdown, None);
    let mut state = composer::State::default();
    let actions = composer::update(
        &mut state,
        composer::Message::Barrier(BarrierAction::Unblock {
            user_id: Snowflake(MALLORY),
        }),
        &app,
        MALLORY_DM,
        std::time::Instant::now(),
    );
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::Friend {
                action: FriendAction::Unblock(id),
                surface: FriendSurface::DmWelcome,
                confirmed: true,
            }] if *id == Snowflake(MALLORY)
        ),
        "{actions:?}"
    );

    // The system user's DM: Info, no button.
    let system = barrier::model(&app, SYSTEM_DM).expect("the system DM barrier");
    assert_eq!(system.icon, IconName::Info);
    assert_eq!(
        system.message,
        "System announcements from Fluxer staff. You can't reply here."
    );
    assert_eq!(system.action, None);

    // Timed out in Forked: Timer, the text and the countdown, over every channel of it.
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("Forked")
        .members
        .get_mut(&Snowflake(CHARLIE))
        .expect("my member")
        .communication_disabled_until = Some(at("2026-11-14T18:02:05.000Z"));
    let timeout = barrier::model(&app, GENERAL).expect("the timeout barrier");
    assert_eq!(timeout.icon, IconName::Timer);
    assert_eq!(
        timeout.message,
        "You're timed out. Messaging, reactions, and voice are paused until the timeout expires."
    );
    assert_eq!(timeout.countdown.as_deref(), Some("2:05"));
    assert_eq!(timeout.action, None);
    assert!(barrier::model(&app, ANNOUNCEMENTS).is_some());

    // Over: the composer is back.
    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-14T18:02:05.000Z")));
    assert_eq!(barrier::model(&app, GENERAL), None);
}

#[test]
fn composer_options_from_context() {
    let mut app = app();

    // An ordinary channel: what `ComposerOptions::default()` was.
    assert_eq!(composer::options(&app, GENERAL), ComposerOptions::default());
    assert_eq!(
        ComposerOptions::from_context(&composer_context(&app, GENERAL)),
        ComposerOptions::default()
    );

    // Without SEND_MESSAGES: the disabled placeholder, nothing to send.
    let options = composer::options(&app, ANNOUNCEMENTS);
    assert_eq!(
        options.placeholder.as_deref(),
        Some(CANNOT_SEND_PLACEHOLDER)
    );
    let view = composer::model(&app, ANNOUNCEMENTS, &options);
    assert_eq!(view.placeholder, "You can't send messages in this channel.");
    assert!(!view.can_send);

    // A forum's own composer writes a new post: Enter is a new line, no slash commands, no
    // typing (`ForumComposer`, Text chat 46).
    let forum = composer::options(&app, IDEAS);
    assert!(!forum.send_on_enter);
    assert!(!forum.slash_commands);
    assert!(!forum.typing);

    // A forum post: `Send a message in "{name}"` (`ThreadComposerArea.tsx:66`).
    create_channel(
        &mut app,
        json!({
            "id": POST.to_string(),
            "type": 11,
            "guild_id": GUILD.to_string(),
            "parent_id": IDEAS.to_string(),
            "name": "Dark mode for the docs",
            "last_message_id": null,
            "thread_metadata": {
                "archived": false,
                "auto_archive_duration": 1440,
                "archive_timestamp": "2026-11-14T17:00:00.000Z",
                "locked": false
            },
        }),
    );
    let post = composer::options(&app, POST);
    assert_eq!(
        post.placeholder.as_deref(),
        Some("Send a message in \"Dark mode for the docs\"")
    );
    assert!(post.send_on_enter);

    // The main screen's composer of the selected channel uses them.
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(ANNOUNCEMENTS));
    let messages = flaxative_ui::screens::main::messages::model(
        &app,
        &flaxative_ui::screens::main::messages::State::default(),
    );
    assert_eq!(
        messages.placeholder,
        "You can't send messages in this channel."
    );
}

/// The timeout's "M:SS" counts down each second and the bar lifts when the timeout ends
/// (`CountdownTimer`, `BarrierComponents.tsx:103-118`): the shell runs a timer while the open
/// channel shows it ([`barrier::countdown`]), waking when the shown second changes.
#[test]
fn timeout_countdown_ticks() {
    let mut app = app();
    // No timer without a timeout, nor over the blocked DM's bar.
    assert_eq!(barrier::countdown(&app, GENERAL), None);
    assert_eq!(barrier::countdown(&app, MALLORY_DM), None);

    let until = at("2026-11-14T18:02:05.000Z");
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("Forked")
        .members
        .get_mut(&Snowflake(CHARLIE))
        .expect("my member")
        .communication_disabled_until = Some(until);
    assert_eq!(barrier::countdown(&app, GENERAL), Some(until));
    // Not over a DM, which no guild times out.
    assert_eq!(barrier::countdown(&app, MALLORY_DM), None);

    // The timer wakes when the whole seconds shown change: "2:05" at 125 000 ms left turns
    // "2:04" a second later; at 124 500 ms, half a second later.
    use std::time::Duration;
    assert_eq!(
        barrier::until_next_second(125_000),
        Duration::from_millis(1000)
    );
    assert_eq!(
        barrier::until_next_second(124_500),
        Duration::from_millis(500)
    );
    assert_eq!(barrier::until_next_second(1), Duration::from_millis(1));
    assert_eq!(barrier::until_next_second(0), Duration::ZERO);

    // A second on, the bar shows "2:04"; at the end it is gone, and so is the timer.
    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-14T18:00:01.000Z")));
    assert_eq!(
        barrier::model(&app, GENERAL)
            .and_then(|bar| bar.countdown)
            .as_deref(),
        Some("2:04")
    );
    app.notif_settings
        .set_clock(Clock::Fixed(at("2026-11-14T18:02:04.400Z")));
    assert_eq!(
        barrier::model(&app, GENERAL)
            .and_then(|bar| bar.countdown)
            .as_deref(),
        Some("0:01")
    );
    // While timed out the composer under the bar is disabled; when the timeout ends the bar
    // and the timer go and the composer returns, enabled.
    assert_eq!(
        composer::options(&app, GENERAL).placeholder.as_deref(),
        Some(CANNOT_SEND_PLACEHOLDER)
    );
    app.notif_settings.set_clock(Clock::Fixed(until));
    assert_eq!(barrier::model(&app, GENERAL), None);
    assert_eq!(barrier::countdown(&app, GENERAL), None);
    let options = composer::options(&app, GENERAL);
    assert_eq!(options.placeholder, None);
    assert!(composer::model(&app, GENERAL, &options).can_send);
}
