//! The channel and category settings screen, its Overview tab and the duplicate modal
//! (Server administration 29; `DesktopChannelSettingsView.tsx`, `CT/ChannelOverviewTab.tsx`,
//! `CT/channel_overview_tab/{ChannelOverviewTopicEditor,SlowmodeControl}.tsx`,
//! `ChannelDuplicateModal.tsx`), without a window, over the devserver `serveradmin`
//! scenario's READY (`fixtures/gateway/serveradmin_ready.json`: the user owns "Forked").

use flaxative_core::admin::channel::{ChannelAdminAction, ChannelPage, ChannelTab};
use flaxative_core::admin::{AdminAction, FieldEdit, FormAction, SettingsTabRef};
use flaxative_core::chat::Confirm;
use flaxative_core::{ApiRequest, ApiResult, App, CoreConfig, CoreEvent, Effect, UserAction};
use flaxative_ui::screens::entity_settings::channel::{self, Message, overview, voice};
use flaxative_ui::screens::entity_settings::shell;
use flaxative_ui::screens::main::media;
use flaxative_ui::screens::main::message_actions::confirm;
use flaxative_ui::screens::main::modals::duplicate_channel;
use fluxer_proto::Snowflake;
use iced::{Rectangle, mouse};
use secrecy::SecretString;
use url::Url;

/// The screen's actions are what was expected (`UserAction` has no `PartialEq`).
macro_rules! assert_actions {
    ($actual:expr, $expected:expr $(, $($arg:tt)+)?) => {
        assert_eq!(format!("{:?}", $actual), format!("{:?}", $expected) $(, $($arg)+)?)
    };
}

mod common;
mod headless;
use common::{GUILD, LOGIN_OK, WELL_KNOWN, dispatch};
use headless::Harness;

const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");

/// The channels of "Forked" in the scenario.
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const RELEASES: Snowflake = Snowflake(1_554_245_923_565_993_990);
const DOCS: Snowflake = Snowflake(1_554_245_923_565_993_993);
const HANGOUT: Snowflake = Snowflake(1_554_245_923_565_993_994);
const IDEAS: Snowflake = Snowflake(1_554_245_923_565_993_991);
const GALLERY: Snowflake = Snowflake(1_554_245_923_565_993_992);

/// Logged in as the owner of "Forked", #general open, no settings yet.
fn logged_in() -> App {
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
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    app
}

/// The settings of `channel_id` open on the Overview.
fn settings_of(channel_id: Snowflake) -> App {
    let mut app = logged_in();
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenChannelSettings {
            channel_id,
            tab: Some(ChannelTab::Overview),
        },
    )));
    app
}

/// Applies the screen's actions to the store; the effects they asked for.
fn apply(app: &mut App, actions: Vec<UserAction>) -> Vec<Effect> {
    actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect()
}

fn texts_of(app: &App) -> Vec<String> {
    let model = channel::model(app).expect("channel settings are open");
    let media = media::State::default();
    let mut harness = Harness::new();
    let mut frame = harness.frame(channel::view(app, &model, &media));
    harness.texts(&mut frame)
}

fn has(texts: &[String], wanted: &str) -> bool {
    texts.iter().any(|text| text == wanted)
}

fn bounds_of(placed: &[(String, Rectangle)], label: &str) -> Rectangle {
    placed
        .iter()
        .find(|(text, _)| text == label)
        .map(|(_, bounds)| *bounds)
        .unwrap_or_else(|| panic!("no text {label:?} in {placed:?}"))
}

/// Clicks the text `label` of the screen and returns what it published.
fn click(app: &App, label: &str) -> Vec<Message> {
    let model = channel::model(app).expect("channel settings are open");
    let media = media::State::default();
    let mut harness = Harness::sized(iced::Size::new(1280.0, 1600.0));
    let mut frame = harness.frame(channel::view(app, &model, &media));
    let placed = harness.placed(&mut frame);
    let at = bounds_of(&placed, label).center();
    harness.click(&mut frame, at, mouse::Button::Left)
}

/// The first five texts from the sidebar's title on.
fn sidebar(texts: &[String], name: &str) -> Vec<String> {
    let start = texts
        .iter()
        .position(|text| text == name)
        .expect("the sidebar title");
    texts[start..]
        .iter()
        .filter(|text| !text.is_empty())
        .take(5)
        .cloned()
        .collect()
}

#[test]
fn sidebar_tabs_by_type() {
    // A text channel: Overview, Permissions, Invites, then "Delete channel"; the header
    // repeats the open tab's name.
    let app = settings_of(GENERAL);
    let texts = texts_of(&app);
    assert_eq!(
        sidebar(&texts, "general"),
        [
            "general",
            "Overview",
            "Permissions",
            "Invites",
            "Delete channel"
        ],
        "{texts:?}"
    );
    let model = channel::model(&app).expect("open");
    assert_eq!(
        model.nav,
        [
            ChannelTab::Overview,
            ChannelTab::Permissions,
            ChannelTab::Invites
        ]
    );
    // A row selects its tab through the store; the danger row asks the store to delete.
    assert!(matches!(
        click(&app, "Permissions").as_slice(),
        [Message::Tab(ChannelTab::Permissions)]
    ));
    let deleted = click(&app, "Delete channel");
    assert!(
        matches!(deleted.as_slice(), [Message::Delete]),
        "{deleted:?}"
    );
    assert_actions!(
        channel::update(Message::Delete, &app),
        [UserAction::Admin(AdminAction::Channel(
            ChannelAdminAction::Delete {
                channel_id: GENERAL,
                confirmed: false,
            }
        ))]
    );
    assert_actions!(
        channel::update(Message::Tab(ChannelTab::Invites), &app),
        [UserAction::Admin(AdminAction::SelectTab(
            SettingsTabRef::Channel(ChannelTab::Invites)
        ))]
    );

    // A category: Overview and Permissions, then "Delete category".
    let app = settings_of(LOBBY);
    let texts = texts_of(&app);
    let rows = sidebar(&texts, "Lobby");
    assert_eq!(
        rows[..4],
        ["Lobby", "Overview", "Permissions", "Delete category"],
        "{texts:?}"
    );
    assert!(!has(&texts, "Invites"), "{texts:?}");
}

