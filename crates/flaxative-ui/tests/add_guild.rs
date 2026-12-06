//! "Create or join a community" and the invite modal (Daily use plan, Task 34b; spec §3.6),
//! against the devserver `dailyuse` scenario's READY (`fixtures/gateway/dailyuse_ready.json`):
//! the add button at the end of the guild rail (`AddGuildButton.tsx`) with its menu, the
//! add-a-community modal's views (`AddGuildModal.tsx`, `add_guild_modal/*`), the invite modal
//! of a channel with its "Invite link settings" (`InviteModal.tsx`), and "Leave community"
//! through the leave confirm shared with groups (`modals/leave.rs`, Daily use 33).
//!
//! The pictures are the `add_guild_*` and `invite_*` screenshot tests.

mod common;
mod headless;

use common::{ADA, GENERAL, GUILD, dailyuse_app, user};
use flaxative_core::chat::{FileRef, FileSource};
use flaxative_core::invites::{AddGuildBody, add_guild as add_guild_model};
use flaxative_core::{
    AddGuildAction, AddGuildStep, ApiResult, App, CoreEvent, InviteAction, InviteSettings,
    UserAction,
};
use flaxative_ui::Local;
use flaxative_ui::screens::main::dms::group_settings;
use flaxative_ui::screens::main::menus::{self, Target};
use flaxative_ui::screens::main::modals::{add_guild, invite, leave};
use flaxative_ui::screens::main::{self, Message};
use fluxer_proto::Snowflake;
use headless::Harness;
use iced::{Event, Point, mouse};

const INVITE_METADATA: &str = include_str!("../../../fixtures/rest/invite_metadata.json");

/// `UserAction` has no `PartialEq`: compares what `Debug` prints.
macro_rules! assert_actions {
    ($left:expr, $right:expr $(,)?) => {
        assert_eq!(format!("{:?}", $left), format!("{:?}", $right))
    };
}

fn apply(app: &mut App, actions: &[UserAction]) {
    for action in actions {
        app.apply(CoreEvent::User(action.clone()));
    }
}

/// What the main screen tells the store for `message`, which the store then hears.
fn tell(local: &mut Local, app: &mut App, message: Message) -> Vec<UserAction> {
    let actions = main::update(local, message, app);
    apply(app, &actions);
    actions
}

fn add(message: add_guild::Message) -> Message {
    Message::AddGuild(message)
}

fn inv(message: invite::Message) -> Message {
    Message::Invite(message)
}

