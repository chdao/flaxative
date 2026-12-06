//! #925: the bindings recorded in Settings → Keybinds survive a restart. The store
//! (`flaxative-core`) is started from the real `settings.toml` in a temporary directory, as the
//! runtime does (`settings::load`, then `PersistResult::Loaded`), and every `SaveMachineSettings` it
//! asks for is written with `settings::save`, joined with the account half in the file; a restart is a new store from the same file.

use std::fs;

use flaxative_core::shell::keybinds::Keybinds;
use flaxative_core::shell::{
    BackendKind, Desktop, Env, KeyCombo, KeybindAction, Modifiers, SessionType, ShellAction,
    ShellCommand, ShellEvent, ShortcutAction, ShortcutInput, ShortcutsCommand,
};
use flaxative_core::{
    App, CoreConfig, CoreEvent, Effect, LocalSettings, MachineSettings, PersistOp, PersistResult,
    UserAction,
};
use flaxative_platform::{Paths, settings};
use url::Url;

/// A store started from what the file holds, with the session's environment reported (X11:
/// the hook back end registers the global bindings); the effects of that start.
fn start(paths: &Paths) -> (App, Vec<Effect>) {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let mut effects = app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: settings::load(paths),
        cached_ready: None,
    }));
    effects.extend(
        app.apply(CoreEvent::Shell(ShellEvent::Environment(Env::linux(
            SessionType::X11,
            Desktop::Other,
        )))),
    );
    (app, effects)
}

/// Writes what the effects ask to write, as the runtime does.
fn write_saves(paths: &Paths, effects: &[Effect]) -> bool {
    let saves: Vec<&MachineSettings> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.as_ref()),
            _ => None,
        })
        .collect();
    for saved in &saves {
        settings::save(
            paths,
            &LocalSettings::join((*saved).clone(), settings::load(paths).split().1),
        )
        .expect("save");
    }
    !saves.is_empty()
}

fn keybind(app: &mut App, paths: &Paths, action: KeybindAction) -> bool {
    let effects = app.apply(CoreEvent::User(UserAction::Shell(ShellAction::Keybind(
        action,
    ))));
    write_saves(paths, &effects)
}

fn record(app: &mut App, paths: &Paths, action: ShortcutAction, combo: KeyCombo) -> bool {
    keybind(app, paths, KeybindAction::Record(action));
    keybind(app, paths, KeybindAction::Captured(combo))
}

fn ctrl_shift(code: &str, key: &str) -> KeyCombo {
    KeyCombo {
        code: Some(code.to_owned()),
        key: key.to_owned(),
        ctrl: true,
        shift: true,
        global: true,
        ..KeyCombo::default()
    }
}

/// Whether the start asked for the hook back end (the system-wide registration).
fn starts_hook(effects: &[Effect]) -> bool {
    effects.iter().any(|effect| {
        matches!(
            effect,
            Effect::Shell(ShellCommand::Shortcuts(ShortcutsCommand::Start(
                BackendKind::XRecord
            )))
        )
    })
}

/// The actions a key press with Ctrl+Shift held stands for, through the store's matcher (the
/// bindings the back end's inputs are matched against).
fn ctrl_shift_press_matches(app: &mut App, code: &str, layout: &str) -> bool {
    let input = |pressed| {
        CoreEvent::Shell(ShellEvent::ShortcutInput(ShortcutInput {
            code: Some(code.to_owned()),
            layout_key: Some(layout.to_owned()),
            raw_code: 36,
            mouse_button: None,
            modifiers: Modifiers {
                ctrl: true,
                alt: false,
                shift: true,
                meta: false,
            },
            unflagged_modifiers: Vec::new(),
            pressed,
        }))
    };
    app.apply(input(true));
    let held = app
        .machine
        .shell
        .matcher
        .is_held(ShortcutAction::ToggleMute);
    app.apply(input(false));
    held
}

