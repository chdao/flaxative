//! The composer of the thread side panel (#621 and its comment): a thread or a forum post
//! opens in the panel while its parent channel or forum stays the selected channel, so what
//! the panel's composer, message list and expression picker send has to name the panel's
//! thread, not the selected channel. Each case runs for a thread and for a forum post,
//! through `main::update` as the window drives it. Models only: no renderer, so these run on
//! Windows too.

mod common;

use std::path::PathBuf;

use common::{ADA, GENERAL, GUILD, IDEAS, forum_app, textchat_app, user};
use flaxative_core::chat::{
    FileDialog, FilePurpose, FileRef, FileSource, FilesPicked, MessageAction,
};
use flaxative_core::{ApiResult, App, CoreEvent, UserAction};
use flaxative_ui::app::Local;
use flaxative_ui::screens::main::composer::{self, ComposerOptions, InputButton, Pasted, PlusItem};
use flaxative_ui::screens::main::expressions::{self, emoji_grid, gifs, stickers};
use flaxative_ui::screens::main::message_actions as actions;
use flaxative_ui::screens::main::{self, forum, messages, threads};
use flaxative_ui::widgets::composer::{self as text_area, Key};
use fluxer_proto::Snowflake;
use iced::Rectangle;

/// "Release checklist", a thread of #general the user joined.
const THREAD: Snowflake = Snowflake(1_554_256_794_769_948_672);
/// "Keyboard shortcut to jump to unread", a post of the "ideas" forum the user is in.
const POST: Snowflake = Snowflake(1_553_959_083_072_028_683);
/// ada's message in the panel's thread.
const ADAS: Snowflake = Snowflake(1_554_300_000_000_000_002);

/// A message of ada's in `channel`.
fn adas_message(channel: Snowflake) -> fluxer_proto::Message {
    serde_json::from_value(serde_json::json!({
        "id": ADAS.to_string(),
        "channel_id": channel.to_string(),
        "author": {"id": ADA.to_string(), "username": "ada", "discriminator": "0000"},
        "type": 0,
        "content": "in the thread",
        "timestamp": "2026-11-11T13:50:00Z",
    }))
    .expect("a message")
}

/// #general selected, "Release checklist" open in the panel.
fn thread_app() -> App {
    let mut app = textchat_app(None);
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    user(&mut app, UserAction::OpenThread(THREAD));
    app
}

/// The "ideas" forum selected, the post open in the panel.
fn post_app() -> App {
    let mut app = forum_app(IDEAS);
    let open = forum::update(
        &mut forum::State::default(),
        forum::Message::Open(POST),
        &app,
    );
    for action in open {
        user(&mut app, action);
    }
    app
}

/// Both cases: the selected channel, the panel's thread and the store.
fn cases() -> Vec<(&'static str, Snowflake, Snowflake, App)> {
    vec![
        ("thread", GENERAL, THREAD, thread_app()),
        ("forum post", IDEAS, POST, post_app()),
    ]
}

/// The panel's thread has ada's message loaded, and the window's view state follows the
/// store.
fn ready(app: &mut App, thread: Snowflake) -> Local {
    app.apply(CoreEvent::Api(ApiResult::Messages {
        channel_id: thread,
        before: None,
        items: vec![adas_message(thread)],
    }));
    assert_eq!(app.chat.threads.open_panel, Some(thread));
    assert!(
        threads::panel::model(app).is_some_and(|panel| panel.thread_id == thread),
        "the panel shows {thread:?}"
    );
    let mut local = Local::default();
    sync(&mut local, app);
    local
}

fn sync(local: &mut Local, app: &App) {
    local.account.messages.sync(app);
    local.account.threads.sync(app, &local.account.messages);
}

/// What happened in the panel's message view, as the window wraps it.
fn in_panel(message: messages::Message) -> main::Message {
    main::Message::Threads(threads::Message::Panel(threads::panel::Message::Chat(
        message,
    )))
}

fn panel_composer(message: composer::Message) -> main::Message {
    in_panel(messages::Message::Composer(message))
}

/// Runs `message` through the main screen, applies what it says to the store and brings
/// the view state up to date, as the shell does; returns the actions.
fn run(local: &mut Local, app: &mut App, message: main::Message) -> Vec<UserAction> {
    let actions = main::update(local, message, app);
    for action in actions.clone() {
        app.apply(CoreEvent::User(action));
    }
    sync(local, app);
    actions
}

fn draft(app: &App, channel: Snowflake) -> Option<&flaxative_core::chat::Draft> {
    app.chat.composer.by_channel.get(&channel)
}

