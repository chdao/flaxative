//! An instance without the soundboard (#1407): no soundboard anywhere in the UI. The bug
//! this fixes: an administrator (here charlie, the owner of "Forked", who holds every
//! permission bit) got a soundboard button in the voice panel and the control bar on a
//! server that has no soundboard. The store is driven through `App::apply` with the
//! fixtures; the widgets run through iced's widget protocol with the software renderer.

use flaxative_core::admin::perm_spec;
use flaxative_core::shell::ports::ShortcutAction;
use flaxative_core::voice::VoiceEvent;
use flaxative_core::{App, CoreError, CoreEvent, Effect, SoundboardSupport, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::call::{self, control_bar};
use flaxative_ui::screens::main::{self, Message, participant_menu, voice_panel};
use flaxative_ui::screens::settings::{search, voice_video};
use fluxer_proto::GatewayEvent;
use fluxer_proto::permissions::Permissions;
use iced::mouse;
use iced::widget::container;
use serde_json::Value;

mod common;
mod headless;
use common::{CHARLIE, GENERAL, GUILD, HANGOUT, app_with_history, user, voice_state, voice_update};
use headless::Harness;

/// The connection id of `fixtures/gateway/voice_server_update.json`.
const MINE: &str = "amber-kestrel";
const ADA: u64 = 1_554_240_000_000_000_002;
const ADAS: &str = "brisk-marten";

/// Logged in as charlie, in #Hangout, the room up. `supported`: the fixtures' instance,
/// which advertises the soundboard; otherwise an instance whose discovery document does not
/// say and whose probe answered 404, as an upstream server does.
fn connected(supported: bool) -> App {
    let mut app = if supported {
        app_with_history(Vec::new())
    } else {
        upstream_app()
    };
    user(
        &mut app,
        UserAction::JoinVoice {
            guild_id: Some(GUILD),
            channel_id: HANGOUT,
        },
    );
    let frame: Value = serde_json::from_str(include_str!(
        "../../../fixtures/gateway/voice_server_update.json"
    ))
    .expect("fixture frame");
    let event = GatewayEvent::from_dispatch("VOICE_SERVER_UPDATE", frame["d"].clone())
        .expect("a voice server update");
    app.apply(CoreEvent::Gateway(event));
    app.apply(CoreEvent::Voice(VoiceEvent::Connected));
    voice_update(&mut app, voice_state(CHARLIE, MINE));
    assert_eq!(
        app.session.soundboard,
        if supported {
            SoundboardSupport::Supported
        } else {
            SoundboardSupport::Unsupported
        }
    );
    app
}

/// Logged in as charlie on an instance without the soundboard: the discovery document has
/// no `features.soundboard`, so `READY` probes, and the probe answers 404. "Forked" and
/// #general selected, as [`app_with_history`].
fn upstream_app() -> App {
    let mut app = App::new(flaxative_core::CoreConfig::new(
        url::Url::parse("https://fluxer.example/").expect("instance URL"),
    ));
    let mut discovery: Value =
        serde_json::from_str(include_str!("../../../fixtures/rest/well_known.json"))
            .expect("well_known fixture");
    discovery["features"]
        .as_object_mut()
        .expect("features")
        .remove("soundboard");
    user(
        &mut app,
        UserAction::SubmitLogin {
            login: "demo".to_owned(),
            password: secrecy::SecretString::from("demo"),
        },
    );
    app.apply(CoreEvent::Api(flaxative_core::ApiResult::Discover(
        serde_json::from_value(discovery).expect("well_known"),
    )));
    app.apply(CoreEvent::Api(flaxative_core::ApiResult::Login(
        serde_json::from_str(include_str!("../../../fixtures/rest/login_ok.json"))
            .expect("login_ok fixture"),
    )));
    let ready: Value = serde_json::from_str(include_str!("../../../fixtures/gateway/ready.json"))
        .expect("ready fixture");
    let effects = app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("READY", ready["d"].clone()).expect("READY"),
    ));
    let probe = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: flaxative_core::ApiRequest::ProbeSoundboard { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("the probe");
    app.apply(CoreEvent::EffectFailed {
        id: probe,
        error: CoreError::Http {
            status: 404,
            code: Some("NOT_FOUND".to_owned()),
            message: "Not Found".to_owned(),
        },
    });
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    app
}