#[test]
fn recorded_binding_survives_a_restart_and_is_registered() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());

    // First run: the defaults. Toggle mute gets Ctrl+Shift+J (its default Ctrl+Shift+M
    // cleared), Disconnect gets Ctrl+Shift+K, Toggle deafen is unbound.
    let (mut app, _) = start(&paths);
    assert!(keybind(
        &mut app,
        &paths,
        KeybindAction::Clear(ShortcutAction::ToggleMute, 0)
    ));
    assert!(record(
        &mut app,
        &paths,
        ShortcutAction::ToggleMute,
        ctrl_shift("KeyJ", "j")
    ));
    assert!(record(
        &mut app,
        &paths,
        ShortcutAction::Disconnect,
        ctrl_shift("KeyK", "k")
    ));
    assert!(keybind(
        &mut app,
        &paths,
        KeybindAction::Clear(ShortcutAction::ToggleDeafen, 0)
    ));
    let text = fs::read_to_string(settings::file(&paths)).expect("the file");
    assert!(text.contains("voice_toggle_mute"), "{text}");
    assert!(text.contains("voice_disconnect"), "{text}");
    let first_run = app.machine.shell.keybinds.clone();

    // Restart: the bindings are back, and registered as recorded ones are.
    let (mut app, effects) = start(&paths);
    assert_eq!(app.machine.shell.keybinds, first_run);
    assert_eq!(
        app.machine
            .shell
            .keybinds
            .effective(ShortcutAction::ToggleMute),
        vec![ctrl_shift("KeyJ", "j")]
    );
    assert_eq!(
        app.machine
            .shell
            .keybinds
            .effective(ShortcutAction::Disconnect),
        vec![ctrl_shift("KeyK", "k")]
    );
    assert!(
        app.machine
            .shell
            .keybinds
            .effective(ShortcutAction::ToggleDeafen)
            .is_empty()
    );
    assert!(starts_hook(&effects), "the hook back end is started");
    assert!(ctrl_shift_press_matches(&mut app, "KeyJ", "j"));
    assert!(!ctrl_shift_press_matches(&mut app, "KeyM", "m"));

    // Reset to the defaults, restart: the defaults are back, the others stay.
    assert!(keybind(
        &mut app,
        &paths,
        KeybindAction::ResetDefaults(ShortcutAction::ToggleMute)
    ));
    let (mut app, _) = start(&paths);
    assert_eq!(
        app.machine
            .shell
            .keybinds
            .effective(ShortcutAction::ToggleMute),
        ShortcutAction::ToggleMute.default_combos()
    );
    assert!(ctrl_shift_press_matches(&mut app, "KeyM", "m"));
    assert_eq!(
        app.machine
            .shell
            .keybinds
            .effective(ShortcutAction::Disconnect),
        vec![ctrl_shift("KeyK", "k")]
    );

    // Cleared, restart: unbound, not the defaults; nothing global is left, so no back end.
    assert!(keybind(
        &mut app,
        &paths,
        KeybindAction::Clear(ShortcutAction::Disconnect, 0)
    ));
    assert!(keybind(
        &mut app,
        &paths,
        KeybindAction::Clear(ShortcutAction::ToggleMute, 0)
    ));
    // The overlay's toggle is global by default too (Overlay spec §18 Q9).
    assert!(keybind(
        &mut app,
        &paths,
        KeybindAction::Clear(ShortcutAction::ToggleOverlay, 0)
    ));
    let (app, effects) = start(&paths);
    assert!(
        app.machine
            .shell
            .keybinds
            .effective(ShortcutAction::Disconnect)
            .is_empty()
    );
    assert!(
        app.machine
            .shell
            .keybinds
            .effective(ShortcutAction::ToggleMute)
            .is_empty()
    );
    assert!(!starts_hook(&effects), "no global binding, no back end");
}

#[test]
fn damaged_and_unknown_entries_do_not_stop_the_load() {
    let dir = tempfile::tempdir().expect("temp dir");
    let paths = Paths::under(dir.path());
    fs::create_dir_all(&paths.config_dir).expect("config dir");
    fs::write(
        settings::file(&paths),
        r#"installation_id = "0b0e6f0e-6a53-4c0e-9d0a-3f1f8f1d2c3b"

[status_api]
token = "abcdefghijklmnopqrstuvwxyz012345"

[keybinds]
voice_toggle_mute = [{ code = 5, key = "m" }, { code = "KeyJ", key = "j", ctrl = true, shift = true, global = true }]
voice_toggle_deafen = "not a list"
voice_disconnect = [{ code = "KeyK", key = "k", ctrl = "yes" }]
voice_toggle_camera = [{ code = "KeyC", key = "c", ctrl = true }]
"#,
    )
    .expect("write");

    let (mut app, effects) = start(&paths);
    // The unreadable combo is skipped, the readable one kept.
    assert_eq!(
        app.machine
            .shell
            .keybinds
            .effective(ShortcutAction::ToggleMute),
        vec![ctrl_shift("KeyJ", "j")]
    );
    assert!(starts_hook(&effects));
    assert!(ctrl_shift_press_matches(&mut app, "KeyJ", "j"));
    // An entry that is not a list is no entry: the defaults.
    assert_eq!(
        app.machine
            .shell
            .keybinds
            .effective(ShortcutAction::ToggleDeafen),
        ShortcutAction::ToggleDeafen.default_combos()
    );
    // An entry whose only combo is unreadable: no combo.
    assert!(
        app.machine
            .shell
            .keybinds
            .effective(ShortcutAction::Disconnect)
            .is_empty()
    );

    // A newer version's action survives this version's save.
    assert!(record(
        &mut app,
        &paths,
        ShortcutAction::ToggleSoundboard,
        ctrl_shift("KeyL", "l")
    ));
    let saved = settings::load(&paths);
    assert_eq!(
        saved.keybinds.get("voice_toggle_camera"),
        Some(
            &[KeyCombo {
                code: Some("KeyC".to_owned()),
                key: "c".to_owned(),
                ctrl: true,
                ..KeyCombo::default()
            }][..]
        )
    );
    let mut expected = Keybinds::default();
    expected.apply_stored(
        saved
            .keybinds
            .stored()
            .into_iter()
            .map(|(id, combos)| (id, combos.to_vec())),
    );
    assert_eq!(app.machine.shell.keybinds, expected);
}
