//! The voice follow-ups of Daily use 36 (spec §3.8): the user-limit badge of a voice
//! channel in the sidebar (`VoiceChannelUserCount.tsx`), the refusal modals of a join
//! (`VoiceChannelFullModal.tsx` and the generic error modals of `MediaEngineFacade.ts`) and
//! the moderation failure modals (`VoiceMemberModerationFailedModal.tsx`). The store is the
//! devserver `dailyuse` scenario, where "Small room" admits 2 and grace and linus are in it.

use flaxative_core::voice::{MemberModerationFailure, MemberVoiceChange, ModerationFailureModal};
use flaxative_core::{App, CoreEvent, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::media::Hovered;
use flaxative_ui::screens::main::modals::upload_errors::ErrorModal;
use flaxative_ui::screens::main::modals::voice_refusal;
use flaxative_ui::screens::main::voice_participants::{self, UserCount};
use flaxative_ui::screens::main::{self, Message, participant_menu};
use fluxer_proto::Snowflake;
use fluxer_proto::gateway::{GatewayError, GatewayErrorCode};
use iced::{Event, mouse};

mod common;
mod headless;
use common::{GUILD, dailyuse_app, user};
use headless::Harness;

/// "Small room" of the `dailyuse` scenario: `user_limit` 2, grace and linus in it.
const SMALL_ROOM: Snowflake = Snowflake(1_554_245_923_565_993_997);
/// "Hangout" of the `dailyuse` scenario: `user_limit` 0, nobody in it.
const HANGOUT: Snowflake = Snowflake(1_554_245_923_565_993_994);

const FULL_TITLE: &str = "Voice channel full";
const FULL_BODY: &str =
    "This voice channel has reached its user limit. Try again later or join a different channel.";

/// The `dailyuse` scenario with "Forked" selected, so the sidebar lists its channels.
fn forked() -> App {
    let mut app = dailyuse_app();
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    app
}

fn texts(harness: &mut Harness, app: &App, local: &Local) -> Vec<String> {
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    harness.texts(&mut frame)
}

#[test]
fn badge_two_digit_cells() {
    // `minimumIntegerDigits: 2`: the count cell 1.75 rem, the limit cell 1.25 rem with the
    // .3125 rem notch.
    let cells = UserCount {
        current: 3,
        limit: 10,
    }
    .cells();
    assert_eq!(cells[0].label, "03");
    assert_eq!(cells[1].label, "10");
    assert!((cells[0].width - 28.0).abs() < f32::EPSILON);
    assert!((cells[1].width - 20.0).abs() < f32::EPSILON);
    assert!(!cells[0].notch);
    assert!(cells[1].notch);
    assert!((voice_participants::COUNT_NOTCH_WIDTH - 5.0).abs() < f32::EPSILON);
    assert!((voice_participants::COUNT_HEIGHT - 16.0).abs() < f32::EPSILON);

    // The limit is the store's (`voice::user_limit`); 0 is none.
    let app = forked();
    let local = Local::default();
    let small = voice_participants::channel(&app, SMALL_ROOM, &local.sidebar.voice);
    assert_eq!(
        small.user_count,
        Some(UserCount {
            current: 2,
            limit: 2
        })
    );
    let hangout = voice_participants::channel(&app, HANGOUT, &local.sidebar.voice);
    assert_eq!(hangout.user_count, None);
}

#[test]
fn badge_hidden_on_hover() {
    let app = forked();
    let mut local = Local::default();
    let model = voice_participants::channel(&app, SMALL_ROOM, &local.sidebar.voice);
    assert_eq!(
        voice_participants::shown_user_count(&model, false),
        model.user_count
    );
    assert_eq!(voice_participants::shown_user_count(&model, true), None);

    // On screen: the two "02" cells, gone while the row is hovered.
    let mut harness = Harness::new();
    let count = |texts: &[String]| texts.iter().filter(|text| *text == "02").count();
    let shown = count(&texts(&mut harness, &app, &local));
    local.media.hover(Hovered::VoiceChannel(SMALL_ROOM));
    let hovered = count(&texts(&mut harness, &app, &local));
    assert_eq!(shown - hovered, 2, "shown {shown}, hovered {hovered}");

    // The pointer over the row is what hovers it.
    local.media.unhover(Hovered::VoiceChannel(SMALL_ROOM));
    let model = main::model(&app);
    let mut frame = harness.frame(main::view(
        &model,
        &main::RailModel::solo(&app),
        &local,
        &app,
    ));
    let (_, bounds) = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == "Small room")
        .expect("the Small room row");
    let at = bounds.center();
    let published = harness.event(
        &mut frame,
        at,
        &Event::Mouse(mouse::Event::CursorMoved { position: at }),
    );
    assert!(
        published.contains(&Message::Hover(Hovered::VoiceChannel(SMALL_ROOM))),
        "{published:?}"
    );
}