#[test]
fn overview_fields_by_type() {
    // A text channel: its name, the topic, slowmode and the announcement switch.
    let texts = texts_of(&settings_of(GENERAL));
    for shown in [
        "Channel name",
        overview::TOPIC,
        overview::SLOWMODE,
        overview::ANNOUNCEMENT_CHANNEL,
        overview::ANNOUNCEMENT_DESCRIPTION,
    ] {
        assert!(has(&texts, shown), "{shown}: {texts:?}");
    }
    assert!(!has(&texts, overview::URL), "{texts:?}");

    // An announcement channel has the same fields, the switch on.
    let app = settings_of(RELEASES);
    let Some(ChannelPage::Overview(page)) = channel::model(&app).map(|model| model.page) else {
        panic!("the Overview");
    };
    assert_eq!(page.announcement, Some(true));
    assert!(has(&texts_of(&app), overview::ANNOUNCEMENT_CHANNEL));

    // A link channel: its name and URL, no topic, slowmode or switch.
    let texts = texts_of(&settings_of(DOCS));
    assert!(has(&texts, "Channel name"), "{texts:?}");
    assert!(has(&texts, overview::URL), "{texts:?}");
    for gone in [
        overview::TOPIC,
        overview::SLOWMODE,
        overview::ANNOUNCEMENT_CHANNEL,
    ] {
        assert!(!has(&texts, gone), "{gone}: {texts:?}");
    }

    // A voice channel: its name, topic and slowmode; the switch is a text channel's.
    let texts = texts_of(&settings_of(HANGOUT));
    assert!(has(&texts, overview::TOPIC), "{texts:?}");
    assert!(!has(&texts, overview::ANNOUNCEMENT_CHANNEL), "{texts:?}");

    // Each field edits the store's draft.
    let edit = |edit: FieldEdit| vec![UserAction::Admin(AdminAction::Form(FormAction::Edit(edit)))];
    let cases = [
        (
            overview::Message::Name("lobby".to_owned()),
            FieldEdit::Name("lobby".to_owned()),
        ),
        (
            overview::Message::Topic("Hi".to_owned()),
            FieldEdit::Topic("Hi".to_owned()),
        ),
        (overview::Message::Slowmode(300), FieldEdit::Slowmode(300)),
        (
            overview::Message::Url("https://example.org".to_owned()),
            FieldEdit::Url("https://example.org".to_owned()),
        ),
    ];
    let app = settings_of(GENERAL);
    for (message, expected) in cases {
        assert_actions!(
            channel::update(Message::Overview(message.clone()), &app),
            edit(expected),
            "{message:?}"
        );
    }
    // Enter in a field saves, as the original's form.
    assert_actions!(
        channel::update(Message::Overview(overview::Message::Submit), &app),
        [UserAction::Admin(AdminAction::Form(FormAction::Save))]
    );
}

#[test]
fn slowmode_slider_text() {
    for (seconds, shown) in [
        (0, "Off"),
        (5, "5 seconds"),
        (1, "1 second"),
        (60, "1 minute"),
        (120, "2 minutes"),
        (900, "15 minutes"),
        (3600, "1 hour"),
        (5400, "1 hour, 30 minutes"),
        (3661, "1 hour, 1 minute, 1 second"),
        (21600, "6 hours"),
    ] {
        assert_eq!(overview::slowmode_text(seconds), shown, "{seconds}");
    }
    // The value is drawn right of the slider, and follows the draft.
    let mut app = settings_of(GENERAL);
    assert!(has(&texts_of(&app), "Off"));
    let actions = channel::update(Message::Overview(overview::Message::Slowmode(300)), &app);
    apply(&mut app, actions);
    let texts = texts_of(&app);
    assert!(has(&texts, "5 minutes"), "{texts:?}");
    assert!(
        has(
            &texts,
            "Wait between messages. Members with \"Bypass slowmode\" can bypass this."
        ),
        "{texts:?}"
    );
}

#[test]
fn topic_counter() {
    // "Say hello": 9 of 1,024 characters.
    let mut app = settings_of(GENERAL);
    let texts = texts_of(&app);
    assert!(has(&texts, "9/1,024"), "{texts:?}");
    apply(
        &mut app,
        vec![UserAction::Admin(AdminAction::Form(FormAction::Edit(
            FieldEdit::Topic("x".repeat(2000)),
        )))],
    );
    // The store keeps at most 1,024.
    assert!(has(&texts_of(&app), "1,024/1,024"));
}

