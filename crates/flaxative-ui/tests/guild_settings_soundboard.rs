//! Community settings' Soundboard tab (#1573): the list with its search, the slot counter
//! and the upload's limits, the drop zone, a sound's preview, edit and delete (with its
//! confirmation and the alert of a refused deletion), the no-slots alert, the empty,
//! loading, failed and no-results states, and who sees what. The store is driven through
//! `App::apply`; the widgets run through iced's widget protocol with the software renderer.

use flaxative_core::admin::guild::GuildTab;
use flaxative_core::admin::{AdminAction, SettingsTabRef};
use flaxative_core::voice::MAX_GUILD_SOUNDS;
use flaxative_core::{ApiResult, App, CoreError, CoreEvent, Effect, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::entity_settings::guild::{self, soundboard};
use flaxative_ui::screens::main::soundboard as popout;
use fluxer_proto::{Permissions, Snowflake, SoundboardSound};
use iced::{Point, mouse};
use serde_json::json;

mod common;
mod headless;
use common::{ADA, CHARLIE, GUILD, app_with_history, user};
use headless::Harness;

const AIRHORN: Snowflake = Snowflake(1_554_260_000_000_000_101);
const TROMBONE: Snowflake = Snowflake(1_554_260_000_000_000_102);
const TADA: Snowflake = Snowflake(1_554_260_000_000_000_103);

fn sound(
    id: Snowflake,
    name: &str,
    emoji: &str,
    by: u64,
    duration_ms: u64,
    volume: f64,
) -> SoundboardSound {
    serde_json::from_value(json!({
        "sound_id": id.0.to_string(),
        "guild_id": GUILD.to_string(),
        "name": name,
        "volume": volume,
        "emoji_id": null,
        "emoji_name": emoji,
        "user_id": by.to_string(),
        "available": true,
        "duration_ms": duration_ms,
        "content_type": "audio/ogg",
        "url": format!("https://media.fluxer.test/soundboard-sounds/{}/{}.ogg", GUILD.0, id.0),
    }))
    .expect("a sound")
}

/// Forked's sounds: an airhorn by Ada, a trombone and a "tada" by Charlie.
fn forked_sounds() -> Vec<SoundboardSound> {
    vec![
        sound(AIRHORN, "airhorn", "📯", ADA, 1200, 0.8),
        sound(TROMBONE, "sad trombone", "🎺", CHARLIE, 4210, 1.0),
        sound(TADA, "tada", "🎉", CHARLIE, 3000, 1.0),
    ]
}

/// Charlie's store with community settings of Forked open on Soundboard.
fn opened(app: &mut App) {
    user(
        app,
        UserAction::Admin(AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Soundboard),
        }),
    );
}

/// [`opened`], the tab synced (it asks for the list) and the list answered with `sounds`.
fn loaded(sounds: Vec<SoundboardSound>) -> (App, Local) {
    let mut app = app_with_history(Vec::new());
    opened(&mut app);
    let mut local = Local::default();
    let asked = local.account.guild_settings.sync(&app);
    assert!(said(&asked).contains(&load()), "{asked:?}");
    for action in asked {
        app.apply(CoreEvent::User(action));
    }
    app.apply(CoreEvent::Api(ApiResult::GuildSounds {
        guild_id: GUILD,
        sounds,
    }));
    (app, local)
}

fn texts(app: &App, local: &Local) -> Vec<String> {
    let mut harness = Harness::new();
    let mut frame = harness.frame(flaxative_ui::view(app, local));
    harness.texts(&mut frame)
}

fn tab(state: &mut Local, app: &App, message: soundboard::Message) -> Vec<UserAction> {
    guild::update(
        &mut state.account.guild_settings,
        guild::Message::Soundboard(message),
        app,
    )
}

/// Every message a click on the window publishes, scanning it.
fn clicks(app: &App, local: &Local) -> Vec<guild::Message> {
    let mut harness = Harness::new();
    let mut frame = harness.frame(flaxative_ui::view(app, local));
    let mut hits = Vec::new();
    for y in (0u16..600).step_by(6) {
        for x in (0u16..900).step_by(6) {
            let at = Point::new(f32::from(x), f32::from(y));
            for message in harness.click(&mut frame, at, mouse::Button::Left) {
                if let flaxative_ui::UiMessage::GuildSettings(message) = message {
                    let seen = format!("{message:?}");
                    if !hits
                        .iter()
                        .any(|hit: &guild::Message| format!("{hit:?}") == seen)
                    {
                        hits.push(message);
                    }
                }
            }
        }
    }
    hits
}

