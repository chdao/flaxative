//! The status picker and the custom status (Daily use plan, Task 32; spec §3.3), against the
//! devserver `dailyuse` scenario's READY (`fixtures/gateway/dailyuse_ready.json`): charlie
//! online, with no custom status.
//!
//! A click on the user area's avatar and name opens the status popout
//! (`UserAreaPopout.tsx`): its status rows set the status until changed, their expiry
//! submenus for a duration; "Set a custom status" opens the custom status modal
//! (`CustomStatusModal.tsx`), whose emoji button opens the expression picker's emoji tab in a
//! pick-one mode that hands the emoji back to the modal instead of the store.

use flaxative_core::{App, CoreEvent, CustomStatusDraft, StatusDuration, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::modals::custom_status;
use flaxative_ui::screens::main::{self, Message, expressions, status_popout};
use fluxer_proto::UserStatus;
use iced::Rectangle;

mod common;
use common::dailyuse_app;

/// `UserAction` has no `PartialEq`: compares what `Debug` prints.
macro_rules! assert_actions {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

/// Where the user area's avatar and name are in a 1280 × 720 window.
const USER_INFO: Rectangle = Rectangle {
    x: 88.0,
    y: 676.0,
    width: 160.0,
    height: 36.0,
};

fn apply(app: &mut App, actions: Vec<UserAction>) {
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
}

/// Sends `message` to the main screen and the store what it says.
fn send(app: &mut App, local: &mut Local, message: Message) -> Vec<UserAction> {
    let actions = main::update(local, message, app);
    apply(app, actions.clone());
    actions
}

/// The `dailyuse` READY with the status popout open.
fn with_popout() -> (App, Local) {
    let mut app = dailyuse_app();
    let mut local = Local::default();
    let actions = send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::Open(USER_INFO)),
    );
    assert_actions!(actions, vec![UserAction::OpenStatusPopout]);
    assert!(app.presence.popout_open);
    (app, local)
}

/// The `dailyuse` READY with the custom status modal open from the popout.
fn with_modal() -> (App, Local) {
    let (mut app, mut local) = with_popout();
    let actions = send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::CustomStatus),
    );
    assert_actions!(actions, vec![UserAction::CloseStatusPopout]);
    assert!(!app.presence.popout_open);
    assert!(
        local.account.status.custom_status.is_some(),
        "the modal is open"
    );
    (app, local)
}

fn modal(app: &App, local: &Local) -> custom_status::CustomStatusModel {
    custom_status::model(
        app,
        local
            .account
            .status
            .custom_status
            .as_ref()
            .expect("open modal"),
    )
}

#[test]
fn status_row_emits_set_status() {
    let (mut app, mut local) = with_popout();
    let popout = status_popout::model(&app, &local.account.status).expect("open popout");
    assert_eq!(popout.status_label, "Online");
    assert_eq!(popout.set_custom_status, "Set a custom status");
    assert_eq!(popout.edit_profile, "Edit profile");
    assert_eq!(popout.copy_user_id, "Copy user ID");
    let rows: Vec<_> = popout
        .rows
        .iter()
        .map(|row| (row.label.as_str(), row.description, row.expiry.len()))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("Online", None, 0),
            ("Idle", None, 9),
            (
                "Do not disturb",
                Some("You won't receive notifications on desktop"),
                9
            ),
            ("Invisible", Some("You'll appear offline"), 9),
        ]
    );

    // The status button opens the status menu (`hoverDelay={0}`).
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::StatusMenu(true)),
    );
    assert!(local.account.status.status_menu);

    // A click on a row sets it until changed and closes the popout.
    let actions = send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::SetStatus(2)),
    );
    assert_actions!(
        actions,
        vec![
            UserAction::CloseStatusPopout,
            UserAction::SetStatus {
                status: UserStatus::Dnd,
                duration: None,
            },
        ]
    );
    assert!(!app.presence.popout_open);
    assert!(
        !local.account.status.status_menu,
        "the menus close with the popout"
    );
    assert_eq!(app.presence.me.chosen, UserStatus::Dnd);

    // Clicking the user area again opens it on the new status.
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::Open(USER_INFO)),
    );
    let popout = status_popout::model(&app, &local.account.status).expect("open popout");
    assert_eq!(popout.status, UserStatus::Dnd);
    assert_eq!(popout.status_label, "Do not disturb");

    // And a second click on it closes it (`usePopout` toggles).
    let actions = send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::Open(USER_INFO)),
    );
    assert_actions!(actions, vec![UserAction::CloseStatusPopout]);
    assert!(status_popout::model(&app, &local.account.status).is_none());
}

