//! The moderation modals and confirms (Server administration 27; spec §3.5, §3.6):
//! "Change nickname" (`BaseChangeNicknameModal.tsx`), "Timeout" (`TimeoutMemberModal.tsx`),
//! "Ban member" (`BanMemberModal.tsx`), and the generic confirm's "Kick member", "Remove
//! timeout", "Delete channel" / "Delete category" and "Stop being an announcement channel?",
//! with the original's strings, without a window. Over the devserver `serveradmin`
//! scenario's READY (`fixtures/gateway/serveradmin_ready.json`: the user owns "Forked").

use std::time::Duration;

use flaxative_core::admin::members::BanDuration;
use flaxative_core::admin::{AdminAction, BanForm, ChannelAdminAction, MemberAction};
use flaxative_core::chat::Confirm;
use flaxative_core::{ApiResult, App, CoreConfig, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::menus::{self, Moderation};
use flaxative_ui::screens::main::message_actions::{State as ActionsState, confirm};
use flaxative_ui::screens::main::modals::{ban, nickname, timeout};
use flaxative_ui::screens::main::{self, Message};
use fluxer_proto::Snowflake;
use secrecy::SecretString;
use url::Url;

mod common;
mod headless;
use common::{GENERAL, GUILD, LOGIN_OK, WELL_KNOWN, dispatch};
use headless::Harness;

const READY: &str = include_str!("../../../fixtures/gateway/serveradmin_ready.json");
/// mallory: a member of "Forked" with the Members role, no nickname.
const MALLORY: Snowflake = Snowflake(1_554_240_000_000_000_006);
/// The category "Lobby" and its eight channels.
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);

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

fn member(app: &mut App, action: MemberAction) {
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Member(
        action,
    ))));
}

fn apply(app: &mut App, actions: Vec<UserAction>) {
    for action in actions {
        app.apply(CoreEvent::User(action));
    }
}

/// The texts of the main screen with its menus and modals.
fn screen_texts(app: &App, local: &Local) -> Vec<String> {
    let model = main::model(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.texts(&mut frame)
}

fn has(texts: &[String], text: &str) -> bool {
    texts.iter().any(|shown| shown == text)
}

/// "Change nickname": the field starts from the member's nickname, holds at most 32
/// characters, the X clears it, "Save" sends what is typed (the store trims it and clears
/// the nickname for an empty one), the X of the header closes it.
#[test]
fn nickname_modal_max_and_clear() {
    let mut app = logged_in();
    member(
        &mut app,
        MemberAction::OpenNickname {
            guild_id: GUILD,
            user_id: MALLORY,
        },
    );
    assert!(main::open_modals(&Local::default(), &app).contains(&main::Modal::Moderation));
    let mut form = None;
    let shown = nickname::model(&app, form.as_ref()).expect("the modal is open");
    assert_eq!(shown.title, "Change nickname");
    assert_eq!(shown.label, "Nickname");
    assert_eq!(shown.value, "");
    assert!(!shown.clear);
    assert_eq!(shown.save, "Save");

    let long = "x".repeat(40);
    assert!(nickname::update(&mut form, nickname::Message::Input(long), &app).is_empty());
    let shown = nickname::model(&app, form.as_ref()).expect("open");
    assert_eq!(shown.value.chars().count(), 32);
    assert!(shown.clear);
    nickname::update(&mut form, nickname::Message::Clear, &app);
    assert_eq!(
        nickname::model(&app, form.as_ref()).expect("open").value,
        ""
    );

    let told = nickname::update(&mut form, nickname::Message::Save, &app);
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Admin(AdminAction::Member(MemberAction::SetNickname(nick)))] if nick.is_empty()
        ),
        "{told:?}"
    );
    nickname::update(
        &mut form,
        nickname::Message::Input("  rowdy one  ".to_owned()),
        &app,
    );
    let told = nickname::update(&mut form, nickname::Message::Save, &app);
    assert!(matches!(
        told.as_slice(),
        [UserAction::Admin(AdminAction::Member(MemberAction::SetNickname(nick)))] if nick == "  rowdy one  "
    ));

    let mut local = Local::default();
    local.account.menus.moderation.nickname = form.clone();
    let texts = screen_texts(&app, &local);
    for text in ["Change nickname", "Nickname", "Save"] {
        assert!(has(&texts, text), "{text:?} in {texts:?}");
    }

    let told = nickname::update(&mut form, nickname::Message::Close, &app);
    assert!(matches!(
        told.as_slice(),
        [UserAction::Admin(AdminAction::CloseModal)]
    ));
    assert!(form.is_none());
    apply(&mut app, told);
    assert!(nickname::model(&app, None).is_none());
}