fn said(actions: &[UserAction]) -> Vec<String> {
    actions.iter().map(|action| format!("{action:?}")).collect()
}

fn load() -> String {
    format!("{:?}", UserAction::LoadGuildSounds(GUILD))
}

fn debug(messages: &[guild::Message]) -> Vec<String> {
    messages
        .iter()
        .map(|message| format!("{message:?}"))
        .collect()
}

/// The page: the search, "Sound slots" with the count, "Upload sound", the limits, the
/// drop zone, then each sound with its details line and who uploaded it.
#[test]
fn the_tab_lists_the_sounds_with_the_slot_counter() {
    let (app, local) = loaded(forked_sounds());
    let model = flaxative_core::admin::guild::settings_model(&app).expect("open");
    assert_eq!(model.title, "Soundboard");
    assert_eq!(
        guild::tab_icon(GuildTab::Soundboard),
        flaxative_ui::theme::icons::IconName::MusicNotes
    );
    let found = texts(&app, &local);
    for wanted in [
        "Soundboard",
        soundboard::SOUND_SLOTS,
        &soundboard::slots_text(3, MAX_GUILD_SOUNDS),
        soundboard::UPLOAD_SOUND,
        &soundboard::requirements(),
        soundboard::DROP_SOUND,
        "airhorn",
        "sad trombone",
        "tada",
        &soundboard::details(1200, 0.8, Some("ada")),
        "3 / 200",
    ] {
        assert!(
            found.iter().any(|text| text == wanted),
            "{wanted:?} not in {found:?}"
        );
    }
    assert_eq!(soundboard::slots_text(3, MAX_GUILD_SOUNDS), "3 / 200");
    assert_eq!(
        soundboard::details(1200, 0.8, Some("ada")),
        "1.2s · 80% volume · Uploaded by ada"
    );
}

/// The search: the best matches first; nothing matched says so.
#[test]
fn the_search_filters_and_says_when_nothing_matches() {
    let (app, mut local) = loaded(forked_sounds());
    tab(
        &mut local,
        &app,
        soundboard::Message::Search("TRO".to_owned()),
    );
    let found = texts(&app, &local);
    assert!(found.iter().any(|text| text == "sad trombone"));
    assert!(!found.iter().any(|text| text == "airhorn" || text == "tada"));
    tab(
        &mut local,
        &app,
        soundboard::Message::Search("kazoo".to_owned()),
    );
    let found = texts(&app, &local);
    assert!(
        found.iter().any(|text| text == soundboard::NO_SOUNDS_FOUND),
        "{found:?}"
    );
    assert!(
        found
            .iter()
            .any(|text| text == soundboard::NO_SOUNDS_FOUND_BODY)
    );
}

/// No sound yet; the list on its way; a fetch that failed, with "Try again".
#[test]
fn empty_loading_and_failed_states() {
    let (app, local) = loaded(Vec::new());
    let found = texts(&app, &local);
    assert!(found.iter().any(|text| text == soundboard::NO_SOUNDS));
    assert!(found.iter().any(|text| text == soundboard::NO_SOUNDS_BODY));

    let mut app = app_with_history(Vec::new());
    opened(&mut app);
    let mut local = Local::default();
    let mut ids = Vec::new();
    for action in local.account.guild_settings.sync(&app) {
        for effect in app.apply(CoreEvent::User(action)) {
            if let Effect::Api { id, .. } = effect {
                ids.push(id);
            }
        }
    }
    let found = texts(&app, &local);
    assert!(
        !found.iter().any(|text| text == soundboard::NO_SOUNDS),
        "loading: {found:?}"
    );
    for id in ids {
        app.apply(CoreEvent::EffectFailed {
            id,
            error: CoreError::Network("offline".to_owned()),
        });
    }
    let found = texts(&app, &local);
    assert!(
        found.iter().any(|text| text == soundboard::FAILED_TO_LOAD),
        "{found:?}"
    );
    let hits = debug(&clicks(&app, &local));
    assert!(
        hits.contains(&format!(
            "{:?}",
            guild::Message::Soundboard(soundboard::Message::Retry)
        )),
        "{hits:?}"
    );
    assert_eq!(
        said(&tab(&mut local, &app, soundboard::Message::Retry)),
        [load()]
    );
    // Synced again on the same tab, it asks nothing more.
    assert!(local.account.guild_settings.sync(&app).is_empty());
}