/// The labels of every text the main screen draws now.
fn screen_texts(app: &App, local: &Local) -> Vec<String> {
    let model = main::model(app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.texts(&mut frame)
}

/// A static PNG picked as the icon.
fn icon_file() -> FileRef {
    FileRef {
        id: 7,
        source: FileSource::Path("/tmp/icon.png".into()),
        name: "icon.png".to_owned(),
        size: 2_048,
        content_type: "image/png".to_owned(),
    }
}

/// The invite modal of #general, with the default invite created (`invite_metadata.json`,
/// code `Xk3mQ9aB`).
fn invite_open(app: &mut App, local: &mut Local) {
    let opened = main::update(
        local,
        Message::Menus(menus::Message::Open {
            target: Target::Channel(GENERAL),
            position: Point::new(200.0, 250.0),
        }),
        app,
    );
    assert!(opened.is_empty());
    let row = menus::model(app, Target::Channel(GENERAL))
        .flatten()
        .iter()
        .position(|row| {
            matches!(row, flaxative_core::menus::MenuRow::Item(item) if item.label == "Invite people")
        })
        .expect("an \"Invite people\" row");
    let told = tell(local, app, Message::Menus(menus::Message::Pick(row)));
    assert_actions!(
        told,
        [UserAction::Invite(InviteAction::Create {
            channel_id: GENERAL
        })]
    );
    app.apply(CoreEvent::Api(ApiResult::InviteCreated {
        channel_id: GENERAL,
        invite: Box::new(serde_json::from_str(INVITE_METADATA).expect("invite metadata")),
    }));
}

#[test]
fn add_guild_views() {
    let mut app = dailyuse_app();
    let mut local = Local::default();
    assert_eq!(add_guild::TOOLTIP, "Create or join a community");

    // The rail's add button: a right press opens its menu where the cursor is; a click the
    // landing view.
    let model = main::model(&app);
    let mut harness = Harness::new();
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let mut pressed = None;
    for y in (0u16..700).step_by(3) {
        let at = Point::new(36.0, f32::from(y));
        let published = harness.event(
            &mut frame,
            at,
            &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
        );
        if let Some(message) = published
            .into_iter()
            .find(|message| matches!(message, Message::AddGuild(add_guild::Message::OpenMenu(_))))
        {
            pressed = Some((at, message));
            break;
        }
    }
    let (at, message) = pressed.expect("the rail's add button takes a right press");
    assert_eq!(message, add(add_guild::Message::OpenMenu(at)));
    // The right press reaches the whole 48 px slot; the button is the 44 px circle in it.
    let clicked = harness.click(
        &mut frame,
        Point::new(36.0, at.y + 12.0),
        mouse::Button::Left,
    );
    assert!(
        clicked.contains(&add(add_guild::Message::Open)),
        "{clicked:?}"
    );
    drop(frame);

    // The menu (`AddGuildButton.tsx`): "Create community" (House), "Join community" (Link).
    let menu = add_guild::menu();
    let labels: Vec<String> = menu
        .flatten()
        .iter()
        .filter_map(|row| match row {
            flaxative_core::menus::MenuRow::Item(item) => Some(item.label.clone()),
            flaxative_core::menus::MenuRow::Separator => None,
        })
        .collect();
    assert_eq!(labels, ["Create community", "Join community"]);
    assert!(tell(&mut local, &mut app, add(add_guild::Message::OpenMenu(at))).is_empty());
    assert_eq!(local.account.add_guild.menu, Some(at));
    let told = tell(&mut local, &mut app, add(add_guild::Message::MenuPick(1)));
    assert_actions!(
        told,
        [UserAction::AddGuild(AddGuildAction::Open(
            AddGuildStep::Join
        ))]
    );
    assert_eq!(local.account.add_guild.menu, None);
    assert!(matches!(
        add_guild_model(&app).modal.map(|view| view.body),
        Some(AddGuildBody::Join { .. })
    ));
    let _ = tell(&mut local, &mut app, add(add_guild::Message::Close));
    assert!(add_guild_model(&app).modal.is_none());
    let _ = tell(&mut local, &mut app, add(add_guild::Message::OpenMenu(at)));
    let told = tell(&mut local, &mut app, add(add_guild::Message::MenuPick(0)));
    assert_actions!(
        told,
        [UserAction::AddGuild(AddGuildAction::Open(
            AddGuildStep::Create
        ))]
    );
    let _ = tell(&mut local, &mut app, add(add_guild::Message::Close));

    // The landing view: two tiles, and "Import Discord template" under them (#1533).
    let told = tell(&mut local, &mut app, add(add_guild::Message::Open));
    assert_actions!(
        told,
        [UserAction::AddGuild(AddGuildAction::Open(
            AddGuildStep::Landing
        ))]
    );
    let texts = screen_texts(&app, &local);
    for expected in [
        "Add a community",
        "Create a new community or join an existing one.",
        "Create community",
        "Join community",
        "Import Discord template",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "{expected:?} in {texts:?}"
        );
    }

    // The create view: name, icon picked through the dialog, removed, created.
    let told = tell(
        &mut local,
        &mut app,
        add(add_guild::Message::Show(AddGuildStep::Create)),
    );
    assert_actions!(
        told,
        [UserAction::AddGuild(AddGuildAction::Open(
            AddGuildStep::Create
        ))]
    );
    let told = tell(
        &mut local,
        &mut app,
        add(add_guild::Message::Name("Book club".to_owned())),
    );
    assert_actions!(
        told,
        [UserAction::AddGuild(AddGuildAction::SetName(
            "Book club".to_owned()
        ))]
    );
    assert!(!local.account.add_guild.take_pick_request());
    assert!(tell(&mut local, &mut app, add(add_guild::Message::UploadIcon)).is_empty());
    assert!(
        local.account.add_guild.take_pick_request(),
        "the open dialog is asked for"
    );
    assert!(!local.account.add_guild.take_pick_request(), "once");
    // A still picture is read for "Crop community icon" before the store hears of it (#604).
    assert!(
        tell(
            &mut local,
            &mut app,
            add(add_guild::Message::IconPicked(Some(icon_file()))),
        )
        .is_empty()
    );
    assert!(
        tell(
            &mut local,
            &mut app,
            add(add_guild::Message::IconPicked(None))
        )
        .is_empty()
    );
    let request = local
        .account
        .add_guild
        .take_icon_request(&app)
        .expect("the picked icon to read");
    assert_eq!(request.file_id, 7);
    assert!(local.account.add_guild.take_icon_request(&app).is_none());
    assert!(
        tell(
            &mut local,
            &mut app,
            add(add_guild::Message::IconRead {
                file_id: 7,
                bytes: Some(std::sync::Arc::new(png(512, 512))),
            }),
        )
        .is_empty()
    );
    assert!(
        local.account.add_guild.crop.is_some(),
        "the crop step opens"
    );
    let texts = screen_texts(&app, &local);
    for expected in ["Crop community icon", "Skip cropping", "Save icon"] {
        assert!(
            texts.iter().any(|text| text == expected),
            "{expected:?} in {texts:?}"
        );
    }
    // Untouched and square, "Save icon" sends the file as picked (`handleSave`).
    let told = tell(
        &mut local,
        &mut app,
        add(add_guild::Message::Crop(group_settings::Message::CropSave)),
    );
    assert_actions!(
        told,
        [UserAction::AddGuild(AddGuildAction::SetIcon(Some(
            icon_file()
        )))]
    );
    assert!(local.account.add_guild.crop.is_none());
    assert!(
        local.account.add_guild.icon_picture(&app).is_some(),
        "the picture is the preview"
    );
    assert!(
        local.account.add_guild.take_icon_request(&app).is_none(),
        "not read again"
    );
    let texts = screen_texts(&app, &local);
    for expected in [
        "Create a community",
        "Create a community for you and your friends to chat.",
        "Community icon",
        "Change icon",
        "Remove icon",
        "Community name",
        "Back",
        "Create community",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "{expected:?} in {texts:?}"
        );
    }
    let told = tell(&mut local, &mut app, add(add_guild::Message::RemoveIcon));
    assert_actions!(told, [UserAction::AddGuild(AddGuildAction::SetIcon(None))]);
    let told = tell(&mut local, &mut app, add(add_guild::Message::Create));
    assert_actions!(told, [UserAction::AddGuild(AddGuildAction::Create)]);
    let told = tell(&mut local, &mut app, add(add_guild::Message::Back));
    assert_actions!(told, [UserAction::AddGuild(AddGuildAction::Back)]);

    // The join view.
    let told = tell(
        &mut local,
        &mut app,
        add(add_guild::Message::Show(AddGuildStep::Join)),
    );
    assert_actions!(
        told,
        [UserAction::AddGuild(AddGuildAction::Open(
            AddGuildStep::Join
        ))]
    );
    let link = "https://fluxer.forked.io/invite/Xk3mQ9aB".to_owned();
    let told = tell(
        &mut local,
        &mut app,
        add(add_guild::Message::InviteLink(link.clone())),
    );
    assert_actions!(
        told,
        [UserAction::AddGuild(AddGuildAction::SetInviteLink(link))]
    );
    let texts = screen_texts(&app, &local);
    for expected in [
        "Join a community",
        "Enter the invite link to join a community.",
        "Invite link",
        "Join community",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "{expected:?} in {texts:?}"
        );
    }
    let told = tell(&mut local, &mut app, add(add_guild::Message::Join));
    assert_actions!(told, [UserAction::AddGuild(AddGuildAction::Join)]);

    // Closing forgets the preview.
    let told = tell(&mut local, &mut app, add(add_guild::Message::Close));
    assert_actions!(told, [UserAction::AddGuild(AddGuildAction::Close)]);
    assert!(add_guild_model(&app).modal.is_none());
    assert!(
        !screen_texts(&app, &local)
            .iter()
            .any(|text| text == "Join a community")
    );
}

