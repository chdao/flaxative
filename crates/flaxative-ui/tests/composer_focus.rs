//! The keyboard focus of the composers when files are attached (#661), through iced's widget
//! protocol with the software renderer: no window, no GPU.
//!
//! After an image is pasted, dropped or picked, Enter sends it: the composer the files went
//! to (the channel's, or the thread side panel's) has the keyboard. A composer that had it
//! keeps it while its upload tray, its reply bar or its character counter come and go, and
//! one that did not takes it when files land in its tray, as the original focuses its
//! textarea (`UploadManager.tsx` `focusTextarea` after a drop or a paste,
//! `LexicalChannelTextareaContent.tsx:615-659` `handleFileButtonClick` after the file picker).

use std::path::PathBuf;

use flaxative_core::chat::{FilePurpose, FileRef, FileSource, FilesPicked};
use flaxative_core::{ApiResult, App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::keybinds::{self, Focus};
use flaxative_ui::screens::main::composer::{self, Pasted};
use flaxative_ui::screens::main::{self, ComposerAt, threads};
use fluxer_proto::Snowflake;
use iced::advanced::widget::Tree;
use iced::advanced::widget::operation::focusable;

mod common;
use common::{ADA, GENERAL, GUILD, app_with_history, message, textchat_app, user};

mod headless;
use headless::Harness;

/// "Release checklist", a thread of #general the user joined.
const THREAD: Snowflake = Snowflake(1_554_256_794_769_948_672);
/// ada's message in the panel's thread.
const ADAS: Snowflake = Snowflake(1_554_300_000_000_000_002);
const FIRST: u64 = 1_554_260_000_000_000_100;

fn image(id: u64) -> FileRef {
    FileRef {
        id,
        source: FileSource::Path(PathBuf::from("/tmp/pasted.png")),
        name: "pasted.png".to_owned(),
        size: 1024,
        content_type: "image/png".to_owned(),
    }
}

/// #general with one message of ada's.
fn channel_app() -> App {
    app_with_history(vec![message(
        FIRST,
        ADA,
        "2026-11-11T14:00:00.000Z",
        "the first message",
    )])
}

/// #general selected, "Release checklist" open in the side panel with a message of ada's.
fn panel_app() -> App {
    let mut app = textchat_app(None);
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    user(&mut app, UserAction::OpenThread(THREAD));
    let ada: fluxer_proto::Message = serde_json::from_value(serde_json::json!({
        "id": ADAS.to_string(),
        "channel_id": THREAD.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "in the thread",
        "timestamp": "2026-11-11T13:50:00Z",
    }))
    .expect("a message");
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: THREAD,
        before: None,
        items: vec![ada],
    }));
    assert!(threads::panel::model(&app).is_some(), "the panel is open");
    app
}

/// Both composers: which one, its channel, the store with it shown and what it reports
/// focused.
fn cases() -> Vec<(ComposerAt, Snowflake, App, Focus)> {
    vec![
        (ComposerAt::Channel, GENERAL, channel_app(), Focus::Composer),
        (ComposerAt::Panel, THREAD, panel_app(), Focus::PanelComposer),
    ]
}

/// One way of attaching a file to the composer under test.
type Attach = Box<dyn Fn(&mut Local, &mut App)>;

/// The view state brought up to date with the store, as the shell does on a snapshot.
fn sync(local: &mut Local, app: &App) {
    local.account.messages.sync(app);
    local.account.threads.sync(app, &local.account.messages);
}

/// The next frame of the main screen (the first without `tree`), with what has the
/// keyboard in it and the tree for the frame after.
fn frame(
    harness: &mut Harness,
    local: &Local,
    app: &App,
    tree: Option<Tree>,
    focus: Option<&'static str>,
) -> (Focus, Tree) {
    let model = main::model(app);
    let mut frame = match tree {
        Some(tree) => harness.frame_after(
            main::view(&model, &main::RailModel::solo(app), local, app),
            tree,
        ),
        None => harness.frame(main::view(&model, &main::RailModel::solo(app), local, app)),
    };
    if let Some(id) = focus {
        let _: Option<()> = harness.run(&mut frame, focusable::focus(iced::widget::Id::new(id)));
    }
    let focused = harness
        .run(&mut frame, keybinds::focused())
        .unwrap_or_default();
    (focused, frame.into_tree())
}

/// Applies `actions` to the store and syncs the view state.
fn apply(local: &mut Local, app: &mut App, actions: Vec<UserAction>) {
    for action in actions {
        user(app, action);
    }
    sync(local, app);
}