/// A row's buttons: preview for anyone; edit and delete for who may manage the sound.
#[test]
fn a_row_previews_edits_and_deletes() {
    let (app, mut local) = loaded(forked_sounds());
    let hits = debug(&clicks(&app, &local));
    for wanted in [
        soundboard::Message::Upload,
        soundboard::Message::Preview(AIRHORN),
        soundboard::Message::Edit(AIRHORN),
        soundboard::Message::Delete(AIRHORN),
        soundboard::Message::Delete(TADA),
    ] {
        let wanted = format!("{:?}", guild::Message::Soundboard(wanted));
        assert!(hits.contains(&wanted), "{wanted} not in {hits:?}");
    }
    assert_eq!(
        said(&tab(
            &mut local,
            &app,
            soundboard::Message::Preview(AIRHORN)
        )),
        [format!(
            "{:?}",
            UserAction::PreviewSound {
                guild_id: Some(GUILD),
                sound_id: AIRHORN,
                volume: Some(0.8),
            }
        )]
    );
    // Edit: the popout's edit dialog, over the screen.
    tab(&mut local, &app, soundboard::Message::Edit(AIRHORN));
    let state = &local.account.guild_settings.soundboard;
    assert!(state.dialogs.edit.is_some());
    let found = texts(&app, &local);
    assert!(
        found.iter().any(|text| text == popout::edit::TITLE),
        "{found:?}"
    );
    // Escape closes it, and nothing else.
    assert!(
        guild::escape(&mut local.account.guild_settings, &app).is_some_and(|told| told.is_empty())
    );
    assert!(
        local
            .account
            .guild_settings
            .soundboard
            .dialogs
            .edit
            .is_none()
    );
    assert!(guild::escape(&mut local.account.guild_settings, &app).is_none());

    // Delete asks first, then deletes.
    tab(&mut local, &app, soundboard::Message::Delete(AIRHORN));
    let found = texts(&app, &local);
    assert!(
        found
            .iter()
            .any(|text| text == "Delete airhorn? Members will no longer be able to play it."),
        "{found:?}"
    );
    assert_eq!(
        said(&tab(
            &mut local,
            &app,
            soundboard::Message::Dialog(popout::Message::ConfirmDelete)
        )),
        [format!(
            "{:?}",
            UserAction::DeleteSound {
                guild_id: GUILD,
                sound_id: AIRHORN,
            }
        )]
    );
}

/// A refused deletion says "Couldn't delete this sound" until closed.
#[test]
fn a_refused_deletion_shows_the_alert() {
    let (mut app, mut local) = loaded(forked_sounds());
    let effects = app.apply(CoreEvent::User(UserAction::DeleteSound {
        guild_id: GUILD,
        sound_id: AIRHORN,
    }));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the delete");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    let found = texts(&app, &local);
    assert!(
        found
            .iter()
            .any(|text| text == soundboard::COULD_NOT_DELETE),
        "{found:?}"
    );
    assert!(
        guild::escape(&mut local.account.guild_settings, &app).is_some_and(|told| told.is_empty())
    );
    let found = texts(&app, &local);
    assert!(
        !found
            .iter()
            .any(|text| text == soundboard::COULD_NOT_DELETE)
    );
}

