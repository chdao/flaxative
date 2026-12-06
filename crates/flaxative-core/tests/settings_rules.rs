//! The appearance, accessibility and time rules of the user settings (Settings plan Task
//! 10; spec §6.3, §7, §10): what the pages show and send, and what the message list, the DM
//! rows, the voice rows and the animated things read. Each rule is a pure function or a
//! selector over the store; the store is driven as the pages will drive it.

use flaxative_core::MachineSettings;
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::selectors::settings_pages;
use flaxative_core::settings::accessibility::{
    self, DmLastMessage, DmPreviewText, Motion, MotionInputs, MotionWrite, ReducedMotionSource,
    RowClick, StickerAnimation, VoiceRowOutcome,
};
use flaxative_core::settings::appearance::{
    self, AppearanceAction, FONT_SIZE_STOPS, GROUP_SPACING_STOPS, SystemScheme,
};
use flaxative_core::settings::{AccessibilityLocal, LocalChange, SettingsAction};
use flaxative_core::time::format;
use flaxative_core::time::{Clock, Style, TimeSettings};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, PersistOp, UserAction,
};
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::prefs::{AccessibilityValues, DmPreview, SyncedPreferences};
use fluxer_proto::{
    GatewayEvent, LoginResponse, ReadyPayload, Theme, TimeFormat, TimestampFormat, UserSettings,
    WellKnown,
};
use secrecy::SecretString;
use time::macros::{datetime, offset};
use time::{OffsetDateTime, UtcOffset};
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready")
}

/// A store with its settings loaded, logged in, after `READY`.
fn app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::nil(), "token".to_owned()),
        cached_ready: None,
    }));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "someone@example.com".to_owned(),
        password: SecretString::from("made up"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app
}

fn act(app: &mut App, action: AppearanceAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Appearance(action),
    )))
}

/// The account's settings of the fixture with `patch` laid over them.
fn account(patch: &UserSettingsPatch) -> UserSettings {
    let mut settings = ready().user_settings;
    settings.apply(patch);
    settings
}

/// Another device changed the account's settings.
fn remote(app: &mut App, patch: &UserSettingsPatch) -> Vec<Effect> {
    app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        account(patch),
    )))
}

/// The account's settings with this synced-preferences snapshot.
fn with_prefs(prefs: &SyncedPreferences) -> UserSettingsPatch {
    UserSettingsPatch {
        synced_preferences: Some(Some(prefs.encode())),
        ..UserSettingsPatch::default()
    }
}

fn writes(effects: &[Effect]) -> Vec<(u64, &UserSettingsPatch)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::WriteUserSettings { seq, patch, .. },
                ..
            } => Some((*seq, &**patch)),
            _ => None,
        })
        .collect()
}

fn saved(effects: &[Effect]) -> Option<&MachineSettings> {
    effects.iter().rev().find_map(|effect| match effect {
        Effect::Persist(PersistOp::SaveMachineSettings(settings)) => Some(settings.as_ref()),
        _ => None,
    })
}

fn synced_sent(patch: &UserSettingsPatch) -> SyncedPreferences {
    SyncedPreferences::decode(
        patch
            .synced_preferences
            .as_ref()
            .expect("a synced member")
            .as_deref()
            .unwrap_or(""),
    )
    .expect("decodes")
}

// --- Themes (spec §6.3) ------------------------------------------------------------------

#[test]
fn effective_theme_for_every_choice_and_scheme() {
    let schemes = [
        SystemScheme::Dark,
        SystemScheme::Light,
        SystemScheme::NoPreference,
    ];
    for scheme in schemes {
        for choice in [Theme::Dark, Theme::DarkLegacy, Theme::Coal, Theme::Light] {
            assert_eq!(
                appearance::effective(choice, scheme),
                choice,
                "{choice:?} is itself under {scheme:?}"
            );
        }
    }
    assert_eq!(
        appearance::effective(Theme::System, SystemScheme::Dark),
        Theme::Dark
    );
    assert_eq!(
        appearance::effective(Theme::System, SystemScheme::Light),
        Theme::Light
    );
    // The original's `systemPrefersDark` starts false and a desktop without a preference
    // matches no `prefers-color-scheme: dark`: light.
    assert_eq!(
        appearance::effective(Theme::System, SystemScheme::NoPreference),
        Theme::Light
    );

    // Through the store: the choice, then the scheme the UI reports.
    let mut app = app();
    assert_eq!(settings_pages::theme_choice(&app), Theme::Dark);
    act(&mut app, AppearanceAction::SetTheme(Theme::System));
    assert_eq!(settings_pages::theme_choice(&app), Theme::System);
    assert_eq!(
        settings_pages::effective_theme(&app, SystemScheme::Light),
        Theme::Light
    );
    assert_eq!(
        settings_pages::effective_theme(&app, SystemScheme::Dark),
        Theme::Dark
    );
}

#[test]
fn theme_sync_on_writes_the_account_and_follows_remote() {
    let mut app = app();
    assert!(
        app.machine
            .settings
            .as_ref()
            .expect("loaded")
            .appearance
            .theme_sync
    );
    let effects = act(&mut app, AppearanceAction::SetTheme(Theme::Light));
    let sent = writes(&effects);
    assert_eq!(sent.len(), 1, "one write through the queue");
    let (seq, patch) = sent[0];
    assert_eq!(patch.theme, Some(Theme::Light));
    assert!(saved(&effects).is_none(), "nothing local is written");
    assert_eq!(settings_pages::theme_choice(&app), Theme::Light, "at once");

    // Another device's choice while ours is on its way: ours is shown until it is answered.
    let coal = UserSettingsPatch {
        theme: Some(Theme::Coal),
        ..UserSettingsPatch::default()
    };
    remote(&mut app, &coal);
    assert_eq!(settings_pages::theme_choice(&app), Theme::Light);
    let light = UserSettingsPatch {
        theme: Some(Theme::Light),
        ..UserSettingsPatch::default()
    };
    app.apply(CoreEvent::Api(ApiResult::UserSettingsWritten {
        seq,
        settings: Box::new(account(&light)),
    }));
    assert_eq!(settings_pages::theme_choice(&app), Theme::Light);
    // Then another device changes it: followed.
    remote(&mut app, &coal);
    assert_eq!(settings_pages::theme_choice(&app), Theme::Coal);
    assert_eq!(
        app.machine
            .settings
            .as_ref()
            .expect("loaded")
            .appearance
            .local_theme,
        Theme::Dark,
        "the local theme is not touched while syncing"
    );
}

