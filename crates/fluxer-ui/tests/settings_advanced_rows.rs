//! The Advanced rows (Settings plan Task 20; spec §12, rows 70–74): "Developer mode" and
//! what it shows (the Developer group's two tabs, "Copy build info", "Copy device ID"),
//! "Keyboard hints" in the tooltips that carry a shortcut, and "Voice channel join behavior"
//! on the voice channel rows. The store is driven through `App::apply` with the fixtures.

use fluxer_core::settings::{PrefsChange, SettingsAction};
use fluxer_core::update::{BuildInfo, InstallCapability, UpdateEvent};
use fluxer_core::voice::VoiceEvent;
use fluxer_core::{App, CoreEvent, SettingsTab, UserAction};
use fluxer_proto::update::{Channel, PlatformKey};
use fluxer_proto::{GatewayEvent, Snowflake};
use fluxer_ui::screens::main::{self, Message, header, participant_menu, status_popout, user_area};
use fluxer_ui::screens::settings::{self, Outcome, Panel, advanced, advanced_chat, nav};
use fluxer_ui::widgets::tooltip;
use serde_json::Value;

mod common;
use common::{ADA, CHARLIE, GUILD, HANGOUT, app_with_history, user, voice_state, voice_update};

/// The connection ids of `fixtures/gateway/voice_server_update.json` and of Ada.
const MINE: &str = "amber-kestrel";
const ADAS: &str = "brisk-marten";

fn developer_mode(app: &mut App, on: bool) {
    user(
        app,
        UserAction::Settings(fluxer_core::settings::developer_mode_change(on)),
    );
}

fn prefs(app: &mut App, change: PrefsChange) {
    user(
        app,
        UserAction::Settings(SettingsAction::WritePrefs(vec![change])),
    );
}

fn listed(app: &App) -> Vec<SettingsTab> {
    settings::model(app)
        .nav
        .iter()
        .flat_map(|group| group.items.iter().map(|item| item.tab))
        .collect()
}

#[test]
fn developer_tabs_listed_only_in_developer_mode() {
    let mut app = app_with_history(Vec::new());
    let tabs = listed(&app);
    assert!(!tabs.contains(&SettingsTab::EmbedDebugger));
    assert!(!tabs.contains(&SettingsTab::ComponentGallery));
    assert!(
        tabs.contains(&SettingsTab::Applications),
        "Applications stays"
    );
    developer_mode(&mut app, true);
    let tabs = listed(&app);
    assert!(tabs.contains(&SettingsTab::EmbedDebugger));
    assert!(tabs.contains(&SettingsTab::ComponentGallery));
    // The full list stays what the parity check compares.
    assert_eq!(
        nav::model(SettingsTab::AdvancedSettings),
        nav::model_for(SettingsTab::AdvancedSettings, true, true)
    );

    // The switch, in the Advanced tab's Developer section, writes the account's member.
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::AdvancedSettings)),
    );
    let developer = settings::model(&app)
        .panels
        .into_iter()
        .find_map(|panel| match panel {
            Panel::AdvancedRows(advanced::RowsSection::Developer { developer_mode }) => {
                Some(developer_mode)
            }
            _ => None,
        });
    assert_eq!(developer, Some(true));
    match settings::update(
        settings::Message::AdvancedRows(advanced::RowMessage::DeveloperMode(false)),
        &app,
    ) {
        Outcome::Action(action) => {
            app.apply(CoreEvent::User(action));
        }
        other => panic!("an action: {other:?}"),
    }
    assert!(!app.user_settings.developer_mode());
}

/// In #Hangout with Ada: joined, the server answered, the room is up.
fn in_call() -> App {
    let mut app = app_with_history(Vec::new());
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
    voice_update(&mut app, voice_state(ADA, ADAS));
    app
}