#[test]
fn announcement_switch_emits_action() {
    let app = settings_of(GENERAL);
    assert_actions!(
        channel::update(
            Message::Overview(overview::Message::Announcement(true)),
            &app
        ),
        [UserAction::Admin(AdminAction::Channel(
            ChannelAdminAction::SetAnnouncement {
                on: true,
                confirmed: false,
            }
        ))]
    );

    // Turning it off on an announcement channel and saving asks the follower count; with
    // followers the store asks to confirm, drawn over the screen. "Convert" sends the save.
    let mut app = settings_of(RELEASES);
    let actions = channel::update(
        Message::Overview(overview::Message::Announcement(false)),
        &app,
    );
    apply(&mut app, actions);
    let actions = channel::update(Message::Shell(shell::Message::Save), &app);
    let effects = apply(&mut app, actions);
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::FetchFollowerStats { channel_id },
                ..
            } if *channel_id == RELEASES
        )),
        "{effects:?}"
    );
    app.chat.confirm = Some(Confirm::AnnouncementOff {
        channel_id: RELEASES,
        followers: 3,
    });
    let shown = channel::confirm(&app).expect("the confirm");
    assert_eq!(shown.title, "Stop being an announcement channel?");
    assert_eq!(
        shown.body,
        "3 channels follow this channel. Converting it to a text channel removes those follows."
    );
    assert_eq!(shown.primary, "Convert");
    assert!(shown.danger);
    let texts = texts_of(&app);
    assert!(
        has(&texts, "Stop being an announcement channel?"),
        "{texts:?}"
    );
    assert_actions!(
        channel::update(Message::Confirm(confirm::Message::Confirm), &app),
        [UserAction::Admin(AdminAction::Channel(
            ChannelAdminAction::SetAnnouncement {
                on: false,
                confirmed: true,
            }
        ))]
    );
    assert_actions!(
        channel::update(Message::Confirm(confirm::Message::Cancel), &app),
        [UserAction::CloseConfirm]
    );
    // Escape closes the confirm before the screen.
    assert_actions!(channel::escape(&app), [UserAction::CloseConfirm]);

    // The delete confirm of the open channel, with its danger button.
    app.chat.confirm = Some(Confirm::DeleteChannel {
        channel_id: RELEASES,
    });
    let shown = channel::confirm(&app).expect("the confirm");
    assert_eq!(shown.title, "Delete channel");
    assert_eq!(
        shown.body,
        "Are you sure you want to delete releases? This cannot be undone."
    );
    assert_actions!(
        channel::update(Message::Confirm(confirm::Message::Confirm), &app),
        [UserAction::Admin(AdminAction::Channel(
            ChannelAdminAction::Delete {
                channel_id: RELEASES,
                confirmed: true,
            }
        ))]
    );
    // Another channel's confirm is not this screen's.
    app.chat.confirm = Some(Confirm::DeleteChannel {
        channel_id: GENERAL,
    });
    assert!(channel::confirm(&app).is_none());
    app.chat.confirm = None;
    assert_actions!(
        channel::escape(&app),
        [UserAction::Admin(AdminAction::CloseSettings)]
    );
}

/// The PATCH `effects` sent for `channel_id`.
fn patch_of(
    effects: &[Effect],
    channel_id: Snowflake,
) -> fluxer_proto::models::ChannelUpdateRequest {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                req:
                    ApiRequest::UpdateChannel {
                        channel_id: id,
                        request,
                    },
                ..
            } if *id == channel_id => Some((**request).clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the PATCH: {effects:?}"))
}

#[test]
fn every_channel_kind_can_be_renamed() {
    // Forum, media, voice, link and category channels, as their manager: the settings open
    // on the Overview, with the name field, and a new name saves as the PATCH's name.
    for (channel_id, label) in [
        (IDEAS, "Channel name"),
        (GALLERY, "Channel name"),
        (HANGOUT, "Channel name"),
        (DOCS, "Channel name"),
        (LOBBY, "Category name"),
    ] {
        let mut app = settings_of(channel_id);
        let model = channel::model(&app).expect("open");
        assert!(
            model.nav.contains(&ChannelTab::Overview),
            "{channel_id:?}: {:?}",
            model.nav
        );
        assert_eq!(model.tab, ChannelTab::Overview, "{channel_id:?}");
        let texts = texts_of(&app);
        assert!(has(&texts, label), "{channel_id:?}: {texts:?}");
        apply(
            &mut app,
            vec![UserAction::Admin(AdminAction::Form(FormAction::Edit(
                FieldEdit::Name("renamed".to_owned()),
            )))],
        );
        let effects = apply(
            &mut app,
            vec![UserAction::Admin(AdminAction::Form(FormAction::Save))],
        );
        let request = patch_of(&effects, channel_id);
        assert_eq!(request.name.as_deref(), Some("renamed"), "{channel_id:?}");
        assert_eq!(request.topic, None, "{channel_id:?}");
    }
}

#[test]
fn forum_overview_fields() {
    // A forum (`ForumOverviewTab`): its name, the post guidelines and the post slowmode;
    // no announcement switch, URL or voice settings.
    let mut app = settings_of(IDEAS);
    let texts = texts_of(&app);
    for shown in [
        "Channel name",
        "Post guidelines",
        "Slowmode for creating posts",
    ] {
        assert!(has(&texts, shown), "{shown}: {texts:?}");
    }
    for gone in [
        overview::TOPIC,
        overview::SLOWMODE,
        overview::URL,
        overview::ANNOUNCEMENT_CHANNEL,
    ] {
        assert!(!has(&texts, gone), "{gone}: {texts:?}");
    }
    // The guidelines take 4,096 characters, past a channel topic's 1,024.
    let long = "g".repeat(5000);
    apply(
        &mut app,
        vec![
            UserAction::Admin(AdminAction::Form(FormAction::Edit(FieldEdit::Topic(long)))),
            UserAction::Admin(AdminAction::Form(FormAction::Edit(FieldEdit::Slowmode(60)))),
        ],
    );
    let effects = apply(
        &mut app,
        vec![UserAction::Admin(AdminAction::Form(FormAction::Save))],
    );
    let request = patch_of(&effects, IDEAS);
    assert_eq!(
        request.topic.flatten().map(|topic| topic.chars().count()),
        Some(fluxer_proto::models::forum::FORUM_TOPIC_MAX)
    );
    assert_eq!(request.rate_limit_per_user, Some(60));
    assert_eq!(request.name, None);
}