#[test]
fn theme_sync_off_writes_local_and_ignores_remote() {
    let mut app = app();
    let coal = UserSettingsPatch {
        theme: Some(Theme::Coal),
        ..UserSettingsPatch::default()
    };
    remote(&mut app, &coal);
    assert_eq!(settings_pages::theme_choice(&app), Theme::Coal);

    // Turning sync off keeps the theme shown (`AccountTheme.setSyncAcrossDevices`).
    let effects = act(&mut app, AppearanceAction::SetThemeSync(false));
    assert!(writes(&effects).is_empty());
    let local = *saved(&effects).expect("written at once").appearance;
    assert!(!local.theme_sync);
    assert_eq!(local.local_theme, Theme::Coal, "the theme shown is kept");
    assert_eq!(settings_pages::theme_choice(&app), Theme::Coal);

    // A choice now is this machine's only.
    let effects = act(&mut app, AppearanceAction::SetTheme(Theme::Light));
    assert!(writes(&effects).is_empty(), "the account is not written");
    assert_eq!(
        saved(&effects).expect("written").appearance.local_theme,
        Theme::Light
    );
    assert_eq!(settings_pages::theme_choice(&app), Theme::Light);

    // Another device's choice is not followed.
    let dark_legacy = UserSettingsPatch {
        theme: Some(Theme::DarkLegacy),
        ..UserSettingsPatch::default()
    };
    remote(&mut app, &dark_legacy);
    assert_eq!(settings_pages::theme_choice(&app), Theme::Light);

    // Sync on again: the account's choice, nothing written to it.
    let effects = act(&mut app, AppearanceAction::SetThemeSync(true));
    assert!(writes(&effects).is_empty());
    assert!(saved(&effects).expect("written").appearance.theme_sync);
    assert_eq!(settings_pages::theme_choice(&app), Theme::DarkLegacy);
}

// --- Zoom, font size, spacing, avatars (spec §7.1, §7.3) ---------------------------------

#[test]
fn zoom_clamps_and_steps_by_ten() {
    // `nextZoomLevel` (`Accessibility.ts:124-132`): to the next multiple of ten.
    for (from, up, to) in [
        (100, true, 110),
        (105, true, 110),
        (110, true, 120),
        (195, true, 200),
        (200, true, 200),
        (100, false, 90),
        (105, false, 100),
        (55, false, 50),
        (50, false, 50),
    ] {
        assert_eq!(appearance::next_zoom(from, up), to, "{from} {up}");
    }

    let mut app = app();
    let zoom = |effects: &[Effect]| saved(effects).expect("written").appearance.zoom;
    assert_eq!(zoom(&act(&mut app, AppearanceAction::ZoomIn)), 110);
    assert_eq!(zoom(&act(&mut app, AppearanceAction::ZoomIn)), 120);
    assert_eq!(zoom(&act(&mut app, AppearanceAction::ZoomReset)), 100);
    for _ in 0..10 {
        act(&mut app, AppearanceAction::ZoomOut);
    }
    assert_eq!(
        app.machine
            .settings
            .as_ref()
            .expect("loaded")
            .appearance
            .zoom,
        50
    );
    let effects = act(&mut app, AppearanceAction::ZoomOut);
    assert!(
        saved(&effects).is_none(),
        "already at the least: nothing changes"
    );
    // The slider's own value is clamped by the local change.
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Local(LocalChange::Zoom(250)),
    )));
    assert_eq!(settings_pages::appearance_page(&app).zoom, 200);
}