fn with_build(app: &mut App) {
    app.apply(CoreEvent::Update(UpdateEvent::Started {
        build: BuildInfo {
            version: None,
            channel: Channel::Nightly,
            commit: "0123456789ab".to_owned(),
            platform: Some(PlatformKey::LinuxX86_64),
        },
        install: InstallCapability::Restart,
        install_location: None,
        now_ms: 1_000,
    }));
}

fn popout(app: &mut App) -> status_popout::PopoutModel {
    user(app, UserAction::OpenStatusPopout);
    status_popout::model(app, &status_popout::State::default()).expect("the popout is open")
}

#[test]
fn copy_items_only_in_developer_mode() {
    let mut app = in_call();
    with_build(&mut app);
    assert!(!popout(&mut app).copy_build_info);
    assert!(
        !participant_menu::model(&app, Snowflake(ADA), Some(ADAS))
            .labels()
            .contains(&participant_menu::COPY_DEVICE_ID)
    );
    developer_mode(&mut app, true);
    assert!(popout(&mut app).copy_build_info);
    // "Copy build info" copies the tray's build line through the store.
    let mut state = status_popout::State::default();
    let actions = status_popout::update(&mut state, status_popout::Message::CopyBuildInfo, &app);
    let effects: Vec<_> = actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect();
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            fluxer_core::Effect::Clipboard(fluxer_core::chat::ClipboardWrite::Text(text))
                if text == "Nightly Desktop dev (0123456789ab)"
        )),
        "{effects:?}"
    );
    // "Copy device ID" ends the menu of one connection, with that connection's id; not on
    // the row of the user as a whole.
    let menu = participant_menu::model(&app, Snowflake(ADA), Some(ADAS));
    assert_eq!(
        menu.groups.last().map(Vec::as_slice),
        Some(&[participant_menu::Entry::CopyDeviceId(ADAS.to_owned())][..])
    );
    assert!(
        !participant_menu::model(&app, Snowflake(ADA), None)
            .labels()
            .contains(&participant_menu::COPY_DEVICE_ID)
    );
    // The row closes the menu (the shell writes the clipboard).
    let mut open = Some(participant_menu::State {
        user_id: Snowflake(ADA),
        connection_id: Some(ADAS.to_owned()),
        position: iced::Point::ORIGIN,
        submenu: None,
        surface: participant_menu::Surface::List,
    });
    let actions = participant_menu::update(
        &mut open,
        participant_menu::Message::CopyDeviceId(ADAS.to_owned()),
        &app,
    );
    assert!(actions.is_empty() && open.is_none());
}

#[test]
fn copy_id_items_are_unconditional() {
    let mut app = app_with_history(Vec::new());
    for on in [false, true] {
        developer_mode(&mut app, on);
        assert_eq!(popout(&mut app).copy_user_id, status_popout::COPY_USER_ID);
        let menu = fluxer_core::menus::user::user(
            &app,
            fluxer_core::menus::user::UserMenuContext {
                user_id: Snowflake(ADA),
                guild_id: Some(GUILD),
                channel_id: None,
                message: None,
            },
        );
        assert!(
            menu.groups
                .iter()
                .flatten()
                .any(|item| item.label == "Copy user ID"),
            "developer mode {on}"
        );
    }
}

fn hangout_row(app: &App) -> main::ChannelItem {
    main::model(app)
        .sidebar
        .sections
        .iter()
        .flat_map(|section| section.channels.iter())
        .find(|channel| channel.id == HANGOUT)
        .cloned()
        .expect("#Hangout in the sidebar")
}

fn join() -> Message {
    Message::JoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    }
}

