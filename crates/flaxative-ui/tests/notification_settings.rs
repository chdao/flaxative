//! The "Notification settings" modal and the muted look (Daily use 30, spec §3.4): the guild
//! and channel menus' "Notification settings" opens the modal of the guild
//! (`GuildNotificationSettingsModal.tsx`); each of its controls tells the store a
//! `SetGuildNotifications` change; the overrides picker lists the categories, then the
//! other channels; channels and categories muted by their own override are drawn dimmed;
//! the guild rail's tooltip says "Muted" / "Muted until {datetime}". The store is the
//! `dailyuse` scenario's READY, its clock fixed before READY so that the 15-minute mute of
//! "Quiet corner" is still running.

use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    ApiResult, App, CoreConfig, CoreEvent, GuildKey, GuildNotifChange, MuteDuration, MuteTarget,
    OverrideChange, UserAction,
};
use flaxative_ui::Local;
use flaxative_ui::screens::main::menus::{self, Target};
use flaxative_ui::screens::main::modals::notification_settings::{self as modal, Control};
use flaxative_ui::screens::main::{self, Message};
use fluxer_proto::models::MessageNotifications;
use fluxer_proto::{Snowflake, Timestamp};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

mod common;
mod headless;
use common::{GENERAL, GUILD, LOGIN_OK, WELL_KNOWN, dispatch, user};
use headless::Harness;

const DAILYUSE_READY: &str = include_str!("../../../fixtures/gateway/dailyuse_ready.json");
/// The category "Lobby" of "Forked".
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
/// The category "Quiet corner", muted for 15 minutes until 12:02 UTC in the READY.
const QUIET_CORNER: Snowflake = Snowflake(1_554_245_919_271_026_689);
/// The category "Archive", collapsed, with an INHERIT override.
const ARCHIVE: Snowflake = Snowflake(1_554_245_919_271_026_690);
/// The announcement channel "releases", muted until turned back on.
const RELEASES: Snowflake = Snowflake(1_554_245_923_565_993_990);
/// The media channel "gallery", at only mentions.
const GALLERY: Snowflake = Snowflake(1_554_245_923_565_993_992);
/// "off-topic", in "Quiet corner".
const OFF_TOPIC: Snowflake = Snowflake(1_554_245_923_565_993_995);

/// 11:50 UTC on the scenario's day: the READY's mute of "Quiet corner" runs until 12:02.
fn now() -> Timestamp {
    "2026-11-14T11:50:00.000Z".parse().expect("timestamp")
}

/// Logged in to the `dailyuse` scenario's READY at [`now`], in #general of "Forked".
fn dailyuse_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    // The login starts a new store: its clock is set after it.
    app.notif_settings.set_clock(Clock::Fixed(now()));
    let mut ready: Value = serde_json::from_str(DAILYUSE_READY).expect("dailyuse READY");
    ready["t"] = json!("READY");
    app.apply(CoreEvent::Gateway(dispatch(&ready.to_string())));
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app
}

/// Opens the modal the way the user does: "Notification settings" of the menu of `target`.
fn open_from_menu(local: &mut Local, app: &App, target: Target) -> Vec<UserAction> {
    let told = main::update(
        local,
        Message::Menus(menus::Message::Open {
            target,
            position: iced::Point::new(200.0, 200.0),
        }),
        app,
    );
    assert!(told.is_empty());
    let row = menus::model(app, target)
        .flatten()
        .iter()
        .position(|row| {
            matches!(row, flaxative_core::menus::MenuRow::Item(item) if item.label == "Notification settings")
        })
        .expect("a \"Notification settings\" row");
    main::update(local, Message::Menus(menus::Message::Pick(row)), app)
}

/// What the store is told when `message` comes from the open modal.
fn told(local: &mut Local, app: &App, message: modal::Message) -> Vec<UserAction> {
    main::update(local, Message::NotificationSettings(message), app)
}

/// `UserAction` has no `PartialEq`: the two lists say the same.
fn assert_same(actual: &[UserAction], expected: &[UserAction]) {
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
}

fn change(change: GuildNotifChange) -> Vec<UserAction> {
    vec![UserAction::SetGuildNotifications {
        guild: GuildKey::Guild(GUILD),
        change,
    }]
}

/// The control labelled `label` (in the row of `channel` for the overrides table).
fn control<'c>(controls: &'c [Control], label: &str, channel: Option<Snowflake>) -> &'c Control {
    controls
        .iter()
        .find(|control| control.label == label && control.channel_id == channel)
        .unwrap_or_else(|| panic!("no control {label:?} for {channel:?} in {controls:#?}"))
}

