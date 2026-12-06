//! The upload tray, the drop overlay, the attachment modals and paste (Text chat plan,
//! Task 26; spec §3.3, §9.2): what they show and what they ask of the store. The store is
//! the devserver `textchat` scenario's READY (`fixtures/gateway/textchat_ready.json`)
//! driven through `App::apply`.
//!
//! Nothing here builds a renderer, so this binary runs on every CI runner; the pictures are
//! the `upload_*` and `attachment_edit_modal` screenshot tests.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use flaxative_core::chat::{FilePurpose, FileRef, FileSource, UploadEvent, UploadRefusal};
use flaxative_core::{ApiResult, App, CoreConfig, CoreError, CoreEvent, UserAction};
use flaxative_ui::screens::main::composer::attachments::{
    self, Message as Tray, drop_index, progress_rows, tiles,
};
use flaxative_ui::screens::main::composer::{
    self, ComposerOptions, Message as ComposerMessage, Pasted, State,
};
use flaxative_ui::screens::main::messages;
use flaxative_ui::screens::main::modals::attachment_edit::{
    self, MAX_ALT_TEXT, MAX_FILENAME, Message as EditMessage,
};
use flaxative_ui::screens::main::modals::drop_overlay;
use flaxative_ui::screens::main::modals::upload_errors::{self, ErrorModal, for_refusal};
use flaxative_ui::theme::icons::IconName;
use flaxative_ui::widgets::composer::{self as text_area, Key, KeyContext};
use fluxer_proto::{GatewayEvent, Snowflake};
use iced::keyboard::{self, key};
use iced::widget::text_editor::{self, Binding, KeyPress, Status};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/textchat_ready.json");

const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const MIB: u64 = 1024 * 1024;

fn dispatch(frame: &str) -> GatewayEvent {
    let frame: Value = serde_json::from_str(frame).expect("fixture frame");
    let name = frame["t"].as_str().expect("dispatch name");
    GatewayEvent::from_dispatch(name, frame["d"].clone()).expect("typed dispatch")
}

