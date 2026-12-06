//! Threads (Text chat plan, Task 18; spec §6.2 "Threads", scope of §17 Q4): which guilds
//! have them, the THREAD_* events, the side panel, creating a thread, the chip under the
//! starter message and the sidebar's joined threads.

use flaxative_core::chat::threads::ThreadStarter;
use flaxative_core::chat::threads::{
    can_create_private_thread, can_create_public_thread, suggested_name,
};
use flaxative_core::selectors::{
    TimelineItem, can_create_thread, sidebar_threads, thread_chip, thread_panel,
};
use flaxative_core::{ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, UserAction};
use fluxer_proto::{
    Channel, ChannelType, GatewayEvent, LoginResponse, Message, Permissions, Snowflake, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The guild of the `READY` fixture that has the `threads` key; the user owns it.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
/// The `READY` guild without the key.
const OTHER_GUILD: Snowflake = Snowflake(1_554_245_914_976_059_393);
/// `#general` (text), `#news` (announcement) and `Hangout` (voice) of `GUILD`.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
const NEWS: Snowflake = Snowflake(1_554_245_923_565_993_985);
const VOICE: Snowflake = Snowflake(1_554_245_927_860_961_280);
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// A thread started from the message with the same id.
const THREAD: Snowflake = Snowflake(1_554_260_000_000_000_010);
const OTHER_THREAD: Snowflake = Snowflake(1_554_260_000_000_000_020);

fn ready_d() -> Value {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    frame["d"].clone()
}

fn gateway(t: &str, d: Value) -> CoreEvent {
    CoreEvent::Gateway(GatewayEvent::from_dispatch(t, d).expect("typed dispatch"))
}

fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

fn app_with_ready(ready: Value) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(user(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(gateway("READY", ready));
    app
}

fn app() -> App {
    app_with_ready(ready_d())
}

/// A thread channel as `THREAD_CREATE` / `THREAD_LIST_SYNC` carry it
/// (`fixtures/gateway/thread_create.json`), with the viewer's membership when `joined`.
fn thread(id: Snowflake, parent: Snowflake, name: &str, joined: bool, archived: bool) -> Value {
    let mut thread = json!({
        "id": id.to_string(),
        "type": 11,
        "guild_id": GUILD.to_string(),
        "parent_id": parent.to_string(),
        "owner_id": ADA.to_string(),
        "name": name,
        "last_message_id": null,
        "last_pin_timestamp": null,
        "rate_limit_per_user": 0,
        "flags": 0,
        "thread_metadata": {
            "archived": archived,
            "auto_archive_duration": 4320,
            "archive_timestamp": "2026-11-12T09:35:00.000Z",
            "locked": false,
            "create_timestamp": "2026-11-12T09:35:00.000Z"
        },
        "message_count": 12,
        "total_message_sent": 14,
        "member_count": 3
    });
    if joined {
        thread["member"] = member(id, ME);
    }
    thread
}

fn member(thread: Snowflake, user: Snowflake) -> Value {
    json!({
        "id": thread.to_string(),
        "user_id": user.to_string(),
        "join_timestamp": "2026-11-12T09:40:00.000Z",
        "flags": 0,
        "muted": false,
        "mute_config": null
    })
}

fn message(id: Snowflake, channel: Snowflake, author: Snowflake, content: &str) -> Value {
    json!({
        "id": id.to_string(),
        "channel_id": channel.to_string(),
        "guild_id": GUILD.to_string(),
        "author": {
            "id": author.to_string(),
            "username": "ada",
            "discriminator": "0000",
            "global_name": "Ada L.",
            "avatar": null,
            "flags": 0
        },
        "type": 0,
        "flags": 0,
        "content": content,
        "timestamp": "2026-11-12T10:00:00.000Z",
        "edited_timestamp": null,
        "pinned": false,
        "mention_everyone": false,
        "tts": false,
        "mentions": [],
        "mention_roles": [],
        "embeds": [],
        "attachments": [],
        "reactions": []
    })
}

fn typed_message(value: Value) -> Message {
    serde_json::from_value(value).expect("message")
}

fn api_requests(effects: &[Effect]) -> Vec<&ApiRequest> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { req, .. } => Some(req),
            _ => None,
        })
        .collect()
}

fn create_thread(app: &mut App, value: Value) {
    app.apply(gateway("THREAD_CREATE", value));
}

