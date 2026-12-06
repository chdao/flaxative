//! The threads UI (Text chat 31, spec §9.7 and §3.7): the chip under a thread's starter
//! message, the side panel, the create pane and the thread rows of the sidebar. Models only:
//! no renderer, so these run on Windows too.

use flaxative_core::chat::threads::ThreadStarter;
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_ui::screens::main::threads::{self, chip, create, panel};
use flaxative_ui::screens::main::{composer, messages};
use fluxer_proto::{GatewayEvent, Message, Snowflake};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");
const HISTORY: &str = include_str!("../../../fixtures/textchat/history.json");
/// The archived thread "Old bikeshed" lives here since Text chat 41 (READY lists only the
/// active threads the user joined).
const CHANNEL_TYPES: &str = include_str!("../../../fixtures/textchat/channel_types.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// ada's release message, which has no thread.
const RELEASE: Snowflake = Snowflake(1_554_250_503_313_948_672);
/// The message that started "Release checklist", and so the thread's id; the user joined it.
const THREAD: Snowflake = Snowflake(1_554_256_794_769_948_672);
/// "Old bikeshed": archived, and the user is not in it.
const ARCHIVED: Snowflake = Snowflake(1_554_257_298_086_428_672);

/// `UserAction` has no `PartialEq`: compare what `Debug` prints.
fn same(actual: Vec<UserAction>, expected: Vec<UserAction>) {
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
}

fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

fn user(app: &mut App, action: UserAction) {
    app.apply(CoreEvent::User(action));
}

/// Logged in as charlie (a Moderator of "Forked") with #general open and its showcase
/// messages loaded.
fn general() -> App {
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
    app.apply(CoreEvent::Gateway(dispatch(READY)));
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    let value: Value = serde_json::from_str(HISTORY).expect("the history fixture");
    let mut items: Vec<Message> =
        serde_json::from_value(value["messages"].clone()).expect("messages");
    items.retain(|message| message.channel_id == GENERAL);
    items.sort_by_key(|message| std::cmp::Reverse(message.id));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items,
    }));
    app
}

fn message(app: &App, id: Snowflake) -> &Message {
    &app.messages
        .by_channel
        .get(&GENERAL)
        .and_then(|messages| messages.items.get(&id))
        .unwrap_or_else(|| panic!("message {id}"))
        .message
}

#[test]
fn chip_click_opens_panel() {
    let mut app = general();

    // The starter message carries the chip: the name, the count, and (the thread's
    // messages are not loaded and it has some) no preview line.
    let model = chip::model(&app, message(&app, THREAD)).expect("a chip under the starter");
    assert_eq!(model.thread_id, THREAD);
    assert_eq!(model.name, "Release checklist");
    assert_eq!(model.count, "3 messages");
    assert_eq!(model.preview, None);
    assert_eq!(chip::count_label(1), "1 message");
    assert!(chip::model(&app, message(&app, RELEASE)).is_none());

    // No panel until the chip is clicked.
    assert!(panel::model(&app).is_none());
    let mut state = messages::State::default();
    state.sync(&app);
    let actions = messages::update(&mut state, messages::Message::OpenThread(THREAD), &app);
    same(actions.clone(), vec![UserAction::OpenThread(THREAD)]);
    for action in actions {
        user(&mut app, action);
    }
    assert_eq!(app.chat.threads.open_panel, Some(THREAD));

    let model = panel::model(&app).expect("the side panel");
    assert_eq!(model.thread_id, THREAD);
    assert_eq!(model.header, panel::PanelHeader::Thread);
    assert_eq!(model.title, "Release checklist");
    // The composer is set up from `composer_context`, as the main view's (#602): a thread
    // that is not a forum post has the channel's own placeholder
    // (`ThreadComposerArea.tsx`).
    let options = panel::composer_options(&app, THREAD);
    assert_eq!(options, composer::options(&app, THREAD));
    assert_eq!(options.placeholder, None);
    assert_eq!(
        composer::model(&app, THREAD, &options).placeholder,
        "Message #Release checklist"
    );

    // The panel's chat is the thread's, keyed by its id; its X closes it.
    let mut local = threads::State::default();
    local.sync(&app, &state);
    assert_eq!(local.panel.chat.channel(), Some(THREAD));
    let actions = threads::update(
        &mut local,
        threads::Message::Panel(panel::Message::Close),
        &app,
    );
    same(actions, vec![UserAction::CloseThread]);

    // The panel belongs to the thread's parent: in another channel it is not shown.
    user(
        &mut app,
        UserAction::SelectChannel(Snowflake(1_554_245_923_565_993_987)),
    );
    assert!(panel::model(&app).is_none());
}

