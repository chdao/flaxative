//! Invite cards under messages and the accept modal (Daily use 34a; spec §3.6), against the
//! devserver's `dailyuse` scenario: `forked` (Forked, which the user is in), `lounge` (a
//! guild the user is not in), `w33kend` (the group DM "Weekend plans", which the user is in)
//! and `oldparty` (unknown).

mod common;
mod headless;

use common::dailyuse::{self, LOUNGE, LOUNGE_WELCOME, WEEKEND, dailyuse_app, history_with};
use flaxative_core::invites::{self, AcceptBody, InviteCard, InviteError};
use flaxative_core::{ApiRequest, App, CoreError, CoreEvent, Effect, InviteAction, UserAction};
use flaxative_ui::screens::main::modals::invite_accept;
use flaxative_ui::widgets::message_content::invite::{self, Message};
use fluxer_proto::Snowflake;
use headless::Harness;
use iced::{Point, mouse};

const FORKED: Snowflake = common::GUILD;

/// #general with the scenario's three invite links, every code answered, and a message
/// linking to `lounge`.
fn app() -> App {
    let mut history = history_with("/invite/");
    let mut lounge = history[0].clone();
    lounge.id = Snowflake(1_554_264_092_858_908_999);
    lounge.content = "Come over: https://fluxer.forked.io/invite/lounge".to_owned();
    history.push(lounge);
    let mut app = dailyuse_app(history);
    for action in invite::unresolved(&app) {
        let effects = app.apply(CoreEvent::User(action));
        dailyuse::answer_fetches(&mut app, &effects);
    }
    app
}

/// `UserAction` has no `PartialEq` (it can carry a password): compared by its `Debug`.
fn debug(actions: &[UserAction]) -> String {
    format!("{actions:?}")
}

/// The cards of the message linking to `code`.
fn cards_of(app: &App, code: &str) -> Vec<invites::InviteCardModel> {
    let channel = &app.messages.by_channel[&common::GENERAL];
    let record = channel
        .items
        .values()
        .find(|record| record.message.content.contains(&format!("/invite/{code}")))
        .expect("a message with the link");
    invites::cards(app, common::GENERAL, record.message.id)
}

/// What a click on the card's button publishes (the button is the last 36 px of the card,
/// inside its 13.6 px padding).
fn click_button(harness: &mut Harness, model: &invites::InviteCardModel) -> Vec<Message> {
    let mut frame = harness.frame(invite::card(model, invite::Pictures::default()));
    let bounds = frame.node().bounds();
    let at = Point::new(
        bounds.x + bounds.width / 2.0,
        bounds.y + bounds.height - 13.6 - 18.0,
    );
    harness.click(&mut frame, at, mouse::Button::Left)
}

#[test]
fn card_button_states() {
    let app = app();
    let mut harness = Harness::new();
    // Every code was asked for once; nothing is left to ask.
    assert!(invite::unresolved(&app).is_empty());

    // label, enabled, the texts the card shows
    let cases: [(&str, &str, bool, &[&str]); 4] = [
        (
            "forked",
            "Go to community",
            true,
            &["Forked", "2 online", "6 members"],
        ),
        (
            "lounge",
            "Join community",
            true,
            &["Lounge", "4 online", "12 members"],
        ),
        (
            "w33kend",
            "Already joined",
            false,
            &["Weekend plans", "3 members"],
        ),
        (
            "oldparty",
            "Invite unavailable",
            false,
            &["Unknown invite", "Try asking for a new invite."],
        ),
    ];
    for (code, label, enabled, shown) in cases {
        let cards = cards_of(&app, code);
        assert_eq!(cards.len(), 1, "{code}");
        let mut frame = harness.frame(invite::card(&cards[0], invite::Pictures::default()));
        let texts = harness.texts(&mut frame);
        assert!(texts.iter().any(|text| text == label), "{code}: {texts:?}");
        for text in shown {
            assert!(texts.iter().any(|shown| shown == text), "{code}: {texts:?}");
        }
        let hits = click_button(&mut harness, &cards[0]);
        if enabled {
            assert_eq!(hits, [Message::Accept(code.to_owned())], "{code}");
        } else {
            assert!(hits.is_empty(), "{code}: {hits:?}");
        }
    }

    // Not answered yet: the skeleton, no text and no button.
    let loading = invites::InviteCardModel {
        code: "pending".to_owned(),
        card: InviteCard::Loading,
    };
    let mut frame = harness.frame(invite::card(&loading, invite::Pictures::default()));
    assert!(harness.texts(&mut frame).is_empty());
    assert!(click_button(&mut harness, &loading).is_empty());

    // Paused invites: "Invites disabled", disabled, with the notice.
    let mut paused = app.clone();
    let mut answer = dailyuse::invite("lounge").expect("lounge");
    if let Some(guild) = answer.guild.as_mut() {
        guild.features.push("INVITES_DISABLED".to_owned());
    }
    paused.apply(CoreEvent::Api(flaxative_core::ApiResult::Invite {
        code: "lounge".to_owned(),
        invite: Box::new(answer),
    }));
    let cards = cards_of(&paused, "lounge");
    let mut frame = harness.frame(invite::card(&cards[0], invite::Pictures::default()));
    let texts = harness.texts(&mut frame);
    assert!(
        texts.iter().any(|text| text == "Invites disabled"),
        "{texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|text| text == "Invites are paused for this community."),
        "{texts:?}"
    );
    assert!(click_button(&mut harness, &cards[0]).is_empty());
}