#[test]
fn expiry_submenu_opens_after_a_200_ms_hover() {
    let (mut app, mut local) = with_popout();
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::StatusMenu(true)),
    );
    assert_eq!(
        status_popout::EXPIRY_HOVER_DELAY,
        std::time::Duration::from_millis(200)
    );

    // The pointer comes onto "Idle": nothing opens yet, a timer is armed for 200 ms later.
    let before = std::time::Instant::now();
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::Expiry(Some(1))),
    );
    assert_eq!(local.account.status.expiry, None);
    let due = local.account.status.expiry_due().expect("a hover timer");
    assert!(due >= before + status_popout::EXPIRY_HOVER_DELAY);
    assert!(
        status_popout::model(&app, &local.account.status)
            .expect("open popout")
            .expiry
            .is_none()
    );

    // It leaves before the timer: nothing opens, even if a late timer fires.
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::ExpiryLeft(1)),
    );
    assert_eq!(local.account.status.expiry_due(), None);
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::ExpiryDue),
    );
    assert_eq!(local.account.status.expiry, None);

    // It stays on "Do not disturb": the submenu opens when the timer fires.
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::Expiry(Some(2))),
    );
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::ExpiryDue),
    );
    assert_eq!(local.account.status.expiry, Some(2));
    assert_eq!(local.account.status.expiry_due(), None);

    // Onto "Idle": DND's stays open until Idle's timer fires; leaving DND's row for its
    // submenu does not close it.
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::ExpiryLeft(2)),
    );
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::Expiry(Some(1))),
    );
    assert_eq!(local.account.status.expiry, Some(2));
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::ExpiryDue),
    );
    assert_eq!(local.account.status.expiry, Some(1));

    // Folding the status menu drops a waiting timer.
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::Expiry(Some(2))),
    );
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::StatusMenu(false)),
    );
    assert_eq!(local.account.status.expiry_due(), None);
}

#[test]
fn expiry_submenu_emits_duration() {
    let (mut app, mut local) = with_popout();
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::StatusMenu(true)),
    );
    // Resting on "Idle" for 200 ms opens its submenu; hovering "Online", which has none,
    // closes it.
    let hover = |app: &mut App, local: &mut Local, row| {
        send(
            app,
            local,
            Message::StatusPopout(status_popout::Message::Expiry(Some(row))),
        );
        send(
            app,
            local,
            Message::StatusPopout(status_popout::Message::ExpiryDue),
        );
    };
    hover(&mut app, &mut local, 1);
    assert_eq!(local.account.status.expiry, Some(1));
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::Expiry(Some(0))),
    );
    assert_eq!(local.account.status.expiry, None, "Online has no submenu");
    hover(&mut app, &mut local, 2);
    let popout = status_popout::model(&app, &local.account.status).expect("open popout");
    let labels: Vec<&str> = popout.rows[2]
        .expiry
        .iter()
        .map(|option| option.label.as_str())
        .collect();
    assert_eq!(
        labels,
        vec![
            "Until I change it",
            "For 15 minutes",
            "For 30 minutes",
            "For 1 hour",
            "For 3 hours",
            "For 4 hours",
            "For 8 hours",
            "For 24 hours",
            "For 3 days",
        ]
    );

    let actions = send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::SetStatusFor { row: 2, option: 3 }),
    );
    assert_actions!(
        actions,
        vec![
            UserAction::CloseStatusPopout,
            UserAction::SetStatus {
                status: UserStatus::Dnd,
                duration: Some(StatusDuration::Hours(1)),
            },
        ]
    );
    assert!(app.presence.me.resets_at.is_some());
    assert_eq!(local.account.status.expiry, None);

    // Rows and options that are not there do nothing.
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::Open(USER_INFO)),
    );
    let actions = send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::SetStatusFor { row: 0, option: 1 }),
    );
    assert!(actions.is_empty());
    let actions = send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::SetStatus(9)),
    );
    assert!(actions.is_empty());
}