/// #661: a focused composer keeps the keyboard while its upload tray opens (a pasted
/// image) and closes (the image removed or sent), and while its reply bar and character
/// counter come and go: Enter after Ctrl+V sends.
#[test]
fn a_focused_composer_keeps_the_keyboard_while_its_box_changes() {
    for (at, channel, mut app, focused) in cases() {
        let mut local = Local::default();
        let mut harness = Harness::new();
        sync(&mut local, &app);
        let (now, mut tree) = frame(&mut harness, &local, &app, None, Some(at.editor_id()));
        assert_eq!(now, focused, "{at:?}: the composer has the keyboard");
        let _ = main::take_attachment_focus(&mut local);

        let mut steps: Vec<(&str, Vec<UserAction>)> = vec![
            (
                "the tray opens",
                vec![UserAction::AddFiles {
                    channel_id: channel,
                    files: vec![image(1)],
                }],
            ),
            (
                "the tray closes",
                vec![UserAction::RemoveAttachment {
                    channel_id: channel,
                    index: 0,
                }],
            ),
        ];
        let reply_to = if at == ComposerAt::Panel {
            ADAS
        } else {
            Snowflake(FIRST)
        };
        steps.push((
            "the reply bar opens",
            vec![UserAction::StartReply {
                channel_id: channel,
                message_id: reply_to,
                mention: true,
            }],
        ));
        steps.push((
            "the reply bar closes",
            vec![UserAction::CancelReply(channel)],
        ));
        let long = "a".repeat(1900);
        steps.push((
            "the counter shows",
            vec![UserAction::ComposerEdited {
                channel_id: channel,
                cursor: long.len(),
                text: long,
            }],
        ));
        steps.push((
            "the counter goes",
            vec![UserAction::ComposerEdited {
                channel_id: channel,
                text: "a".to_owned(),
                cursor: 1,
            }],
        ));
        for (step, actions) in steps {
            apply(&mut local, &mut app, actions);
            let (now, next) = frame(&mut harness, &local, &app, Some(tree), None);
            tree = next;
            assert_eq!(
                now, focused,
                "{at:?}: {step}: the composer lost the keyboard"
            );
        }
    }
}

/// #661: files that land in a composer's tray give it the keyboard, whichever way they
/// came (a paste, a drop, the file picker) and wherever the keyboard was: the shell
/// focuses the composer [`main::take_attachment_focus`] names, once.
#[test]
fn attached_files_give_their_composer_the_keyboard() {
    for (at, channel, app, focused) in cases() {
        let ways: [(&str, Attach); 3] = [
            (
                "a paste",
                Box::new(move |local, app| {
                    let actions = main::update(
                        local,
                        at.message(composer::Message::Pasted(Pasted::Files(vec![image(2)]))),
                        app,
                    );
                    apply(local, app, actions);
                }),
            ),
            (
                "a drop",
                Box::new(move |local, app| {
                    app.apply(CoreEvent::Files(FilesPicked {
                        purpose: FilePurpose::Attach {
                            channel_id: channel,
                        },
                        files: vec![image(3)],
                    }));
                    sync(local, app);
                }),
            ),
            (
                "the file picker",
                Box::new(move |local, app| {
                    // The plus button's click took the keyboard out of the composer.
                    let actions = main::update(
                        local,
                        at.message(composer::Message::PlusItem(composer::PlusItem::UploadFile)),
                        app,
                    );
                    apply(local, app, actions);
                    app.apply(CoreEvent::Files(FilesPicked {
                        purpose: FilePurpose::Attach {
                            channel_id: channel,
                        },
                        files: vec![image(4)],
                    }));
                    sync(local, app);
                }),
            ),
        ];
        for (way, attach) in ways {
            let mut app = app.clone();
            let mut local = Local::default();
            let mut harness = Harness::new();
            sync(&mut local, &app);
            // The keyboard is elsewhere (nothing has it).
            let (now, tree) = frame(&mut harness, &local, &app, None, None);
            assert_eq!(now, Focus::Nothing);
            assert_eq!(main::take_attachment_focus(&mut local), None);

            attach(&mut local, &mut app);
            assert_eq!(
                app.chat
                    .composer
                    .by_channel
                    .get(&channel)
                    .map(|draft| draft.attachments.len()),
                Some(1),
                "{at:?}, {way}: the file is in the tray"
            );
            let target = main::take_attachment_focus(&mut local);
            assert_eq!(target, Some(at), "{at:?}, {way}: the composer to focus");
            assert_eq!(main::take_attachment_focus(&mut local), None, "once");
            let (now, _) = frame(
                &mut harness,
                &local,
                &app,
                Some(tree),
                target.map(ComposerAt::editor_id),
            );
            assert_eq!(now, focused, "{at:?}, {way}: the composer has the keyboard");
        }
    }
}