/// The badge also gives way while the row's context menu is open and while its chat is open
/// (`hoverAffordancesActive`: `contextMenuOpen`, `shouldShowSelectedState`; #634).
#[test]
fn badge_hidden_while_menu_open_or_selected() {
    assert!(!voice_participants::hover_affordances(false, false, false));
    assert!(voice_participants::hover_affordances(true, false, false));
    assert!(voice_participants::hover_affordances(false, true, false));
    assert!(voice_participants::hover_affordances(false, false, true));

    let mut app = forked();
    let mut local = Local::default();
    let mut harness = Harness::new();
    let count = |texts: &[String]| texts.iter().filter(|text| *text == "02").count();
    let shown = count(&texts(&mut harness, &app, &local));
    // The channel menu of "Small room".
    main::update(
        &mut local,
        Message::Menus(main::menus::Message::Open {
            target: main::menus::Target::Channel(SMALL_ROOM),
            position: iced::Point::new(100.0, 100.0),
        }),
        &app,
    );
    let with_menu = count(&texts(&mut harness, &app, &local));
    assert_eq!(shown - with_menu, 2, "shown {shown}, with menu {with_menu}");
    // Another channel's menu leaves it.
    main::update(
        &mut local,
        Message::Menus(main::menus::Message::Open {
            target: main::menus::Target::Channel(HANGOUT),
            position: iced::Point::new(100.0, 100.0),
        }),
        &app,
    );
    assert_eq!(count(&texts(&mut harness, &app, &local)), shown);
    main::update(
        &mut local,
        Message::Menus(main::menus::Message::Close),
        &app,
    );
    // Its chat open.
    user(&mut app, UserAction::SelectChannel(SMALL_ROOM));
    assert_eq!(app.ui.selected_channel, Some(SMALL_ROOM));
    let selected = count(&texts(&mut harness, &app, &local));
    assert_eq!(shown - selected, 2, "shown {shown}, selected {selected}");
}

#[test]
fn refusal_modal_strings() {
    // A join of a full channel is refused before any request, with "Voice channel full".
    let mut app = forked();
    assert_eq!(voice_refusal::model(&app), None);
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: SMALL_ROOM,
        },
    );
    assert_eq!(
        voice_refusal::model(&app),
        Some(ErrorModal {
            title: FULL_TITLE.to_owned(),
            description: FULL_BODY.to_owned(),
        })
    );
    let mut harness = Harness::new();
    let shown = texts(&mut harness, &app, &Local::default());
    assert!(shown.iter().any(|text| text == FULL_TITLE), "{shown:?}");
    assert!(shown.iter().any(|text| text == FULL_BODY), "{shown:?}");
    // The X, a click beside it and Escape dismiss it through the store.
    assert!(matches!(
        voice_refusal::update(voice_refusal::Message::Close).as_slice(),
        [UserAction::DismissVoiceError]
    ));
    user(&mut app, UserAction::DismissVoiceError);
    assert_eq!(voice_refusal::model(&app), None);

    // The gateway's refusals of a join (op 12), as the original words them.
    let table: [(GatewayErrorCode, Option<(&str, &str)>); 6] = [
        (
            GatewayErrorCode::VoiceChannelFull,
            Some((FULL_TITLE, FULL_BODY)),
        ),
        (
            GatewayErrorCode::VoiceMemberTimedOut,
            Some((
                "Something went wrong",
                "You can't join while you're timed out.",
            )),
        ),
        (
            GatewayErrorCode::VoiceConnectionLimitReached,
            Some((
                "Something went wrong",
                "You've reached this voice channel's connection limit.",
            )),
        ),
        (
            GatewayErrorCode::VoiceChannelNotFound,
            Some((
                "Something went wrong",
                "This voice channel is no longer available.",
            )),
        ),
        (
            GatewayErrorCode::VoiceGuildNotFound,
            Some((
                "Something went wrong",
                "This voice channel is no longer available.",
            )),
        ),
        // Aborted without a word.
        (GatewayErrorCode::VoicePermissionDenied, None),
    ];
    for (code, expected) in table {
        let mut app = forked();
        user(
            &mut app,
            UserAction::JoinVoice {
                guild_id: Some(GUILD),
                channel_id: HANGOUT,
            },
        );
        app.apply(CoreEvent::GatewayError(GatewayError {
            code: code.clone(),
            message: String::new(),
        }));
        let expected = expected.map(|(title, description)| ErrorModal {
            title: title.to_owned(),
            description: description.to_owned(),
        });
        assert_eq!(voice_refusal::model(&app), expected, "{code:?}");
    }

    // The moderation failures (`VoiceMemberModerationFailedModal.tsx:13-62`).
    let change = MemberVoiceChange::Mute(true);
    let moderation = [
        (
            MemberModerationFailure::MissingPermissions,
            "You can't do that",
            "You don't have permission to do this to this member.",
        ),
        (
            MemberModerationFailure::UserNotInVoice,
            "They left the call",
            "This member isn't connected to voice anymore.",
        ),
        (
            MemberModerationFailure::UnknownMember,
            "Member not found",
            "This member is no longer in the community. Refresh and try again.",
        ),
        (
            MemberModerationFailure::Other,
            "Community mute",
            "Something went wrong. Please try again in a moment.",
        ),
    ];
    for (kind, title, body) in moderation {
        let (core_title, core_body) = kind.strings(&change);
        let modal = ModerationFailureModal {
            kind,
            title: core_title,
            body: core_body,
        };
        assert_eq!(
            participant_menu::failure_alert(&modal),
            ErrorModal {
                title: title.to_owned(),
                description: body.to_owned(),
            },
            "{kind:?}"
        );
    }
    assert_eq!(participant_menu::failure_model(&forked()), None);
    let mut menu = None;
    assert!(matches!(
        participant_menu::update(&mut menu, participant_menu::Message::DismissFailure, &app)
            .as_slice(),
        [UserAction::DismissModerationFailure]
    ));
}