#[test]
fn category_label_is_category_name() {
    let app = settings_of(LOBBY);
    let texts = texts_of(&app);
    assert!(has(&texts, "Category name"), "{texts:?}");
    assert!(!has(&texts, "Channel name"), "{texts:?}");
    for gone in [overview::TOPIC, overview::SLOWMODE, overview::URL] {
        assert!(!has(&texts, gone), "{gone}: {texts:?}");
    }
    let Some(ChannelPage::Overview(page)) = channel::model(&app).map(|model| model.page) else {
        panic!("the Overview");
    };
    let name = page.name.expect("the name field");
    assert_eq!(name.placeholder, "My category");
}

#[test]
fn bar_saves_and_flashes() {
    let mut app = settings_of(GENERAL);
    assert!(!has(&texts_of(&app), channel::UNSAVED_CHANGES));
    apply(
        &mut app,
        vec![UserAction::Admin(AdminAction::Form(FormAction::Edit(
            FieldEdit::Name("hello".to_owned()),
        )))],
    );
    let texts = texts_of(&app);
    for shown in [
        channel::UNSAVED_CHANGES,
        channel::RESET,
        channel::SAVE_CHANGES,
    ] {
        assert!(has(&texts, shown), "{shown}: {texts:?}");
    }
    // A tab while dirty flashes the bar and stays.
    let flash = channel::model(&app)
        .and_then(|model| model.bar)
        .expect("the bar")
        .flash;
    {
        let actions = channel::update(Message::Tab(ChannelTab::Permissions), &app);
        apply(&mut app, actions)
    };
    let model = channel::model(&app).expect("open");
    assert_eq!(model.tab, ChannelTab::Overview);
    assert_eq!(model.bar.expect("the bar").flash, flash + 1);
    // Closing while dirty flashes too.
    {
        let actions = channel::update(Message::Shell(shell::Message::Close), &app);
        apply(&mut app, actions)
    };
    assert!(channel::model(&app).is_some(), "still open");

    // "Save changes" sends the PATCH with the name alone.
    let save = click(&app, channel::SAVE_CHANGES);
    assert!(
        matches!(save.as_slice(), [Message::Shell(shell::Message::Save)]),
        "{save:?}"
    );
    let effects = {
        let actions = channel::update(save[0].clone(), &app);
        apply(&mut app, actions)
    };
    let request = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                req:
                    ApiRequest::UpdateChannel {
                        channel_id,
                        request,
                    },
                ..
            } if *channel_id == GENERAL => Some(request.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the PATCH: {effects:?}"));
    assert_eq!(request.name.as_deref(), Some("hello"));
    assert_eq!(request.topic, None);

    // "Reset" restores.
    let mut app = settings_of(GENERAL);
    apply(
        &mut app,
        vec![UserAction::Admin(AdminAction::Form(FormAction::Edit(
            FieldEdit::Name("hello".to_owned()),
        )))],
    );
    {
        let actions = channel::update(Message::Shell(shell::Message::Reset), &app);
        apply(&mut app, actions)
    };
    assert!(channel::model(&app).expect("open").bar.is_none());
}

#[test]
fn duplicate_modal_prefilled() {
    let mut app = logged_in();
    assert!(duplicate_channel::model(&app).is_none());
    apply(
        &mut app,
        vec![UserAction::Admin(AdminAction::Channel(
            ChannelAdminAction::OpenDuplicate {
                channel_id: GENERAL,
            },
        ))],
    );
    let model = duplicate_channel::model(&app).expect("the modal");
    let mut state = duplicate_channel::State::default();
    assert_eq!(state.name(&model), "general");

    let mut harness = Harness::new();
    let mut frame = harness.frame(duplicate_channel::card(&model, &state));
    let texts = harness.texts(&mut frame);
    for shown in [
        duplicate_channel::TITLE,
        "Channel name",
        "Cancel",
        "Create channel",
    ] {
        assert!(has(&texts, shown), "{shown}: {texts:?}");
    }
    // The helper, the source's name in bold.
    assert_eq!(
        model.helper,
        "The new channel will reuse the permissions from #general."
    );
    assert_eq!(
        duplicate_channel::helper_parts(&model.helper),
        (
            "The new channel will reuse the permissions from ",
            "#general",
            "."
        )
    );
    assert_eq!(
        duplicate_channel::helper_parts(
            "The new channel will reuse the permissions from this channel."
        ),
        (
            "The new channel will reuse the permissions from ",
            "this channel",
            "."
        )
    );

    // As typed, then "Create channel".
    assert!(
        duplicate_channel::update(
            &mut state,
            duplicate_channel::Message::Name("general-2".to_owned()),
            &app
        )
        .is_empty()
    );
    assert_eq!(state.name(&model), "general-2");
    assert_actions!(
        duplicate_channel::update(&mut state, duplicate_channel::Message::Submit, &app),
        [UserAction::Admin(AdminAction::Channel(
            ChannelAdminAction::Duplicate {
                channel_id: GENERAL,
                name: "general-2".to_owned(),
            }
        ))]
    );
    // Cancel closes it; once closed, a new one opens with the source's name again.
    assert_actions!(
        duplicate_channel::update(&mut state, duplicate_channel::Message::Close, &app),
        [UserAction::Admin(AdminAction::CloseModal)]
    );
    apply(&mut app, vec![UserAction::Admin(AdminAction::CloseModal)]);
    state.sync(&app);
    apply(
        &mut app,
        vec![UserAction::Admin(AdminAction::Channel(
            ChannelAdminAction::OpenDuplicate {
                channel_id: GENERAL,
            },
        ))],
    );
    let model = duplicate_channel::model(&app).expect("the modal");
    assert_eq!(state.name(&model), "general");

    // A voice channel's helper names the user limit and the bitrate.
    apply(&mut app, vec![UserAction::Admin(AdminAction::CloseModal)]);
    apply(
        &mut app,
        vec![UserAction::Admin(AdminAction::Channel(
            ChannelAdminAction::OpenDuplicate {
                channel_id: HANGOUT,
            },
        ))],
    );
    let model = duplicate_channel::model(&app).expect("the modal");
    assert!(
        model.helper.starts_with(
            "The new voice channel will reuse the permissions, user limit, and bitrate"
        ),
        "{}",
        model.helper
    );
}