/// "Upload sound" asks for the system's open dialog first; the upload dialog opens once a
/// file is picked, and nothing opens when the open dialog is cancelled (the original). A
/// file dropped on the window opens it with that file. With every slot taken, the alert
/// says so instead.
#[test]
fn upload_and_drop_open_the_dialog_unless_the_slots_are_full() {
    let (app, mut local) = loaded(forked_sounds());
    tab(&mut local, &app, soundboard::Message::Upload);
    let state = &mut local.account.guild_settings.soundboard;
    assert!(
        state.dialogs.upload.is_none(),
        "nothing before a file is picked"
    );
    assert_eq!(
        state.take_pick_request(),
        Some(GUILD),
        "the open dialog is asked for"
    );
    assert_eq!(state.take_pick_request(), None, "once");
    // Cancelled: nothing opens.
    tab(
        &mut local,
        &app,
        soundboard::Message::Picked {
            guild_id: GUILD,
            path: None,
        },
    );
    assert!(!local.account.guild_settings.soundboard.dialogs.has_dialog());
    // Picked for another community: dropped.
    tab(
        &mut local,
        &app,
        soundboard::Message::Picked {
            guild_id: Snowflake(42),
            path: Some("/music/elsewhere.mp3".into()),
        },
    );
    assert!(!local.account.guild_settings.soundboard.dialogs.has_dialog());
    // Picked: the dialog, with the file and its name.
    tab(
        &mut local,
        &app,
        soundboard::Message::Picked {
            guild_id: GUILD,
            path: Some("/music/long take.mp3".into()),
        },
    );
    let form = local
        .account
        .guild_settings
        .soundboard
        .dialogs
        .upload
        .as_ref()
        .expect("the upload dialog");
    assert_eq!(form.guild_id, GUILD);
    assert_eq!(form.path, "/music/long take.mp3");
    assert_eq!(form.name, "long take");
    let found = texts(&app, &local);
    assert!(
        found.iter().any(|text| text == popout::upload::TITLE),
        "{found:?}"
    );
    // Escape closes the dialog.
    assert!(guild::escape(&mut local.account.guild_settings, &app).is_some());
    assert!(!local.account.guild_settings.soundboard.dialogs.has_dialog());

    // A drop of three files: the first one only (the original's `files[0]`).
    for path in ["/music/one.mp3", "/music/two.mp3", "/music/three.mp3"] {
        tab(&mut local, &app, soundboard::Message::Dropped(path.into()));
    }
    tab(&mut local, &app, soundboard::Message::DropEnded);
    let form = local
        .account
        .guild_settings
        .soundboard
        .dialogs
        .upload
        .as_ref()
        .expect("open");
    assert_eq!(form.path, "/music/one.mp3");
    // The next drop goes to the open dialog.
    tab(
        &mut local,
        &app,
        soundboard::Message::Dropped("/music/four.mp3".into()),
    );
    let form = local
        .account
        .guild_settings
        .soundboard
        .dialogs
        .upload
        .as_ref()
        .expect("open");
    assert_eq!(form.path, "/music/four.mp3");

    // Full: the alert, no dialog.
    let full: Vec<SoundboardSound> = (0..MAX_GUILD_SOUNDS as u64)
        .map(|n| {
            sound(
                Snowflake(1_554_260_000_000_001_000 + n),
                &format!("sound {n}"),
                "🔔",
                CHARLIE,
                1000,
                1.0,
            )
        })
        .collect();
    let (app, mut local) = loaded(full);
    tab(&mut local, &app, soundboard::Message::Upload);
    assert!(
        local
            .account
            .guild_settings
            .soundboard
            .dialogs
            .upload
            .is_none()
    );
    let found = texts(&app, &local);
    assert!(
        found.iter().any(|text| text == soundboard::NO_SOUND_SLOTS),
        "{found:?}"
    );
    assert!(
        found
            .iter()
            .any(|text| text == soundboard::NO_SOUND_SLOTS_BODY)
    );
    tab(&mut local, &app, soundboard::Message::DismissAlert);
    tab(
        &mut local,
        &app,
        soundboard::Message::Dropped("/x.mp3".into()),
    );
    assert!(local.account.guild_settings.soundboard.no_slots);
    assert!(
        local
            .account
            .guild_settings
            .soundboard
            .take_pick_request()
            .is_none()
    );
}

/// Who sees what: with `CREATE_EXPRESSIONS` only, edit and delete for one's own sounds; with
/// `MANAGE_EXPRESSIONS` only, no upload; with neither, no tab.
#[test]
fn the_buttons_follow_the_permissions() {
    let with = |permissions: Permissions| {
        let (mut app, local) = loaded(forked_sounds());
        let record = app.guilds.by_id.get_mut(&GUILD).expect("Forked");
        record.guild.owner_id = Snowflake(ADA);
        for role in record.roles.values_mut() {
            role.permissions = Permissions::VIEW_CHANNEL | permissions;
        }
        (app, local)
    };
    let (app, local) = with(Permissions::CREATE_EXPRESSIONS);
    let hits = debug(&clicks(&app, &local));
    let has = |message: soundboard::Message| {
        hits.contains(&format!("{:?}", guild::Message::Soundboard(message)))
    };
    assert!(has(soundboard::Message::Upload));
    assert!(has(soundboard::Message::Preview(AIRHORN)));
    assert!(!has(soundboard::Message::Edit(AIRHORN)), "Ada's sound");
    assert!(has(soundboard::Message::Edit(TADA)), "Charlie's own");

    let (app, local) = with(Permissions::MANAGE_EXPRESSIONS);
    let found = texts(&app, &local);
    assert!(!found.iter().any(|text| text == soundboard::SOUND_SLOTS));
    assert!(!found.iter().any(|text| text == soundboard::DROP_SOUND));
    let model =
        soundboard::model(&app, GUILD, &local.account.guild_settings.soundboard).expect("the tab");
    assert!(model.rows.iter().all(|row| row.can_modify));

    let (app, local) = with(Permissions::empty());
    assert!(soundboard::model(&app, GUILD, &local.account.guild_settings.soundboard).is_none());
}