#[test]
fn card_button_joins_link_opens_modal() {
    let mut app = app();

    // The card's button joins at once: the accept request, no modal.
    let actions = invite::update(&app, Message::Accept("lounge".to_owned()));
    assert_eq!(
        debug(&actions),
        debug(&[UserAction::Invite(InviteAction::Accept(
            "lounge".to_owned()
        ))])
    );
    let mut accepted = Vec::new();
    for action in actions {
        accepted.extend(app.apply(CoreEvent::User(action)));
    }
    assert!(
        accepted.iter().any(|effect| matches!(
            effect,
            Effect::Api { req: ApiRequest::AcceptInvite { code }, .. } if code == "lounge"
        )),
        "{accepted:?}"
    );
    assert!(invite_accept::model(&app).is_none());

    // The title opens what the user is in, and nothing else.
    assert_eq!(
        debug(&invite::update(&app, Message::OpenGroup(WEEKEND))),
        debug(&[
            UserAction::SelectGuild(None),
            UserAction::SelectChannel(WEEKEND)
        ])
    );
    assert_eq!(
        debug(&invite::update(
            &app,
            Message::OpenGuild {
                guild_id: FORKED,
                channel_id: common::GENERAL
            },
        )),
        debug(&[
            UserAction::SelectGuild(Some(FORKED)),
            UserAction::SelectChannel(common::GENERAL)
        ])
    );
    assert!(
        invite::update(
            &app,
            Message::OpenGuild {
                guild_id: LOUNGE,
                channel_id: LOUNGE_WELCOME
            },
        )
        .is_empty()
    );

    // A click on the link text (`UserAction::OpenExternal`): the accept modal, not the
    // external-link warning.
    app.apply(CoreEvent::User(UserAction::OpenExternal {
        url: "https://fluxer.forked.io/invite/forked".to_owned(),
    }));
    assert_eq!(app.chat.link_warning, None);
    let model = invite_accept::model(&app).expect("the accept modal");
    assert_eq!(model.modal.expect("open").code, "forked");

    // Its X closes it.
    for action in invite_accept::update(invite_accept::Message::Close) {
        app.apply(CoreEvent::User(action));
    }
    assert!(invite_accept::model(&app).is_none());
}

/// The texts of the accept modal open on `code`.
fn modal_texts(harness: &mut Harness, app: &mut App, code: &str) -> Vec<String> {
    app.apply(CoreEvent::User(UserAction::Invite(
        InviteAction::OpenModal(code.to_owned()),
    )));
    let model = invite_accept::model(app).expect("the modal");
    let modal = model.modal.expect("open");
    let mut frame = harness.frame(invite_accept::view(&modal, invite::Pictures::default()));
    let texts = harness.texts(&mut frame);
    app.apply(CoreEvent::User(UserAction::Invite(InviteAction::Close)));
    texts
}