/// The create view's guidelines note opens the instance's guidelines in the browser
/// (`ExternalLink`, #604).
fn png(width: u32, height: u32) -> Vec<u8> {
    let picture = image::RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([(x % 256) as u8, (y % 256) as u8, 128, 255])
    });
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(picture)
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .expect("encode");
    bytes
}

/// "Crop community icon" (#604): a zoomed crop goes to the shell as a PNG, the named file to
/// the store with the cropped picture as the preview; "Cancel" and Escape drop the pick, an
/// animated GIF goes to the store as picked.
#[test]
fn create_icon_crop_step() {
    let mut app = dailyuse_app();
    let mut local = Local::default();
    let _ = tell(
        &mut local,
        &mut app,
        add(add_guild::Message::Show(AddGuildStep::Create)),
    );
    let open_crop = |local: &mut Local, app: &mut App, width, height| {
        let _ = tell(
            local,
            app,
            add(add_guild::Message::IconPicked(Some(icon_file()))),
        );
        let _ = local
            .account
            .add_guild
            .take_icon_request(app)
            .expect("read");
        let _ = tell(
            local,
            app,
            add(add_guild::Message::IconRead {
                file_id: 7,
                bytes: Some(std::sync::Arc::new(png(width, height))),
            }),
        );
        assert!(local.account.add_guild.crop.is_some());
    };

    open_crop(&mut local, &mut app, 1200, 800);
    assert!(
        tell(
            &mut local,
            &mut app,
            add(add_guild::Message::Crop(
                group_settings::Message::CropCancel
            )),
        )
        .is_empty()
    );
    assert!(local.account.add_guild.crop.is_none());
    assert!(add_guild_model(&app).modal.is_some(), "the modal stays");

    open_crop(&mut local, &mut app, 1200, 800);
    assert!(
        local.account.add_guild.close_crop(),
        "Escape closes the crop"
    );
    assert!(!local.account.add_guild.close_crop());

    open_crop(&mut local, &mut app, 1200, 800);
    let _ = tell(
        &mut local,
        &mut app,
        add(add_guild::Message::Crop(group_settings::Message::CropZoom(
            2.0,
        ))),
    );
    assert!(
        tell(
            &mut local,
            &mut app,
            add(add_guild::Message::Crop(group_settings::Message::CropSave)),
        )
        .is_empty()
    );
    let out = local
        .account
        .add_guild
        .take_crop_output()
        .expect("the cropped PNG");
    let cropped = image::load_from_memory(&out).expect("a PNG");
    assert_eq!((cropped.width(), cropped.height()), (400, 400));
    assert!(local.account.add_guild.take_crop_output().is_none(), "once");
    let named = FileRef {
        id: 42,
        source: FileSource::Clipboard(42),
        name: "image.png".to_owned(),
        size: out.len() as u64,
        content_type: "image/png".to_owned(),
    };
    let told = tell(
        &mut local,
        &mut app,
        add(add_guild::Message::Cropped(named.clone())),
    );
    assert_actions!(
        told,
        [UserAction::AddGuild(AddGuildAction::SetIcon(Some(named)))]
    );
    assert!(local.account.add_guild.icon_picture(&app).is_some());

    // An animated GIF is the store's to take or refuse, as picked.
    let gif = FileRef {
        id: 8,
        content_type: "image/gif".to_owned(),
        name: "spin.gif".to_owned(),
        ..icon_file()
    };
    let told = tell(
        &mut local,
        &mut app,
        add(add_guild::Message::IconPicked(Some(gif.clone()))),
    );
    assert_actions!(
        told,
        [UserAction::AddGuild(AddGuildAction::SetIcon(Some(gif)))]
    );
    assert!(local.account.add_guild.crop.is_none());
}