/// Logged in with the textchat READY, #general open.
fn app() -> App {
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

fn file(id: u64, name: &str, size: u64, content_type: &str) -> FileRef {
    FileRef {
        id,
        source: FileSource::Path(PathBuf::from(format!("/tmp/{name}"))),
        name: name.to_owned(),
        size,
        content_type: content_type.to_owned(),
    }
}

fn apply(app: &mut App, actions: Vec<UserAction>) {
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
}

fn add(app: &mut App, files: Vec<FileRef>) {
    apply(
        app,
        vec![UserAction::AddFiles {
            channel_id: GENERAL,
            files,
        }],
    );
}

/// Runs `message` through the composer of #general and the store, as the shell does.
fn run(state: &mut State, app: &mut App, message: ComposerMessage) -> Vec<UserAction> {
    let actions = composer::update(state, message, app, GENERAL, Instant::now());
    apply(app, actions.clone());
    state.sync(app, GENERAL);
    actions
}

fn tray(state: &mut State, app: &mut App, message: Tray) -> Vec<UserAction> {
    run(state, app, ComposerMessage::Tray(message))
}

fn names(app: &App) -> Vec<String> {
    tiles(app, GENERAL)
        .into_iter()
        .map(|tile| tile.name)
        .collect()
}

/// `UserAction` has no `PartialEq`: compare what it prints.
#[track_caller]
fn assert_actions(actual: &[UserAction], expected: &[UserAction]) {
    assert_eq!(format!("{actual:?}"), format!("{expected:?}"));
}

fn three_files(app: &mut App) {
    add(
        app,
        vec![
            file(1, "cat.png", 1536, "image/png"),
            file(2, "notes.txt", 37_300, "text/plain"),
            file(3, "SPOILER_bundle.zip", 3 * MIB, "application/zip"),
        ],
    );
}

#[test]
fn tray_tiles_and_actions_emit() {
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    assert!(tiles(&app, GENERAL).is_empty());
    three_files(&mut app);
    state.sync(&app, GENERAL);

    let shown = tiles(&app, GENERAL);
    assert_eq!(
        shown
            .iter()
            .map(|tile| (
                tile.name.as_str(),
                tile.size.as_str(),
                tile.extension.as_str(),
                tile.icon,
                tile.spoiler
            ))
            .collect::<Vec<_>>(),
        vec![
            ("cat.png", "1.5kB", "png", IconName::File, false),
            ("notes.txt", "36.4kB", "txt", IconName::FileText, false),
            ("bundle.zip", "3MB", "zip", IconName::FileZip, true),
        ]
    );
    // The composer's model carries them, and Send is allowed with files only.
    let view = composer::model(&app, GENERAL, &ComposerOptions::default());
    assert_eq!(view.attachments, shown);
    assert!(!view.has_text);

    // `getFileExtension` keeps one to four characters.
    assert_eq!(attachments::extension("archive.tar.gz"), "gz");
    assert_eq!(attachments::extension("movie.webm"), "webm");
    assert_eq!(attachments::extension("data.jsonld"), "");
    assert_eq!(attachments::extension("README"), "");

    // The action bar.
    assert_actions(
        &tray(&mut state, &mut app, Tray::ToggleSpoiler(0)),
        &[UserAction::SetAttachmentSpoiler {
            channel_id: GENERAL,
            index: 0,
            spoiler: true,
        }],
    );
    assert!(tiles(&app, GENERAL)[0].spoiler);
    assert_actions(
        &tray(&mut state, &mut app, Tray::ToggleSpoiler(0)),
        &[UserAction::SetAttachmentSpoiler {
            channel_id: GENERAL,
            index: 0,
            spoiler: false,
        }],
    );
    assert!(tray(&mut state, &mut app, Tray::Edit(2)).is_empty());
    let form = state.edit_form().expect("the edit modal is open");
    assert_eq!(
        (
            form.index,
            form.filename.as_str(),
            form.spoiler,
            form.alt_text
        ),
        (2, "bundle.zip", true, false)
    );
    run(
        &mut state,
        &mut app,
        ComposerMessage::EditModal(EditMessage::Cancel),
    );
    assert!(state.edit_form().is_none());

    // A click on a covered spoiler uncovers it, in the tray only.
    assert!(!state.tray().revealed(3));
    tray(&mut state, &mut app, Tray::Press(2));
    assert!(tray(&mut state, &mut app, Tray::Release(2)).is_empty());
    assert!(state.tray().revealed(3));
    assert!(tiles(&app, GENERAL)[2].spoiler);

    assert_actions(
        &tray(&mut state, &mut app, Tray::Remove(1)),
        &[UserAction::RemoveAttachment {
            channel_id: GENERAL,
            index: 1,
        }],
    );
    assert_eq!(names(&app), ["cat.png", "bundle.zip"]);
    // A tile that is not there does nothing.
    assert!(tray(&mut state, &mut app, Tray::Remove(5)).is_empty());
    assert!(tray(&mut state, &mut app, Tray::ToggleSpoiler(5)).is_empty());
}

#[test]
fn drag_reorder_emits_move() {
    // `handleAttachmentDrop`: before the target, or after it; moving right past it counts
    // the gap the tile leaves.
    assert_eq!(drop_index(0, 2, true), 2);
    assert_eq!(drop_index(0, 2, false), 2);
    assert_eq!(drop_index(2, 0, false), 0);
    assert_eq!(drop_index(2, 0, true), 1);
    assert_eq!(drop_index(1, 2, true), 2);

    let mut app = app();
    let mut state = State::default();
    three_files(&mut app);
    state.sync(&app, GENERAL);

    tray(&mut state, &mut app, Tray::Press(0));
    // Over itself: no line.
    tray(
        &mut state,
        &mut app,
        Tray::Move {
            index: 0,
            after: true,
        },
    );
    assert_eq!(state.tray().drop_target(), None);
    tray(
        &mut state,
        &mut app,
        Tray::Move {
            index: 1,
            after: false,
        },
    );
    assert_eq!(state.tray().drop_target(), Some((0, 1, false)));
    tray(
        &mut state,
        &mut app,
        Tray::Move {
            index: 2,
            after: true,
        },
    );
    assert_eq!(state.tray().drop_target(), Some((0, 2, true)));
    assert_actions(
        &tray(&mut state, &mut app, Tray::Release(2)),
        &[UserAction::MoveAttachment {
            channel_id: GENERAL,
            from: 0,
            to: 2,
        }],
    );
    tray(&mut state, &mut app, Tray::DragEnd);
    assert_eq!(names(&app), ["notes.txt", "bundle.zip", "cat.png"]);
    assert_eq!(state.tray().drop_target(), None);

    // Back to the front, dropped on the left half of the first tile.
    tray(&mut state, &mut app, Tray::Press(2));
    tray(
        &mut state,
        &mut app,
        Tray::Move {
            index: 0,
            after: false,
        },
    );
    tray(&mut state, &mut app, Tray::Release(0));
    assert_eq!(names(&app), ["cat.png", "notes.txt", "bundle.zip"]);

    // Released outside the tiles: nothing moves.
    tray(&mut state, &mut app, Tray::Press(0));
    tray(
        &mut state,
        &mut app,
        Tray::Move {
            index: 1,
            after: true,
        },
    );
    assert!(tray(&mut state, &mut app, Tray::DragEnd).is_empty());
    assert!(tray(&mut state, &mut app, Tray::Release(1)).is_empty());
    assert_eq!(names(&app), ["cat.png", "notes.txt", "bundle.zip"]);
}

#[test]
fn edit_modal_limits() {
    let mut app = app();
    let mut state = State::default();
    three_files(&mut app);
    state.sync(&app, GENERAL);

    tray(&mut state, &mut app, Tray::Edit(0));
    let form = state.edit_form().expect("open");
    assert!(form.alt_text, "an image has alt text");
    assert_eq!(form.filename, "cat.png");
    let edit = |state: &mut State, app: &mut App, message: EditMessage| {
        run(state, app, ComposerMessage::EditModal(message))
    };
    edit(&mut state, &mut app, EditMessage::Filename("n".repeat(600)));
    assert_eq!(
        state.edit_form().expect("open").filename.chars().count(),
        MAX_FILENAME
    );
    edit(
        &mut state,
        &mut app,
        EditMessage::Description(text_editor::Action::Edit(text_editor::Edit::Paste(
            Arc::new("é".repeat(5000)),
        ))),
    );
    assert_eq!(
        state
            .edit_form()
            .expect("open")
            .description_text()
            .chars()
            .count(),
        MAX_ALT_TEXT
    );
    edit(&mut state, &mut app, EditMessage::Spoiler(true));
    let actions = edit(&mut state, &mut app, EditMessage::Save);
    assert_actions(
        &actions,
        &[UserAction::EditAttachment {
            channel_id: GENERAL,
            index: 0,
            filename: "n".repeat(MAX_FILENAME),
            description: Some("é".repeat(MAX_ALT_TEXT)),
            spoiler: true,
        }],
    );
    assert!(state.edit_form().is_none());
    let tile = &tiles(&app, GENERAL)[0];
    assert!(tile.spoiler);
    assert_eq!(tile.name, "n".repeat(MAX_FILENAME));

    // A text file has no alt text: none is sent.
    tray(&mut state, &mut app, Tray::Edit(1));
    assert!(!state.edit_form().expect("open").alt_text);
    let actions = edit(&mut state, &mut app, EditMessage::Save);
    assert_actions(
        &actions,
        &[UserAction::EditAttachment {
            channel_id: GENERAL,
            index: 1,
            filename: "notes.txt".to_owned(),
            description: None,
            spoiler: false,
        }],
    );

    // The form closes when its attachment is gone.
    tray(&mut state, &mut app, Tray::Edit(2));
    assert!(state.edit_form().is_some());
    tray(&mut state, &mut app, Tray::Remove(2));
    assert!(state.edit_form().is_none());
    // Nothing to edit: no form.
    let mut form = None;
    assert!(attachment_edit::update(&mut form, EditMessage::Save).is_empty());
}

#[test]
fn refusal_opens_matching_modal() {
    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    assert_eq!(upload_errors::model(&app), None);

    add(
        &mut app,
        (0..11).map(|i| file(i, "x.png", 10, "image/png")).collect(),
    );
    assert_eq!(
        upload_errors::model(&app),
        Some(ErrorModal {
            title: "Whoa, this is heavy".to_owned(),
            description: "You can only upload 10 files at a time. Try again with fewer files."
                .to_owned(),
        })
    );
    let actions = run(
        &mut state,
        &mut app,
        ComposerMessage::Refusal(upload_errors::Message::Close),
    );
    assert_actions(&actions, &[UserAction::DismissUploadRefusal]);
    assert_eq!(upload_errors::model(&app), None);

    add(
        &mut app,
        vec![file(20, "huge.bin", 30 * MIB, "application/octet-stream")],
    );
    assert_eq!(
        upload_errors::model(&app),
        Some(ErrorModal {
            title: "File size too large".to_owned(),
            description: "One or more files you're trying to upload exceed the maximum size \
                          limit of 25MB per file. This limit is configured by your instance \
                          administrator."
                .to_owned(),
        })
    );

    assert_eq!(
        for_refusal(UploadRefusal::NoPermission),
        ErrorModal {
            title: "Can't upload files here".to_owned(),
            description: "You can't attach files in this channel.".to_owned(),
        }
    );
    assert_eq!(
        for_refusal(UploadRefusal::TooMany { max: 1 }).description,
        "You can only upload 1 file at a time. Try again with fewer files."
    );
}

#[test]
fn drop_overlay_shift_sends_directly() {
    let app = app();
    let mut drop = drop_overlay::State::default();
    assert_eq!(drop_overlay::model(&app, GENERAL, &drop), None);

    drop.hover();
    let card = drop_overlay::model(&app, GENERAL, &drop).expect("shown while hovering");
    assert_eq!(card.title, "Upload to #general");
    assert_eq!(
        card.description,
        "You can add comments before uploading. Hold Shift to upload directly."
    );
    assert_eq!(card.banner, "Hold for instant upload");
    assert!(!card.direct);

    drop.modifiers(true);
    let card = drop_overlay::model(&app, GENERAL, &drop).expect("shown");
    assert_eq!(card.title, "Upload directly to #general");
    assert_eq!(
        card.description,
        "Files will be sent immediately without preview."
    );
    assert_eq!(card.banner, "Direct upload active");
    assert!(card.direct);

    // One event per file; the first asks the shell to take them.
    assert!(drop.dropped(PathBuf::from("/tmp/a.png")));
    assert!(!drop.dropped(PathBuf::from("/tmp/b.png")));
    assert_eq!(drop_overlay::model(&app, GENERAL, &drop), None);
    assert_eq!(
        drop.take(&app, GENERAL),
        Some((
            FilePurpose::AttachAndSend {
                channel_id: GENERAL
            },
            vec![PathBuf::from("/tmp/a.png"), PathBuf::from("/tmp/b.png")],
        ))
    );
    assert_eq!(drop.take(&app, GENERAL), None);

    // Without Shift the files wait in the tray.
    drop.modifiers(false);
    drop.hover();
    assert!(drop.dropped(PathBuf::from("/tmp/c.png")));
    assert_eq!(
        drop.take(&app, GENERAL).map(|(purpose, _)| purpose),
        Some(FilePurpose::Attach {
            channel_id: GENERAL
        })
    );

    // Escape hides the card; leaving resets it.
    drop.hover();
    assert!(drop.escape());
    assert_eq!(drop_overlay::model(&app, GENERAL, &drop), None);
    assert!(!drop.escape());
    drop.left();
    assert!(!drop.hovering());
    drop.hover();
    assert!(drop_overlay::model(&app, GENERAL, &drop).is_some());
}

fn press(key: keyboard::Key, modifiers: keyboard::Modifiers) -> KeyPress {
    KeyPress {
        key: key.clone(),
        modified_key: key,
        physical_key: key::Physical::Unidentified(key::NativeCode::Unidentified),
        modifiers,
        text: None,
        status: Status::Focused { is_hovered: false },
    }
}

#[test]
fn paste_image_becomes_file() {
    // Ctrl+V is the composer's; in the inline edit box it stays the editor's.
    let ctrl_v = || {
        press(
            keyboard::Key::Character("v".into()),
            keyboard::Modifiers::CTRL,
        )
    };
    assert!(matches!(
        text_area::binding(ctrl_v(), &KeyContext::default()),
        Some(Binding::Custom(text_area::Message::Key(Key::Paste)))
    ));
    let inline = KeyContext {
        inline_edit: true,
        ..KeyContext::default()
    };
    assert!(matches!(
        text_area::binding(ctrl_v(), &inline),
        Some(Binding::Paste)
    ));

    let mut app = app();
    let mut state = State::default();
    state.sync(&app, GENERAL);
    let key = ComposerMessage::TextArea(text_area::Message::Key(Key::Paste));
    assert!(run(&mut state, &mut app, key).is_empty());
    assert_eq!(state.take_paste_request(), Some(GENERAL));
    assert_eq!(state.take_paste_request(), None);

    // An image on the clipboard: the runtime keeps it and it joins the tray.
    let image = FileRef {
        id: 7,
        source: FileSource::Clipboard(1),
        name: "image.png".to_owned(),
        size: 2048,
        content_type: "image/png".to_owned(),
    };
    let actions = run(
        &mut state,
        &mut app,
        ComposerMessage::Pasted(Pasted::Files(vec![image.clone()])),
    );
    assert_actions(
        &actions,
        &[UserAction::AddFiles {
            channel_id: GENERAL,
            files: vec![image],
        }],
    );
    assert_eq!(names(&app), ["image.png"]);

    // Text is pasted into the box.
    let actions = run(
        &mut state,
        &mut app,
        ComposerMessage::Pasted(Pasted::Text(Some("draft ".to_owned()))),
    );
    assert_actions(
        &actions,
        &[UserAction::ComposerEdited {
            channel_id: GENERAL,
            text: "draft ".to_owned(),
            cursor: 6,
        }],
    );
    assert_eq!(state.text(), "draft ");
    assert!(
        run(
            &mut state,
            &mut app,
            ComposerMessage::Pasted(Pasted::Text(None))
        )
        .is_empty()
    );

    // An autocompleted mention in the draft: "draft @someone ".
    run(
        &mut state,
        &mut app,
        ComposerMessage::Pasted(Pasted::Text(Some("@".to_owned()))),
    );
    assert!(
        composer::model(&app, GENERAL, &ComposerOptions::default())
            .autocomplete
            .is_some(),
        "the members popup"
    );
    run(&mut state, &mut app, ComposerMessage::AutocompleteSelect(0));
    let before = app.chat.composer.by_channel[&GENERAL].clone();
    assert_eq!(before.mentions.len(), 1, "the pick left a mention span");
    assert_eq!(state.text(), before.text);

    // Text over the limit (2000) becomes message.txt; the draft, its mention span and its
    // cursor stay, and the store hears of nothing else (no typing, no draft save).
    let long = "x".repeat(2001);
    let actions = run(
        &mut state,
        &mut app,
        ComposerMessage::Pasted(Pasted::Text(Some(long.clone()))),
    );
    match actions.as_slice() {
        [UserAction::AddFiles { channel_id, files }] => {
            assert_eq!(*channel_id, GENERAL);
            assert!(matches!(
                files.as_slice(),
                [FileRef { source: FileSource::Text(text), name, size: 2001, content_type, .. }]
                    if *text == long && name == "message.txt" && content_type == "text/plain"
            ));
        }
        other => panic!("expected one AddFiles, got {other:?}"),
    }
    assert_eq!(names(&app), ["image.png", "message.txt"]);
    assert_eq!(tiles(&app, GENERAL)[1].size, "2kB");
    let after = &app.chat.composer.by_channel[&GENERAL];
    assert_eq!(after.text, before.text, "the store's draft stays");
    assert_eq!(after.cursor, before.cursor);
    assert_eq!(after.mentions, before.mentions, "the mention span survives");
    assert_eq!(state.text(), before.text);

    // A second long paste is another file with its own id.
    run(
        &mut state,
        &mut app,
        ComposerMessage::Pasted(Pasted::Text(Some(long))),
    );
    let ids: Vec<u64> = tiles(&app, GENERAL)
        .iter()
        .map(|tile| tile.file_id)
        .collect();
    assert_eq!(ids.len(), 3);
    assert_ne!(ids[1], ids[2]);
    assert!(!ids[..1].contains(&ids[1]) && !ids[..1].contains(&ids[2]));
}

#[test]
fn progress_row_cancel() {
    let mut app = app();
    add(&mut app, vec![file(1, "cat.png", 2048, "image/png")]);
    apply(&mut app, vec![UserAction::SendDraft(GENERAL)]);
    let nonce = app
        .chat
        .uploads
        .jobs
        .keys()
        .next()
        .cloned()
        .expect("a job started");
    let rows = progress_rows(&app, &nonce);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (
            rows[0].name.as_str(),
            rows[0].size.as_str(),
            rows[0].progress,
            rows[0].failed
        ),
        ("cat.png", "2kB", 0.0, false)
    );
    app.apply(CoreEvent::Upload(UploadEvent::Progress {
        nonce: nonce.clone(),
        sent: 1024,
        total: 2048,
    }));
    assert!((progress_rows(&app, &nonce)[0].progress - 0.5).abs() < f32::EPSILON);
    assert!(progress_rows(&app, "no such nonce").is_empty());

    // "Cancel upload" on the pending message.
    let mut view = messages::State::default();
    view.sync(&app);
    let actions = messages::update(
        &mut view,
        messages::Message::CancelUpload {
            nonce: nonce.clone(),
        },
        &app,
    );
    assert_actions(
        &actions,
        &[UserAction::CancelUpload {
            nonce: nonce.clone(),
        }],
    );
    apply(&mut app, actions);
    assert!(progress_rows(&app, &nonce).is_empty());
    assert_eq!(names(&app), ["cat.png"], "the files are back in the tray");

    // A failed upload's bar turns red.
    apply(&mut app, vec![UserAction::SendDraft(GENERAL)]);
    let nonce = app
        .chat
        .uploads
        .jobs
        .keys()
        .next()
        .cloned()
        .expect("a job started");
    app.apply(CoreEvent::Upload(UploadEvent::Failed {
        nonce: nonce.clone(),
        error: CoreError::Network("offline".to_owned()),
    }));
    assert!(progress_rows(&app, &nonce)[0].failed);
}