/// Makes the user an ordinary member of `GUILD` (the fixture makes them its owner).
fn not_owner(app: &mut App) {
    let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    record.guild.owner_id = ADA;
}

#[test]
fn enabled_only_with_threads_key() {
    let mut app = app();
    assert!(app.chat.threads.enabled.contains(&GUILD));
    assert!(!app.chat.threads.enabled.contains(&OTHER_GUILD));

    // A thread of a guild without threads is not kept.
    let mut elsewhere = thread(OTHER_THREAD, TEXT, "elsewhere", true, false);
    elsewhere["guild_id"] = json!(OTHER_GUILD.to_string());
    create_thread(&mut app, elsewhere);
    assert!(!app.chat.threads.by_id.contains_key(&OTHER_THREAD));

    // READY's joined threads are kept, and are channels the rest of the store knows.
    let mut ready = ready_d();
    ready["guilds"][0]["threads"] = json!([thread(THREAD, TEXT, "joined", true, false)]);
    let mut app = app_with_ready(ready.clone());
    assert!(app.chat.threads.by_id.contains_key(&THREAD));
    assert_eq!(app.chat.threads.by_parent.get(&TEXT), Some(&vec![THREAD]));
    assert!(app.channels.by_id.contains_key(&THREAD));

    // A GUILD_CREATE without the key turns threads off and forgets the guild's threads.
    let mut guild = ready["guilds"][0].clone();
    guild
        .as_object_mut()
        .expect("guild object")
        .remove("threads");
    app.apply(gateway("GUILD_CREATE", guild.clone()));
    assert!(!app.chat.threads.enabled.contains(&GUILD));
    assert!(!app.chat.threads.by_id.contains_key(&THREAD));
    assert!(!app.channels.by_id.contains_key(&THREAD));

    // With the key (even `null`) they are back on.
    guild["threads"] = Value::Null;
    app.apply(gateway("GUILD_CREATE", guild));
    assert!(app.chat.threads.enabled.contains(&GUILD));

    // Leaving the guild turns them off.
    app.apply(gateway(
        "GUILD_DELETE",
        json!({"id": GUILD.to_string(), "unavailable": false}),
    ));
    assert!(!app.chat.threads.enabled.contains(&GUILD));
}