#[test]
fn guidelines_link_opens_the_browser() {
    let mut app = dailyuse_app();
    let mut local = Local::default();
    let told = tell(
        &mut local,
        &mut app,
        add(add_guild::Message::OpenGuidelines(
            "https://forked.io/guidelines".to_owned(),
        )),
    );
    assert_actions!(
        told,
        [UserAction::OpenUrl(
            url::Url::parse("https://forked.io/guidelines").expect("a URL")
        )]
    );
    // Not a URL: nothing.
    assert!(
        tell(
            &mut local,
            &mut app,
            add(add_guild::Message::OpenGuidelines("guidelines".to_owned())),
        )
        .is_empty()
    );
}

/// "Copied" goes back to "Copy" 3 s after a copy (`InviteModal.tsx`, #604): its clock
/// starts with the next snapshot, as the menus' toast.
#[test]
fn invite_copied_resets_after_three_seconds() {
    let mut app = dailyuse_app();
    let mut local = Local::default();
    invite_open(&mut app, &mut local);
    let copy = |app: &App, local: &Local| match invite::model(app, &local.account.invite)
        .expect("the invite modal")
        .body
    {
        invite::Body::Friends(friends) => friends.copy,
        other => panic!("{other:?}"),
    };
    assert_eq!(copy(&app, &local), invite::COPY);
    assert_eq!(local.account.invite.copied_until(), None);
    let _ = tell(&mut local, &mut app, inv(invite::Message::Copy));
    assert_eq!(copy(&app, &local), invite::COPIED);
    local.account.invite.sync_clock(100);
    assert_eq!(local.account.invite.copied_until(), Some(103));
    local.account.invite.sync_clock(102);
    assert_eq!(copy(&app, &local), invite::COPIED);
    local.account.invite.sync_clock(103);
    assert_eq!(copy(&app, &local), invite::COPY);
    assert_eq!(local.account.invite.copied_until(), None);
}