#[test]
fn popout_actions_edit_profile_and_copy_user_id() {
    let (mut app, mut local) = with_popout();
    let actions = send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::CopyUserId),
    );
    assert_actions!(
        actions,
        vec![UserAction::CopyId(
            flaxative_core::IdKind::User,
            fluxer_proto::Snowflake(common::CHARLIE),
        )]
    );
    assert!(app.presence.popout_open, "copying keeps the popout open");
    let actions = send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::EditProfile),
    );
    assert_actions!(
        actions,
        vec![
            UserAction::CloseStatusPopout,
            UserAction::OpenSettings(Some(flaxative_core::SettingsTab::MyProfile)),
        ]
    );
}

#[test]
fn custom_status_modal_binds() {
    let (mut app, mut local) = with_modal();
    let shown = modal(&app, &local);
    assert_eq!(shown.title, "Set your status");
    assert_eq!(shown.placeholder, "What's happening?");
    assert_eq!(shown.counter, "0/128");
    assert_eq!(shown.emoji_label, "Choose an emoji");
    assert!(!shown.clear, "nothing to clear in an empty draft");
    assert_eq!(shown.clear_after_label, "Clear after");
    assert_eq!(shown.submit, "Update my status");
    // "Don't clear", then the eight durations with when they end; 24 hours by default.
    assert_eq!(shown.options.len(), 9);
    assert_eq!(shown.options[0].label, "Don't clear");
    assert!(shown.options[7].label.starts_with("24 hours ("));
    assert_eq!(shown.selected, Some(StatusDuration::Hours(24)));

    // The text is cut at 128 characters as it is typed.
    let long = "x".repeat(200);
    send(
        &mut app,
        &mut local,
        Message::CustomStatus(custom_status::Message::Input(long)),
    );
    let shown = modal(&app, &local);
    assert_eq!(shown.text.chars().count(), 128);
    assert_eq!(shown.counter, "128/128");
    assert!(shown.clear);

    // The X resets the draft.
    send(
        &mut app,
        &mut local,
        Message::CustomStatus(custom_status::Message::Clear),
    );
    let shown = modal(&app, &local);
    assert_eq!(shown.text, "");
    assert!(!shown.clear);

    send(
        &mut app,
        &mut local,
        Message::CustomStatus(custom_status::Message::Input("  Writing Rust  ".to_owned())),
    );
    send(
        &mut app,
        &mut local,
        Message::CustomStatus(custom_status::Message::ClearAfter(Some(
            StatusDuration::Hours(1),
        ))),
    );
    assert_eq!(modal(&app, &local).selected, Some(StatusDuration::Hours(1)));
    let actions = send(
        &mut app,
        &mut local,
        Message::CustomStatus(custom_status::Message::Submit),
    );
    assert_actions!(
        actions,
        vec![UserAction::SetCustomStatus(Some(CustomStatusDraft {
            text: "Writing Rust".to_owned(),
            emoji: None,
            clear_after: Some(StatusDuration::Hours(1)),
        }))]
    );
    assert!(
        local.account.status.custom_status.is_none(),
        "the modal closes"
    );
    let custom = app.presence.me.custom.clone().expect("shown at once");
    assert_eq!(custom.text.as_deref(), Some("Writing Rust"));

    // Opened again, it starts from the custom status; an emptied draft clears it.
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::Open(USER_INFO)),
    );
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::CustomStatus),
    );
    let shown = modal(&app, &local);
    assert_eq!(shown.text, "Writing Rust");
    assert_eq!(shown.selected, Some(StatusDuration::Hours(1)));
    send(
        &mut app,
        &mut local,
        Message::CustomStatus(custom_status::Message::Clear),
    );
    let actions = send(
        &mut app,
        &mut local,
        Message::CustomStatus(custom_status::Message::Submit),
    );
    assert_actions!(actions, vec![UserAction::SetCustomStatus(None)]);
    assert!(app.presence.me.custom.is_none());

    // Close leaves the custom status alone.
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::Open(USER_INFO)),
    );
    send(
        &mut app,
        &mut local,
        Message::StatusPopout(status_popout::Message::CustomStatus),
    );
    let actions = send(
        &mut app,
        &mut local,
        Message::CustomStatus(custom_status::Message::Close),
    );
    assert!(actions.is_empty());
    assert!(local.account.status.custom_status.is_none());
}