/// The panel's composer follows the composer barriers (#602): timed out in the guild, the
/// timeout bar replaces it, its options say "You can't send messages in this channel.",
/// and the shell's countdown timer runs for the panel's thread.
#[test]
fn panel_composer_follows_the_timeout_barrier() {
    use flaxative_core::notif_settings::Clock;
    use flaxative_core::selectors::composer::CANNOT_SEND_PLACEHOLDER;
    let mut app = general();
    let now: fluxer_proto::Timestamp = "2026-11-14T18:00:00.000Z".parse().expect("time");
    let until: fluxer_proto::Timestamp = "2026-11-14T18:02:05.000Z".parse().expect("time");
    app.notif_settings.set_clock(Clock::Fixed(now));
    user(&mut app, UserAction::OpenThread(THREAD));
    assert!(panel::model(&app).is_some());
    assert_eq!(panel::countdown(&app), None);

    let me = app.session.user().expect("logged in").id;
    app.guilds
        .by_id
        .get_mut(&GUILD)
        .expect("the guild")
        .members
        .get_mut(&me)
        .expect("my member")
        .communication_disabled_until = Some(until);
    assert_eq!(panel::countdown(&app), Some(until));
    assert_eq!(
        panel::composer_options(&app, THREAD).placeholder.as_deref(),
        Some(CANNOT_SEND_PLACEHOLDER)
    );
    let bar = composer::barrier::model(&app, THREAD).expect("the timeout bar");
    assert_eq!(bar.countdown.as_deref(), Some("2:05"));

    // Over, the bar and the timer go.
    app.notif_settings.set_clock(Clock::Fixed(until));
    assert_eq!(panel::countdown(&app), None);
    assert_eq!(panel::composer_options(&app, THREAD).placeholder, None);
}

#[test]
fn panel_width_clamped() {
    assert_eq!(panel::WIDTH_DEFAULT, 450);
    assert_eq!(panel::clamp_width(0), panel::WIDTH_MIN);
    assert_eq!(panel::clamp_width(359), 360);
    assert_eq!(panel::clamp_width(600), 600);
    assert_eq!(panel::clamp_width(901), 900);
    assert_eq!(panel::clamp_width(u16::MAX), panel::WIDTH_MAX);

    let app = general();
    let mut state = threads::State::default();
    assert_eq!(state.panel.width, panel::WIDTH_DEFAULT);
    for (asked, kept) in [(1_000, 900), (200, 360), (512, 512)] {
        let actions = threads::update(
            &mut state,
            threads::Message::Panel(panel::Message::Resized(asked)),
            &app,
        );
        assert!(actions.is_empty(), "resizing is view state");
        assert_eq!(state.panel.width, kept);
    }
}

fn pane(state: &mut threads::State, app: &App, message: create::Message) -> Vec<UserAction> {
    threads::update(state, threads::Message::Create(message), app)
}