#[test]
fn font_size_snaps_to_the_seven_stops() {
    assert_eq!(FONT_SIZE_STOPS, [12, 14, 15, 16, 18, 20, 24]);
    // `getNearestFontSize` (`ScalingTab.tsx:46-57`): the nearest stop, the lower on a tie.
    for (value, stop) in [
        (16.0, 16),
        (12.0, 12),
        (13.0, 12),
        (15.5, 15),
        (17.0, 16),
        (19.0, 18),
        (22.0, 20),
        (23.0, 24),
        (100.0, 24),
        (2.0, 12),
        (f64::NAN, 16),
    ] {
        assert_eq!(appearance::font_size_stop(value), stop, "{value}");
    }
    // `clampFontSize` (`Accessibility.ts:102-105`): 8–48, not a number is 16.
    assert!((appearance::clamp_font_size(100.0) - 48.0).abs() < f64::EPSILON);
    assert!((appearance::clamp_font_size(2.0) - 8.0).abs() < f64::EPSILON);
    assert!((appearance::clamp_font_size(f64::INFINITY) - 16.0).abs() < f64::EPSILON);
    assert!((appearance::clamp_font_size(30.0) - 30.0).abs() < f64::EPSILON);

    // The chat reads the clamped size, the page its stop.
    let mut app = app();
    assert!((settings_pages::message_display(&app).font_size - 16.0).abs() < f32::EPSILON);
    let mut prefs = SyncedPreferences::default();
    prefs.accessibility.font_size = Some(30.0);
    remote(&mut app, &with_prefs(&prefs));
    assert!((settings_pages::message_display(&app).font_size - 30.0).abs() < f32::EPSILON);
    assert_eq!(settings_pages::appearance_page(&app).font_size, 24);
    prefs.accessibility.font_size = Some(400.0);
    remote(&mut app, &with_prefs(&prefs));
    assert!((settings_pages::message_display(&app).font_size - 48.0).abs() < f32::EPSILON);

    // A write is clamped before it is sent.
    let effects = act(&mut app, AppearanceAction::SetFontSize(100.0));
    let sent = writes(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(synced_sent(sent[0].1).accessibility.font_size, Some(48.0));
}

#[test]
fn group_spacing_is_kept_per_mode() {
    assert_eq!(GROUP_SPACING_STOPS, [0, 4, 8, 16, 24]);
    assert_eq!(appearance::group_spacing_stop(16.0), 16);
    assert_eq!(appearance::group_spacing_stop(12.0), 8, "a tie: the lower");
    assert_eq!(appearance::group_spacing_stop(64.0), 24);

    let mut app = app();
    // The defaults: 16 Comfy, 0 Dense (`MessageGroupSpacing.ts:3-4`).
    let page = settings_pages::appearance_page(&app);
    assert!(!page.compact);
    assert_eq!((page.group_spacing, page.group_spacing_default), (16, 16));
    assert!((settings_pages::message_display(&app).group_spacing - 16.0).abs() < f32::EPSILON);
    let dense = UserSettingsPatch {
        message_display_compact: Some(true),
        ..UserSettingsPatch::default()
    };
    remote(&mut app, &dense);
    let page = settings_pages::appearance_page(&app);
    assert_eq!((page.group_spacing, page.group_spacing_default), (0, 0));
    assert!(settings_pages::message_display(&app).group_spacing.abs() < f32::EPSILON);

    // Each mode has its member; a change in Dense writes the Dense member only.
    let effects = act(&mut app, AppearanceAction::SetGroupSpacing(8.0));
    let (seq, patch) = writes(&effects)[0];
    let sent = synced_sent(patch).accessibility;
    assert_eq!(sent.compact_message_group_spacing, Some(8.0));
    assert_eq!(
        sent.message_group_spacing, None,
        "Comfy's is left as it was"
    );
    assert!((settings_pages::message_display(&app).group_spacing - 8.0).abs() < f32::EPSILON);
    let mut answer = SyncedPreferences::default();
    answer.accessibility.compact_message_group_spacing = Some(8.0);
    let mut answered = with_prefs(&answer);
    answered.message_display_compact = Some(true);
    app.apply(CoreEvent::Api(ApiResult::UserSettingsWritten {
        seq,
        settings: Box::new(account(&answered)),
    }));
    // Back in Comfy: Comfy's own spacing.
    let mut comfy = answered.clone();
    comfy.message_display_compact = Some(false);
    remote(&mut app, &comfy);
    assert!((settings_pages::message_display(&app).group_spacing - 16.0).abs() < f32::EPSILON);

    // Clamped to 0–64 on read (`clampMessageGroupSpacing`), not-a-number is the default.
    let mut prefs = SyncedPreferences::default();
    prefs.accessibility.message_group_spacing = Some(100.0);
    prefs.accessibility.compact_message_group_spacing = Some(f64::NAN);
    let values = accessibility::values(Some(&prefs.accessibility));
    assert!((values.message_group_spacing - 64.0).abs() < f64::EPSILON);
    assert!(values.compact_message_group_spacing.abs() < f64::EPSILON);
    prefs.accessibility.message_group_spacing = Some(-3.0);
    prefs.accessibility.compact_message_group_spacing = Some(4.0);
    let values = accessibility::values(Some(&prefs.accessibility));
    assert!(values.message_group_spacing.abs() < f64::EPSILON);
    assert!((values.compact_message_group_spacing - 4.0).abs() < f64::EPSILON);

    // A legacy single spacing (`migrateLegacyMessageGroupSpacing`): at Comfy's default both
    // modes have their defaults, otherwise both take it.
    let mut legacy = SyncedPreferences::default();
    legacy.accessibility.message_group_spacing = Some(16.0);
    let values = accessibility::values(Some(&legacy.accessibility));
    assert!((values.message_group_spacing - 16.0).abs() < f64::EPSILON);
    assert!(values.compact_message_group_spacing.abs() < f64::EPSILON);
    legacy.accessibility.message_group_spacing = Some(4.0);
    let values = accessibility::values(Some(&legacy.accessibility));
    assert!((values.message_group_spacing - 4.0).abs() < f64::EPSILON);
    assert!((values.compact_message_group_spacing - 4.0).abs() < f64::EPSILON);

    // Writing Comfy's member over a legacy block also writes Dense's as it reads, as the
    // original (which writes every member) does; otherwise Dense would follow Comfy.
    let mut app = self::app();
    remote(&mut app, &with_prefs(&legacy));
    let effects = act(&mut app, AppearanceAction::SetGroupSpacing(24.0));
    let sent = synced_sent(writes(&effects)[0].1).accessibility;
    assert_eq!(sent.message_group_spacing, Some(24.0));
    assert_eq!(sent.compact_message_group_spacing, Some(4.0));
    let values = accessibility::values(Some(&sent));
    assert!((values.compact_message_group_spacing - 4.0).abs() < f64::EPSILON);
}

#[test]
fn hide_avatars_only_in_dense() {
    let mut values = AccessibilityValues::default();
    // Comfy always draws avatars; the switch is not on the page.
    assert!(appearance::show_avatars(false, &values));
    values.show_user_avatars_in_compact_mode = true;
    assert!(appearance::show_avatars(false, &values));
    // Dense: "Hide user avatars" is the member's opposite, on by default.
    assert!(appearance::show_avatars(true, &values));
    values.show_user_avatars_in_compact_mode = false;
    assert!(!appearance::show_avatars(true, &values));

    let mut app = app();
    assert_eq!(settings_pages::appearance_page(&app).hide_avatars, None);
    assert!(settings_pages::message_display(&app).show_avatars);
    let dense = UserSettingsPatch {
        message_display_compact: Some(true),
        ..UserSettingsPatch::default()
    };
    remote(&mut app, &dense);
    assert_eq!(
        settings_pages::appearance_page(&app).hide_avatars,
        Some(true)
    );
    assert!(!settings_pages::message_display(&app).show_avatars);
    assert_eq!(
        appearance::hide_avatars_change(false),
        flaxative_core::settings::PrefsChange::ShowUserAvatarsInCompactMode(true)
    );
}

// --- Time and date (spec §7.4) -----------------------------------------------------------

/// `FORMAT_SAMPLE_DATE` (`LanguageTab.tsx:187`): 24 November 2026, 14:30, local.
const SAMPLE: OffsetDateTime = datetime!(2026-11-24 14:30:00 UTC);

fn settings(time_format: TimeFormat, timestamp_format: TimestampFormat) -> TimeSettings {
    TimeSettings {
        time_format,
        timestamp_format,
        ..TimeSettings::default()
    }
}

#[test]
fn time_format_auto_is_twelve_hour() {
    let auto = TimeSettings::default();
    assert!(auto.hour12(), "Auto is en-US's: twelve-hour (spec §15 D5)");
    assert_eq!(format::time(SAMPLE, UtcOffset::UTC, auto), "2:30 PM");
    let twelve = settings(TimeFormat::TwelveHour, TimestampFormat::Auto);
    assert_eq!(format::time(SAMPLE, UtcOffset::UTC, twelve), "2:30 PM");
    let twenty_four = settings(TimeFormat::TwentyFourHour, TimestampFormat::Auto);
    assert_eq!(format::time(SAMPLE, UtcOffset::UTC, twenty_four), "14:30");
    // `resolveHour12`: Auto with ISO 8601 dates is twenty-four-hour, an explicit choice wins.
    let iso = settings(TimeFormat::Auto, TimestampFormat::Iso8601);
    assert!(!iso.hour12());
    assert_eq!(format::time(SAMPLE, UtcOffset::UTC, iso), "14:30");
    let iso_twelve = settings(TimeFormat::TwelveHour, TimestampFormat::Iso8601);
    assert_eq!(format::time(SAMPLE, UtcOffset::UTC, iso_twelve), "02:30 PM");
    // Midnight and noon.
    let midnight = datetime!(2026-11-24 00:05:00 UTC);
    assert_eq!(format::time(midnight, UtcOffset::UTC, auto), "12:05 AM");
    assert_eq!(format::time(midnight, UtcOffset::UTC, twenty_four), "00:05");
    let noon = datetime!(2026-11-24 12:00:00 UTC);
    assert_eq!(format::time(noon, UtcOffset::UTC, auto), "12:00 PM");
    // A site that kept twenty-four-hour times keeps them at Auto, not under a choice.
    let site = auto.with_auto_clock(Clock::TwentyFourHour);
    assert_eq!(format::time(SAMPLE, UtcOffset::UTC, site), "14:30");
    assert_eq!(
        format::time(
            SAMPLE,
            UtcOffset::UTC,
            twelve.with_auto_clock(Clock::TwentyFourHour)
        ),
        "2:30 PM"
    );

    // The page's sample lines (`LanguageTab.tsx:485-506`).
    let app = app();
    let choices = settings_pages::time_format_choices(&app);
    let lines: Vec<(TimeFormat, &str, &str)> = choices
        .iter()
        .map(|choice| (choice.value, choice.label, choice.sample.as_str()))
        .collect();
    assert_eq!(
        lines,
        [
            (TimeFormat::Auto, "Auto", "Regional format: 2:30 PM"),
            (TimeFormat::TwelveHour, "12-hour", "2:30 PM"),
            (TimeFormat::TwentyFourHour, "24-hour", "14:30"),
        ]
    );
}

#[test]
fn date_formats_for_each_choice() {
    let utc = UtcOffset::UTC;
    let auto = TimeSettings::default();
    let iso = settings(TimeFormat::Auto, TimestampFormat::Iso8601);
    let day_first = settings(TimeFormat::Auto, TimestampFormat::DayMonthYear);
    let month_first = settings(TimeFormat::Auto, TimestampFormat::MonthDayYear);

    // `getFormattedDateTime` and the presets' `formatPresetDateTime`.
    assert_eq!(format::date_time(SAMPLE, utc, auto), "11/24/2026, 2:30 PM");
    assert_eq!(format::date_time(SAMPLE, utc, iso), "2026-11-24 14:30");
    assert_eq!(
        format::date_time(SAMPLE, utc, day_first),
        "24/11/2026 2:30 PM"
    );
    assert_eq!(
        format::date_time(SAMPLE, utc, month_first),
        "11/24/2026 2:30 PM"
    );
    let iso_twelve = settings(TimeFormat::TwelveHour, TimestampFormat::Iso8601);
    assert_eq!(
        format::date_time(SAMPLE, utc, iso_twelve),
        "2026-11-24 02:30 PM"
    );
    let day_first_24 = settings(TimeFormat::TwentyFourHour, TimestampFormat::DayMonthYear);
    assert_eq!(
        format::date_time(SAMPLE, utc, day_first_24),
        "24/11/2026 14:30"
    );

    // Two-digit days and months in the presets.
    let march = datetime!(2026-03-05 09:07:00 UTC);
    assert_eq!(format::short_date(march, utc, day_first), "05/03/2026");
    assert_eq!(format::short_date(march, utc, month_first), "03/05/2026");
    assert_eq!(format::short_date(march, utc, iso), "2026-03-05");
    assert_eq!(format::short_date(march, utc, auto), "Mar 5, 2026");

    // The compact form becomes the preset's date and time.
    assert_eq!(
        format::compact_date_time(SAMPLE, utc, auto),
        "11/24/26, 2:30 PM"
    );
    assert_eq!(
        format::compact_date_time(SAMPLE, utc, day_first),
        "24/11/2026 2:30 PM"
    );

    // "Today at" keeps its words, with the preset's time.
    let now = datetime!(2026-11-24 20:00:00 UTC);
    assert_eq!(
        format::relative_date(SAMPLE, now, utc, iso),
        "Today at 14:30"
    );
    let later = datetime!(2026-12-01 20:00:00 UTC);
    assert_eq!(
        format::relative_date(SAMPLE, later, utc, iso),
        "2026-11-24 14:30"
    );
    assert_eq!(
        format::relative_date(SAMPLE, later, utc, auto),
        "11/24/2026, 2:30 PM"
    );

    // `<t:…>` styles: the presets replace the numeric ones only (`formatPresetStyle`).
    assert_eq!(
        format::styled(SAMPLE, utc, Style::ShortDate, day_first),
        "24/11/2026"
    );
    assert_eq!(
        format::styled(SAMPLE, utc, Style::LongTime, iso),
        "14:30:00"
    );
    assert_eq!(
        format::styled(SAMPLE, utc, Style::ShortDateMediumTime, day_first),
        "24/11/2026 2:30:00 PM"
    );
    assert_eq!(
        format::styled(SAMPLE, utc, Style::LongDate, day_first),
        "November 24, 2026"
    );
    assert_eq!(
        format::styled(SAMPLE, utc, Style::LongDateTime, iso),
        "Tuesday, November 24, 2026 at 14:30"
    );

    // The page's sample lines (`LanguageTab.tsx:507-536`).
    let app = app();
    let choices = settings_pages::date_format_choices(&app);
    let lines: Vec<(TimestampFormat, &str, &str)> = choices
        .iter()
        .map(|choice| (choice.value, choice.label, choice.sample.as_str()))
        .collect();
    assert_eq!(
        lines,
        [
            (
                TimestampFormat::Auto,
                "Auto",
                "Regional format: 11/24/2026, 2:30 PM"
            ),
            (TimestampFormat::Iso8601, "ISO 8601", "2026-11-24 14:30"),
            (
                TimestampFormat::DayMonthYear,
                "Day first",
                "24/11/2026 2:30 PM"
            ),
            (
                TimestampFormat::MonthDayYear,
                "Month first",
                "11/24/2026 2:30 PM"
            ),
        ]
    );
}

#[test]
fn a_timestamp_format_the_server_drops_reads_as_auto() {
    // The fork's API description has no `timestamp_format`: its answer may leave it out.
    let mut app = app();
    let effects = app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Write(Box::new(UserSettingsPatch {
            timestamp_format: Some(TimestampFormat::DayMonthYear),
            ..UserSettingsPatch::default()
        })),
    )));
    assert_eq!(
        settings_pages::time_settings(&app).timestamp_format,
        TimestampFormat::DayMonthYear,
        "shown at once"
    );
    let (seq, _) = writes(&effects)[0];
    app.apply(CoreEvent::Api(ApiResult::UserSettingsWritten {
        seq,
        settings: Box::new(ready().user_settings),
    }));
    let time = settings_pages::time_settings(&app);
    assert_eq!(time.timestamp_format, TimestampFormat::Auto);
    assert_eq!(
        format::date_time(SAMPLE, UtcOffset::UTC, time),
        "11/24/2026, 2:30 PM",
        "the en-US form, as before the choice"
    );
}