/// Every message a click on the bottom of the sidebar (the user area and the voice panel)
/// publishes.
fn panel_clicks(app: &App) -> Vec<Message> {
    let mut harness = Harness::new();
    let local = Local::default();
    let model = main::model(app);
    harness
        .click_each(
            || main::view(&model, &main::RailModel::solo(app), &local, app),
            headless::grid((76u16..392).step_by(4), (360u16..600).step_by(4)),
            mouse::Button::Left,
        )
        .into_iter()
        .flat_map(|(_, published)| published)
        .collect()
}

/// Every message a click on the call's control bar publishes.
fn bar_clicks(bar: &control_bar::ControlBarModel) -> Vec<call::Message> {
    let mut harness = Harness::new();
    harness
        .click_each(
            || container(control_bar::view(bar)).center(iced::Fill).into(),
            headless::grid((250u16..650).step_by(4), (260u16..340).step_by(4)),
            mouse::Button::Left,
        )
        .into_iter()
        .flat_map(|(_, published)| published)
        .collect()
}

#[test]
fn an_administrator_on_an_unsupported_server_has_no_soundboard_button() {
    let app = connected(false);
    let me = app.session.user().expect("logged in").id;
    let hangout = app.channels.by_id.get(&HANGOUT).expect("Hangout");
    assert!(
        app.guilds
            .permissions_in(me, hangout)
            .contains(Permissions::USE_SOUNDBOARD),
        "the owner holds the bit"
    );

    // The voice panel.
    let panel = voice_panel::model(&app).expect("the panel shows");
    assert_eq!(panel.soundboard, None);
    let hits = panel_clicks(&app);
    assert!(
        !hits
            .iter()
            .any(|hit| matches!(hit, Message::Voice(voice_panel::Message::OpenSoundboard(_)))),
        "{hits:?}"
    );
    assert!(
        hits.iter()
            .any(|hit| matches!(hit, Message::Voice(voice_panel::Message::ScreenShare(_)))),
        "the screen share button stays: {hits:?}"
    );

    // The call's control bar.
    let bar = control_bar::model(&app);
    assert!(!bar.soundboard);
    let hits = bar_clicks(&bar);
    assert!(!hits.contains(&call::Message::OpenSoundboard), "{hits:?}");
    assert!(hits.contains(&call::Message::ToggleSelfMute), "{hits:?}");
    assert!(hits.contains(&call::Message::Disconnect), "{hits:?}");
    // One button narrower than on an instance with the soundboard.
    let with = control_bar::model(&connected(true));
    assert!(control_bar::width(&bar) < control_bar::width(&with));
}

#[test]
fn a_supported_server_keeps_both_buttons() {
    let app = connected(true);
    assert!(
        voice_panel::model(&app)
            .expect("panel")
            .soundboard
            .is_some()
    );
    let bar = control_bar::model(&app);
    assert!(bar.soundboard);
    assert!(bar_clicks(&bar).contains(&call::Message::OpenSoundboard));
}

/// A stray message from a button (or the keybind) opens nothing and tells the store
/// nothing; an open popout closes once the instance is known not to have the soundboard.
#[test]
fn nothing_opens_the_popout_on_an_unsupported_server() {
    let app = connected(false);
    let mut local = Local::default();
    for message in [
        Message::Call(call::Message::OpenSoundboard),
        Message::Voice(voice_panel::Message::OpenSoundboard(
            iced::Rectangle::default(),
        )),
    ] {
        let told = main::update(&mut local, message, &app);
        assert!(told.is_empty(), "{told:?}");
        assert!(!local.soundboard.open);
    }
    assert!(!flaxative_ui::keybinds::available(
        &app,
        ShortcutAction::ToggleSoundboard
    ));
    assert!(flaxative_ui::keybinds::available(
        &connected(true),
        ShortcutAction::ToggleSoundboard
    ));

    let supported = connected(true);
    main::update(
        &mut local,
        Message::Call(call::Message::OpenSoundboard),
        &supported,
    );
    assert!(local.soundboard.open);
    local.soundboard.sync(&app);
    assert!(!local.soundboard.open);
}