fn image(id: u64) -> FileRef {
    FileRef {
        id,
        source: FileSource::Path(PathBuf::from("/tmp/pasted.png")),
        name: "pasted.png".to_owned(),
        size: 1024,
        content_type: "image/png".to_owned(),
    }
}

/// #621: Ctrl+V with an image on the clipboard in the panel's composer attaches it to the
/// thread (the channel's composer is left alone).
#[test]
fn pasted_image_goes_to_the_panel_thread() {
    for (case, selected, thread, mut app) in cases() {
        let mut local = ready(&mut app, thread);
        run(
            &mut local,
            &mut app,
            panel_composer(composer::Message::TextArea(text_area::Message::Key(
                Key::Paste,
            ))),
        );
        // The shell reads the clipboard for the composer that asked, and hands it back there.
        let target = main::take_paste_request(&mut local)
            .unwrap_or_else(|| panic!("{case}: the panel's Ctrl+V asks for the clipboard"));
        let actions = run(
            &mut local,
            &mut app,
            target.message(composer::Message::Pasted(Pasted::Files(vec![image(7)]))),
        );
        assert!(
            actions.iter().any(|action| matches!(
                action,
                UserAction::AddFiles { channel_id, .. } if *channel_id == thread
            )),
            "{case}: {actions:?}"
        );
        assert_eq!(
            draft(&app, thread).map(|draft| draft.attachments.len()),
            Some(1),
            "{case}: the image is in the thread's tray"
        );
        assert!(
            draft(&app, selected).is_none_or(|draft| draft.attachments.is_empty()),
            "{case}: not in the selected channel's"
        );
        assert!(
            main::take_paste_request(&mut local).is_none(),
            "{case}: once"
        );

        // The channel's own Ctrl+V still pastes into the channel.
        run(
            &mut local,
            &mut app,
            main::Message::Messages(messages::Message::Composer(composer::Message::TextArea(
                text_area::Message::Key(Key::Paste),
            ))),
        );
        let target = main::take_paste_request(&mut local).expect("the channel's Ctrl+V");
        let actions = run(
            &mut local,
            &mut app,
            target.message(composer::Message::Pasted(Pasted::Files(vec![image(8)]))),
        );
        assert!(
            actions.iter().any(|action| matches!(
                action,
                UserAction::AddFiles { channel_id, .. } if *channel_id == selected
            )),
            "{case}: {actions:?}"
        );
    }
}

/// #621: files dropped on the window while the panel's composer is the one in use go to the
/// thread; once the channel's composer is used again, to the channel.
#[test]
fn dropped_files_go_to_the_composer_in_use() {
    for (case, selected, thread, mut app) in cases() {
        let mut local = ready(&mut app, thread);
        // Opening the post or thread puts it in use.
        assert_eq!(main::drop_target(&app, &local), Some(thread), "{case}");
        run(
            &mut local,
            &mut app,
            main::Message::Messages(messages::Message::Composer(composer::Message::TextArea(
                text_area::Message::Key(Key::Paste),
            ))),
        );
        let _ = main::take_paste_request(&mut local);
        assert_eq!(main::drop_target(&app, &local), Some(selected), "{case}");
        run(
            &mut local,
            &mut app,
            panel_composer(composer::Message::TextArea(text_area::Message::Edit(
                iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Insert(
                    'a',
                )),
            ))),
        );
        let target = main::drop_target(&app, &local).expect("a drop target");
        assert_eq!(target, thread, "{case}");
        local
            .account
            .messages
            .composer
            .drop
            .dropped(PathBuf::from("/tmp/a.png"));
        let (purpose, paths) = local
            .account
            .messages
            .composer
            .drop
            .take(&app, target)
            .expect("the drop");
        assert_eq!(
            purpose,
            FilePurpose::Attach { channel_id: thread },
            "{case}"
        );
        assert_eq!(paths.len(), 1);
    }
}

/// The panel's "+" → "Upload a file" (and its double press) opens the file dialog for the
/// thread, and the files picked land in the thread's tray.
#[test]
fn attach_button_attaches_to_the_panel_thread() {
    for (case, selected, thread, mut app) in cases() {
        let mut local = ready(&mut app, thread);
        let actions = run(
            &mut local,
            &mut app,
            panel_composer(composer::Message::PlusItem(PlusItem::UploadFile)),
        );
        assert!(
            matches!(
                actions.as_slice(),
                [UserAction::OpenFileDialog(FileDialog::Attach { channel_id })]
                    if *channel_id == thread
            ),
            "{case}: {actions:?}"
        );
        app.apply(CoreEvent::Files(FilesPicked {
            purpose: FilePurpose::Attach { channel_id: thread },
            files: vec![image(9)],
        }));
        assert_eq!(
            draft(&app, thread).map(|draft| draft.attachments.len()),
            Some(1),
            "{case}"
        );
        assert!(draft(&app, selected).is_none_or(|draft| draft.attachments.is_empty()));
    }
}