#[test]
fn double_click_required_when_set() {
    let mut app = app_with_history(Vec::new());
    // Off (the default): a click joins, a double click adds nothing.
    let row = hangout_row(&app);
    assert_eq!(row.on_press(), join());
    assert_eq!(row.on_double_press(), None);
    // On: a click opens the channel, a double click joins.
    prefs(
        &mut app,
        PrefsChange::VoiceChannelJoinRequiresDoubleClick(true),
    );
    let row = hangout_row(&app);
    assert_eq!(row.on_press(), Message::SelectChannel(HANGOUT));
    assert_eq!(row.on_double_press(), Some(join()));
    // Once in the channel, neither joins again.
    let app = in_call();
    let row = hangout_row(&app);
    assert_eq!(row.on_press(), Message::SelectChannel(HANGOUT));
    assert_eq!(row.on_double_press(), None);
}

fn appearance(app: &App) -> advanced::AppearanceRows {
    match advanced::appearance_rows(app) {
        advanced::RowsSection::Appearance(rows) => rows,
        other => panic!("the Appearance section: {other:?}"),
    }
}

#[test]
fn confirm_before_joining_when_set_and_disabled_under_double_click() {
    let mut app = app_with_history(Vec::new());
    prefs(
        &mut app,
        PrefsChange::ConfirmBeforeJoiningVoiceChannels(true),
    );
    // A click asks first; its primary button joins, Cancel does not.
    let ask = Message::AskJoinVoice {
        guild_id: Some(GUILD),
        channel_id: HANGOUT,
    };
    assert_eq!(hangout_row(&app).on_press(), ask);
    let mut local = fluxer_ui::Local::default();
    assert!(main::update(&mut local, ask.clone(), &app).is_empty());
    assert_eq!(
        local.account.voice_join_confirm,
        Some((Some(GUILD), HANGOUT))
    );
    let cancel = main::message_actions::confirm::Message::Cancel;
    assert!(main::update(&mut local, Message::JoinVoiceConfirm(cancel), &app).is_empty());
    assert_eq!(local.account.voice_join_confirm, None);
    main::update(&mut local, ask, &app);
    let confirm = main::message_actions::confirm::Message::Confirm;
    let actions = main::update(&mut local, Message::JoinVoiceConfirm(confirm), &app);
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::JoinVoice {
                guild_id: Some(GUILD),
                channel_id: HANGOUT,
            }]
        ),
        "{actions:?}"
    );
    let model = main::message_actions::confirm::join_voice();
    assert_eq!(
        (
            model.title.as_str(),
            model.body.as_str(),
            model.primary.as_str()
        ),
        (
            "Join voice channel",
            "Join this voice channel?",
            "Join voice channel"
        )
    );
    let rows = appearance(&app);
    assert!(rows.confirm_join && !rows.confirm_join_disabled);

    // Under "Require double-click", the switch reads off and is disabled, and the double
    // click joins without asking.
    prefs(
        &mut app,
        PrefsChange::VoiceChannelJoinRequiresDoubleClick(true),
    );
    let rows = appearance(&app);
    assert!(!rows.confirm_join && rows.confirm_join_disabled);
    assert_eq!(hangout_row(&app).on_double_press(), Some(join()));
}

#[test]
fn tooltips_drop_the_shortcut_when_hints_are_off() {
    let mut app = app_with_history(Vec::new());
    assert_eq!(
        tooltip::shown_keys(
            user_area::SETTINGS_KEYS,
            user_area::controls(&app).keyboard_hints
        ),
        Some(user_area::SETTINGS_KEYS)
    );
    assert_eq!(
        tooltip::shown_keys(header::PINS_KEYS, true),
        Some(header::PINS_KEYS)
    );
    assert!(appearance(&app).keyboard_hints);
    // "Keyboard hints" off writes `hide_keyboard_hints`.
    match settings::update(
        settings::Message::AdvancedRows(advanced::RowMessage::KeyboardHints(false)),
        &app,
    ) {
        Outcome::Action(action) => {
            app.apply(CoreEvent::User(action));
        }
        other => panic!("an action: {other:?}"),
    }
    assert!(fluxer_core::selectors::settings_pages::accessibility(&app).hide_keyboard_hints);
    assert!(!appearance(&app).keyboard_hints);
    assert_eq!(
        tooltip::shown_keys(
            user_area::SETTINGS_KEYS,
            user_area::controls(&app).keyboard_hints
        ),
        None
    );
    assert_eq!(tooltip::shown_keys(header::INBOX_KEYS, false), None);
    // A tooltip without a shortcut never shows one.
    assert_eq!(tooltip::shown_keys(&[], true), None);
}