#[test]
fn accept_modal_header_variants() {
    let mut app = app();
    let mut harness = Harness::new();

    let cases: [(&str, &[&str]); 4] = [
        (
            "forked",
            &[
                "You've been invited to join",
                "Forked",
                "2 online",
                "6 members",
                "Go to community",
            ],
        ),
        (
            "lounge",
            &[
                "You've been invited to join",
                "Lounge",
                "4 online",
                "12 members",
                "Join community",
            ],
        ),
        (
            "w33kend",
            &[
                "You've been invited to join a group DM by",
                "Ada L.",
                "3 members",
                "Join group DM",
            ],
        ),
        (
            "oldparty",
            &[
                "Invite not found",
                "This invite may have expired or been deleted.",
            ],
        ),
    ];
    for (code, expected) in cases {
        let texts = modal_texts(&mut harness, &mut app, code);
        for text in expected {
            assert!(texts.iter().any(|shown| shown == text), "{code}: {texts:?}");
        }
    }

    // The modal's button accepts; the X is disabled while the accept is out.
    app.apply(CoreEvent::User(UserAction::Invite(
        InviteAction::OpenModal("lounge".to_owned()),
    )));
    let modal = invite_accept::model(&app)
        .and_then(|model| model.modal)
        .expect("open");
    assert!(matches!(modal.body, AcceptBody::Guild { .. }));
    let mut frame = harness.frame(invite_accept::view(&modal, invite::Pictures::default()));
    let bounds = frame.node().bounds();
    let close_at = Point::new(
        bounds.x + bounds.width - 12.0 - 20.0,
        bounds.y + 12.0 + 20.0,
    );
    assert_eq!(
        harness.click(&mut frame, close_at, mouse::Button::Left),
        [invite_accept::Message::Close]
    );
    let effects = app.apply(CoreEvent::User(UserAction::Invite(InviteAction::Accept(
        "lounge".to_owned(),
    ))));
    let modal = invite_accept::model(&app)
        .and_then(|model| model.modal)
        .expect("still open");
    assert!(modal.accepting);
    let mut frame = harness.frame(invite_accept::view(&modal, invite::Pictures::default()));
    assert!(
        harness
            .click(&mut frame, close_at, mouse::Button::Left)
            .is_empty()
    );

    // The server refuses an adults-only community: the error modal says so, over the
    // accept modal, and closes first.
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::AcceptInvite { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the accept request");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 403,
            code: Some(invites::GUILD_VISIT_AGE_RESTRICTED.to_owned()),
            message: String::new(),
        },
    });
    let model = invite_accept::model(&app).expect("the modals");
    let error = model.error.expect("the error modal");
    assert_eq!(error.kind, InviteError::AdultsOnly);
    assert_eq!(error.message, "This community is for adults only.");
    for action in invite_accept::update(invite_accept::Message::Close) {
        app.apply(CoreEvent::User(action));
    }
    let model = invite_accept::model(&app).expect("the accept modal stays");
    assert!(model.error.is_none());
    assert!(model.modal.is_some());
}

/// #632: the cards ask for their pictures (the guilds' icons, the group's inviter's avatar)
/// and draw the guild's icon once it is loaded instead of its acronym.
#[test]
fn cards_draw_their_pictures() {
    use flaxative_ui::images::LoadedImage;

    let app = app();
    let wanted = invite::wanted(&app);
    assert!(
        wanted.iter().any(|url| url.path().contains("/icons/")),
        "a guild icon: {wanted:?}"
    );
    let cards = cards_of(&app, "forked");
    let InviteCard::Guild(guild) = &cards[0].card else {
        panic!("a guild card");
    };
    let endpoints = app.session.endpoints.as_ref().expect("endpoints");
    let icon = flaxative_core::guild_icon(endpoints, guild.guild_id, guild.icon.as_deref())
        .expect("the guild has an icon");
    assert!(wanted.contains(&icon.still));

    let mut harness = Harness::new();
    let mut frame = harness.frame(invite::card(&cards[0], invite::Pictures::default()));
    assert!(
        harness.texts(&mut frame).iter().any(|text| text == "F"),
        "the acronym before the icon loads"
    );
    let mut local = flaxative_ui::Local::default();
    local.media.images.insert(
        icon.still.clone(),
        LoadedImage::Still(image::RgbaImage::new(4, 4)),
    );
    let pictures = invite::Pictures::of(&app, Some(&local.media));
    let mut frame = harness.frame(invite::card(&cards[0], pictures));
    assert!(
        !harness.texts(&mut frame).iter().any(|text| text == "F"),
        "the icon instead of the acronym"
    );
}