/// "Reply" on a message of the panel (hover bar or menu) starts the reply in the thread's
/// composer; the reply bar's "@ On" and "x" act on that reply.
#[test]
fn reply_from_the_panel() {
    for (case, selected, thread, mut app) in cases() {
        let mut local = ready(&mut app, thread);
        run(
            &mut local,
            &mut app,
            in_panel(messages::Message::Actions(actions::Message::Action {
                channel_id: thread,
                message_id: ADAS,
                action: MessageAction::Reply,
                anchor: None,
            })),
        );
        let options = ComposerOptions::default();
        let reply = composer::model(&app, thread, &options)
            .reply
            .unwrap_or_else(|| panic!("{case}: the thread's composer replies"));
        assert_eq!(reply.message_id, ADAS, "{case}");
        assert!(reply.mention, "{case}: ada is mentioned by default");
        assert!(
            composer::model(&app, selected, &options).reply.is_none(),
            "{case}"
        );

        run(
            &mut local,
            &mut app,
            panel_composer(composer::Message::Reply(
                composer::reply_bar::Action::ToggleMention,
            )),
        );
        assert!(
            !composer::model(&app, thread, &options)
                .reply
                .expect("still replying")
                .mention,
            "{case}: \"@ On\" turned the mention off"
        );
        run(
            &mut local,
            &mut app,
            panel_composer(composer::Message::Reply(
                composer::reply_bar::Action::Cancel,
            )),
        );
        assert!(
            composer::model(&app, thread, &options).reply.is_none(),
            "{case}: the reply is cancelled"
        );

        // A double click on the message replies too, with the setting on.
        app.chat.settings.message_double_click_actions = true;
        run(
            &mut local,
            &mut app,
            in_panel(messages::Message::DoubleClicked(ADAS)),
        );
        assert_eq!(
            composer::model(&app, thread, &options)
                .reply
                .map(|reply| reply.message_id),
            Some(ADAS),
            "{case}"
        );
    }
}

/// The panel composer's emoji button opens the picker on the thread: it shows, a picked
/// emoji goes into the thread's draft, and a sticker or GIF is sent in the thread.
#[test]
fn expression_picker_from_the_panel() {
    for (case, selected, thread, mut app) in cases() {
        let mut local = ready(&mut app, thread);
        let anchor = Rectangle::new(iced::Point::new(900.0, 700.0), iced::Size::new(32.0, 32.0));
        run(
            &mut local,
            &mut app,
            panel_composer(composer::Message::OpenExpressions {
                button: InputButton::Emojis,
                anchor,
            }),
        );
        let open = local
            .expressions
            .open
            .unwrap_or_else(|| panic!("{case}: the picker opens"));
        assert_eq!(open.channel_id, thread, "{case}");
        assert!(
            expressions::shown(&app, &local.expressions),
            "{case}: shown"
        );
        // The panel's button is drawn selected, the channel's is not.
        assert_eq!(
            local.account.threads.panel.chat.composer.expression_button,
            Some(InputButton::Emojis),
            "{case}"
        );
        assert_eq!(
            local.account.messages.composer.expression_button, None,
            "{case}"
        );

        let model = expressions::emoji_model(&app, &local.expressions);
        let (section, item) = model
            .sections
            .iter()
            .enumerate()
            .find_map(|(section, cells)| {
                cells
                    .items
                    .iter()
                    .position(|cell| {
                        !cell.locked
                            && matches!(cell.emoji, flaxative_core::chat::EmojiRef::Unicode(_))
                    })
                    .map(|item| (section, item))
            })
            .expect("a Unicode emoji");
        let flaxative_core::chat::EmojiRef::Unicode(glyph) =
            model.sections[section].items[item].emoji.clone()
        else {
            unreachable!()
        };
        run(
            &mut local,
            &mut app,
            main::Message::Expressions(expressions::Message::Emoji(emoji_grid::Message::Pick(
                section, item,
            ))),
        );
        assert_eq!(
            draft(&app, thread).map(|draft| draft.text.clone()),
            Some(glyph.clone()),
            "{case}: the emoji is in the thread's draft"
        );
        assert!(
            draft(&app, selected).is_none_or(|draft| !draft.text.contains(&glyph)),
            "{case}: not in the selected channel's"
        );

        // A sticker and a GIF picked from the panel's picker go to the thread.
        local
            .expressions
            .toggle(thread, expressions::Tab::Stickers, Some(anchor));
        let sticker = Snowflake(1_554_247_100_000_000_001);
        let actions = main::update(
            &mut local,
            main::Message::Expressions(expressions::Message::Stickers(stickers::Message::Pick(
                sticker,
            ))),
            &app,
        );
        assert!(
            matches!(
                actions.as_slice(),
                [UserAction::PickSticker { channel_id, .. }] if *channel_id == thread
            ),
            "{case}: {actions:?}"
        );
        run(
            &mut local,
            &mut app,
            panel_composer(composer::Message::OpenExpressions {
                button: InputButton::Gifs,
                anchor,
            }),
        );
        let actions = main::update(
            &mut local,
            main::Message::Expressions(expressions::Message::Gifs(gifs::Message::Pick(
                "gif-1".to_owned(),
            ))),
            &app,
        );
        assert!(
            actions.iter().any(|action| matches!(
                action,
                UserAction::PickGif { channel_id, .. } if *channel_id == thread
            )),
            "{case}: {actions:?}"
        );
    }
}