// Server administration 30: the voice settings of the Overview and the Invites tab.

/// The voice channel "Small room" (a participant limit of 2).
const SMALL_ROOM: Snowflake = Snowflake(1_554_245_923_565_993_997);

const REGIONS: &str = include_str!("../../../fixtures/rest/rtc_regions.json");
const INVITES: &str = include_str!("../../../fixtures/serveradmin/invites.json");
const MODERATOR_READY: &str =
    include_str!("../../../fixtures/gateway/serveradmin_moderator_ready.json");

/// What a message of the voice settings tells the store.
fn voice_update(app: &App, message: voice::Message) -> Vec<UserAction> {
    channel::update(Message::Overview(overview::Message::Voice(message)), app)
}

fn edit(edit: FieldEdit) -> Vec<UserAction> {
    vec![UserAction::Admin(AdminAction::Form(FormAction::Edit(edit)))]
}

/// The texts of the screen after a click on `label`, in the frame that follows it.
fn texts_after_click(app: &App, label: &str) -> (Vec<Message>, Vec<String>) {
    let model = channel::model(app).expect("channel settings are open");
    let media = media::State::default();
    let mut harness = Harness::sized(iced::Size::new(1280.0, 1600.0));
    let mut frame = harness.frame(channel::view(app, &model, &media));
    let placed = harness.placed(&mut frame);
    let at = bounds_of(&placed, label).center();
    let published = harness.click(&mut frame, at, mouse::Button::Left);
    let tree = frame.into_tree();
    let mut next = harness.frame_after(channel::view(app, &model, &media), tree);
    (published, harness.texts(&mut next))
}

#[test]
fn bitrate_slider_range_by_guild() {
    // "Forked" has no bitrate feature: 8 to 96 kbps, its markers 8, 64 and 96.
    let app = settings_of(HANGOUT);
    let Some(ChannelPage::Overview(page)) = channel::model(&app).map(|model| model.page) else {
        panic!("the Overview");
    };
    let voice_model = page.voice.as_ref().expect("the voice settings");
    assert_eq!(voice_model.max_bitrate, 96_000);
    assert_eq!(voice::bitrate_markers(96), [8, 64, 96]);
    let texts = texts_of(&app);
    for shown in [voice::VOICE_QUALITY, "64 kbps", "8", "64", "96"] {
        assert!(has(&texts, shown), "{shown}: {texts:?}");
    }
    assert!(!has(&texts, "128"), "{texts:?}");

    // `getBitrateKbpsMarkers`: every stock marker under the maximum, then the maximum.
    assert_eq!(voice::bitrate_markers(128), [8, 64, 128]);
    assert_eq!(voice::bitrate_markers(256), [8, 64, 128, 256]);
    assert_eq!(voice::bitrate_markers(384), [8, 64, 128, 256, 384]);
    assert_eq!(voice::kbps_text(64), "64 kbps");

    // With AUDIO_BITRATE_384_KBPS the slider goes to 384.
    let mut app = settings_of(HANGOUT);
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("Forked")
        .guild
        .features
        .push("AUDIO_BITRATE_384_KBPS".to_owned());
    let texts = texts_of(&app);
    for shown in ["128", "256", "384"] {
        assert!(has(&texts, shown), "{shown}: {texts:?}");
    }

    // The slider moves in whole kbps; the store keeps bit/s.
    assert_actions!(
        voice_update(&app, voice::Message::Bitrate(128)),
        edit(FieldEdit::Bitrate(128_000))
    );
    let actions = voice_update(&app, voice::Message::Bitrate(128));
    apply(&mut app, actions);
    assert!(has(&texts_of(&app), "128 kbps"));
    // Its reset goes back to the factory default, 64 kbps.
    assert_actions!(
        voice_update(&app, voice::Message::Bitrate(64)),
        edit(FieldEdit::Bitrate(64_000))
    );
}