#[test]
fn modal_rows_bind_actions() {
    let app = dailyuse_app();
    let mut local = Local::default();

    // Both menus open it, and the store still hears of it (it ignores it).
    let opened = open_from_menu(&mut local, &app, Target::Guild(GUILD));
    assert_same(
        &opened,
        &[UserAction::OpenNotificationSettings { guild_id: GUILD }],
    );
    assert_eq!(modal::open_guild(&local), Some(GUILD));
    let _ = told(&mut local, &app, modal::Message::Close);
    assert_eq!(modal::open_guild(&local), None);
    let _ = open_from_menu(&mut local, &app, Target::Channel(GENERAL));
    assert_eq!(modal::open_guild(&local), Some(GUILD));

    let model = modal::model(&app, &local).expect("the modal of Forked");
    let controls = modal::controls(&model);

    // The guild's own rows, with what each sends.
    let cases = [
        ("Mute Forked", None, GuildNotifChange::Mute(true)),
        (
            "All messages",
            None,
            GuildNotifChange::Level(MessageNotifications::AllMessages),
        ),
        (
            "Only mentions",
            None,
            GuildNotifChange::Level(MessageNotifications::OnlyMentions),
        ),
        (
            "Nothing",
            None,
            GuildNotifChange::Level(MessageNotifications::NoMessages),
        ),
        (
            "Suppress @everyone and @here",
            None,
            GuildNotifChange::SuppressEveryone(true),
        ),
        (
            "Suppress all role mentions",
            None,
            GuildNotifChange::SuppressRoles(true),
        ),
        (
            "Mobile push notifications",
            None,
            GuildNotifChange::MobilePush(false),
        ),
        // "releases": INHERIT and muted.
        (
            "All",
            Some(RELEASES),
            GuildNotifChange::Override {
                channel_id: RELEASES,
                change: OverrideChange::Level(MessageNotifications::AllMessages),
            },
        ),
        (
            "Mentions",
            Some(RELEASES),
            GuildNotifChange::Override {
                channel_id: RELEASES,
                change: OverrideChange::Level(MessageNotifications::OnlyMentions),
            },
        ),
        (
            "Nothing",
            Some(RELEASES),
            GuildNotifChange::Override {
                channel_id: RELEASES,
                change: OverrideChange::Level(MessageNotifications::NoMessages),
            },
        ),
        (
            "Mute",
            Some(RELEASES),
            GuildNotifChange::Override {
                channel_id: RELEASES,
                change: OverrideChange::Mute(false),
            },
        ),
        // "gallery": only mentions, not muted.
        (
            "Mute",
            Some(GALLERY),
            GuildNotifChange::Override {
                channel_id: GALLERY,
                change: OverrideChange::Mute(true),
            },
        ),
        (
            "Remove override",
            Some(GALLERY),
            GuildNotifChange::RemoveOverride {
                channel_id: GALLERY,
            },
        ),
    ];
    for (label, channel, expected) in cases {
        let message = control(&controls, label, channel).message.clone();
        let actions = told(&mut local, &app, message);
        assert_eq!(
            format!("{actions:?}"),
            format!("{:?}", change(expected)),
            "{label} of {channel:?}"
        );
    }
    // A change leaves the modal open.
    assert_eq!(modal::open_guild(&local), Some(GUILD));

    // The checked state follows the store: the guild at all messages, "releases" inheriting
    // it, "gallery" at only mentions.
    assert!(control(&controls, "All messages", None).checked);
    assert!(!control(&controls, "Mute Forked", None).checked);
    assert!(control(&controls, "Mobile push notifications", None).checked);
    assert!(control(&controls, "All", Some(RELEASES)).checked);
    assert!(control(&controls, "Mute", Some(RELEASES)).checked);
    assert!(control(&controls, "Mentions", Some(GALLERY)).checked);
    assert!(!control(&controls, "All", Some(GALLERY)).checked);

    // Every row is drawn with the original's strings.
    let mut harness = Harness::new();
    let mut frame = harness.frame(modal::card(&app, &model));
    let texts = harness.texts(&mut frame);
    for wanted in [
        "Notification settings",
        "Mute Forked",
        "Muting a community hides its unread badge and prevents notifications from appearing",
        "Community notification settings",
        "All messages",
        "Only mentions",
        "Suppress @everyone and @here",
        "Suppress all role mentions",
        "Mobile push notifications",
        "Notification overrides",
        "Channel or category",
        "releases",
        "gallery",
        "Lobby",
        "Archive",
    ] {
        assert!(
            texts.iter().any(|text| text.eq_ignore_ascii_case(wanted)),
            "{wanted:?} not in {texts:?}"
        );
    }

    // A click on the "Only mentions" option reaches the store.
    let screen = main::model(&app);
    let published = {
        let mut frame = harness.frame(main::view(
            &screen,
            &main::RailModel::solo(&app),
            &local,
            &app,
        ));
        let (_, bounds) = harness
            .placed_texts(&mut frame)
            .into_iter()
            .find(|(text, _)| text == "Only mentions")
            .expect("the \"Only mentions\" option is drawn");
        harness.click(&mut frame, bounds.center(), iced::mouse::Button::Left)
    };
    let actions: Vec<UserAction> = published
        .into_iter()
        .flat_map(|message| main::update(&mut local, message, &app))
        .collect();
    assert_same(
        &actions,
        &change(GuildNotifChange::Level(MessageNotifications::OnlyMentions)),
    );
}