/// "Timeout": the six durations with 1 hour chosen, the reason (at most 512 characters),
/// the original's texts; "Timeout" sends the duration and the reason.
#[test]
fn timeout_modal_options_and_reason() {
    let mut app = logged_in();
    member(
        &mut app,
        MemberAction::OpenTimeout {
            guild_id: GUILD,
            user_id: MALLORY,
        },
    );
    let mut form = None;
    let shown = timeout::model(&app, form.as_ref()).expect("the modal is open");
    assert!(shown.title.starts_with("Time out "), "{}", shown.title);
    assert_eq!(shown.title, format!("Time out {}", shown.tag));
    assert_eq!(
        shown.description,
        format!(
            "Prevent {} from sending messages, reacting, and joining voice channels for the specified duration.",
            shown.tag
        )
    );
    assert_eq!(
        shown
            .durations
            .iter()
            .map(|(seconds, label)| (*seconds, *label))
            .collect::<Vec<_>>(),
        vec![
            (60, "60 seconds"),
            (300, "5 minutes"),
            (600, "10 minutes"),
            (3600, "1 hour"),
            (86_400, "1 day"),
            (604_800, "1 week"),
        ]
    );
    assert_eq!(shown.seconds, 3600);

    timeout::update(&mut form, timeout::Message::Duration(60), &app);
    timeout::update(&mut form, timeout::Message::Duration(12_345), &app);
    timeout::update(&mut form, timeout::Message::Reason("y".repeat(600)), &app);
    let shown = timeout::model(&app, form.as_ref()).expect("open");
    assert_eq!(shown.seconds, 60);
    assert_eq!(shown.reason.chars().count(), 512);
    timeout::update(&mut form, timeout::Message::Reason("spam".to_owned()), &app);

    let mut local = Local::default();
    local.account.menus.moderation.timeout = form.clone();
    let texts = screen_texts(&app, &local);
    for text in [
        shown.title.as_str(),
        "Timeout duration",
        "How long they stay timed out.",
        "Reason (optional)",
        "This reason will be displayed in the activity log in Community settings > Activity log.",
        "Cancel",
        "Timeout",
    ] {
        assert!(has(&texts, text), "{text:?} in {texts:?}");
    }

    let told = timeout::update(&mut form, timeout::Message::Submit, &app);
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Admin(AdminAction::Member(MemberAction::Timeout { duration, reason }))]
                if *duration == Duration::from_secs(60) && reason == "spam"
        ),
        "{told:?}"
    );
    // On its way: the modal waits.
    apply(&mut app, told);
    let shown = timeout::model(&app, form.as_ref()).expect("still open");
    assert!(shown.submitting);
    assert!(timeout::update(&mut form, timeout::Message::Submit, &app).is_empty());
}