/// #632: a right press on an invite card opens its message's menu with the card's "Copy
/// community ID" and "Copy channel ID" after it (`InviteEmbedContextMenu.tsx`); each copies
/// its id with the "Copied to clipboard" toast. A group card copies its channel only.
#[test]
fn card_menu_copies_the_ids() {
    use flaxative_ui::screens::main::message_actions::menu::{
        COPY_CHANNEL_ID, COPY_COMMUNITY_ID, InviteIds,
    };
    use flaxative_ui::screens::main::{self, message_actions, messages};

    let app = app();
    let forked = cards_of(&app, "forked");
    assert_eq!(
        invite::menu_ids(&forked[0].card),
        InviteIds {
            guild: Some(FORKED),
            channel: Some(common::GENERAL),
        }
    );
    let weekend = cards_of(&app, "w33kend");
    assert_eq!(
        invite::menu_ids(&weekend[0].card),
        InviteIds {
            guild: None,
            channel: Some(WEEKEND),
        }
    );
    assert!(invite::menu_ids(&InviteCard::Unknown).is_empty());

    let mut local = flaxative_ui::Local::default();
    // Tall enough for every message of #general to show.
    let mut harness = Harness::sized(iced::Size::new(1280.0, 2400.0));
    let model = main::model(&app);
    let published = {
        let mut frame = harness.frame(main::view(
            &model,
            &main::RailModel::solo(&app),
            &local,
            &app,
        ));
        let at = harness
            .placed(&mut frame)
            .into_iter()
            .find(|(text, _)| text == "Go to community")
            .map(|(_, bounds)| bounds.center())
            .expect("Forked's card");
        let _ = harness.event(
            &mut frame,
            at,
            &iced::Event::Mouse(mouse::Event::CursorMoved { position: at }),
        );
        harness.click(&mut frame, at, mouse::Button::Right)
    };
    assert!(
        published.iter().any(|message| matches!(
            message,
            main::Message::Messages(messages::Message::Actions(
                message_actions::Message::OpenInviteMenu { .. }
            ))
        )),
        "{published:?}"
    );
    for message in published {
        let _ = main::update(&mut local, message, &app);
    }
    let menu = local
        .account
        .messages
        .actions
        .menu
        .clone()
        .expect("the menu");
    assert_eq!(
        menu.invite,
        Some(InviteIds {
            guild: Some(FORKED),
            channel: Some(common::GENERAL),
        })
    );
    // The message's rows, then the card's two, in that order.
    let texts = {
        let mut frame = harness.frame(main::view(
            &model,
            &main::RailModel::solo(&app),
            &local,
            &app,
        ));
        harness.texts(&mut frame)
    };
    let community = texts.iter().position(|text| text == COPY_COMMUNITY_ID);
    let channel = texts.iter().position(|text| text == COPY_CHANNEL_ID);
    let message_id = texts.iter().position(|text| text == "Copy message ID");
    assert!(
        message_id < community && community < channel && message_id.is_some(),
        "{texts:?}"
    );

    let actions = main::update(
        &mut local,
        main::Message::Messages(messages::Message::Actions(
            message_actions::Message::CopyId(flaxative_core::IdKind::Guild, FORKED),
        )),
        &app,
    );
    assert_eq!(
        debug(&actions),
        debug(&[UserAction::CopyId(flaxative_core::IdKind::Guild, FORKED)])
    );
    assert!(
        local.account.messages.actions.menu.is_none(),
        "the row closes it"
    );
    assert_eq!(
        local.account.menus.toast(local.account.messages.now_unix),
        Some(main::menus::guild::COPIED_TO_CLIPBOARD)
    );
}