#[test]
fn the_participant_menu_has_no_soundboard_mute() {
    for (supported, shown) in [(true, true), (false, false)] {
        let mut app = connected(supported);
        voice_update(&mut app, voice_state(ADA, ADAS));
        let labels =
            participant_menu::model(&app, fluxer_proto::Snowflake(ADA), Some(ADAS)).labels();
        assert_eq!(labels.contains(&"Mute soundboard"), shown, "{labels:?}");
        assert!(labels.contains(&"Entrance sound"), "{labels:?}");
    }
}

/// The voice page has no "Soundboard" section, and the settings search does not find its
/// rows; the entrance sound (upstream Fluxer's) stays.
#[test]
fn the_settings_have_no_soundboard_section() {
    for (supported, shown) in [(true, true), (false, false)] {
        let app = connected(supported);
        assert_eq!(voice_video::model(&app).soundboard.is_some(), shown);
        let labels: Vec<String> = search::index(&app)
            .into_iter()
            .map(|item| item.label)
            .collect();
        for row in [
            voice_video::soundboard::PLAY_SOUNDS,
            voice_video::soundboard::VOLUME,
        ] {
            assert_eq!(labels.iter().any(|label| label == row), shown, "{row}");
        }
        assert!(
            labels
                .iter()
                .any(|label| label == voice_video::entrance::TITLE),
            "{labels:?}"
        );
    }
}

#[test]
fn the_permission_editors_have_no_soundboard_rows() {
    for (supported, shown) in [(true, true), (false, false)] {
        let app = connected(supported);
        for groups in [
            perm_spec::guild(&app, GUILD),
            perm_spec::channel(&app, HANGOUT),
        ] {
            let rows: Vec<Permissions> = groups
                .iter()
                .flat_map(|group| group.permissions.iter().map(|row| row.permission))
                .collect();
            assert_eq!(rows.contains(&Permissions::USE_SOUNDBOARD), shown);
            assert_eq!(rows.contains(&Permissions::USE_EXTERNAL_SOUNDS), shown);
        }
    }
}

/// A new gateway session on an instance known to have the soundboard (a reconnect's
/// `READY`) keeps the button and the open popout (#1407).
#[test]
fn a_new_ready_keeps_the_open_popout() {
    let mut app = connected(true);
    let mut local = Local::default();
    main::update(
        &mut local,
        Message::Call(call::Message::OpenSoundboard),
        &app,
    );
    assert!(local.soundboard.open);
    let mut ready: Value =
        serde_json::from_str(include_str!("../../../fixtures/gateway/ready.json"))
            .expect("ready fixture");
    // The server kept the call's connection through the new session (when it did not, the
    // client joins again, #1410).
    let forked = ready["d"]["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"] == GUILD.to_string())
        .expect("Forked");
    forked["voice_states"]
        .as_array_mut()
        .expect("voice states")
        .push(voice_state(CHARLIE, MINE));
    let effects = app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("READY", ready["d"].clone()).expect("READY"),
    ));
    assert!(
        !effects.iter().any(|effect| matches!(
            effect,
            Effect::Api {
                req: flaxative_core::ApiRequest::ProbeSoundboard { .. },
                ..
            }
        )),
        "{effects:?}"
    );
    local.soundboard.sync(&app);
    assert!(local.soundboard.open);
    assert!(voice_panel::model(&app).is_some_and(|panel| panel.soundboard.is_some()));
}