/// The starter composer's files (#392): the plus button asks for the dialog, the tray's
/// "Remove attachment" and a drag set the store's files again, and the create carries them.
#[test]
fn create_pane_starter_files() {
    use composer::attachments;
    use flaxative_core::chat::{FileDialog, FilePurpose, FileRef, FileSource, FilesPicked};
    let file = |id: u64, name: &str| FileRef {
        id,
        source: FileSource::Path(std::path::PathBuf::from(format!("/tmp/{name}"))),
        name: name.to_owned(),
        size: 1_024,
        content_type: "text/plain".to_owned(),
    };
    let mut app = general();
    let mut state = threads::State::default();
    threads::update(
        &mut state,
        threads::Message::StartCreate {
            channel_id: GENERAL,
            message_id: None,
        },
        &app,
    );
    same(
        pane(&mut state, &app, create::Message::Attach),
        vec![UserAction::OpenFileDialog(FileDialog::ThreadStarter {
            parent: GENERAL,
        })],
    );
    app.apply(CoreEvent::Files(FilesPicked {
        purpose: FilePurpose::ThreadStarter { parent: GENERAL },
        files: vec![file(1, "a.txt"), file(2, "b.txt"), file(3, "c.txt")],
    }));
    let tiles = create::starter_tiles(&app, state.create.as_ref().expect("the pane"));
    assert_eq!(
        tiles
            .iter()
            .map(|tile| tile.name.as_str())
            .collect::<Vec<_>>(),
        ["a.txt", "b.txt", "c.txt"]
    );
    assert_eq!(tiles[0].extension, "txt");
    assert!(tiles.iter().all(|tile| !tile.spoiler));

    // "Remove attachment" of the second tile.
    let actions = pane(
        &mut state,
        &app,
        create::Message::Tray(attachments::Message::Remove(1)),
    );
    same(
        actions.clone(),
        vec![UserAction::SetThreadStarterFiles {
            parent: GENERAL,
            files: vec![file(1, "a.txt"), file(3, "c.txt")],
        }],
    );
    for action in actions {
        user(&mut app, action);
    }
    // The first tile dragged after the second.
    pane(
        &mut state,
        &app,
        create::Message::Tray(attachments::Message::Press(0)),
    );
    pane(
        &mut state,
        &app,
        create::Message::Tray(attachments::Message::Move {
            index: 1,
            after: true,
        }),
    );
    let actions = pane(
        &mut state,
        &app,
        create::Message::Tray(attachments::Message::Release(1)),
    );
    same(
        actions.clone(),
        vec![UserAction::SetThreadStarterFiles {
            parent: GENERAL,
            files: vec![file(3, "c.txt"), file(1, "a.txt")],
        }],
    );
    for action in actions {
        user(&mut app, action);
    }
    // The spoiler and edit buttons are not on these tiles: their messages change nothing.
    assert!(
        pane(
            &mut state,
            &app,
            create::Message::Tray(attachments::Message::ToggleSpoiler(0)),
        )
        .is_empty()
    );

    pane(
        &mut state,
        &app,
        create::Message::NameChanged("Files".to_owned()),
    );
    same(
        pane(&mut state, &app, create::Message::Submit),
        vec![UserAction::CreateThread {
            channel_id: GENERAL,
            message_id: None,
            name: "Files".to_owned(),
            private: false,
            starter: ThreadStarter {
                content: String::new(),
                files: vec![file(3, "c.txt"), file(1, "a.txt")],
            },
        }],
    );
}