/// Leaving the tab forgets the search and closes its dialogs; coming back asks for the
/// list again.
#[test]
fn leaving_the_tab_forgets_it() {
    let (mut app, mut local) = loaded(forked_sounds());
    tab(
        &mut local,
        &app,
        soundboard::Message::Search("air".to_owned()),
    );
    tab(&mut local, &app, soundboard::Message::Edit(AIRHORN));
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Guild(
            GuildTab::Overview,
        ))),
    );
    assert!(!said(&local.account.guild_settings.sync(&app)).contains(&load()));
    let state = &local.account.guild_settings.soundboard;
    assert!(state.query.is_empty() && !state.dialogs.has_dialog());
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Guild(
            GuildTab::Soundboard,
        ))),
    );
    assert!(said(&local.account.guild_settings.sync(&app)).contains(&load()));
}

/// The rows' animated custom emoji play under the emoji picker grid's rule (#1575 for the
/// tab).
#[test]
fn the_rows_ask_for_their_emoji() {
    let (app, local) = loaded(forked_sounds());
    let urls = soundboard::wanted(&app, &local.account.guild_settings.soundboard);
    assert_eq!(urls.len(), 3, "{urls:?}");
}

/// The refused deletion fails; what the store counts.
fn fail_a_delete(app: &mut App) {
    let effects = app.apply(CoreEvent::User(UserAction::DeleteSound {
        guild_id: GUILD,
        sound_id: AIRHORN,
    }));
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .expect("the delete");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
}

/// Review of #1573: the alert of a refused deletion shows on the tab only. Dismissed, it
/// stays away on every other tab and in another community's settings, and Escape closes
/// the screen there; a refusal while the tab is not shown is never said later.
#[test]
fn the_deletion_alert_stays_on_the_tab() {
    let (mut app, mut local) = loaded(forked_sounds());
    fail_a_delete(&mut app);
    assert!(soundboard::alert(&local.account.guild_settings.soundboard, &app).is_some());
    assert!(
        guild::escape(&mut local.account.guild_settings, &app).is_some_and(|told| told.is_empty()),
        "Escape dismisses it"
    );
    // Another tab: no alert, and Escape is the screen's.
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Guild(
            GuildTab::Overview,
        ))),
    );
    let _ = local.account.guild_settings.sync(&app);
    let found = texts(&app, &local);
    assert!(
        !found
            .iter()
            .any(|text| text == soundboard::COULD_NOT_DELETE),
        "{found:?}"
    );
    assert!(guild::escape(&mut local.account.guild_settings, &app).is_none());

    // A refusal on the tab, not dismissed, then the tab left: gone there, and not said
    // when the tab shows again.
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Guild(
            GuildTab::Soundboard,
        ))),
    );
    let _ = local.account.guild_settings.sync(&app);
    fail_a_delete(&mut app);
    assert!(soundboard::alert(&local.account.guild_settings.soundboard, &app).is_some());
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Guild(
            GuildTab::Roles,
        ))),
    );
    let _ = local.account.guild_settings.sync(&app);
    assert!(soundboard::alert(&local.account.guild_settings.soundboard, &app).is_none());
    assert!(guild::escape(&mut local.account.guild_settings, &app).is_none());
    // A refusal while another tab shows.
    fail_a_delete(&mut app);
    let _ = local.account.guild_settings.sync(&app);
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Guild(
            GuildTab::Soundboard,
        ))),
    );
    let _ = local.account.guild_settings.sync(&app);
    assert!(soundboard::alert(&local.account.guild_settings.soundboard, &app).is_none());

    // Settings closed, then opened on another community: none either.
    user(&mut app, UserAction::Admin(AdminAction::CloseSettings));
    let _ = local.account.guild_settings.sync(&app);
    fail_a_delete(&mut app);
    let _ = local.account.guild_settings.sync(&app);
    opened(&mut app);
    let _ = local.account.guild_settings.sync(&app);
    assert!(soundboard::alert(&local.account.guild_settings.soundboard, &app).is_none());
}