#[test]
fn override_picker_lists_channels_and_categories() {
    let app = dailyuse_app();
    let mut local = Local::default();
    let _ = open_from_menu(&mut local, &app, Target::Guild(GUILD));
    let model = modal::model(&app, &local).expect("the modal of Forked");

    // `GuildNotificationSettingsModal.tsx`: the categories, then the other channels, by
    // position; the labels are the names.
    let choices = modal::picker_choices(&model);
    let labels: Vec<&str> = choices.iter().map(|choice| choice.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "Lobby",
            "Quiet corner",
            "Archive",
            "general",
            "off-topic",
            "old-news",
            "announcements",
            "releases",
            "ideas",
            "gallery",
            "Docs",
            "Hangout",
            "Small room",
        ]
    );
    assert_eq!(choices[0].value, LOBBY);

    // Picking one adds an override.
    assert_same(
        &told(&mut local, &app, modal::Message::Pick(OFF_TOPIC)),
        &change(GuildNotifChange::Override {
            channel_id: OFF_TOPIC,
            change: OverrideChange::Add,
        }),
    );
    // One that has an override already is left as it is (`handleAddOverride`).
    assert!(told(&mut local, &app, modal::Message::Pick(ARCHIVE)).is_empty());
    assert!(told(&mut local, &app, modal::Message::Pick(RELEASES)).is_empty());

    // The table: by position, a channel with its category, a category without.
    let rows: Vec<(String, Option<String>)> = model
        .overrides
        .iter()
        .map(|row| (row.name.clone(), row.category.clone()))
        .collect();
    assert_eq!(
        rows,
        [
            ("Quiet corner".to_owned(), None),
            ("Archive".to_owned(), None),
            ("releases".to_owned(), Some("Lobby".to_owned())),
            ("gallery".to_owned(), Some("Lobby".to_owned())),
        ]
    );
}

#[test]
fn muted_row_dimmed() {
    let app = dailyuse_app();
    let model = main::model(&app);
    let lobby = model
        .sidebar
        .sections
        .iter()
        .find(|section| section.category_id == Some(LOBBY))
        .expect("Lobby");
    assert!(!lobby.category_muted);
    let row = |id| {
        lobby
            .channels
            .iter()
            .find(|channel| channel.id == id)
            .expect("a row")
    };
    // `ChannelItem.tsx:546`: `isChannelDirectlyMuted && styles.channelItemMutedState`.
    assert!(row(RELEASES).muted);
    assert!(!row(GENERAL).muted);
    // An override that does not mute leaves the row as it is.
    assert!(!row(GALLERY).muted);

    let quiet = model
        .sidebar
        .sections
        .iter()
        .find(|section| section.category_id == Some(QUIET_CORNER))
        .expect("Quiet corner");
    assert!(quiet.category_muted);
    // Muted through its category, not by its own override: not dimmed.
    assert!(!quiet.channels.iter().any(|channel| channel.muted));

    // Unmuted, the row is drawn as before.
    let mut app = app;
    user(&mut app, UserAction::Unmute(MuteTarget::Channel(RELEASES)));
    let model = main::model(&app);
    let releases = model
        .sidebar
        .sections
        .iter()
        .flat_map(|section| &section.channels)
        .find(|channel| channel.id == RELEASES)
        .expect("releases");
    assert!(!releases.muted);
}

#[test]
fn tooltip_shows_muted_until() {
    let mut app = dailyuse_app();
    let forked = |app: &App| {
        main::model(app)
            .guilds
            .into_iter()
            .find(|guild| guild.id == GUILD)
            .expect("Forked")
    };
    assert_eq!(forked(&app).muted, None);

    // `GuildListItemTooltip.tsx:216-229`, `getMutedText`: the end in en-US, here in UTC.
    user(
        &mut app,
        UserAction::Mute(MuteTarget::Guild(GUILD), MuteDuration::Minutes(15)),
    );
    assert_eq!(
        forked(&app).muted.as_deref(),
        Some("Muted until 11/14/2026, 12:05 PM")
    );
    user(
        &mut app,
        UserAction::Mute(MuteTarget::Guild(GUILD), MuteDuration::Forever),
    );
    assert_eq!(forked(&app).muted.as_deref(), Some("Muted"));
    user(&mut app, UserAction::Unmute(MuteTarget::Guild(GUILD)));
    assert_eq!(forked(&app).muted, None);
}