/// The "Private thread" switch (#478): in a text channel, not from a message, where both
/// kinds may be started; on, the thread is private.
#[test]
fn create_pane_private_switch() {
    let mut app = general();
    // Charlie may start public threads; give @everyone private ones too.
    let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    let everyone = record.roles.get_mut(&GUILD).expect("@everyone");
    everyone.permissions |= fluxer_proto::Permissions::CREATE_PRIVATE_THREADS;
    assert_eq!(create::PRIVATE_THREAD, "Private thread");
    assert_eq!(
        create::PRIVATE_THREAD_HINT,
        "Only people you invite and moderators can see this thread."
    );

    // From a message: no switch, a public thread.
    let mut state = threads::State::default();
    threads::update(
        &mut state,
        threads::Message::StartCreate {
            channel_id: GENERAL,
            message_id: Some(RELEASE),
        },
        &app,
    );
    let open = state.create.as_ref().expect("the pane");
    assert!(!create::shows_private_switch(&app, open));
    assert!(!create::private_selected(&app, open));

    // In the channel: the switch, off at first.
    let mut state = threads::State::default();
    threads::update(
        &mut state,
        threads::Message::StartCreate {
            channel_id: GENERAL,
            message_id: None,
        },
        &app,
    );
    let open = state.create.as_ref().expect("the pane");
    assert!(create::shows_private_switch(&app, open));
    assert!(!open.private);
    assert!(!create::private_selected(&app, open));
    pane(
        &mut state,
        &app,
        create::Message::NameChanged("Plans".to_owned()),
    );
    pane(&mut state, &app, create::Message::PrivateChanged(true));
    same(
        pane(&mut state, &app, create::Message::Submit),
        vec![UserAction::CreateThread {
            channel_id: GENERAL,
            message_id: None,
            name: "Plans".to_owned(),
            private: true,
            starter: ThreadStarter::default(),
        }],
    );
    pane(&mut state, &app, create::Message::PrivateChanged(false));
    same(
        pane(&mut state, &app, create::Message::Submit),
        vec![UserAction::CreateThread {
            channel_id: GENERAL,
            message_id: None,
            name: "Plans".to_owned(),
            private: false,
            starter: ThreadStarter::default(),
        }],
    );

    // Where only private threads may be started, there is no switch and the thread is
    // private (`privateSelected = canPrivate && (isPrivate || !canPublic)`).
    let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    for role in record.roles.values_mut() {
        role.permissions
            .remove(fluxer_proto::Permissions::CREATE_PUBLIC_THREADS);
    }
    let open = state.create.as_ref().expect("the pane");
    assert!(!flaxative_core::chat::threads::can_create_public_thread(
        &app, GENERAL
    ));
    assert!(!create::shows_private_switch(&app, open));
    assert!(create::private_selected(&app, open));
}

#[test]
fn create_pane_emits_create() {
    let mut app = general();
    let mut state = threads::State::default();

    // "Create thread" on ada's release message opens the pane in the panel, with the
    // message's text as the suggested name.
    let actions = threads::update(
        &mut state,
        threads::Message::StartCreate {
            channel_id: GENERAL,
            message_id: Some(RELEASE),
        },
        &app,
    );
    assert!(actions.is_empty());
    let open = state.create.as_ref().expect("the create pane");
    assert_eq!(open.parent, GENERAL);
    assert_eq!(open.message_id, Some(RELEASE));
    let suggested = create::placeholder(&app, open);
    assert!(
        suggested.starts_with("Release checklist"),
        "suggested name {suggested:?}"
    );
    assert!(!suggested.contains('\n'));
    assert!(panel::create_open(&app, &state));

    // The name typed, then Enter: the store starts the thread from the message.
    assert!(
        pane(
            &mut state,
            &app,
            create::Message::NameChanged("  Ship it  ".to_owned())
        )
        .is_empty()
    );
    same(
        pane(&mut state, &app, create::Message::Submit),
        vec![UserAction::CreateThread {
            channel_id: GENERAL,
            message_id: Some(RELEASE),
            name: "Ship it".to_owned(),
            private: false,
            starter: ThreadStarter::default(),
        }],
    );

    // What the starter composer holds goes with the create, sent into the new thread (#392).
    assert!(
        pane(
            &mut state,
            &app,
            create::Message::StarterChanged("  First!  ".to_owned())
        )
        .is_empty()
    );
    same(
        pane(&mut state, &app, create::Message::Submit),
        vec![UserAction::CreateThread {
            channel_id: GENERAL,
            message_id: Some(RELEASE),
            name: "Ship it".to_owned(),
            private: false,
            starter: ThreadStarter {
                content: "First!".to_owned(),
                files: Vec::new(),
            },
        }],
    );

    // Without a name, a thread from a message takes the suggestion (the store fills it in).
    let mut state = threads::State::default();
    threads::update(
        &mut state,
        threads::Message::StartCreate {
            channel_id: GENERAL,
            message_id: Some(RELEASE),
        },
        &app,
    );
    same(
        pane(&mut state, &app, create::Message::Submit),
        vec![UserAction::CreateThread {
            channel_id: GENERAL,
            message_id: Some(RELEASE),
            name: String::new(),
            private: false,
            starter: ThreadStarter::default(),
        }],
    );

    // A thread in the channel needs a name: the error, and nothing is sent until one is typed.
    let mut state = threads::State::default();
    threads::update(
        &mut state,
        threads::Message::StartCreate {
            channel_id: GENERAL,
            message_id: None,
        },
        &app,
    );
    assert_eq!(
        create::placeholder(&app, state.create.as_ref().expect("the pane")),
        create::NEW_THREAD
    );
    assert!(pane(&mut state, &app, create::Message::Submit).is_empty());
    assert_eq!(
        state.create.as_ref().and_then(|open| open.error.as_deref()),
        Some(create::NAME_REQUIRED)
    );
    pane(
        &mut state,
        &app,
        create::Message::NameChanged("Plans".to_owned()),
    );
    assert_eq!(
        state.create.as_ref().and_then(|open| open.error.clone()),
        None
    );

    // The thread the store opens once it is created replaces the pane.
    let thread = serde_json::json!({
        "id": "1554260000000000000",
        "type": 11,
        "guild_id": GUILD.to_string(),
        "parent_id": GENERAL.to_string(),
        "name": "Plans",
        "message_count": 0,
    });
    app.apply(CoreEvent::Api(ApiResult::ThreadCreated(Box::new(
        serde_json::from_value(thread).expect("a thread"),
    ))));
    let chat = messages::State::default();
    state.sync(&app, &chat);
    assert!(state.create.is_none());
    assert!(!panel::create_open(&app, &state));
    assert_eq!(
        panel::model(&app).map(|panel| panel.title),
        Some("Plans".to_owned())
    );

    // Cancel closes the pane.
    let mut state = threads::State::default();
    threads::update(
        &mut state,
        threads::Message::StartCreate {
            channel_id: GENERAL,
            message_id: None,
        },
        &app,
    );
    assert!(pane(&mut state, &app, create::Message::Cancel).is_empty());
    assert!(state.create.is_none());
}