#[test]
fn thread_events_maintain_lists() {
    let mut app = app();
    create_thread(
        &mut app,
        thread(THREAD, TEXT, "Text chat rollout", false, false),
    );
    create_thread(&mut app, thread(OTHER_THREAD, TEXT, "Second", true, false));
    assert_eq!(
        app.chat.threads.by_parent.get(&TEXT),
        Some(&vec![THREAD, OTHER_THREAD])
    );
    assert_eq!(
        app.channels
            .by_id
            .get(&THREAD)
            .and_then(|c| c.name.as_deref()),
        Some("Text chat rollout")
    );
    // The guild id is kept on the thread, as the rest of the store expects of guild channels.
    assert_eq!(app.channels.by_id[&THREAD].guild_id, Some(GUILD));

    // THREAD_UPDATE replaces the thread but keeps the user's membership and newest message.
    create_thread(&mut app, {
        let mut t = thread(OTHER_THREAD, TEXT, "Second", true, false);
        t["last_message_id"] = json!("1554260000000000099");
        t
    });
    let mut renamed = thread(OTHER_THREAD, TEXT, "Renamed", false, false);
    renamed["message_count"] = json!(20);
    app.apply(gateway("THREAD_UPDATE", renamed));
    let second = &app.chat.threads.by_id[&OTHER_THREAD];
    assert_eq!(second.name.as_deref(), Some("Renamed"));
    assert_eq!(second.message_count, Some(20));
    assert!(
        second.member.is_some(),
        "an update does not drop the membership"
    );
    assert_eq!(
        second.last_message_id,
        Some(Snowflake(1_554_260_000_000_000_099))
    );
    assert_eq!(
        app.channels.by_id[&OTHER_THREAD].name.as_deref(),
        Some("Renamed")
    );

    // THREAD_MEMBER_UPDATE: the user joined THREAD.
    let mut joined = member(THREAD, ME);
    joined["guild_id"] = json!(GUILD.to_string());
    app.apply(gateway("THREAD_MEMBER_UPDATE", joined));
    assert!(app.chat.threads.by_id[&THREAD].member.is_some());

    // THREAD_MEMBERS_UPDATE: counts follow; removing the user drops the membership.
    app.apply(gateway(
        "THREAD_MEMBERS_UPDATE",
        json!({
            "id": THREAD.to_string(),
            "guild_id": GUILD.to_string(),
            "member_count": 5,
            "added_members": [member(THREAD, ADA)],
            "removed_member_ids": [ME.to_string()]
        }),
    ));
    assert_eq!(app.chat.threads.by_id[&THREAD].member_count, Some(5));
    assert!(app.chat.threads.by_id[&THREAD].member.is_none());

    // THREAD_LIST_SYNC for TEXT: active threads not in the list go; listed ones get the
    // membership the sync carries.
    let archived = Snowflake(1_554_260_000_000_000_030);
    create_thread(&mut app, thread(archived, TEXT, "Old", true, true));
    app.apply(gateway(
        "THREAD_LIST_SYNC",
        json!({
            "guild_id": GUILD.to_string(),
            "channel_ids": [TEXT.to_string()],
            "threads": [thread(THREAD, TEXT, "Text chat rollout", false, false)],
            "members": [member(THREAD, ME)]
        }),
    ));
    assert!(app.chat.threads.by_id.contains_key(&THREAD));
    assert!(app.chat.threads.by_id[&THREAD].member.is_some());
    assert!(!app.chat.threads.by_id.contains_key(&OTHER_THREAD));
    assert!(!app.channels.by_id.contains_key(&OTHER_THREAD));
    assert!(
        app.chat.threads.by_id.contains_key(&archived),
        "a sync lists active threads; archived ones stay"
    );
    assert_eq!(
        app.chat.threads.by_parent.get(&TEXT),
        Some(&vec![THREAD, archived])
    );

    // THREAD_DELETE.
    app.apply(gateway(
        "THREAD_DELETE",
        json!({
            "id": THREAD.to_string(),
            "guild_id": GUILD.to_string(),
            "parent_id": TEXT.to_string(),
            "type": 11
        }),
    ));
    assert!(!app.chat.threads.by_id.contains_key(&THREAD));
    assert!(!app.channels.by_id.contains_key(&THREAD));
    assert_eq!(app.chat.threads.by_parent.get(&TEXT), Some(&vec![archived]));

    // Deleting the parent channel takes its threads with it.
    let parent = app.channels.by_id[&TEXT].clone();
    app.apply(CoreEvent::Gateway(GatewayEvent::ChannelDelete(Box::new(
        parent,
    ))));
    assert!(app.chat.threads.by_id.is_empty());
    assert!(!app.chat.threads.by_parent.contains_key(&TEXT));
}

#[test]
fn open_thread_loads_messages() {
    let mut app = app();
    create_thread(
        &mut app,
        thread(THREAD, TEXT, "Text chat rollout", true, false),
    );

    let effects = app.apply(user(UserAction::OpenThread(THREAD)));
    assert_eq!(app.chat.threads.open_panel, Some(THREAD));
    assert!(
        api_requests(&effects).iter().any(|request| matches!(
            request,
            ApiRequest::FetchMessages { channel_id, before: None, .. } if *channel_id == THREAD
        )),
        "{effects:?}"
    );
    // The selected channel stays: the thread is a side panel.
    let selected = app.ui.selected_channel;

    let page = vec![
        typed_message(message(
            Snowflake(1_554_260_000_000_000_012),
            THREAD,
            ADA,
            "second",
        )),
        typed_message(message(
            Snowflake(1_554_260_000_000_000_011),
            THREAD,
            ADA,
            "first",
        )),
    ];
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: THREAD,
        before: None,
        items: page,
    }));
    let panel = thread_panel(&app).expect("panel");
    assert_eq!(panel.thread.id, THREAD);
    assert_eq!(panel.parent.as_ref().map(|parent| parent.id), Some(TEXT));
    let contents: Vec<&str> = panel
        .items
        .iter()
        .filter_map(|item| match item {
            TimelineItem::Message { record, .. } => Some(record.message.content.as_str()),
            TimelineItem::DaySeparator(_) | TimelineItem::NewMessagesMarker => None,
        })
        .collect();
    assert_eq!(contents, ["first", "second"]);

    // A live message in the thread lands in it and moves the thread's newest message.
    let live = Snowflake(1_554_260_000_000_000_013);
    app.apply(gateway(
        "MESSAGE_CREATE",
        message(live, THREAD, ADA, "live"),
    ));
    assert!(app.messages.by_channel[&THREAD].items.contains_key(&live));
    assert_eq!(app.chat.threads.by_id[&THREAD].last_message_id, Some(live));

    // Posting uses the composer keyed by the thread's id.
    app.apply(user(UserAction::DraftChanged {
        channel_id: THREAD,
        text: "a reply in the thread".to_owned(),
    }));
    let effects = app.apply(user(UserAction::SendDraft(THREAD)));
    assert!(
        api_requests(&effects).iter().any(|request| matches!(
            request,
            ApiRequest::SendMessage { channel_id, content, .. }
                if *channel_id == THREAD && content == "a reply in the thread"
        )),
        "{effects:?}"
    );

    // Opening it again does not load again; closing empties the panel.
    let effects = app.apply(user(UserAction::OpenThread(THREAD)));
    assert!(api_requests(&effects).is_empty(), "{effects:?}");
    app.apply(user(UserAction::CloseThread));
    assert_eq!(app.chat.threads.open_panel, None);
    assert!(thread_panel(&app).is_none());
    assert_eq!(app.ui.selected_channel, selected);

    // An unknown thread is not opened.
    app.apply(user(UserAction::OpenThread(Snowflake(42))));
    assert_eq!(app.chat.threads.open_panel, None);
}