#[test]
fn user_limit_zero_is_no_limit() {
    assert_eq!(voice::participant_limit_text(0), "∞ No limit");
    assert_eq!(voice::participant_limit_text(1), "1 participant");
    assert_eq!(voice::participant_limit_text(25), "25 participants");
    assert_eq!(voice::connection_limit_text(1), "1 connection");
    assert_eq!(voice::connection_limit_text(5), "5 connections");

    // Hangout has no limit; its markers start with ∞.
    let texts = texts_of(&settings_of(HANGOUT));
    for shown in [voice::PARTICIPANT_LIMIT, "∞ No limit", "∞", "25", "99"] {
        assert!(has(&texts, shown), "{shown}: {texts:?}");
    }
    // Small room takes two.
    let app = settings_of(SMALL_ROOM);
    assert!(has(&texts_of(&app), "2 participants"));
    assert_actions!(
        voice_update(&app, voice::Message::UserLimit(0)),
        edit(FieldEdit::UserLimit(0))
    );

    // The connection limit is under "Advanced", folded at first (`defaultExpanded={false}`).
    let texts = texts_of(&app);
    assert!(has(&texts, voice::ADVANCED), "{texts:?}");
    assert!(!has(&texts, voice::CONNECTION_LIMIT), "{texts:?}");
    let (published, texts) = texts_after_click(&app, voice::ADVANCED);
    assert!(published.is_empty(), "{published:?}");
    for shown in [
        voice::CONNECTION_LIMIT,
        voice::CONNECTION_LIMIT_DESCRIPTION,
        "5 connections",
    ] {
        assert!(has(&texts, shown), "{shown}: {texts:?}");
    }
    assert_actions!(
        voice_update(&app, voice::Message::ConnectionLimit(10)),
        edit(FieldEdit::ConnectionLimit(10))
    );
}

#[test]
fn region_select_automatic_and_search() {
    let mut app = settings_of(HANGOUT);
    let region = |app: &App| {
        let Some(ChannelPage::Overview(page)) = channel::model(app).map(|model| model.page) else {
            panic!("the Overview");
        };
        page.region.clone().expect("the region select")
    };
    // Before the regions are in: "Automatic" alone.
    let choices = voice::region_choices(&region(&app), None);
    assert_eq!(choices.len(), 1);
    assert_eq!(choices[0].label, voice::AUTOMATIC);
    assert_eq!(choices[0].value, None);
    let texts = texts_of(&app);
    assert!(has(&texts, voice::VOICE_REGION), "{texts:?}");

    // The regions answered: "Automatic", then the regions by name.
    let flags_before = flaxative_ui::screens::main::media::name_emoji(&app).len();
    app.apply(CoreEvent::Api(ApiResult::RtcRegions {
        channel_id: HANGOUT,
        regions: serde_json::from_str(REGIONS).expect("regions fixture"),
    }));
    let choices = voice::region_choices(&region(&app), None);
    let labels: Vec<&str> = choices.iter().map(|choice| choice.label.as_str()).collect();
    assert_eq!(labels, [voice::AUTOMATIC, "Europe", "US East"]);
    assert_eq!(choices[1].value.as_deref(), Some("eu-central"));
    // The search filters the names.
    let found: Vec<&str> = flaxative_ui::widgets::form::filter(&choices, "eur")
        .into_iter()
        .map(|choice| choice.label.as_str())
        .collect();
    assert_eq!(found, ["Europe"]);
    let found = flaxative_ui::widgets::form::filter(&choices, "auto");
    assert_eq!(found.len(), 1);
    // And the ids (#777 item 4); the flags' images are asked for with the names' emoji.
    let found: Vec<&str> = flaxative_ui::widgets::form::filter(&choices, "us-ea")
        .into_iter()
        .map(|choice| choice.label.as_str())
        .collect();
    assert_eq!(found, ["US East"]);
    assert_eq!(choices[2].keywords.as_deref(), Some("us-east"));
    assert_eq!(
        flaxative_ui::screens::main::media::name_emoji(&app).len(),
        flags_before + 2
    );

    // Picking one edits the draft; "Automatic" is null.
    assert_actions!(
        voice_update(&app, voice::Message::Region(Some("eu-central".to_owned()))),
        edit(FieldEdit::Region(Some("eu-central".to_owned())))
    );
    let actions = voice_update(&app, voice::Message::Region(Some("eu-central".to_owned())));
    apply(&mut app, actions);
    assert_eq!(region(&app).value.as_deref(), Some("eu-central"));
    assert_actions!(
        voice_update(&app, voice::Message::Region(None)),
        edit(FieldEdit::Region(None))
    );
}

/// The moderator of the scenario whose role has UPDATE_RTC_REGION and not MANAGE_CHANNELS,
/// with the settings of Hangout open.
fn region_only_app() -> App {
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
    app.apply(CoreEvent::Gateway(dispatch(MODERATOR_READY)));
    let frame: serde_json::Value = serde_json::from_str(MODERATOR_READY).expect("READY");
    let mut role = frame["d"]["guilds"][0]["roles"]
        .as_array()
        .expect("roles")
        .iter()
        .find(|role| role["id"] == "1554245932155928576")
        .cloned()
        .expect("the Moderators role");
    let permissions: u64 = role["permissions"]
        .as_str()
        .and_then(|value| value.parse().ok())
        .expect("permissions");
    let manage_channels = 1u64 << 4;
    let update_rtc_region = 1u64 << 53;
    role["permissions"] =
        serde_json::json!(((permissions & !manage_channels) | update_rtc_region).to_string());
    let update = serde_json::json!({
        "op": 0,
        "t": "GUILD_ROLE_UPDATE",
        "d": {"guild_id": GUILD.to_string(), "role": role},
    });
    app.apply(CoreEvent::Gateway(dispatch(&update.to_string())));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenChannelSettings {
            channel_id: HANGOUT,
            tab: Some(ChannelTab::Overview),
        },
    )));
    app
}