/// "Ban member": permanent, the last 24 hours deleted and no reason by default; "Custom…"
/// starts at 60 seconds and clamps what is typed to 60–63 072 000; the history radio and
/// the reason; the fields are forgotten when the modal closes.
#[test]
fn ban_modal_defaults_custom_duration_and_reason() {
    let mut app = logged_in();
    let open = |app: &mut App| {
        member(
            app,
            MemberAction::OpenBan {
                guild_id: GUILD,
                user_id: MALLORY,
            },
        );
    };
    open(&mut app);
    let mut local = Local::default();
    let shown = ban::model(&app, None).expect("the modal is open");
    assert!(shown.title.starts_with("Ban "), "{}", shown.title);
    assert_eq!(shown.duration, BanDuration::Seconds(0));
    assert_eq!(shown.history, 86_400);
    assert_eq!(shown.custom, None);
    assert_eq!(shown.reason, "");

    let send = |local: &mut Local, app: &App, message: ban::Message| {
        main::update(local, Message::Menus(menus::Message::Ban(message)), app)
    };
    let told = send(&mut local, &app, ban::Message::Submit);
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Admin(AdminAction::Member(MemberAction::Ban(form)))]
                if *form == BanForm::default()
        ),
        "{told:?}"
    );

    send(
        &mut local,
        &app,
        ban::Message::Duration(BanDuration::Custom),
    );
    let shown = ban::model(&app, local.account.menus.moderation.ban.as_ref()).expect("open");
    assert_eq!(shown.duration, BanDuration::Custom);
    assert_eq!(shown.custom.as_deref(), Some("60"));
    for (typed, seconds) in [
        ("5", 60),
        ("3600", 3600),
        ("99999999999999999999999", 63_072_000),
        ("70000000", 63_072_000),
        ("120", 120),
    ] {
        send(&mut local, &app, ban::Message::Custom(typed.to_owned()));
        let form = local
            .account
            .menus
            .moderation
            .ban
            .as_ref()
            .expect("the form");
        assert_eq!(form.seconds, seconds, "{typed}");
        assert_eq!(form.custom_text, typed);
    }
    send(&mut local, &app, ban::Message::History(3600));
    send(&mut local, &app, ban::Message::History(1234));
    send(&mut local, &app, ban::Message::Reason("raiding".to_owned()));

    let texts = screen_texts(&app, &local);
    for text in [
        "Ban duration",
        "How long they stay banned.",
        "Custom ban duration (seconds)",
        "Any value from 60 to 63072000 seconds.",
        "Delete message history",
        "Reason (optional)",
        "Cancel",
        "Ban member",
    ] {
        assert!(has(&texts, text), "{text:?} in {texts:?}");
    }

    // The radio buttons' labels (iced's radio reports no text to an operation).
    assert_eq!(
        flaxative_core::admin::members::BAN_HISTORY
            .iter()
            .map(|choice| choice.label)
            .collect::<Vec<_>>(),
        vec![
            "Don't delete any",
            "Previous hour",
            "Previous 6 hours",
            "Previous 12 hours",
            "Previous 24 hours",
            "Previous 3 days",
            "Previous 7 days",
        ]
    );

    let told = send(&mut local, &app, ban::Message::Submit);
    assert!(
        matches!(
            told.as_slice(),
            [UserAction::Admin(AdminAction::Member(MemberAction::Ban(form)))]
                if *form == BanForm {
                    duration_seconds: 120,
                    delete_message_seconds: 3600,
                    reason: "raiding".to_owned(),
                }
        ),
        "{told:?}"
    );
    // A fixed duration again.
    send(
        &mut local,
        &app,
        ban::Message::Duration(BanDuration::Seconds(86_400)),
    );
    let shown = ban::model(&app, local.account.menus.moderation.ban.as_ref()).expect("open");
    assert_eq!(shown.custom, None);
    assert_eq!(shown.duration, BanDuration::Seconds(86_400));

    // The store closes it (as on the answer); the next message forgets the fields, so the
    // modal opens afresh.
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::CloseModal)));
    assert!(ban::model(&app, local.account.menus.moderation.ban.as_ref()).is_none());
    assert!(local.account.menus.moderation.ban.is_some());
    main::update(&mut local, Message::Menus(menus::Message::Close), &app);
    assert_eq!(local.account.menus.moderation, Moderation::default());
    open(&mut app);
    let shown = ban::model(&app, local.account.menus.moderation.ban.as_ref()).expect("open");
    assert_eq!(shown.history, 86_400);
    assert_eq!(shown.duration, BanDuration::Seconds(0));

    // Cancel closes it.
    let told = send(&mut local, &app, ban::Message::Close);
    assert!(matches!(
        told.as_slice(),
        [UserAction::Admin(AdminAction::CloseModal)]
    ));
}

fn confirm_model(app: &App) -> confirm::ConfirmModel {
    confirm::model(app, &ActionsState::default()).expect("a confirm")
}