#[test]
fn create_from_message_default_name() {
    // The original's suggestion: the text with whitespace runs collapsed, trimmed, cut to
    // THREAD_NAME_MAX_LENGTH (100) (`ThreadCreatePane.tsx:74-84`).
    assert_eq!(suggested_name("  hello \n\n  world  "), "hello world");
    assert_eq!(suggested_name(""), "");
    let long = "word ".repeat(40);
    assert_eq!(suggested_name(&long).encode_utf16().count(), 100);
    // Cut in UTF-16 code units, as `String.slice`, without splitting a surrogate pair.
    let emoji = "😀".repeat(60);
    let cut = suggested_name(&emoji);
    assert_eq!(cut.chars().count(), 50);

    let mut app = app();
    app.apply(user(UserAction::SelectChannel(TEXT)));
    let starter = Snowflake(1_554_260_000_000_000_050);
    app.apply(gateway(
        "MESSAGE_CREATE",
        message(starter, TEXT, ADA, "  Shall we   ship\nthreads today?  "),
    ));

    let effects = app.apply(user(UserAction::CreateThread {
        channel_id: TEXT,
        message_id: Some(starter),
        name: "   ".to_owned(),
        private: false,
        starter: ThreadStarter::default(),
    }));
    let requests = api_requests(&effects);
    assert!(
        matches!(
            requests.as_slice(),
            [ApiRequest::CreateThreadFromMessage { channel_id, message_id, request }]
                if *channel_id == TEXT
                    && *message_id == starter
                    && request.name == "Shall we ship threads today?"
                    && request.auto_archive_duration.is_none()
        ),
        "{effects:?}"
    );

    // A name the user typed wins, trimmed.
    let effects = app.apply(user(UserAction::CreateThread {
        channel_id: TEXT,
        message_id: Some(starter),
        name: "  Ship it  ".to_owned(),
        private: false,
        starter: ThreadStarter::default(),
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::CreateThreadFromMessage { request, .. }] if request.name == "Ship it"
    ));

    // From the channel: a public thread (an announcement thread under an announcement
    // channel, `publicThreadTypeFor`); no name at all is refused.
    let effects = app.apply(user(UserAction::CreateThread {
        channel_id: TEXT,
        message_id: None,
        name: "Planning".to_owned(),
        private: false,
        starter: ThreadStarter::default(),
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::CreateThread { channel_id, request }]
            if *channel_id == TEXT
                && request.name == "Planning"
                && request.r#type == ChannelType::PublicThread
    ));
    let effects = app.apply(user(UserAction::CreateThread {
        channel_id: NEWS,
        message_id: None,
        name: "Release".to_owned(),
        private: false,
        starter: ThreadStarter::default(),
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::CreateThread { request, .. }]
            if request.r#type == ChannelType::AnnouncementThread
    ));
    let effects = app.apply(user(UserAction::CreateThread {
        channel_id: TEXT,
        message_id: None,
        name: String::new(),
        private: false,
        starter: ThreadStarter::default(),
    }));
    assert!(api_requests(&effects).is_empty(), "{effects:?}");

    // The server's answer opens the new thread in the side panel.
    let created: Channel = serde_json::from_value(thread(
        starter,
        TEXT,
        "Shall we ship threads today?",
        true,
        false,
    ))
    .expect("thread");
    let effects = app.apply(CoreEvent::Api(ApiResult::ThreadCreated(Box::new(created))));
    assert!(app.chat.threads.by_id.contains_key(&starter));
    assert!(app.channels.by_id.contains_key(&starter));
    assert_eq!(app.chat.threads.open_panel, Some(starter));
    assert!(api_requests(&effects).iter().any(|request| matches!(
        request,
        ApiRequest::FetchMessages { channel_id, .. } if *channel_id == starter
    )));
}