#[test]
fn invite_settings_lists() {
    let mut app = dailyuse_app();
    let mut local = Local::default();
    invite_open(&mut app, &mut local);

    // "Edit invite link": the settings, from the link's own (7 days, no limit).
    assert!(tell(&mut local, &mut app, inv(invite::Message::EditLink)).is_empty());
    let view = invite::model(&app, &local.account.invite).expect("the invite modal");
    let invite::Body::Settings(form) = &view.body else {
        panic!("the settings view: {view:?}");
    };
    assert_eq!(view.title, "Invite link settings");
    let expire: Vec<&str> = form
        .expire
        .iter()
        .map(|choice| choice.label.as_str())
        .collect();
    assert_eq!(
        expire,
        [
            "Never",
            "30 minutes",
            "1 hour",
            "6 hours",
            "12 hours",
            "1 day",
            "7 days",
            "Custom…"
        ]
    );
    let uses: Vec<&str> = form
        .max_uses
        .iter()
        .map(|choice| choice.label.as_str())
        .collect();
    assert_eq!(
        uses,
        [
            "No limit",
            "1 use",
            "5 uses",
            "10 uses",
            "25 uses",
            "50 uses",
            "100 uses",
            "Custom…"
        ]
    );
    assert_eq!(form.expire_selected, 6);
    assert_eq!(form.max_uses_selected, 0);
    assert_eq!(form.custom_age, None);
    assert_eq!(form.custom_uses, None);
    assert!(!form.temporary);
    let texts = screen_texts(&app, &local);
    for expected in [
        "Invite link settings",
        "Expire after",
        "Max number of uses",
        "Temporary membership",
        "Members are removed when offline unless given a role.",
        "Cancel",
        "Create new link",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "{expected:?} in {texts:?}"
        );
    }

    // "Custom…" shows the input under its list; what is typed is clamped as the original.
    let _ = tell(&mut local, &mut app, inv(invite::Message::Expire(7)));
    let _ = tell(
        &mut local,
        &mut app,
        inv(invite::Message::CustomExpire("999999".to_owned())),
    );
    let view = invite::model(&app, &local.account.invite).expect("the invite modal");
    let invite::Body::Settings(form) = &view.body else {
        panic!("the settings view");
    };
    assert_eq!(form.expire_selected, 7);
    assert_eq!(form.custom_age.as_deref(), Some("604800"));
    let texts = screen_texts(&app, &local);
    assert!(
        texts
            .iter()
            .any(|text| text == "Custom expiration (seconds)"),
        "{texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|text| text == "Any value from 0 to 604800 seconds. 0 means never expires."),
        "{texts:?}"
    );
    let _ = tell(
        &mut local,
        &mut app,
        inv(invite::Message::CustomExpire("12x".to_owned())),
    );
    let _ = tell(&mut local, &mut app, inv(invite::Message::Expire(5)));
    let _ = tell(&mut local, &mut app, inv(invite::Message::MaxUses(7)));
    let _ = tell(
        &mut local,
        &mut app,
        inv(invite::Message::CustomMaxUses("250".to_owned())),
    );
    let _ = tell(&mut local, &mut app, inv(invite::Message::Temporary(true)));
    let view = invite::model(&app, &local.account.invite).expect("the invite modal");
    let invite::Body::Settings(form) = &view.body else {
        panic!("the settings view");
    };
    assert_eq!(
        (form.expire_selected, form.custom_age.as_deref()),
        (5, None)
    );
    assert_eq!(form.custom_uses.as_deref(), Some("100"));

    // "Create new link": the settings chosen, and back to the friends.
    let told = tell(&mut local, &mut app, inv(invite::Message::CreateLink));
    assert_actions!(
        told,
        [UserAction::Invite(InviteAction::Configure(
            InviteSettings {
                max_age: 86_400,
                max_uses: 100,
                temporary: true,
            }
        ))]
    );
    let view = invite::model(&app, &local.account.invite).expect("the invite modal");
    assert!(matches!(view.body, invite::Body::Friends(_)), "{view:?}");

    // Cancel goes back without a new link.
    let _ = tell(&mut local, &mut app, inv(invite::Message::EditLink));
    assert!(tell(&mut local, &mut app, inv(invite::Message::Cancel)).is_empty());
    let view = invite::model(&app, &local.account.invite).expect("the invite modal");
    assert!(matches!(view.body, invite::Body::Friends(_)));
}

