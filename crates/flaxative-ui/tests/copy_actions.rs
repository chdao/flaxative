//! Every copy row and button that goes through the store (#597), against the devserver
//! `dailyuse` scenario's READY (`fixtures/gateway/dailyuse_ready.json`): what the click
//! tells the store, the text the store then puts on the clipboard (`Effect::Clipboard`,
//! which `apps/flaxative`'s `desktop_rt` writes through the window's clipboard), and the
//! original's confirmation toast, if it shows one.
//!
//! The channel, category, guild, user, member, author, mention and DM menus, the status
//! popout's "Copy user ID", the message actions' "Copy text", "Copy message link" and "Copy
//! message ID" (Shift: `{channel}-{message}`), the forum post's "Copy post link" and the
//! thread menu's "Copy link" and "Copy thread ID" (which the shell writes itself, as the
//! lightbox's "Copy link": `attachment_actions.rs`).

use flaxative_core::chat::{ClipboardWrite, MessageAction};
use flaxative_core::menus::MenuRow;
use flaxative_core::{App, CoreEvent, Effect, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::menus::{self, Target};
use flaxative_ui::screens::main::{self, Message, message_actions, messages, status_popout};
use fluxer_proto::Snowflake;
use iced::{Point, Rectangle};

mod common;
mod headless;
use common::{ADA, CHARLIE, DM_ADA, GENERAL, GROUP_DM, GUILD, NEW, dailyuse_app, message, user};

/// The web app of the fixtures' instance (`well_known.json`: `endpoints.webapp`).
const WEBAPP: &str = "https://fluxer.forked.io";
/// Forked's "Lobby" category.
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
/// Where the menus open.
const AT: Point = Point::new(200.0, 120.0);
/// The screen's clock when a copy is made.
const NOW: i64 = 1_000;

/// Tells the store `actions`; the texts it puts on the clipboard, in order.
fn copied(app: &mut App, actions: Vec<UserAction>) -> Vec<String> {
    actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .filter_map(|effect| match effect {
            Effect::Clipboard(ClipboardWrite::Text(text)) => Some(text),
            _ => None,
        })
        .collect()
}

/// The toast once the copy's snapshot came (its clock starts then).
fn toast(local: &mut Local) -> Option<String> {
    local.account.menus.sync(NOW);
    local.account.menus.toast(NOW).map(str::to_owned)
}

/// Opens the menu of `target` and picks its row labelled `label`; what the store is told.
fn pick(app: &App, local: &mut Local, target: Target, label: &str) -> Vec<UserAction> {
    let opened = main::update(
        local,
        Message::Menus(menus::Message::Open {
            target,
            position: AT,
        }),
        app,
    );
    assert!(opened.is_empty());
    let labels: Vec<String> = menus::model(app, target)
        .flatten()
        .into_iter()
        .map(|row| match row {
            MenuRow::Item(item) => item.label.clone(),
            MenuRow::Separator => "-".to_owned(),
        })
        .collect();
    let row = labels
        .iter()
        .position(|row| row == label)
        .unwrap_or_else(|| panic!("no row {label:?} in {labels:?}"));
    main::update(local, Message::Menus(menus::Message::Pick(row)), app)
}

/// The `dailyuse` READY with Forked's #general open and one message of ada's in it.
fn general() -> App {
    let mut app = dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app.apply(CoreEvent::Api(flaxative_core::ApiResult::Messages {
        channel_id: GENERAL,
        before: None,
        items: vec![message(NEW, ADA, "2026-11-14T10:00:00Z", "hello there")],
    }));
    app
}

#[test]
fn menu_copy_rows_put_their_text_on_the_clipboard() {
    let app = general();
    let ada = Snowflake(ADA);
    let message = Snowflake(NEW);
    // Target, row, the text copied, the toast (`ChannelMenuData.tsx`, `CategoryMenuData.tsx`,
    // `GuildMenuData.tsx`; `CopyUserIdMenuItem` copies without one; `DMMenuData.tsx:489-505`).
    let cases: [(Target, &str, String, Option<&str>); 11] = [
        (
            Target::Channel(GENERAL),
            "Copy channel ID",
            GENERAL.to_string(),
            Some("Channel ID copied"),
        ),
        (
            Target::Channel(GENERAL),
            "Copy channel link",
            format!("{WEBAPP}/channels/{GUILD}/{GENERAL}"),
            Some("Channel link copied"),
        ),
        (
            Target::Category(LOBBY),
            "Copy category ID",
            LOBBY.to_string(),
            Some("Category ID copied"),
        ),
        (
            Target::Guild(GUILD),
            "Copy community ID",
            GUILD.to_string(),
            Some("Copied to clipboard"),
        ),
        (
            Target::User(menus::user::member(&app, ada)),
            "Copy user ID",
            ADA.to_string(),
            None,
        ),
        (
            Target::User(menus::user::author(&app, ada, GENERAL, message)),
            "Copy user ID",
            ADA.to_string(),
            None,
        ),
        (
            Target::User(menus::user::mention(&app, ada, GENERAL)),
            "Copy user ID",
            ADA.to_string(),
            None,
        ),
        (
            Target::User(menus::user::member(&app, Snowflake(CHARLIE))),
            "Copy user ID",
            CHARLIE.to_string(),
            None,
        ),
        (
            Target::Dm(DM_ADA),
            "Copy user ID",
            ADA.to_string(),
            Some("User ID copied"),
        ),
        (
            Target::Dm(DM_ADA),
            "Copy channel ID",
            DM_ADA.to_string(),
            Some("Channel ID copied"),
        ),
        (
            Target::Dm(GROUP_DM),
            "Copy channel ID",
            GROUP_DM.to_string(),
            Some("Channel ID copied"),
        ),
    ];
    for (target, label, text, expected_toast) in cases {
        let mut app = app.clone();
        let mut local = Local::default();
        local.account.messages.now_unix = NOW;
        let actions = pick(&app, &mut local, target, label);
        assert_eq!(
            copied(&mut app, actions),
            vec![text],
            "{target:?} {label:?}"
        );
        assert!(local.account.menus.open.is_none(), "the menu closes");
        assert_eq!(
            toast(&mut local).as_deref(),
            expected_toast,
            "{target:?} {label:?}"
        );
    }
}

#[test]
fn status_popout_copies_own_user_id() {
    // `UserAreaPopout.tsx:447-452`: `TextCopyCommands.copy(i18n, currentUserId)`, which toasts
    // "Copied to clipboard"; the popout stays open.
    let mut app = dailyuse_app();
    let mut local = Local::default();
    local.account.messages.now_unix = NOW;
    let user_info = Rectangle::new(Point::new(88.0, 676.0), iced::Size::new(160.0, 36.0));
    let opened = main::update(
        &mut local,
        Message::StatusPopout(status_popout::Message::Open(user_info)),
        &app,
    );
    copied(&mut app, opened);
    assert!(app.presence.popout_open);
    let actions = main::update(
        &mut local,
        Message::StatusPopout(status_popout::Message::CopyUserId),
        &app,
    );
    assert_eq!(copied(&mut app, actions), vec![CHARLIE.to_string()]);
    assert!(app.presence.popout_open, "copying keeps the popout open");
    assert_eq!(toast(&mut local).as_deref(), Some("Copied to clipboard"));
}

#[test]
fn message_copy_actions_put_their_text_on_the_clipboard() {
    let message = Snowflake(NEW);
    let cases = [
        (MessageAction::CopyText, false, "hello there".to_owned()),
        (
            MessageAction::CopyLink,
            false,
            format!("{WEBAPP}/channels/{GUILD}/{GENERAL}/{message}"),
        ),
        (MessageAction::CopyId, false, message.to_string()),
        // Shift: `{channel}-{message}` (`MessageContextMenu.tsx:656`).
        (MessageAction::CopyId, true, format!("{GENERAL}-{message}")),
    ];
    for (action, shift, text) in cases {
        let mut app = general();
        let mut local = Local::default();
        local.account.messages.now_unix = NOW;
        local.account.messages.actions.shift = shift;
        let actions = main::update(
            &mut local,
            Message::Messages(messages::Message::Actions(
                message_actions::Message::Action {
                    channel_id: GENERAL,
                    message_id: message,
                    action,
                    anchor: None,
                },
            )),
            &app,
        );
        assert_eq!(copied(&mut app, actions), vec![text], "{action:?} {shift}");
        // `TextCopyCommands.copy` toasts (`MessageActionUtils.tsx:545-572`).
        assert_eq!(
            toast(&mut local).as_deref(),
            Some("Copied to clipboard"),
            "{action:?} {shift}"
        );
    }
}

#[test]
fn forum_post_link_copied() {
    use flaxative_core::chat::ForumAction;
    use flaxative_ui::screens::main::forum::post_actions;

    // "Keyboard shortcut…" in #ideas (`fixtures/textchat/forum_*`).
    let post = Snowflake(1_553_959_083_072_028_683);
    let mut app = common::forum_app(common::IDEAS);
    user(&mut app, UserAction::OpenThread(post));
    let actions = post_actions::update(post_actions::Message::CopyLink(post));
    assert!(matches!(
        actions.as_slice(),
        [UserAction::Forum(ForumAction::CopyPostLink(id))] if *id == post
    ));
    let guild = app.chat.threads.by_id[&post]
        .guild_id
        .expect("a guild post");
    assert_eq!(
        copied(&mut app, actions),
        vec![format!("{WEBAPP}/channels/{guild}/{post}")]
    );
    assert_eq!(app.chat.forums.toast.as_deref(), Some("Post link copied"));
}

#[test]
fn thread_menu_copy_rows() {
    use flaxative_ui::screens::main::threads::menu;
    use iced::mouse;

    // A thread of #general (`textchat_ready.json`).
    let thread = Snowflake(1_554_256_794_769_948_672);
    let app = common::textchat_app(None);
    assert!(
        app.chat.threads.by_id.contains_key(&thread),
        "the thread is known"
    );
    let state = menu::State {
        thread,
        kind: menu::Kind::Thread,
        position: AT,
        submenu: None,
    };
    let cases = [
        (
            menu::COPY_LINK,
            format!("{WEBAPP}/channels/{GUILD}/{thread}"),
        ),
        (menu::COPY_THREAD_ID, thread.to_string()),
    ];
    for (label, text) in cases {
        let mut harness = headless::Harness::new();
        let mut frame = harness.frame(menu::over(
            iced::widget::space()
                .width(iced::Fill)
                .height(iced::Fill)
                .into(),
            &app,
            &state,
            |message| message,
        ));
        let placed = harness.placed(&mut frame);
        let (_, bounds) = placed
            .iter()
            .find(|(shown, _)| shown == label)
            .unwrap_or_else(|| panic!("no row {label:?} in {placed:?}"));
        let clicked = harness.click(&mut frame, bounds.center(), mouse::Button::Left);
        // The shell writes it to the clipboard (`app.rs`, `threads::menu::Message::Copy`).
        assert_eq!(clicked, vec![menu::Message::Copy(text)], "{label}");
    }
}