/// What each site wrote before this task, for the default settings (copied from the sites
/// at the commit this task started from; see the PR for each site's file and line).
#[test]
#[allow(clippy::too_many_lines, reason = "one table of every site's texts")]
fn one_formatter_reproduces_every_existing_text() {
    let auto = TimeSettings::default();
    // The sites that wrote twenty-four-hour times at Auto (message rows, the new-messages
    // bar, embed footers) keep doing so: they disagree with the others and the original.
    let clock24 = auto.with_auto_clock(Clock::TwentyFourHour);
    let west = offset!(-5);
    let evening = datetime!(2026-11-14 23:15:07 UTC); // 18:15:07 on a Saturday, west
    let midnight = datetime!(2026-03-05 00:05:09 UTC); // a Thursday
    let morning = datetime!(2005-01-02 09:03:00 UTC);
    let noon = datetime!(2026-11-14 10:00:00 UTC); // 12:00 at +2
    let east = offset!(+2);

    let cases: Vec<(&str, String, &str)> = vec![
        // `notif_settings::format_date_time` ("Muted until …").
        (
            "mute",
            format::date_time(evening, west, auto),
            "11/14/2026, 6:15 PM",
        ),
        (
            "mute",
            format::date_time(midnight, UtcOffset::UTC, auto),
            "3/5/2026, 12:05 AM",
        ),
        (
            "mute",
            format::date_time(noon, east, auto),
            "11/14/2026, 12:00 PM",
        ),
        // `presence::relative_day_time`'s time and date ("today at …", "Nov 17, 2026 at …").
        ("status", format::time(evening, west, auto), "6:15 PM"),
        (
            "status",
            format::short_date(evening, west, auto),
            "Nov 14, 2026",
        ),
        (
            "status",
            format::time(midnight, UtcOffset::UTC, auto),
            "12:05 AM",
        ),
        // `ast_to_spans::format_timestamp`, every style.
        (
            "t:t",
            format::styled(evening, west, Style::ShortTime, auto),
            "6:15 PM",
        ),
        (
            "t:T",
            format::styled(evening, west, Style::LongTime, auto),
            "6:15:07 PM",
        ),
        (
            "t:d",
            format::styled(evening, west, Style::ShortDate, auto),
            "11/14/2026",
        ),
        (
            "t:D",
            format::styled(evening, west, Style::LongDate, auto),
            "November 14, 2026",
        ),
        (
            "t:f",
            format::styled(evening, west, Style::ShortDateTime, auto),
            "November 14, 2026 at 6:15 PM",
        ),
        (
            "t:F",
            format::styled(evening, west, Style::LongDateTime, auto),
            "Saturday, November 14, 2026 at 6:15 PM",
        ),
        (
            "t:s",
            format::styled(evening, west, Style::ShortDateShortTime, auto),
            "11/14/2026, 6:15 PM",
        ),
        (
            "t:S",
            format::styled(evening, west, Style::ShortDateMediumTime, auto),
            "11/14/2026, 6:15:07 PM",
        ),
        (
            "t:F",
            format::styled(midnight, UtcOffset::UTC, Style::LongDateTime, auto),
            "Thursday, March 5, 2026 at 12:05 AM",
        ),
        // `dividers::new_messages_text`'s time.
        (
            "new",
            format::compact_date_time(evening, west, clock24),
            "11/14/26, 18:15",
        ),
        (
            "new",
            format::compact_date_time(morning, UtcOffset::UTC, clock24),
            "1/2/05, 09:03",
        ),
        // `message_row::model`: the row's time and the edited date.
        ("row", format::time(evening, west, clock24), "18:15"),
        (
            "row",
            format::time(midnight, UtcOffset::UTC, clock24),
            "00:05",
        ),
        (
            "row",
            format::time(morning, UtcOffset::UTC, clock24),
            "09:03",
        ),
        (
            "edited",
            format!(
                "{} {}",
                format::day_label(evening, west),
                format::time(evening, west, clock24)
            ),
            "14 November 2026 18:15",
        ),
        // `day_separator::label`.
        ("day", format::day_label(evening, west), "14 November 2026"),
        (
            "day",
            format::day_label(midnight, UtcOffset::UTC),
            "5 March 2026",
        ),
        // `embed::footer_time`.
        (
            "footer",
            format::relative_date(evening, datetime!(2026-11-15 01:00:00 UTC), west, clock24),
            "Today at 18:15",
        ),
        (
            "footer",
            format::relative_date(evening, datetime!(2026-11-15 06:00:00 UTC), west, clock24),
            "Yesterday at 18:15",
        ),
        (
            "footer",
            format::relative_date(evening, datetime!(2026-11-20 06:00:00 UTC), west, clock24),
            "11/14/2026, 18:15",
        ),
        // `selectors::profile`'s local time of a profile (`time::format::time` with the
        // account's settings, #1213).
        ("profile", format::time(evening, west, auto), "6:15 PM"),
    ];
    let wrong: Vec<String> = cases
        .iter()
        .filter(|(_, got, want)| got != want)
        .map(|(site, got, want)| format!("{site}: got {got:?}, want {want:?}"))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");

    // An instant shifted out of range is written in UTC, never a panic (server data).
    let end = datetime!(9999-12-31 23:30:00 UTC);
    assert_eq!(
        format::date_time(end, offset!(+2), auto),
        "12/31/9999, 11:30 PM"
    );
}