#[test]
fn region_only_view() {
    let app = region_only_app();
    let model = channel::model(&app).expect("the Overview with UPDATE_RTC_REGION alone");
    // The moderator has MANAGE_ROLES (Permissions) and not MANAGE_CHANNELS (Invites).
    assert_eq!(model.nav, [ChannelTab::Overview, ChannelTab::Permissions]);
    assert_eq!(model.danger, None);
    let texts = texts_of(&app);
    assert!(has(&texts, voice::VOICE_REGION), "{texts:?}");
    for gone in [
        "Channel name",
        overview::TOPIC,
        overview::SLOWMODE,
        voice::VOICE_QUALITY,
        voice::PARTICIPANT_LIMIT,
        voice::ADVANCED,
        voice::CONNECTION_LIMIT,
    ] {
        assert!(!has(&texts, gone), "{gone}: {texts:?}");
    }
}

#[test]
fn channel_invites_rows_and_create() {
    let mut app = settings_of(GENERAL);
    // The fixture's invites expire at fixed dates (the first on 2026-11-19): the store's clock
    // stands on 15 November, as in `guild_settings.rs`, so the rows do not depend on the day
    // the test runs (#943).
    app.notif_settings
        .set_clock(flaxative_core::notif_settings::Clock::Fixed(
            "2026-11-15T12:00:00Z".parse().expect("time"),
        ));
    let effects = apply(
        &mut app,
        vec![UserAction::Admin(AdminAction::SelectTab(
            SettingsTabRef::Channel(ChannelTab::Invites),
        ))],
    );
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::FetchChannelInvites { channel_id },
                ..
            } if *channel_id == GENERAL
        )),
        "{effects:?}"
    );
    // While the list loads: the heading and the buttons, "Create invite" disabled.
    let texts = texts_of(&app);
    for shown in [
        "Invites",
        channel::invites::CHANNEL_INVITES_SUBTITLE,
        channel::invites::CREATE_INVITE,
        "Pause invites",
    ] {
        assert!(has(&texts, shown), "{shown}: {texts:?}");
    }
    assert!(click(&app, channel::invites::CREATE_INVITE).is_empty());

    // The channel's invites: no channel column, the code, uses and expiry of each.
    let all: Vec<fluxer_proto::models::InviteMetadata> =
        serde_json::from_str(INVITES).expect("invites fixture");
    let mine: Vec<_> = all
        .into_iter()
        .filter(|invite| invite.invite.channel.id == GENERAL)
        .collect();
    app.apply(CoreEvent::Api(ApiResult::ChannelInvites {
        channel_id: GENERAL,
        invites: mine,
    }));
    let texts = texts_of(&app);
    for shown in [
        "forked", "Hq7mPz2K", "17", "3 / 10", "Never", "INVITER", "CODE",
    ] {
        assert!(has(&texts, shown), "{shown}: {texts:?}");
    }
    for gone in ["tmpVisit", "CHANNEL"] {
        assert!(!has(&texts, gone), "{gone}: {texts:?}");
    }

    // "Create invite" opens the invite modal Daily use built.
    let published = click(&app, channel::invites::CREATE_INVITE);
    assert!(
        matches!(
            published.as_slice(),
            [Message::Invites(channel::invites::Message::Create)]
        ),
        "{published:?}"
    );
    let actions = channel::update(published[0].clone(), &app);
    assert_actions!(
        actions,
        [UserAction::Invite(flaxative_core::InviteAction::Create {
            channel_id: GENERAL
        })]
    );
    apply(&mut app, actions);
    assert_eq!(
        app.invites.create.as_ref().map(|create| create.channel_id),
        Some(GENERAL)
    );

    // "Pause invites" asks the store, as the community tab's.
    let published = click(&app, "Pause invites");
    assert_eq!(published.len(), 1, "{published:?}");
    assert_actions!(
        channel::update(published[0].clone(), &app),
        [UserAction::Admin(AdminAction::Invites(
            flaxative_core::admin::InviteListAction::SetPaused {
                guild_id: GUILD,
                paused: true,
                confirmed: false,
            }
        ))]
    );

    // No invite: the slate, with "Create invite" as its action.
    let mut app = settings_of(GENERAL);
    apply(
        &mut app,
        vec![UserAction::Admin(AdminAction::SelectTab(
            SettingsTabRef::Channel(ChannelTab::Invites),
        ))],
    );
    app.apply(CoreEvent::Api(ApiResult::ChannelInvites {
        channel_id: GENERAL,
        invites: Vec::new(),
    }));
    let texts = texts_of(&app);
    assert!(has(&texts, "No invite links"), "{texts:?}");
    let creates = texts
        .iter()
        .filter(|text| *text == channel::invites::CREATE_INVITE)
        .count();
    assert_eq!(creates, 2, "{texts:?}");
}

/// What `message` tells the store, applied; the effects.
fn send(app: &mut App, message: Message) -> Vec<Effect> {
    let actions = channel::update(message, app);
    apply(app, actions)
}