#[test]
fn emoji_pick_one_mode() {
    let (mut app, mut local) = with_modal();
    let button = Rectangle {
        x: 420.0,
        y: 300.0,
        width: 32.0,
        height: 32.0,
    };
    let actions = send(
        &mut app,
        &mut local,
        Message::CustomStatus(custom_status::Message::Emoji(button)),
    );
    assert!(actions.is_empty());
    assert!(local.expressions.is_open());
    assert!(
        local.expressions.pick_one(),
        "the picker picks for the modal"
    );
    assert_eq!(
        local.expressions.offered(&app),
        vec![expressions::Tab::Emojis],
        "the emoji tab alone (`visibleTabs={{['emojis']}}`)"
    );
    assert_eq!(local.expressions.shown_tab(&app), expressions::Tab::Emojis);
    assert_eq!(
        local.account.messages.composer.expression_button, None,
        "no composer button is drawn as selected"
    );

    // The first emoji there is.
    let picker = expressions::emoji_model(&app, &local.expressions);
    let (section, item, emoji) = picker
        .sections
        .iter()
        .enumerate()
        .find_map(|(section, cells)| {
            cells
                .items
                .iter()
                .position(|cell| !cell.locked)
                .map(|item| (section, item, cells.items[item].emoji.clone()))
        })
        .expect("an emoji to pick");
    let actions = send(
        &mut app,
        &mut local,
        Message::Expressions(expressions::Message::Emoji(
            expressions::emoji_grid::Message::Pick(section, item),
        )),
    );
    assert!(
        actions.is_empty(),
        "nothing goes to the store: {actions:?} (no PickEmoji)"
    );
    assert!(!local.expressions.is_open(), "a pick closes the picker");
    assert!(!local.expressions.pick_one());
    let shown = modal(&app, &local);
    assert_eq!(shown.emoji.as_ref(), Some(&emoji));
    assert_eq!(shown.emoji_label, "Change emoji");
    assert!(shown.clear, "an emoji alone is a draft");

    // The composer's Emojis button opens the full picker again, for the composer.
    local
        .expressions
        .toggle(common::GENERAL, expressions::Tab::Emojis, None);
    assert!(!local.expressions.pick_one());

    let actions = send(
        &mut app,
        &mut local,
        Message::CustomStatus(custom_status::Message::Submit),
    );
    assert_actions!(
        actions,
        vec![UserAction::SetCustomStatus(Some(CustomStatusDraft {
            text: String::new(),
            emoji: Some(emoji),
            clear_after: Some(StatusDuration::Hours(24)),
        }))]
    );
}