// --- Accessibility (spec §10) ------------------------------------------------------------

#[test]
fn reduced_motion_from_sync_and_override() {
    let mut local = AccessibilityLocal::default();
    // Syncing (the default): the system's answer.
    let motion = accessibility::reduced_motion(&local, Some(true));
    assert!(motion.active);
    assert_eq!(motion.source, ReducedMotionSource::System);
    assert!(!accessibility::reduced_motion(&local, Some(false)).active);
    // The manual switch does nothing while syncing.
    local.reduced_motion = true;
    assert!(!accessibility::reduced_motion(&local, Some(false)).active);
    // Not syncing: the manual switch.
    local.sync_reduced_motion = false;
    let motion = accessibility::reduced_motion(&local, Some(false));
    assert!(motion.active);
    assert_eq!(motion.source, ReducedMotionSource::Manual);
    // No system answer: the sync switch is off and disabled, the manual one decides.
    let mut local = AccessibilityLocal::default();
    let motion = accessibility::reduced_motion(&local, None);
    assert!(!motion.active);
    assert!(!motion.sync_available);
    assert!(!motion.syncing);
    assert_eq!(motion.source, ReducedMotionSource::Manual);
    local.reduced_motion = true;
    assert!(accessibility::reduced_motion(&local, None).active);

    // Through the store's local table.
    let mut app = app();
    assert!(!settings_pages::motion(&app, Some(false)).reduced_motion);
    assert!(settings_pages::motion(&app, Some(true)).reduced_motion);
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Local(LocalChange::SyncReducedMotion(false)),
    )));
    assert!(!settings_pages::motion(&app, Some(true)).reduced_motion);
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Local(LocalChange::ReducedMotion(true)),
    )));
    assert!(settings_pages::motion(&app, Some(false)).reduced_motion);
}