/// The panel tray's "Edit attachment" opens the modal over the screen, and its "Save" edits
/// the thread's attachment.
#[test]
fn attachment_edit_from_the_panel() {
    use flaxative_ui::screens::main::composer::attachments;
    use flaxative_ui::screens::main::modals::attachment_edit;

    for (case, selected, thread, mut app) in cases() {
        let mut local = ready(&mut app, thread);
        app.apply(CoreEvent::User(UserAction::AddFiles {
            channel_id: thread,
            files: vec![image(11)],
        }));
        sync(&mut local, &app);
        run(
            &mut local,
            &mut app,
            panel_composer(composer::Message::Tray(attachments::Message::Edit(0))),
        );
        let (at, form) =
            main::attachment_form(&local).unwrap_or_else(|| panic!("{case}: the modal opens"));
        assert_eq!(at, main::ComposerAt::Panel, "{case}");
        assert_eq!(form.channel_id, thread, "{case}");
        run(
            &mut local,
            &mut app,
            at.message(composer::Message::EditModal(
                attachment_edit::Message::Filename("renamed.png".to_owned()),
            )),
        );
        let actions = run(
            &mut local,
            &mut app,
            at.message(composer::Message::EditModal(attachment_edit::Message::Save)),
        );
        assert!(
            actions.iter().any(|action| matches!(
                action,
                UserAction::EditAttachment { channel_id, filename, .. }
                    if *channel_id == thread && filename == "renamed.png"
            )),
            "{case}: {actions:?}"
        );
        assert!(main::attachment_form(&local).is_none(), "{case}: closed");
        assert_eq!(
            draft(&app, thread).map(|draft| draft.attachments[0].filename.clone()),
            Some("renamed.png".to_owned()),
            "{case}"
        );
        assert!(draft(&app, selected).is_none_or(|draft| draft.attachments.is_empty()));
    }
}

/// Ctrl+E (and Ctrl+G, Ctrl+S) toggle the picker on the composer in use: the panel's while
/// it is, the channel's once that one is used again.
#[test]
fn picker_shortcut_follows_the_composer_in_use() {
    for (case, selected, thread, mut app) in cases() {
        let mut local = ready(&mut app, thread);
        let shortcut =
            || main::Message::Expressions(expressions::Message::Shortcut(expressions::Tab::Emojis));
        run(&mut local, &mut app, shortcut());
        assert_eq!(
            local.expressions.open.map(|open| open.channel_id),
            Some(thread),
            "{case}"
        );
        assert_eq!(
            local.account.threads.panel.chat.composer.expression_button,
            Some(InputButton::Emojis),
            "{case}"
        );
        run(&mut local, &mut app, shortcut());
        assert!(!local.expressions.is_open(), "{case}: toggled closed");

        run(
            &mut local,
            &mut app,
            main::Message::Messages(messages::Message::Composer(composer::Message::TextArea(
                text_area::Message::Key(Key::Paste),
            ))),
        );
        let _ = main::take_paste_request(&mut local);
        run(&mut local, &mut app, shortcut());
        assert_eq!(
            local.expressions.open.map(|open| open.channel_id),
            Some(selected),
            "{case}"
        );
        assert_eq!(
            local.account.threads.panel.chat.composer.expression_button,
            None
        );
    }
}