/// The create pane's starter message is sent into the new thread once the server created it,
/// as a message typed there: pending at once, as `SendRichMessage` (`sendThreadStarter`,
/// #392). A create that fails sends nothing.
#[test]
fn create_sends_the_starter_into_the_new_thread() {
    let mut app = app();
    app.apply(user(UserAction::SelectChannel(TEXT)));
    let effects = app.apply(user(UserAction::CreateThread {
        channel_id: TEXT,
        message_id: None,
        name: "Planning".to_owned(),
        private: false,
        starter: ThreadStarter {
            content: "  Where do we start?  ".to_owned(),
            files: Vec::new(),
        },
    }));
    // Nothing is sent before the thread exists.
    assert!(
        matches!(
            api_requests(&effects).as_slice(),
            [ApiRequest::CreateThread { .. }]
        ),
        "{effects:?}"
    );
    let id = Snowflake(1_554_260_000_000_000_070);
    let created: Channel =
        serde_json::from_value(thread(id, TEXT, "Planning", true, false)).expect("thread");
    let effects = app.apply(CoreEvent::Api(ApiResult::ThreadCreated(Box::new(created))));
    let sent: Vec<_> = api_requests(&effects)
        .into_iter()
        .filter_map(|request| match request {
            ApiRequest::SendRichMessage {
                channel_id,
                request,
            } => Some((*channel_id, request.content.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(sent, vec![(id, "Where do we start?".to_owned())]);
    let pending = &app.messages.by_channel[&id];
    assert_eq!(pending.pending.len(), 1);
    // The thread's composer is empty again.
    assert!(
        app.chat
            .composer
            .by_channel
            .get(&id)
            .is_none_or(|draft| draft.text.is_empty())
    );

    // A create that fails: its starter is not sent with a later thread.
    let effects = app.apply(user(UserAction::CreateThread {
        channel_id: TEXT,
        message_id: None,
        name: "Doomed".to_owned(),
        private: false,
        starter: ThreadStarter {
            content: "hello".to_owned(),
            files: Vec::new(),
        },
    }));
    let failed = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::CreateThread { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the create");
    app.apply(CoreEvent::EffectFailed {
        id: failed,
        error: flaxative_core::CoreError::Network("reset".to_owned()),
    });
    let other = Snowflake(1_554_260_000_000_000_071);
    let created: Channel =
        serde_json::from_value(thread(other, TEXT, "Other", true, false)).expect("thread");
    let effects = app.apply(CoreEvent::Api(ApiResult::ThreadCreated(Box::new(created))));
    assert!(
        !api_requests(&effects)
            .iter()
            .any(|request| matches!(request, ApiRequest::SendRichMessage { .. })),
        "{effects:?}"
    );
}

/// Files picked in the create pane's composer (#392): the store keeps them for that channel
/// (another channel's are replaced), the pane sets them again after a removal or a move, the
/// create carries them, and they go up into the new thread with its first message; a failed
/// create keeps them.
#[test]
fn starter_files_wait_for_the_thread() {
    use flaxative_core::chat::{FileDialog, FilePurpose, FileRef, FileSource, FilesPicked};
    let file = |id: u64, name: &str| FileRef {
        id,
        source: FileSource::Path(std::path::PathBuf::from(format!("/home/someone/{name}"))),
        name: name.to_owned(),
        size: 2_048,
        content_type: "image/png".to_owned(),
    };
    let picked = |parent: Snowflake, files: Vec<FileRef>| {
        CoreEvent::Files(FilesPicked {
            purpose: FilePurpose::ThreadStarter { parent },
            files,
        })
    };
    let mut app = app();
    app.apply(user(UserAction::SelectChannel(TEXT)));

    // The plus button asks for the dialog, for a known channel only.
    let effects = app.apply(user(UserAction::OpenFileDialog(
        FileDialog::ThreadStarter { parent: TEXT },
    )));
    assert!(effects.iter().any(|effect| matches!(
        effect,
        Effect::OpenFileDialog(FileDialog::ThreadStarter { parent }) if *parent == TEXT
    )));
    let effects = app.apply(user(UserAction::OpenFileDialog(
        FileDialog::ThreadStarter {
            parent: Snowflake(42),
        },
    )));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenFileDialog(_)))
    );

    // Picked files add up; they are not the channel composer's.
    app.apply(picked(TEXT, vec![file(1, "a.png"), file(2, "b.png")]));
    app.apply(picked(TEXT, vec![file(3, "c.png")]));
    let names = |app: &App, parent| -> Vec<String> {
        app.chat
            .threads
            .starter_files(parent)
            .iter()
            .map(|file| file.name.clone())
            .collect()
    };
    assert_eq!(names(&app, TEXT), ["a.png", "b.png", "c.png"]);
    assert!(
        app.chat
            .composer
            .by_channel
            .get(&TEXT)
            .is_none_or(|draft| draft.attachments.is_empty())
    );
    // Another channel's pick replaces them.
    app.apply(picked(NEWS, vec![file(4, "d.png")]));
    assert!(names(&app, TEXT).is_empty());
    assert_eq!(names(&app, NEWS), ["d.png"]);
    app.apply(picked(TEXT, vec![file(1, "a.png"), file(2, "b.png")]));

    // The pane sets them again (one removed): an empty list drops them.
    app.apply(user(UserAction::SetThreadStarterFiles {
        parent: TEXT,
        files: vec![file(2, "b.png")],
    }));
    assert_eq!(names(&app, TEXT), ["b.png"]);

    // A create that fails keeps them.
    let effects = app.apply(user(UserAction::CreateThread {
        channel_id: TEXT,
        message_id: None,
        name: "Doomed".to_owned(),
        private: false,
        starter: ThreadStarter {
            content: String::new(),
            files: vec![file(2, "b.png")],
        },
    }));
    let failed = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::CreateThread { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the create");
    app.apply(CoreEvent::EffectFailed {
        id: failed,
        error: flaxative_core::CoreError::Network("reset".to_owned()),
    });
    assert_eq!(names(&app, TEXT), ["b.png"]);

    // Created: the file goes up into the thread, and the pane's files are gone.
    app.apply(user(UserAction::CreateThread {
        channel_id: TEXT,
        message_id: None,
        name: "Pictures".to_owned(),
        private: false,
        starter: ThreadStarter {
            content: "Look".to_owned(),
            files: vec![file(2, "b.png")],
        },
    }));
    let id = Snowflake(1_554_260_000_000_000_072);
    let created: Channel =
        serde_json::from_value(thread(id, TEXT, "Pictures", true, false)).expect("thread");
    let effects = app.apply(CoreEvent::Api(ApiResult::ThreadCreated(Box::new(created))));
    assert!(
        effects
            .iter()
            .any(|effect| matches!(effect, Effect::Upload(_))),
        "{effects:?}"
    );
    assert!(names(&app, TEXT).is_empty());
    app.apply(user(UserAction::SetThreadStarterFiles {
        parent: TEXT,
        files: Vec::new(),
    }));
    assert!(app.chat.threads.all_starter_files().next().is_none());
}

#[test]
fn create_needs_permission() {
    let mut app = app();
    // The owner may do anything; text and announcement channels take threads, voice does not.
    assert!(can_create_thread(&app, TEXT));
    assert!(can_create_thread(&app, NEWS));
    assert!(!can_create_thread(&app, VOICE));
    assert!(!can_create_thread(&app, Snowflake(42)));

    // An ordinary member without CREATE_PUBLIC_THREADS may not.
    not_owner(&mut app);
    assert!(!can_create_thread(&app, TEXT));
    let effects = app.apply(user(UserAction::CreateThread {
        channel_id: TEXT,
        message_id: None,
        name: "Planning".to_owned(),
        private: false,
        starter: ThreadStarter::default(),
    }));
    assert!(api_requests(&effects).is_empty(), "{effects:?}");

    // With it on `@everyone`, they may.
    let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    let everyone = record.roles.get_mut(&GUILD).expect("@everyone");
    everyone.permissions |= Permissions::CREATE_PUBLIC_THREADS;
    assert!(can_create_thread(&app, TEXT));

    // Not in a guild without threads.
    app.chat.threads.enabled.remove(&GUILD);
    assert!(!can_create_thread(&app, TEXT));
    let effects = app.apply(user(UserAction::CreateThread {
        channel_id: TEXT,
        message_id: None,
        name: "Planning".to_owned(),
        private: false,
        starter: ThreadStarter::default(),
    }));
    assert!(api_requests(&effects).is_empty(), "{effects:?}");
}

/// A private thread (#478): type 12, only in a text channel, not from a message, with
/// CREATE_PRIVATE_THREADS (`canCreateThreadIn(parent, 'private')`).
#[test]
fn create_private_thread() {
    let mut app = app();
    assert!(can_create_private_thread(&app, TEXT));
    assert!(!can_create_private_thread(&app, NEWS), "text channels only");
    let effects = app.apply(user(UserAction::CreateThread {
        channel_id: TEXT,
        message_id: None,
        name: "Secret plans".to_owned(),
        private: true,
        starter: ThreadStarter::default(),
    }));
    assert!(matches!(
        api_requests(&effects).as_slice(),
        [ApiRequest::CreateThread { channel_id, request }]
            if *channel_id == TEXT
                && request.name == "Secret plans"
                && request.r#type == ChannelType::PrivateThread
    ));
    // Not in an announcement channel.
    let effects = app.apply(user(UserAction::CreateThread {
        channel_id: NEWS,
        message_id: None,
        name: "Secret plans".to_owned(),
        private: true,
        starter: ThreadStarter::default(),
    }));
    assert!(api_requests(&effects).is_empty(), "{effects:?}");

    // A member with CREATE_PRIVATE_THREADS alone starts private threads only.
    not_owner(&mut app);
    let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    let everyone = record.roles.get_mut(&GUILD).expect("@everyone");
    everyone
        .permissions
        .remove(Permissions::CREATE_PUBLIC_THREADS);
    everyone.permissions |= Permissions::CREATE_PRIVATE_THREADS;
    assert!(can_create_private_thread(&app, TEXT));
    assert!(!can_create_public_thread(&app, TEXT));
    assert!(can_create_thread(&app, TEXT), "the browser's Create shows");
    let effects = app.apply(user(UserAction::CreateThread {
        channel_id: TEXT,
        message_id: None,
        name: "Planning".to_owned(),
        private: false,
        starter: ThreadStarter::default(),
    }));
    assert!(api_requests(&effects).is_empty(), "{effects:?}");
    let effects = app.apply(user(UserAction::CreateThread {
        channel_id: TEXT,
        message_id: None,
        name: "Planning".to_owned(),
        private: true,
        starter: ThreadStarter::default(),
    }));
    assert_eq!(api_requests(&effects).len(), 1);
}

#[test]
fn chip_model_counts() {
    let mut app = app();
    app.apply(user(UserAction::SelectChannel(TEXT)));
    let starter = typed_message(message(THREAD, TEXT, ADA, "starter"));
    assert!(thread_chip(&app, &starter).is_none(), "no thread, no chip");

    let mut value = thread(THREAD, TEXT, "Text chat rollout", false, false);
    value["last_message_id"] = json!("1554260000000000099");
    create_thread(&mut app, value);
    let chip = thread_chip(&app, &starter).expect("chip");
    assert_eq!(chip.name, "Text chat rollout");
    assert_eq!(chip.message_count, 12);
    assert_eq!(chip.last, None, "the newest message is not loaded");

    // Once the thread's newest message is loaded, the chip shows who said what.
    app.apply(user(UserAction::OpenThread(THREAD)));
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: THREAD,
        before: None,
        items: vec![typed_message(message(
            Snowflake(1_554_260_000_000_000_099),
            THREAD,
            ADA,
            "latest news",
        ))],
    }));
    let chip = thread_chip(&app, &starter).expect("chip");
    // Ada's guild nickname in the `READY` fixture is "ada".
    assert_eq!(
        chip.last,
        Some(("ada".to_owned(), "latest news".to_owned()))
    );
    assert_eq!(chip.thread_id, THREAD);

    // A message of another channel with the same id has no chip.
    let elsewhere = typed_message(message(THREAD, NEWS, ADA, "elsewhere"));
    assert!(thread_chip(&app, &elsewhere).is_none());

    // A thread the message carries counts too, before any thread event.
    let mut app = self::app();
    let mut carried = message(THREAD, TEXT, ADA, "starter");
    carried["flags"] = json!(32);
    carried["thread"] = thread(THREAD, TEXT, "Carried", false, false);
    let carried = typed_message(carried);
    let chip = thread_chip(&app, &carried).expect("chip from the message");
    assert_eq!((chip.name.as_str(), chip.message_count), ("Carried", 12));
    // Without threads in the guild there is no chip.
    app.chat.threads.enabled.clear();
    assert!(thread_chip(&app, &carried).is_none());
}