#[test]
fn animation_under_reduced_motion_follows_the_originals_table() {
    let inputs = MotionInputs::default();
    assert_eq!(inputs.animate_stickers, StickerAnimation::Always);
    // Without reduced motion: the account's switches as they are.
    let calm = accessibility::motion(inputs);
    assert_eq!(
        calm,
        Motion {
            reduced_motion: false,
            animate_emoji: true,
            gif_auto_play: true,
            animate_stickers: StickerAnimation::Always,
            emoji_overrides_reduced_motion: false,
            gif_overrides_reduced_motion: false,
            sticker_overrides_reduced_motion: false,
        }
    );
    // Reduced motion: emoji and GIFs stop, stickers animate on interaction only.
    let reduced = MotionInputs {
        reduced_motion: true,
        ..inputs
    };
    let motion = accessibility::motion(reduced);
    assert!(!motion.animate_emoji);
    assert!(!motion.gif_auto_play);
    assert_eq!(motion.animate_stickers, StickerAnimation::OnInteraction);
    // "Never" stays never; "On interaction" stays.
    for kept in [StickerAnimation::Never, StickerAnimation::OnInteraction] {
        let motion = accessibility::motion(MotionInputs {
            animate_stickers: kept,
            ..reduced
        });
        assert_eq!(motion.animate_stickers, kept);
    }
    // Kept under reduced motion: the account's switch again, and the override is reported.
    let kept = accessibility::motion(MotionInputs {
        keep_emoji: true,
        keep_gif: true,
        keep_stickers: true,
        ..reduced
    });
    assert!(kept.animate_emoji && kept.gif_auto_play);
    assert_eq!(kept.animate_stickers, StickerAnimation::Always);
    assert!(kept.emoji_overrides_reduced_motion);
    assert!(kept.gif_overrides_reduced_motion);
    assert!(kept.sticker_overrides_reduced_motion);
    // An override is reported only when the switch is on.
    let off = accessibility::motion(MotionInputs {
        animate_emoji: false,
        keep_emoji: true,
        ..reduced
    });
    assert!(!off.animate_emoji && !off.emoji_overrides_reduced_motion);

    // The switches' writes (`resolveAnimateEmojiRequest` and the two after it).
    assert_eq!(
        accessibility::animate_emoji_request(inputs, false),
        MotionWrite {
            animate_emoji: Some(false),
            ..MotionWrite::default()
        }
    );
    assert_eq!(
        accessibility::animate_emoji_request(reduced, true),
        MotionWrite {
            animate_emoji: Some(true),
            keep_emoji: Some(true),
            ..MotionWrite::default()
        }
    );
    assert_eq!(
        accessibility::animate_emoji_request(reduced, false),
        MotionWrite {
            keep_emoji: Some(false),
            ..MotionWrite::default()
        },
        "turning it off under reduced motion only drops the keep"
    );
    assert_eq!(
        accessibility::gif_auto_play_request(reduced, true),
        MotionWrite {
            gif_auto_play: Some(true),
            keep_gif: Some(true),
            ..MotionWrite::default()
        }
    );
    assert_eq!(
        accessibility::animate_stickers_request(reduced, StickerAnimation::Never),
        MotionWrite {
            animate_stickers: Some(StickerAnimation::Never),
            keep_stickers: Some(false),
            ..MotionWrite::default()
        }
    );
    assert_eq!(
        accessibility::animate_stickers_request(reduced, StickerAnimation::Always),
        MotionWrite {
            animate_stickers: Some(StickerAnimation::Always),
            keep_stickers: Some(true),
            ..MotionWrite::default()
        }
    );
    let patch = accessibility::animate_emoji_request(reduced, true).patch();
    assert_eq!(patch.animate_emoji, Some(true));

    // Through the store: the account's switches.
    let mut app = app();
    remote(
        &mut app,
        &UserSettingsPatch {
            animate_stickers: Some(1),
            gif_auto_play: Some(false),
            ..UserSettingsPatch::default()
        },
    );
    let motion = settings_pages::motion(&app, Some(false));
    assert!(motion.animate_emoji);
    assert!(!motion.gif_auto_play);
    assert_eq!(motion.animate_stickers, StickerAnimation::OnInteraction);
    assert!(!settings_pages::motion(&app, Some(true)).animate_emoji);
}