#[test]
fn sidebar_thread_rows_indented() {
    let mut app = general();
    // The store learns of the archived thread the user is not in (its archiving).
    let value: Value = serde_json::from_str(CHANNEL_TYPES).expect("the channel types fixture");
    let archived = value["threads"]
        .as_array()
        .expect("threads")
        .iter()
        .find(|thread| thread["id"] == ARCHIVED.to_string())
        .expect("the archived thread")
        .clone();
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("THREAD_UPDATE", archived).expect("THREAD_UPDATE"),
    ));

    // Under #general: the joined, active thread; not the archived one the user is not in.
    let rows = threads::sidebar_rows(&app, GENERAL);
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    assert_eq!(row.id, THREAD);
    assert_eq!(row.parent, GENERAL);
    assert_eq!(row.name, "Release checklist");
    assert!(row.last);
    assert!(!row.selected);
    assert!(rows.iter().all(|row| row.id != ARCHIVED));
    // `.threadRow { padding-inline-start: 1.75rem }`, the spine at 1.5625rem.
    assert!((threads::SIDEBAR_ROW_INDENT - 28.0).abs() < f32::EPSILON);
    assert!((threads::SPINE_LEFT - 25.0).abs() < f32::EPSILON);

    // A click opens the thread's full view (`openThreadFullView`, Text chat 44).
    let mut state = threads::State::default();
    let actions = threads::update(
        &mut state,
        threads::Message::OpenFromSidebar {
            parent: GENERAL,
            thread: THREAD,
        },
        &app,
    );
    same(actions.clone(), vec![UserAction::OpenThreadFull(THREAD)]);
    for action in actions {
        user(&mut app, action);
    }
    let rows = threads::sidebar_rows(&app, GENERAL);
    assert!(rows[0].selected);

    // Opening the archived one lists it too, while it is open, as the last row.
    user(&mut app, UserAction::OpenThread(ARCHIVED));
    let rows = threads::sidebar_rows(&app, GENERAL);
    assert_eq!(
        rows.iter()
            .map(|row| (row.id, row.last))
            .collect::<Vec<_>>(),
        vec![(THREAD, false), (ARCHIVED, true)]
    );
}