#[test]
fn sidebar_shows_joined_threads() {
    let mut app = app();
    let archived = Snowflake(1_554_260_000_000_000_030);
    let unjoined = Snowflake(1_554_260_000_000_000_040);
    create_thread(&mut app, thread(OTHER_THREAD, TEXT, "Second", true, false));
    create_thread(&mut app, thread(THREAD, TEXT, "First", true, false));
    create_thread(&mut app, thread(archived, TEXT, "Old", true, true));
    create_thread(&mut app, thread(unjoined, TEXT, "Lurking", false, false));

    let names = |app: &App| -> Vec<String> {
        sidebar_threads(app, TEXT)
            .into_iter()
            .map(|thread| thread.name.unwrap_or_default())
            .collect()
    };
    // Active joined threads, oldest first; never as rows of their own in the tree.
    assert_eq!(names(&app), ["First", "Second"]);
    assert!(
        flaxative_core::selectors::channel_tree(&app, GUILD)
            .iter()
            .flat_map(|section| &section.channels)
            .all(|channel| channel.id != THREAD)
    );
    assert!(sidebar_threads(&app, NEWS).is_empty());

    // The thread open in the panel is listed too, joined or not.
    app.apply(user(UserAction::OpenThread(unjoined)));
    assert_eq!(names(&app), ["First", "Second", "Lurking"]);

    // Nothing when the parent cannot be seen.
    not_owner(&mut app);
    let record = app.guilds.by_id.get_mut(&GUILD).expect("guild");
    let everyone = record.roles.get_mut(&GUILD).expect("@everyone");
    everyone.permissions -= Permissions::VIEW_CHANNEL;
    for role in record.roles.values_mut() {
        role.permissions -= Permissions::VIEW_CHANNEL;
    }
    assert!(sidebar_threads(&app, TEXT).is_empty());
}