#[test]
fn copy_link_emits() {
    let mut app = dailyuse_app();
    let mut local = Local::default();

    // While the invite is being created there is no link to copy.
    user(
        &mut app,
        UserAction::Invite(InviteAction::Create {
            channel_id: GENERAL,
        }),
    );
    assert!(tell(&mut local, &mut app, inv(invite::Message::Copy)).is_empty());
    let _ = tell(&mut local, &mut app, inv(invite::Message::Close));
    assert!(invite::model(&app, &local.account.invite).is_none());

    invite_open(&mut app, &mut local);
    let view = invite::model(&app, &local.account.invite).expect("the invite modal");
    assert_eq!(view.title, "Invite friends to Forked");
    let invite::Body::Friends(friends) = &view.body else {
        panic!("the friends view: {view:?}");
    };
    assert_eq!(
        friends.link.as_deref(),
        Some("https://fluxer.forked.io/invite/Xk3mQ9aB")
    );
    assert_eq!(friends.copy, "Copy");
    assert_eq!(friends.expiry_text, "Your invite link expires in 7 days.");
    let texts = screen_texts(&app, &local);
    for expected in [
        "Invite friends to Forked",
        "Recipients will be taken to",
        "general",
        "Or send an invite link to a friend:",
        "Your invite link expires in 7 days.",
        "Edit invite link",
        "Copy",
        "Invite",
        "Direct message",
        "Group DM",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "{expected:?} in {texts:?}"
        );
    }

    // The copy button: the store puts the link on the clipboard, the button says so.
    let told = tell(&mut local, &mut app, inv(invite::Message::Copy));
    assert_actions!(told, [UserAction::Invite(InviteAction::Copy)]);
    let view = invite::model(&app, &local.account.invite).expect("the invite modal");
    let invite::Body::Friends(friends) = &view.body else {
        panic!("the friends view");
    };
    assert_eq!(friends.copy, "Copied");

    // The search filters the rows; "Invite" sends the link to the friend.
    let all = friends.recipients.len();
    assert!(all >= 2, "{:?}", friends.recipients);
    let _ = tell(
        &mut local,
        &mut app,
        inv(invite::Message::Search("ada".to_owned())),
    );
    let view = invite::model(&app, &local.account.invite).expect("the invite modal");
    let invite::Body::Friends(friends) = &view.body else {
        panic!("the friends view");
    };
    assert!(friends.recipients.len() < all);
    assert!(friends.recipients.iter().all(|row| row.matches("ada")));
    let told = tell(
        &mut local,
        &mut app,
        inv(invite::Message::Send(Snowflake(ADA))),
    );
    assert_actions!(
        told,
        [UserAction::Invite(InviteAction::SendToFriend {
            user_id: Snowflake(ADA)
        })]
    );
    let _ = tell(
        &mut local,
        &mut app,
        inv(invite::Message::Search("zelda".to_owned())),
    );
    let view = invite::model(&app, &local.account.invite).expect("the invite modal");
    let invite::Body::Friends(friends) = &view.body else {
        panic!("the friends view");
    };
    assert!(friends.recipients.is_empty());
    assert_eq!(friends.empty.as_deref(), Some("No friends match that."));

    // The X closes it, and a new opening starts afresh.
    let told = tell(&mut local, &mut app, inv(invite::Message::Close));
    assert_actions!(told, [UserAction::Invite(InviteAction::Close)]);
    assert!(invite::model(&app, &local.account.invite).is_none());
    invite_open(&mut app, &mut local);
    let view = invite::model(&app, &local.account.invite).expect("the invite modal");
    let invite::Body::Friends(friends) = &view.body else {
        panic!("the friends view");
    };
    assert_eq!(friends.copy, "Copy");
    assert_eq!(local.account.invite.query, "");
}