/// Settings plan Task 19: the three "keep … under reduced motion" switches live in the
/// `[accessibility]` table and reach the animation table, so turning "Play animated emojis"
/// (and the GIF and sticker equivalents) on under reduced motion keeps them playing.
#[test]
fn keep_switches_reach_the_animation_table_under_reduced_motion() {
    let mut app = app();
    let local_change = |app: &mut App, change| {
        app.apply(CoreEvent::User(UserAction::Settings(
            SettingsAction::Local(change),
        )))
    };
    // Reduced motion from the system: everything stops, nothing is kept.
    let inputs = settings_pages::motion_inputs(&app, Some(true));
    assert!(!inputs.keep_emoji && !inputs.keep_gif && !inputs.keep_stickers);
    let motion = settings_pages::motion(&app, Some(true));
    assert!(!motion.animate_emoji && !motion.gif_auto_play);
    assert_eq!(motion.animate_stickers, StickerAnimation::OnInteraction);

    // What the three switches write under reduced motion, applied: the account's part and
    // the table's part.
    let write = accessibility::animate_emoji_request(inputs, true);
    assert_eq!(write.keep_emoji, Some(true));
    local_change(&mut app, LocalChange::KeepAnimatedEmoji(true));
    let motion = settings_pages::motion(&app, Some(true));
    assert!(motion.animate_emoji, "kept playing");
    assert!(motion.emoji_overrides_reduced_motion);
    assert!(!motion.gif_auto_play, "the GIF switch is its own");

    local_change(&mut app, LocalChange::KeepGifAutoPlay(true));
    local_change(&mut app, LocalChange::KeepStickerAnimation(true));
    let motion = settings_pages::motion(&app, Some(true));
    assert!(motion.gif_auto_play && motion.gif_overrides_reduced_motion);
    assert_eq!(motion.animate_stickers, StickerAnimation::Always);
    assert!(motion.sticker_overrides_reduced_motion);

    // Without reduced motion the keeps change nothing.
    let calm = settings_pages::motion(&app, Some(false));
    assert!(!calm.emoji_overrides_reduced_motion && !calm.gif_overrides_reduced_motion);

    // Turning one off again under reduced motion drops only its keep.
    let inputs = settings_pages::motion_inputs(&app, Some(true));
    assert_eq!(
        accessibility::animate_emoji_request(inputs, false).keep_emoji,
        Some(false)
    );
    local_change(&mut app, LocalChange::KeepAnimatedEmoji(false));
    let motion = settings_pages::motion(&app, Some(true));
    assert!(!motion.animate_emoji);
    assert!(motion.gif_auto_play, "the GIF keep stays");

    // The table stores them, under the appended keys, and reads them back.
    let local = settings_pages::accessibility_local(&app);
    assert!(!local.keep_animated_emoji && local.keep_gif_auto_play && local.keep_sticker_animation);
    let stored = local.stored();
    let mut read = AccessibilityLocal::default();
    read.apply_stored(stored);
    assert_eq!(read, local);
}