#[test]
fn thread_delete_closes_panel() {
    let mut app = app();
    create_thread(
        &mut app,
        thread(THREAD, TEXT, "Text chat rollout", true, false),
    );
    app.apply(user(UserAction::OpenThread(THREAD)));
    assert_eq!(app.chat.threads.open_panel, Some(THREAD));

    // Another thread going does not close it.
    create_thread(&mut app, thread(OTHER_THREAD, TEXT, "Second", true, false));
    app.apply(gateway(
        "THREAD_DELETE",
        json!({"id": OTHER_THREAD.to_string(), "guild_id": GUILD.to_string(), "type": 11}),
    ));
    assert_eq!(app.chat.threads.open_panel, Some(THREAD));

    app.apply(gateway(
        "THREAD_DELETE",
        json!({
            "id": THREAD.to_string(),
            "guild_id": GUILD.to_string(),
            "parent_id": TEXT.to_string(),
            "type": 11
        }),
    ));
    assert_eq!(app.chat.threads.open_panel, None);
    assert!(thread_panel(&app).is_none());
    assert!(!app.messages.by_channel.contains_key(&THREAD));

    // Logging out forgets everything.
    create_thread(&mut app, thread(THREAD, TEXT, "Again", true, false));
    app.apply(user(UserAction::Logout));
    assert!(app.chat.threads.by_id.is_empty());
    assert!(app.chat.threads.enabled.is_empty());
}