#[test]
fn leave_community_uses_shared_modal() {
    let mut app = dailyuse_app();
    let mut local = Local::default();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));

    // "Leave community" of the guild menu asks with the shared leave confirm.
    let _ = main::update(
        &mut local,
        Message::Menus(menus::Message::Open {
            target: Target::Guild(GUILD),
            position: Point::new(40.0, 92.0),
        }),
        &app,
    );
    let row = menus::model(&app, Target::Guild(GUILD))
        .flatten()
        .iter()
        .position(|row| {
            matches!(row, flaxative_core::menus::MenuRow::Item(item) if item.label == "Leave community")
        })
        .expect("a \"Leave community\" row");
    let told = tell(
        &mut local,
        &mut app,
        Message::Menus(menus::Message::Pick(row)),
    );
    assert_actions!(
        told,
        [UserAction::LeaveGuild {
            guild_id: GUILD,
            confirmed: false
        }]
    );
    let model = leave::model(&app, &local.account.leave).expect("the leave confirm");
    assert_eq!(model.title, "Leave community");
    assert_eq!(model.confirm, "Leave community");
    assert!(
        model.switch.is_none(),
        "no \"Delete my messages\", no \"Leave silently\""
    );
    let texts = screen_texts(&app, &local);
    assert!(texts.iter().any(|text| text == &model.body), "{texts:?}");
    let told = tell(
        &mut local,
        &mut app,
        Message::Leave(leave::Message::Confirm),
    );
    assert_actions!(
        told,
        [UserAction::LeaveGuild {
            guild_id: GUILD,
            confirmed: true
        }]
    );
}

/// `.createGuildButtonIcon`: the dashed ring stays fully round, hovered or not (only its
/// border colour turns `--text-primary`), and `.contextMenuHover` keeps the hover look while
/// the add button's menu is open.
#[test]
fn add_button_ring_round_and_lit_with_menu() {
    let ring = add_guild::ring_svg(44.0);
    assert!(
        ring.contains("width=\"42\" height=\"42\" rx=\"21\""),
        "{ring}"
    );
    assert!(!add_guild::ring_lit(false, false));
    assert!(add_guild::ring_lit(true, false));
    assert!(add_guild::ring_lit(false, true));
}