/// The two chat rows sit at the end of Advanced → Chat, in the original's order, and write
/// their settings.
#[test]
fn chat_rows_write_their_settings() {
    let mut app = app_with_history(Vec::new());
    user(
        &mut app,
        UserAction::OpenSettings(Some(SettingsTab::AdvancedSettings)),
    );
    let chat = advanced_chat::model(&app);
    let tail: Vec<_> = chat.rows.iter().rev().take(2).rev().collect();
    assert_eq!(
        tail,
        [
            &advanced_chat::Row::Setting {
                row: advanced_chat::SettingRow::SequentialFileSend,
                value: false,
            },
            &advanced_chat::Row::Setting {
                row: advanced_chat::SettingRow::HideBlockedMessages,
                value: false,
            },
        ]
    );
    let action = advanced_chat::update(advanced_chat::Message::Setting(
        advanced_chat::SettingRow::SequentialFileSend,
        true,
    ))
    .expect("an action");
    app.apply(CoreEvent::User(action));
    assert!(fluxer_core::selectors::settings_pages::accessibility(&app).sequential_file_send);
}

/// "Copy voice diagnostics" (#1226, `UserAreaPopout.tsx:619-631`): in developer mode only,
/// with "In a call" under it while connected; its press asks the store, which asks the
/// runtime for `--debug-info`'s text, and the runtime's answer is copied as it is.
#[test]
fn copy_voice_diagnostics_in_developer_mode() {
    let mut app = app_with_history(Vec::new());
    assert_eq!(popout(&mut app).copy_voice_diagnostics, None);
    developer_mode(&mut app, true);
    assert_eq!(popout(&mut app).copy_voice_diagnostics, Some(None));
    let mut state = status_popout::State::default();
    let actions = status_popout::update(
        &mut state,
        status_popout::Message::CopyVoiceDiagnostics,
        &app,
    );
    assert!(
        matches!(
            actions.as_slice(),
            [UserAction::Settings(SettingsAction::CopyVoiceDiagnostics)]
        ),
        "{actions:?}"
    );
    let effects: Vec<_> = actions
        .into_iter()
        .flat_map(|action| app.apply(CoreEvent::User(action)))
        .collect();
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            fluxer_core::Effect::Settings(
                fluxer_core::settings::SettingsCommand::CollectDiagnostics
            )
        )),
        "{effects:?}"
    );
    let report = "flaxative 0.1.0 (git 0123456789ab)\nos: linux x86_64 (Example OS)\n";
    let effects = app.apply(CoreEvent::Api(
        fluxer_core::ApiResult::DiagnosticsCollected(Some(
            fluxer_core::settings::diagnostics::DiagnosticsText::new(report),
        )),
    ));
    assert!(
        effects.iter().any(|effect| matches!(
            effect,
            fluxer_core::Effect::Clipboard(fluxer_core::chat::ClipboardWrite::Text(text))
                if text == report
        )),
        "{effects:?}"
    );
    assert_eq!(app.admin.toast.as_deref(), Some("Copied to clipboard"));

    // In a call: the hint.
    let mut app = in_call();
    developer_mode(&mut app, true);
    assert_eq!(
        popout(&mut app).copy_voice_diagnostics,
        Some(Some(status_popout::IN_A_CALL))
    );
    assert_eq!(status_popout::IN_A_CALL, "In a call");
    assert_eq!(
        status_popout::COPY_VOICE_DIAGNOSTICS,
        "Copy voice diagnostics"
    );
}