#[test]
fn forum_overview_has_the_forum_sections() {
    // Threads are active in "Forked": the tags with "Add tag" and the requirement switch,
    // the default reaction (its "Remove", as one is set), sort order and layout, the thread
    // defaults, "Age restriction" and "Content warning" (`ForumOverviewTab`). The radios'
    // labels are drawn by the radio widget, which the harness does not read.
    let app = settings_of(IDEAS);
    let texts = texts_of(&app);
    for shown in [
        "Tags",
        "Tags help people find posts. You can add up to 20 tags.",
        "Bug",
        "Feature",
        "Announcement",
        "Add tag",
        "Require people to select tags when posting",
        "Default reaction",
        "Shown on every post so people can react with one click.",
        "Remove",
        "Default sort order",
        "Default layout",
        "Default hide after inactivity",
        "Default thread slowmode",
        "Age restriction",
        "Who can open this channel",
        "Content warning",
        "Show a content warning",
    ] {
        assert!(has(&texts, shown), "{shown}: {texts:?}");
    }
    assert!(!has(&texts, "Hide media download options"));
    assert!(!has(&texts, "Warning text"));

    // A media channel: the download switch instead of the layout; no reaction, no "Remove".
    let app = settings_of(GALLERY);
    let texts = texts_of(&app);
    for shown in ["Screenshot", "Clip", "Hide media download options"] {
        assert!(has(&texts, shown), "{shown}: {texts:?}");
    }
    for gone in ["Default layout", "Remove"] {
        assert!(!has(&texts, gone), "{gone}: {texts:?}");
    }
}

#[test]
fn forum_overview_controls_tell_the_store() {
    use fluxer_proto::ForumSortOrder;
    let app = settings_of(IDEAS);
    // "Add tag" and a choice: what they publish, and what the store is told.
    assert_actions!(
        click(&app, "Add tag"),
        [Message::Overview(overview::Message::AddTag)]
    );
    assert_actions!(
        channel::update(
            Message::Overview(overview::Message::SortOrder(ForumSortOrder::CreationTime)),
            &app
        ),
        [UserAction::Admin(AdminAction::Form(FormAction::Edit(
            FieldEdit::SortOrder(ForumSortOrder::CreationTime)
        )))]
    );
    assert_actions!(
        channel::update(
            Message::Overview(overview::Message::AutoArchive(10_080)),
            &app
        ),
        [UserAction::Admin(AdminAction::Form(FormAction::Edit(
            FieldEdit::AutoArchive(10_080)
        )))]
    );
    assert_actions!(
        channel::update(
            Message::Overview(overview::Message::AgeRestriction(Some(true))),
            &app
        ),
        [UserAction::Admin(AdminAction::Form(FormAction::Edit(
            FieldEdit::AgeRestriction(Some(true))
        )))]
    );
    assert_actions!(
        channel::update(Message::Overview(overview::Message::AddTag), &app),
        [UserAction::Admin(AdminAction::Channel(
            ChannelAdminAction::OpenTagEditor { tag_id: None }
        ))]
    );
    assert_actions!(
        channel::update(Message::Overview(overview::Message::RemoveReaction), &app),
        [UserAction::Admin(AdminAction::Form(FormAction::Edit(
            FieldEdit::DefaultReaction(None)
        )))]
    );
    // The emoji button is the shell's: it opens the picker.
    assert!(
        channel::update(
            Message::Overview(overview::Message::ReactionEmoji(Rectangle::default())),
            &app
        )
        .is_empty()
    );

    // "Show a content warning" on: the text field, the default text as its placeholder.
    let mut app = settings_of(IDEAS);
    send(
        &mut app,
        Message::Overview(overview::Message::ContentWarning(true)),
    );
    let texts = texts_of(&app);
    assert!(has(&texts, "Warning text"), "{texts:?}");
}

#[test]
fn tag_editor_over_the_settings() {
    use flaxative_ui::screens::entity_settings::channel::tag_editor;
    // A tag's pencil: "Edit tag" with its values and "Delete tag"; Escape closes it before
    // the screen.
    let mut app = settings_of(IDEAS);
    send(
        &mut app,
        Message::Overview(overview::Message::EditTag(Snowflake(
            1_554_245_923_565_994_004,
        ))),
    );
    let texts = texts_of(&app);
    for shown in [
        "Edit tag",
        "Tag name",
        "Emoji",
        "Only moderators can use this tag",
        "Members who can manage posts can add or remove it.",
        "Delete tag",
        "Cancel",
        "Save",
    ] {
        assert!(has(&texts, shown), "{shown}: {texts:?}");
    }
    assert_actions!(
        channel::escape(&app),
        [UserAction::Admin(AdminAction::CloseModal)]
    );
    assert_actions!(
        click(&app, "Delete tag"),
        [Message::TagEditor(tag_editor::Message::Delete)]
    );
    let effects = send(&mut app, Message::TagEditor(tag_editor::Message::Delete));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::DeleteForumTag { .. },
                ..
            }
        )),
        "{effects:?}"
    );

    // "Add tag": "Create tag", no "Delete tag"; a name typed is the store's.
    let mut app = settings_of(IDEAS);
    send(&mut app, Message::Overview(overview::Message::AddTag));
    let texts = texts_of(&app);
    assert!(has(&texts, "Create tag"), "{texts:?}");
    assert!(!has(&texts, "Delete tag"), "{texts:?}");
    send(
        &mut app,
        Message::TagEditor(tag_editor::Message::Name("Question".to_owned())),
    );
    assert_eq!(tag_editor::model(&app).expect("open").name, "Question");
    send(&mut app, Message::TagEditor(tag_editor::Message::Close));
    assert!(tag_editor::model(&app).is_none());
}