/// Daily use 35 × #621: the window's keyboard paths follow the composer in use. While the
/// panel's is, Tab and the quick switcher's closing put the focus into its text box and
/// Ctrl+Shift+U opens the thread's file dialog; its text box focused counts as a composer
/// for the keybinds (its own text decides the "when empty" ones). Once the channel's
/// composer is used again, they go there.
#[test]
fn keybinds_follow_the_composer_in_use() {
    use flaxative_ui::keybinds::{self, Chord, Command, Focus, Key as Bind};

    for (case, selected, thread, mut app) in cases() {
        let mut local = ready(&mut app, thread);
        assert_eq!(
            keybinds::composer_editor(&app, &local),
            Some(threads::panel::EDITOR_ID),
            "{case}"
        );
        let upload = keybinds::upload(&app, &local);
        assert!(
            matches!(
                upload,
                Some(UserAction::OpenFileDialog(FileDialog::Attach { channel_id }))
                    if channel_id == thread
            ),
            "{case}: {upload:?}"
        );

        // The panel's text box focused, with text in it.
        run(
            &mut local,
            &mut app,
            panel_composer(composer::Message::TextArea(text_area::Message::Edit(
                iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Insert(
                    'a',
                )),
            ))),
        );
        let context = keybinds::context(&app, &local, Focus::PanelComposer, true);
        assert!(!context.composer_empty, "{case}");
        // "Mark community as read" (`allow`) works from it; the page keys
        // (`allow_when_empty`) do not while it has text; Ctrl+I stays its italic.
        assert_eq!(
            keybinds::resolve(Chord::new(Bind::Escape).shift(), &context),
            Some(Command::Navigate(flaxative_core::NavAction::MarkGuildRead)),
            "{case}"
        );
        assert_eq!(
            keybinds::resolve(Chord::new(Bind::PageUp), &context),
            None,
            "{case}"
        );
        assert_eq!(
            keybinds::resolve(Chord::new(Bind::Char('i')).ctrl(), &context),
            None,
            "{case}"
        );
        // The channel's composer is empty: from it the page keys work.
        let channel = keybinds::context(&app, &local, Focus::Composer, true);
        assert!(channel.composer_empty, "{case}");

        // The channel's composer used again.
        run(
            &mut local,
            &mut app,
            main::Message::Messages(messages::Message::Composer(composer::Message::TextArea(
                text_area::Message::Key(Key::Paste),
            ))),
        );
        let _ = main::take_paste_request(&mut local);
        assert_eq!(
            keybinds::composer_editor(&app, &local),
            Some(text_area::EDITOR_ID),
            "{case}"
        );
        let upload = keybinds::upload(&app, &local);
        assert!(
            upload.as_ref().is_none_or(|action| matches!(
                action,
                UserAction::OpenFileDialog(FileDialog::Attach { channel_id })
                    if *channel_id == selected
            )),
            "{case}: {upload:?}"
        );
    }
}

/// Daily use 38 × #621: Shift alone and a click on a user mentions them in the composer in
/// use: the panel's thread while it is, the selected channel once its composer is used
/// again.
#[test]
fn shift_click_mentions_into_the_composer_in_use() {
    for (case, selected, thread, mut app) in cases() {
        let mut local = ready(&mut app, thread);
        run(
            &mut local,
            &mut app,
            main::Message::Expressions(expressions::Message::Modifiers(
                iced::keyboard::Modifiers::SHIFT,
            )),
        );
        let click = || {
            in_panel(messages::Message::OpenProfile {
                user_id: Snowflake(ADA),
                bounds: Rectangle::default(),
            })
        };
        let actions = run(&mut local, &mut app, click());
        assert!(
            matches!(
                actions.as_slice(),
                [UserAction::MentionUser { user_id, channel_id: Some(channel) }]
                    if *user_id == Snowflake(ADA) && *channel == thread
            ),
            "{case}: {actions:?}"
        );
        assert!(
            draft(&app, thread).is_some_and(|draft| draft.text.contains("ada")),
            "{case}: the thread's draft has the mention"
        );
        assert!(
            draft(&app, selected).is_none_or(|draft| draft.text.is_empty()),
            "{case}: not the channel's"
        );

        run(
            &mut local,
            &mut app,
            main::Message::Messages(messages::Message::Composer(composer::Message::TextArea(
                text_area::Message::Key(Key::Paste),
            ))),
        );
        let _ = main::take_paste_request(&mut local);
        let actions = run(&mut local, &mut app, click());
        assert!(
            matches!(
                actions.as_slice(),
                [UserAction::MentionUser { channel_id: Some(channel), .. }] if *channel == selected
            ),
            "{case}: {actions:?}"
        );
    }
}