#[test]
fn custom_status_line_ellipsised() {
    use flaxative_ui::screens::main::status_popout::{LINE_SIZE, ellipsize};
    // Short enough: whole.
    assert_eq!(ellipsize("Writing Rust", 200.0, LINE_SIZE), "Writing Rust");
    // Too long for the row: cut, ending in an ellipsis, and it fits.
    let long = "Reading the whole Fluxer source to clone the status picker".to_owned();
    let cut = ellipsize(&long, 120.0, LINE_SIZE);
    assert!(cut.ends_with('…'), "{cut}");
    assert!(cut.chars().count() < long.chars().count());
    assert!(
        flaxative_ui::widgets::inline_flow::measure_text(
            &cut,
            flaxative_ui::theme::fonts::FONT_SANS_MEDIUM,
            LINE_SIZE
        ) <= 120.0
    );
    // No room at all: the ellipsis alone.
    assert_eq!(ellipsize(&long, 1.0, LINE_SIZE), "…");

    // The rows read the custom status the store shows: none when it has expired.
    let mut app = dailyuse_app();
    let me = fluxer_proto::Snowflake(common::CHARLIE);
    assert!(status_popout::line(&app, me).is_none());
    apply(
        &mut app,
        vec![UserAction::SetCustomStatus(Some(CustomStatusDraft {
            text: long.clone(),
            emoji: Some(flaxative_core::chat::EmojiRef::Unicode("🦀".to_owned())),
            clear_after: None,
        }))],
    );
    let line = status_popout::line(&app, me).expect("a custom status");
    assert_eq!(line.text.as_deref(), Some(long.as_str()));
}

/// #648: the status menu's indicators are in their status colours (green, yellow, red,
/// grey), as the popout's own; the original passes `monochromeColor` but not
/// `appearance="monochrome"`, so `StatusIndicator` keeps `var(--status-*)`
/// (`UserAreaPopout.tsx` status menu, `StatusIndicator.tsx`). Drawn with the software
/// renderer.
#[test]
fn status_menu_indicators_are_in_status_colours() {
    #[path = "headless/mod.rs"]
    mod headless;
    use flaxative_ui::widgets::avatar::status_color;

    let mut app = dailyuse_app();
    let mut local = Local::default();
    // The user area in the harness's 900 × 600 window.
    let user_info = Rectangle {
        y: 556.0,
        ..USER_INFO
    };
    for message in [
        status_popout::Message::Open(user_info),
        status_popout::Message::StatusMenu(true),
    ] {
        send(&mut app, &mut local, Message::StatusPopout(message));
    }
    let mut harness = headless::Harness::new();
    let model = main::model(&app);
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let placed = harness.placed(&mut frame);
    let pixels = harness.draw(&frame, iced::Point::ORIGIN, "status_menu");
    let column = placed
        .iter()
        .find(|(shown, _)| shown == "Invisible")
        .map(|(_, bounds)| bounds.x)
        .expect("the status menu");
    for (label, status) in [
        ("Online", UserStatus::Online),
        ("Idle", UserStatus::Idle),
        ("Do not disturb", UserStatus::Dnd),
        ("Invisible", UserStatus::Invisible),
    ] {
        // The menu's row: its labels line up ("Online" is also the popout's own row and
        // a tab of the friends page).
        let bounds = placed
            .iter()
            .filter(|(shown, bounds)| shown == label && (bounds.x - column).abs() < 1.0)
            .map(|(_, bounds)| *bounds)
            .next()
            .unwrap_or_else(|| panic!("{label} is not drawn"));
        let want = status_color(&status).into_rgba8();
        // The indicator is in the 22 px box left of the label.
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "window coordinates"
        )]
        let (left, top) = ((bounds.x - 30.0) as usize, (bounds.y - 6.0) as usize);
        let found = (top..top + 30).any(|y| {
            (left..left + 30).any(|x| {
                let pixel = headless::pixel(&pixels, x, y);
                (0..3).all(|channel| pixel[channel].abs_diff(want[channel]) <= 6)
            })
        });
        assert!(found, "{label}'s indicator is not in {want:?}");
    }
}