/// Review of #1573: leaving the account closes the tab's dialogs with the reads they wait
/// for, and stops the trimmer's preview.
#[test]
fn leaving_the_account_closes_the_tab_s_dialogs() {
    let (app, mut local) = loaded(forked_sounds());
    tab(
        &mut local,
        &app,
        soundboard::Message::Dropped("/music/a.mp3".into()),
    );
    tab(&mut local, &app, soundboard::Message::DropEnded);
    tab(
        &mut local,
        &app,
        soundboard::Message::Dialog(popout::Message::Upload(popout::upload::Message::Submit)),
    );
    let state = &mut local.account.guild_settings.soundboard;
    let read = state.dialogs.take_file_request().expect("the file is read");
    tab(
        &mut local,
        &app,
        soundboard::Message::Dialog(popout::Message::Upload(
            read.answer(Ok(b"OggS".to_vec().into())),
        )),
    );
    let state = &mut local.account.guild_settings.soundboard;
    let outline = state
        .dialogs
        .take_outline_request()
        .expect("the trimmer outlines it");
    tab(
        &mut local,
        &app,
        soundboard::Message::Dialog(popout::Message::Upload(popout::upload::Message::Trimmer(
            outline.answer(Ok(flaxative_ui::files::SoundOutline {
                duration: std::time::Duration::from_secs(4),
                channels: 2,
                peaks: vec![0.5; 64],
                truncated: false,
            })),
        ))),
    );
    let told = tab(
        &mut local,
        &app,
        soundboard::Message::Dialog(popout::Message::Upload(popout::upload::Message::Trimmer(
            popout::trimmer::Message::Play,
        ))),
    );
    assert!(told.is_empty());
    let trim = local
        .account
        .guild_settings
        .soundboard
        .dialogs
        .take_trim_request()
        .expect("trimmed to play");
    tab(
        &mut local,
        &app,
        soundboard::Message::Dialog(popout::Message::Upload(popout::upload::Message::Trimmer(
            trim.answer(Ok(b"RIFF".to_vec().into())),
        ))),
    );
    let state = &mut local.account.guild_settings.soundboard;
    let stop = state.leave_account();
    assert_eq!(said(&stop), ["StopPreview"]);
    assert!(!state.dialogs.has_dialog());
    assert!(state.dialogs.take_trim_request().is_none());
    // Shown again, the tab asks for its list again.
    assert!(said(&local.account.guild_settings.sync(&app)).contains(&load()));
}

/// Review of #1573: a file read for the upload dialog of one community never reaches the
/// dialog opened next, in another community or after the tab was left.
#[test]
fn a_late_read_does_not_reach_a_later_dialog() {
    let (mut app, mut local) = loaded(forked_sounds());
    tab(
        &mut local,
        &app,
        soundboard::Message::Dropped("/music/a.mp3".into()),
    );
    tab(&mut local, &app, soundboard::Message::DropEnded);
    tab(
        &mut local,
        &app,
        soundboard::Message::Dialog(popout::Message::Upload(popout::upload::Message::Submit)),
    );
    let read = local
        .account
        .guild_settings
        .soundboard
        .dialogs
        .take_file_request()
        .expect("read");
    // Another tab and back: a new opening.
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Guild(
            GuildTab::Overview,
        ))),
    );
    let _ = local.account.guild_settings.sync(&app);
    user(
        &mut app,
        UserAction::Admin(AdminAction::SelectTab(SettingsTabRef::Guild(
            GuildTab::Soundboard,
        ))),
    );
    let _ = local.account.guild_settings.sync(&app);
    tab(
        &mut local,
        &app,
        soundboard::Message::Dropped("/music/b.mp3".into()),
    );
    tab(&mut local, &app, soundboard::Message::DropEnded);
    tab(
        &mut local,
        &app,
        soundboard::Message::Dialog(popout::Message::Upload(popout::upload::Message::Submit)),
    );
    tab(
        &mut local,
        &app,
        soundboard::Message::Dialog(popout::Message::Upload(
            read.answer(Ok(b"OggS a".to_vec().into())),
        )),
    );
    let state = &mut local.account.guild_settings.soundboard;
    let form = state.dialogs.upload.as_ref().expect("open");
    assert!(
        form.reading && form.trimmer.is_none(),
        "the late read is not this dialog's"
    );
    assert!(state.dialogs.take_outline_request().is_none());
}