/// #632: a guild card with an embed splash has it across its top, at its aspect ratio
/// clamped to the wide asset range (16:9 to 32:9) on the card's full width, 3.75 rem high
/// without a size; the picture is asked for.
#[test]
fn card_draws_the_embed_splash() {
    assert!((invite::splash_height(None) - invite::SPLASH_MIN_HEIGHT).abs() < 0.01);
    assert!((invite::splash_height(Some((1920, 1080))) - 202.5).abs() < 0.01);
    // 6:1 is clamped to 32:9, 1:1 to 16:9.
    assert!((invite::splash_height(Some((3000, 500))) - 101.25).abs() < 0.01);
    assert!((invite::splash_height(Some((500, 500))) - 202.5).abs() < 0.01);

    let app = app();
    let plain = cards_of(&app, "forked").remove(0);
    let mut splashed = plain.clone();
    let InviteCard::Guild(guild) = &mut splashed.card else {
        panic!("a guild card");
    };
    guild.embed_splash = Some("0a1b2c3d4e5f6a7b".to_owned());
    guild.embed_splash_size = Some((1920, 1080));
    let mut harness = Harness::new();
    let height = |harness: &mut Harness, model: &invites::InviteCardModel| {
        let frame = harness.frame(invite::card(model, invite::Pictures::default()));
        frame.node().bounds().height
    };
    let added = height(&mut harness, &splashed) - height(&mut harness, &plain);
    assert!((added - 202.5).abs() < 0.5, "{added}");

    // The devserver answers with the guild's embed splash: its URL is wanted.
    let mut invite: fluxer_proto::models::InviteResponse = serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/rest/invite_guild.json"
        ))
        .expect("the fixture"),
    )
    .expect("an invite");
    let guild = invite.guild.as_mut().expect("a guild");
    guild.embed_splash = Some("0a1b2c3d4e5f6a7b".to_owned());
    let endpoints = app.session.endpoints.as_ref().expect("endpoints");
    let url =
        flaxative_core::guild_embed_splash(endpoints, guild.id, guild.embed_splash.as_deref())
            .expect("a URL")
            .still;
    assert!(url.path().contains("/embed-splashes/"), "{url}");
    assert!(
        url.query().unwrap_or_default().contains("size=1024"),
        "{url}"
    );
}

/// #632: behind the accept modal, a community's splash (cover, from its bottom centre),
/// else the original's pattern; the splash is asked for while the modal is open.
#[test]
fn accept_modal_backdrop() {
    let mut app = app();
    for (code, splash) in [("lounge", true), ("forked", false)] {
        let effects = app.apply(CoreEvent::User(UserAction::Invite(
            InviteAction::OpenModal(code.to_owned()),
        )));
        dailyuse::answer_fetches(&mut app, &effects);
        let modal = invites::invite_accept_modal(&app).modal.expect("the modal");
        let backdrop = invite_accept::backdrop(&modal, app.session.endpoints.as_ref());
        match backdrop {
            invite_accept::Backdrop::Splash(url) => {
                assert!(splash, "{code}");
                assert!(url.path().contains("/splashes/"), "{url}");
                assert!(invite::wanted(&app).contains(&url), "{code}: asked for");
            }
            invite_accept::Backdrop::Pattern => assert!(!splash, "{code}"),
        }
        let _ = app.apply(CoreEvent::User(UserAction::Invite(InviteAction::Close)));
    }

    // The crop of a picture taller than the box keeps its bottom.
    let handle = iced::widget::image::Handle::from_rgba(100, 100, vec![0; 100 * 100 * 4]);
    let region = invite_accept::bottom_centre_crop(&handle, 2.0).expect("a crop");
    assert_eq!(
        (region.x, region.y, region.width, region.height),
        (0, 50, 100, 50)
    );
    let region = invite_accept::bottom_centre_crop(&handle, 0.5).expect("a crop");
    assert_eq!(
        (region.x, region.y, region.width, region.height),
        (25, 0, 50, 100)
    );
}