#[test]
fn dm_preview_mode_decides_the_row_text() {
    let text = DmLastMessage::Text {
        mine: false,
        author: "Alice",
        content: "first line\nsecond line",
    };
    // The whole Markdown: the row draws it on one line (`DMListItem.tsx:255-276`).
    let shown = Some(DmPreviewText {
        prefix: "Alice: ".to_owned(),
        text: "first line\nsecond line".to_owned(),
        italic: false,
        markdown: true,
    });
    // All: always; unread only: when unread; never: never.
    assert_eq!(
        accessibility::dm_preview(DmPreview::All, false, text),
        shown
    );
    assert_eq!(
        accessibility::dm_preview(DmPreview::UnreadOnly, true, text),
        shown
    );
    assert_eq!(
        accessibility::dm_preview(DmPreview::UnreadOnly, false, text),
        None
    );
    assert_eq!(
        accessibility::dm_preview(DmPreview::Never, true, text),
        None
    );
    // The user's own message, an attachment only, a system message, nothing.
    let mine = DmLastMessage::Text {
        mine: true,
        author: "Me",
        content: "hello",
    };
    assert_eq!(
        accessibility::dm_preview(DmPreview::All, false, mine),
        Some(DmPreviewText {
            prefix: "You: ".to_owned(),
            text: "hello".to_owned(),
            italic: false,
            markdown: true,
        })
    );
    let attachment = DmLastMessage::Attachments {
        mine: false,
        author: "Alice",
    };
    assert_eq!(
        accessibility::dm_preview(DmPreview::All, false, attachment),
        Some(DmPreviewText {
            prefix: "Alice: ".to_owned(),
            text: "Sent an attachment".to_owned(),
            italic: true,
            markdown: false,
        })
    );
    let system = DmLastMessage::System("Alice started a call.");
    assert_eq!(
        accessibility::dm_preview(DmPreview::All, false, system),
        Some(DmPreviewText {
            prefix: String::new(),
            text: "Alice started a call".to_owned(),
            italic: false,
            markdown: false,
        })
    );
    assert_eq!(
        accessibility::dm_preview(DmPreview::All, false, DmLastMessage::None),
        None
    );
    // The default on the desktop is never (no block at all).
    assert_eq!(
        settings_pages::accessibility(&app()).dm_message_preview_mode,
        DmPreview::Never
    );
}

#[test]
fn join_behaviour_double_click_and_confirm() {
    let mut values = AccessibilityValues::default();
    let click = |values: &AccessibilityValues, click, connected, can| {
        accessibility::voice_row_click(values, click, connected, can)
    };
    // The default: a click joins, a double click too (and never asks).
    assert_eq!(
        click(&values, RowClick::Single, false, true),
        VoiceRowOutcome::Join
    );
    assert_eq!(
        click(&values, RowClick::Double, false, true),
        VoiceRowOutcome::Join
    );
    // Connected here, or not allowed to connect: a click opens the channel.
    assert_eq!(
        click(&values, RowClick::Single, true, true),
        VoiceRowOutcome::Open
    );
    assert_eq!(
        click(&values, RowClick::Single, false, false),
        VoiceRowOutcome::Open
    );
    assert_eq!(
        click(&values, RowClick::Double, true, true),
        VoiceRowOutcome::Nothing
    );
    assert_eq!(
        click(&values, RowClick::Double, false, false),
        VoiceRowOutcome::Nothing
    );
    // "Confirm before joining voice channels": a click asks; a double click does not.
    values.confirm_before_joining_voice_channels = true;
    assert_eq!(
        click(&values, RowClick::Single, false, true),
        VoiceRowOutcome::Confirm
    );
    assert_eq!(
        click(&values, RowClick::Double, false, true),
        VoiceRowOutcome::Join
    );
    assert_eq!(accessibility::confirm_join_switch(&values), (true, false));
    // "Require double-click": a click opens, a double click joins without asking, and the
    // confirm switch shows off and disabled.
    values.voice_channel_join_requires_double_click = true;
    assert_eq!(
        click(&values, RowClick::Single, false, true),
        VoiceRowOutcome::Open
    );
    assert_eq!(
        click(&values, RowClick::Double, false, true),
        VoiceRowOutcome::Join
    );
    assert_eq!(accessibility::confirm_join_switch(&values), (false, true));
}

/// "Developer mode" (Settings plan Task 20, spec §12): the account's `developer_mode`, as
/// shown (a change on its way included), written through the queue, and another device's
/// change followed.
#[test]
fn developer_mode_follows_the_account() {
    let mut app = app();
    assert!(
        !app.user_settings.developer_mode(),
        "off when the account says nothing"
    );
    let effects = app.apply(CoreEvent::User(UserAction::Settings(
        flaxative_core::settings::developer_mode_change(true),
    )));
    assert!(app.user_settings.developer_mode(), "shown at once");
    let sent = writes(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1.developer_mode, Some(true));
    assert_eq!(
        *sent[0].1,
        UserSettingsPatch {
            developer_mode: Some(true),
            ..UserSettingsPatch::default()
        },
        "the one member"
    );
    let seq = sent[0].0;
    app.apply(CoreEvent::Api(ApiResult::UserSettingsWritten {
        seq,
        settings: Box::new(account(&UserSettingsPatch {
            developer_mode: Some(true),
            ..UserSettingsPatch::default()
        })),
    }));
    assert!(app.user_settings.developer_mode());
    // Another device turns it off.
    remote(
        &mut app,
        &UserSettingsPatch {
            developer_mode: Some(false),
            ..UserSettingsPatch::default()
        },
    );
    assert!(!app.user_settings.developer_mode());
}