/// The generic confirm draws the administration confirms with the original's titles,
/// bodies and red buttons, and accepts each with its action confirmed.
#[test]
fn confirm_strings_for_each_new_variant() {
    let mut app = logged_in();

    // "Kick member" (`KickMemberModal.tsx`): no reason; its buttons wait for the answer.
    member(
        &mut app,
        MemberAction::Kick {
            guild_id: GUILD,
            user_id: MALLORY,
            confirmed: false,
        },
    );
    let shown = confirm_model(&app);
    assert_eq!(shown.kind, confirm::Kind::KickMember);
    assert_eq!(shown.title, "Kick member");
    assert!(shown.body.starts_with("Are you sure you want to kick "));
    assert!(
        shown
            .body
            .ends_with(" from the community? They will be able to rejoin with a new invite.")
    );
    assert_eq!(shown.primary, "Kick");
    assert!(shown.danger && !shown.waiting && !shown.alert);
    let mut state = ActionsState::default();
    let told = confirm::update(&mut state, confirm::Message::Confirm, &app);
    assert!(matches!(
        told.as_slice(),
        [UserAction::Admin(AdminAction::Member(MemberAction::Kick {
            confirmed: true,
            ..
        }))]
    ));
    assert!(matches!(
        confirm::update(&mut state, confirm::Message::Cancel, &app).as_slice(),
        [UserAction::CloseConfirm]
    ));
    apply(&mut app, told);
    let shown = confirm_model(&app);
    assert!(shown.waiting);
    assert!(confirm::update(&mut state, confirm::Message::Confirm, &app).is_empty());
    app.apply(CoreEvent::User(UserAction::CloseConfirm));

    // "Remove timeout" (`RemoveTimeoutModal.tsx`).
    let mut app = logged_in();
    member(
        &mut app,
        MemberAction::RemoveTimeout {
            guild_id: GUILD,
            user_id: MALLORY,
            confirmed: false,
        },
    );
    let shown = confirm_model(&app);
    assert_eq!(shown.kind, confirm::Kind::RemoveTimeout);
    assert_eq!(shown.title, "Remove timeout");
    assert!(shown.body.starts_with("Removing the timeout will allow "));
    assert!(
        shown
            .body
            .ends_with(" to send messages, react, and join voice channels again.")
    );
    assert_eq!(shown.primary, "Remove timeout");
    let told = confirm::update(&mut state, confirm::Message::Confirm, &app);
    assert!(matches!(
        told.as_slice(),
        [UserAction::Admin(AdminAction::Member(
            MemberAction::RemoveTimeout {
                confirmed: true,
                ..
            }
        ))]
    ));

    // "Delete channel" (`ChannelDeleteModal.tsx`).
    let mut app = logged_in();
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Channel(
        ChannelAdminAction::Delete {
            channel_id: GENERAL,
            confirmed: false,
        },
    ))));
    let shown = confirm_model(&app);
    assert_eq!(shown.kind, confirm::Kind::DeleteChannel);
    assert_eq!(shown.title, "Delete channel");
    assert_eq!(
        shown.body,
        "Are you sure you want to delete general? This cannot be undone."
    );
    assert_eq!(shown.primary, "Delete channel");
    assert!(shown.danger);
    let told = confirm::update(&mut state, confirm::Message::Confirm, &app);
    assert!(matches!(
        told.as_slice(),
        [UserAction::Admin(AdminAction::Channel(
            ChannelAdminAction::Delete {
                channel_id: GENERAL,
                confirmed: true,
            }
        ))]
    ));

    // "Delete category" (`CategoryMenuData.tsx`): its channels lose their parent.
    let mut app = logged_in();
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Channel(
        ChannelAdminAction::Delete {
            channel_id: LOBBY,
            confirmed: false,
        },
    ))));
    let shown = confirm_model(&app);
    assert_eq!(shown.title, "Delete category");
    assert!(
        shown
            .body
            .starts_with("Are you sure you want to delete the category \"Lobby\"? All "),
        "{}",
        shown.body
    );
    assert!(
        shown
            .body
            .ends_with(" channels inside will be moved to the top of the channel list.")
    );
    assert_eq!(shown.primary, "Delete category");

    // "Stop being an announcement channel?" (`ChannelOverviewTab.tsx`).
    let mut app = logged_in();
    app.chat.confirm = Some(Confirm::AnnouncementOff {
        channel_id: GENERAL,
        followers: 2,
    });
    let shown = confirm_model(&app);
    assert_eq!(shown.kind, confirm::Kind::AnnouncementOff);
    assert_eq!(shown.title, "Stop being an announcement channel?");
    assert_eq!(
        shown.body,
        "2 channels follow this channel. Converting it to a text channel removes those follows."
    );
    assert_eq!(shown.primary, "Convert");
    assert!(shown.danger);
    let told = confirm::update(&mut state, confirm::Message::Confirm, &app);
    assert!(matches!(
        told.as_slice(),
        [UserAction::Admin(AdminAction::Channel(
            ChannelAdminAction::SetAnnouncement {
                on: false,
                confirmed: true,
            }
        ))]
    ));

    // A refused request with no screen to show it: the generic error modal.
    let mut app = logged_in();
    app.admin.error = Some("Failed to kick member. Try again.".to_owned());
    let shown = confirm_model(&app);
    assert_eq!(shown.kind, confirm::Kind::AdminError);
    assert_eq!(shown.title, "Something went wrong");
    assert_eq!(shown.body, "Failed to kick member. Try again.");
    assert!(shown.alert);
    let told = confirm::update(&mut state, confirm::Message::Cancel, &app);
    assert!(matches!(
        told.as_slice(),
        [UserAction::Admin(AdminAction::DismissError)]
    ));
    apply(&mut app, told);
    assert!(confirm::model(&app, &ActionsState::default()).is_none());
}