/// #1323: a rest of 220 ms on a sidebar thread row loads the thread, as on a channel row
/// (`useChannelHoverPreload`).
#[test]
fn a_rest_on_a_sidebar_thread_row_loads_the_thread() {
    use flaxative_core::{ApiRequest, Effect, GatewayState};

    let mut app = general();
    app.apply(CoreEvent::GatewayState(GatewayState::Ready {
        session_id: "session".to_owned(),
    }));
    assert!(
        threads::sidebar_rows(&app, GENERAL)
            .iter()
            .any(|row| row.id == THREAD)
    );
    let mut state = threads::State::default();
    let actions = threads::update(
        &mut state,
        threads::Message::SidebarHover {
            thread: THREAD,
            hovered: true,
        },
        &app,
    );
    same(
        actions.clone(),
        vec![UserAction::HoverChannelRow {
            channel_id: THREAD,
            hovered: true,
        }],
    );
    let effects: Vec<Effect> = actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect();
    let rest = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Schedule { id, after }
                if *after == flaxative_core::messages::preload::HOVER_REST =>
            {
                Some(*id)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("the rest's timer: {effects:?}"));
    let effects = app.apply(CoreEvent::Timer(rest));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: ApiRequest::FetchMessages { channel_id, .. },
                ..
            } if *channel_id == THREAD
        )),
        "{effects:?}"
    );
}

/// The pictures of the thread open in the side panel load like the channel's: without a
/// request for them, the panel showed only their blurred placeholders.
#[test]
fn panel_thread_pictures_are_requested() {
    let mut app = general();
    user(&mut app, UserAction::OpenThread(THREAD));
    let value: Value = serde_json::from_str(HISTORY).expect("the history fixture");
    // One of #general's photo messages, posted in the thread with a picture of its own.
    let mut photo = value["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .find(|message| message["id"] == "1554250754972188672")
        .expect("the photo message")
        .clone();
    let text = serde_json::to_string(&photo)
        .expect("json")
        .replace("1554245923565993984/", "1554256794769948672/")
        .replace("photo-1-1.jpg", "thread-photo.jpg");
    photo = serde_json::from_str(&text).expect("json");
    photo["channel_id"] = Value::from(THREAD.0.to_string());
    photo["id"] = Value::from("1554256794769948673");
    let photo: Message = serde_json::from_value(photo).expect("a message");
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: THREAD,
        before: None,
        items: vec![photo],
    }));
    let url = "https://fluxer.forked.io/media/attachments/1554256794769948672/1554250750777884672/thread-photo.jpg";

    let local = flaxative_ui::Local::default();
    let model = flaxative_ui::screens::main::model(&app);
    let (still, _) = flaxative_ui::screens::main::media::wanted(&model, &app, &local);
    assert!(
        still.iter().any(|wanted| wanted.as_str().starts_with(url)),
        "{url} not in {still:#?}"
    );
}

/// A thread named as the bug forum names finished threads: the emoji, then struck-through
/// text (#622).
const DONE: &str = "✅ s̶e̶a̶r̶c̶h̶ ̶b̶o̶x̶";

/// The emoji in the names of threads, channels and guilds are drawn as Twemoji images, so
/// the screen asks for them (#622): without the request, the names kept the font's
/// monochrome glyph.
#[test]
fn name_emoji_are_requested() {
    let mut app = general();
    let mut rename = |id: Snowflake, name: &str| {
        app.channels.by_id.get_mut(&id).expect("a channel").name = Some(name.to_owned());
        if let Some(thread) = app.chat.threads.by_id.get_mut(&id) {
            thread.name = Some(name.to_owned());
        }
    };
    rename(THREAD, DONE);
    rename(GENERAL, "💬 general");
    app.guilds.by_id.get_mut(&GUILD).expect("Forked").guild.name = "Forked 🍴".to_owned();

    let local = flaxative_ui::Local::default();
    let model = flaxative_ui::screens::main::model(&app);
    let (still, _) = flaxative_ui::screens::main::media::wanted(&model, &app, &local);
    for codepoints in ["2705", "1f4ac", "1f374"] {
        let url = format!("https://fluxer.forked.io/emoji/{codepoints}.svg");
        assert!(
            still.iter().any(|wanted| wanted.as_str().starts_with(&url)),
            "{url} not in {still:#?}"
        );
    }
}
