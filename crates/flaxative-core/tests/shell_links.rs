//! `fluxer://` and `flaxative://` links (Desktop shell plan, Task 10; spec §10.3, §12): the
//! original's validation (`D/DeepLinks.ts:15-138`), its routes
//! (`feat/navigation/utils/DeepLinkUtils.ts:78-124`, `UserSettingsDeepLinks.ts`), and what the
//! running client does with a link, driven only through `App::apply`.

use std::time::Duration;

use flaxative_core::notif_settings::Clock;
use flaxative_core::shell::links::{self, DUPLICATE_WINDOW, DeepLink, LinkError, MAX_LINK_BYTES};
use flaxative_core::shell::{InstanceMessage, ShellAction, ShellEvent};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, LocalSettings, PersistResult,
    ProfileTab, SettingsTab, UserAction, WindowCommand,
};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, Timestamp, WellKnown};
use proptest::prelude::*;
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// Guild of the `READY` fixture.
const GUILD: Snowflake = Snowflake(1_554_245_923_565_993_985);
/// Guild text channel "general" of the `READY` fixture.
const TEXT: Snowflake = Snowflake(1_554_245_923_565_993_984);
/// DM of the `READY` fixture.
const DM: Snowflake = Snowflake(1_554_246_065_299_914_752);
/// Another member of the `READY` fixture.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const MESSAGE: Snowflake = Snowflake(1_554_250_000_000_000_100);

const NOW_MS: i64 = 1_790_000_000_000;

fn at(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(millis).expect("timestamp")
}

fn ready() -> ReadyPayload {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

/// A store whose settings are loaded, logged out.
fn logged_out() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings: LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned()),
        cached_ready: None,
    }));
    app
}

/// Logs the store in; returns the effects of each step.
fn log_in(app: &mut App) -> Vec<Effect> {
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    let mut effects = app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    effects.extend(app.apply(CoreEvent::Api(ApiResult::Discover(well_known))));
    effects.extend(app.apply(CoreEvent::Api(ApiResult::Login(login))));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    effects.extend(app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready())))));
    effects
}

/// A logged-in store, its clock fixed (a logged-out store reads the system clock: logging
/// out resets the notification settings, and their clock with them).
fn logged_in() -> App {
    let mut app = logged_out();
    log_in(&mut app);
    app.notif_settings.set_clock(Clock::Fixed(at(NOW_MS)));
    app
}

fn link(url: &str) -> CoreEvent {
    CoreEvent::User(UserAction::Shell(ShellAction::Link(url.to_owned())))
}

fn second_launch(url: &str) -> CoreEvent {
    CoreEvent::Shell(ShellEvent::Instance(InstanceMessage::OpenUrl(
        url.to_owned(),
    )))
}

fn raises(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|effect| matches!(effect, Effect::Window(WindowCommand::Raise)))
        .count()
}

#[test]
fn routes_accepted() {
    let cases: Vec<(&str, DeepLink)> = vec![
        (
            "fluxer://invite/forked",
            DeepLink::Invite("forked".to_owned()),
        ),
        (
            "flaxative://invite/w33k-end",
            DeepLink::Invite("w33k-end".to_owned()),
        ),
        (
            "FLUXER://invite/forked",
            DeepLink::Invite("forked".to_owned()),
        ),
        (
            "fluxer:///invite/forked",
            DeepLink::Invite("forked".to_owned()),
        ),
        (
            "fluxer://-/invite/forked",
            DeepLink::Invite("forked".to_owned()),
        ),
        (
            "fluxer:invite/forked",
            DeepLink::Invite("forked".to_owned()),
        ),
        (
            "fluxer://invite/forked/login",
            DeepLink::Invite("forked".to_owned()),
        ),
        (
            "fluxer://invite/forked?login=1",
            DeepLink::Invite("forked".to_owned()),
        ),
        ("fluxer://users/1554240000000000002", DeepLink::User(ADA)),
        (
            "flaxative://users/1554240000000000002/",
            DeepLink::User(ADA),
        ),
        ("fluxer://channels/@me", DeepLink::Dms),
        ("fluxer://channels/@me/", DeepLink::Dms),
        (
            "fluxer://channels/@me/1554246065299914752",
            DeepLink::Channel {
                guild: None,
                channel: DM,
                message: None,
            },
        ),
        (
            "fluxer://channels/@me/1554246065299914752/1554250000000000100",
            DeepLink::Channel {
                guild: None,
                channel: DM,
                message: Some(MESSAGE),
            },
        ),
        (
            "fluxer://channels/1554245923565993985/1554245923565993984",
            DeepLink::Channel {
                guild: Some(GUILD),
                channel: TEXT,
                message: None,
            },
        ),
        (
            "flaxative://channels/1554245923565993985/1554245923565993984/1554250000000000100",
            DeepLink::Channel {
                guild: Some(GUILD),
                channel: TEXT,
                message: Some(MESSAGE),
            },
        ),
        (
            "fluxer://settings/user?tab=voice_video",
            DeepLink::Settings(SettingsTab::VoiceVideo),
        ),
        (
            "fluxer://settings/user/?tab=keybinds&section=global-shortcuts",
            DeepLink::Settings(SettingsTab::Keybinds),
        ),
        (
            "flaxative://settings/user?tab=desktop_settings",
            DeepLink::Settings(SettingsTab::DesktopSettings),
        ),
        (
            "fluxer://settings/user?tab=account_security",
            DeepLink::Settings(SettingsTab::AccountSecurity),
        ),
        // Valid links that go nowhere the client has: the window is raised, nothing more.
        ("fluxer://gift/abc", DeepLink::Unknown),
        ("fluxer://theme/abc", DeepLink::Unknown),
        ("fluxer://", DeepLink::Unknown),
        ("fluxer://channels", DeepLink::Unknown),
        ("fluxer://channels/1554245923565993985", DeepLink::Unknown),
        ("fluxer://channels/abc/def", DeepLink::Unknown),
        ("fluxer://channels/1/2/3/4", DeepLink::Unknown),
        ("fluxer://users/ada", DeepLink::Unknown),
        ("fluxer://invite/", DeepLink::Unknown),
        ("fluxer://invite/a%2Fb", DeepLink::Unknown),
        ("fluxer://settings/user", DeepLink::Unknown),
        ("fluxer://settings/user?tab=nope", DeepLink::Unknown),
        (
            "fluxer://settings/user?tab=client_developer_settings",
            DeepLink::Unknown,
        ),
        (
            "fluxer://settings/user?tab=appearance&section=a.b",
            DeepLink::Unknown,
        ),
        ("fluxer://settings/other?tab=appearance", DeepLink::Unknown),
    ];
    for (url, expected) in cases {
        assert_eq!(links::parse(url), Ok(expected.clone()), "{url}");
    }
}

#[test]
fn rejections() {
    let designating = [
        "api",
        "apibase",
        "apiendpoint",
        "domain",
        "endpoint",
        "gateway",
        "host",
        "instance",
        "instancekey",
        "origin",
    ];
    // Every case and separator variant of each key, as the host and as a query key.
    for key in designating {
        let mut variants = vec![key.to_owned(), key.to_uppercase()];
        let mut capitalised = key.to_owned();
        capitalised[..1].make_ascii_uppercase();
        variants.push(capitalised);
        if key.len() > 3 {
            let (head, tail) = key.split_at(3);
            for separator in ["_", "-", ".", "%20", "+"] {
                variants.push(format!("{head}{separator}{tail}"));
                variants.push(format!("{}{separator}{}", head.to_uppercase(), tail));
            }
        }
        variants.push(format!("%{:02X}{}", key.as_bytes()[0], &key[1..]));
        for variant in variants {
            for url in [
                format!("fluxer://invite/forked?{variant}=evil.example"),
                format!("fluxer://invite/forked?login=1&{variant}=evil.example"),
                format!("flaxative://channels/@me?{variant}="),
                format!("fluxer://invite/forked#x?{variant}=evil.example"),
            ] {
                assert_eq!(
                    links::parse(&url),
                    Err(LinkError::DesignatesInstance),
                    "{url}"
                );
            }
            if !variant.contains('%') && !variant.contains('+') {
                let url = format!("fluxer://{variant}/invite/forked");
                assert_eq!(
                    links::parse(&url),
                    Err(LinkError::DesignatesInstance),
                    "{url}"
                );
            }
        }
    }
    // A key that only contains a designating word is not one.
    assert!(links::parse("fluxer://invite/forked?hostname_hint=1").is_ok());

    for character in [
        '"', '\'', '<', '>', '\\', '|', '\t', '\r', '\n', '\0', '\u{7f}', '\u{85}',
    ] {
        let url = format!("fluxer://invite/for{character}ked");
        assert_eq!(
            links::parse(&url),
            Err(LinkError::ForbiddenCharacter),
            "{url:?}"
        );
    }

    let long = format!("fluxer://invite/{}", "a".repeat(MAX_LINK_BYTES));
    assert_eq!(links::parse(&long), Err(LinkError::TooLong));
    let exactly = format!(
        "fluxer://invite/{}",
        "a".repeat(MAX_LINK_BYTES - "fluxer://invite/".len())
    );
    assert_eq!(exactly.len(), MAX_LINK_BYTES);
    assert_eq!(links::parse(&exactly), Ok(DeepLink::Unknown));

    for url in [
        "https://fluxer.forked.io/invite/forked",
        "http://invite/forked",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "fluxerx://invite/forked",
        "flux://invite/forked",
        "fluxer",
        "fluxer:",
        "",
        " fluxer://invite/forked",
    ] {
        assert_eq!(links::parse(url), Err(LinkError::Scheme), "{url:?}");
    }

    for url in [
        "fluxer://user:secret@invite/forked",
        "fluxer://token@invite/forked",
        "fluxer://invite:443/forked",
        "fluxer://[::1/invite",
    ] {
        assert_eq!(links::parse(url), Err(LinkError::Malformed), "{url}");
    }
}

#[test]
fn errors_and_links_print_the_kind_only() {
    for error in [
        LinkError::TooLong,
        LinkError::Scheme,
        LinkError::ForbiddenCharacter,
        LinkError::DesignatesInstance,
        LinkError::Malformed,
    ] {
        assert!(!error.to_string().is_empty());
    }
    assert_eq!(DeepLink::Invite("x".to_owned()).kind(), "invite");
    assert_eq!(DeepLink::User(ADA).kind(), "user");
    assert_eq!(DeepLink::Dms.kind(), "dms");
    assert_eq!(DeepLink::Settings(SettingsTab::Keybinds).kind(), "settings");
    assert_eq!(DeepLink::Unknown.kind(), "unknown");
}

#[test]
fn no_url_text_in_debug() {
    let secret = "s3cretc0de";
    let url = format!("fluxer://invite/{secret}");
    let parsed = links::parse(&url).expect("invite");
    assert!(!format!("{parsed:?}").contains(secret), "{parsed:?}");
    let channel = links::parse(
        "fluxer://channels/1554245923565993985/1554245923565993984/1554250000000000100",
    )
    .expect("channel");
    let printed = format!("{channel:?}");
    assert!(!printed.contains("1554245923565993984"), "{printed}");
    for event in [link(&url), second_launch(&url)] {
        assert!(!format!("{event:?}").contains(secret), "{event:?}");
    }
    let error = links::parse(&format!("fluxer://invite/{secret}?instance=evil")).unwrap_err();
    assert!(!format!("{error:?} {error}").contains(secret));
    assert!(!format!("{error:?} {error}").contains("evil"));

    // The store's state after a link while logged out keeps the link, never prints it.
    let mut app = logged_out();
    app.apply(link(&url));
    assert!(
        !format!("{:?}", app.machine.shell).contains(secret),
        "{:?}",
        app.machine.shell
    );
}

#[test]
fn invite_opens_modal_never_joins() {
    let mut app = logged_in();
    let effects = app.apply(link("fluxer://invite/forked"));
    assert_eq!(raises(&effects), 1, "{effects:?}");
    assert_eq!(
        app.invites.modal.as_ref().map(|modal| modal.code.as_str()),
        Some("forked")
    );
    assert_eq!(app.ui.selected_guild, None, "the home, as the original");
    for effect in &effects {
        assert!(
            !matches!(
                effect,
                Effect::Api {
                    req: ApiRequest::AcceptInvite { .. },
                    ..
                }
            ),
            "never joins: {effects:?}"
        );
    }
}

#[test]
fn routes_go_to_existing_actions() {
    let mut app = logged_in();
    app.apply(second_launch(
        "fluxer://channels/1554245923565993985/1554245923565993984/1554250000000000100",
    ));
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, Some(TEXT));

    let mut app = logged_in();
    app.apply(link("fluxer://channels/@me/1554246065299914752"));
    assert_eq!(app.ui.selected_guild, None);
    assert_eq!(app.ui.selected_channel, Some(DM));

    let mut app = logged_in();
    app.apply(link("fluxer://settings/user?tab=keybinds"));
    assert_eq!(app.ui.settings, Some(SettingsTab::Keybinds));

    let mut app = logged_in();
    app.apply(link("fluxer://users/1554240000000000002"));
    let modal = app.profiles.modal.as_ref().expect("profile modal");
    assert_eq!(modal.user_id, ADA);
    assert_eq!(modal.tab, ProfileTab::Overview);

    // Unknown: raised, nothing else.
    let mut app = logged_in();
    let before = (
        app.ui.selected_guild,
        app.ui.selected_channel,
        app.ui.settings,
    );
    let effects = app.apply(link("fluxer://gift/abc"));
    assert_eq!(raises(&effects), 1);
    assert_eq!(
        (
            app.ui.selected_guild,
            app.ui.selected_channel,
            app.ui.settings
        ),
        before
    );

    // Refused: nothing at all, not even a raise.
    let effects = app.apply(link("fluxer://invite/forked?instance=evil.example"));
    assert!(effects.is_empty(), "{effects:?}");
    assert!(app.invites.modal.is_none());
    assert_eq!(
        app.session.instance.as_str(),
        "https://fluxer.forked.io/",
        "a link never changes the instance"
    );
}

#[test]
fn duplicate_suppressed() {
    let mut app = logged_in();
    let url = "fluxer://settings/user?tab=keybinds";
    assert_eq!(raises(&app.apply(link(url))), 1);
    app.apply(CoreEvent::User(UserAction::CloseSettings));

    // The same link again within 1.5 s, by either path or either scheme: dropped.
    app.notif_settings
        .set_clock(Clock::Fixed(at(NOW_MS + 1_499)));
    assert!(app.apply(second_launch(url)).is_empty());
    assert!(
        app.apply(link("flaxative://settings/user?tab=keybinds"))
            .is_empty()
    );
    assert_eq!(app.ui.settings, None);

    // Another link is not a duplicate.
    assert_eq!(raises(&app.apply(link("fluxer://channels/@me"))), 1);

    // After the window, the same link runs again.
    let mut app = logged_in();
    app.apply(link(url));
    app.apply(CoreEvent::User(UserAction::CloseSettings));
    let later = NOW_MS + i64::try_from(DUPLICATE_WINDOW.as_millis()).expect("ms");
    app.notif_settings.set_clock(Clock::Fixed(at(later)));
    assert_eq!(raises(&app.apply(link(url))), 1);
    assert_eq!(app.ui.settings, Some(SettingsTab::Keybinds));
    assert_eq!(DUPLICATE_WINDOW, Duration::from_millis(1_500));
}

#[test]
fn pending_link_runs_after_login() {
    let mut app = logged_out();
    // Two links while logged out: the last one is kept.
    let effects = app.apply(link("fluxer://settings/user?tab=appearance"));
    assert_eq!(raises(&effects), 1);
    assert_eq!(app.ui.settings, None);
    app.apply(second_launch("fluxer://channels/@me/1554246065299914752"));
    // An unknown route is not kept over it.
    app.apply(link("fluxer://gift/abc"));
    assert_eq!(app.ui.selected_channel, None);

    log_in(&mut app);
    assert_eq!(app.ui.selected_guild, None);
    assert_eq!(app.ui.selected_channel, Some(DM));
    assert_eq!(app.ui.settings, None, "the earlier link was replaced");

    // It ran once: a logout and a new login do not run it again.
    app.apply(CoreEvent::User(UserAction::SelectChannel(TEXT)));
    app.apply(CoreEvent::User(UserAction::Logout));
    log_in(&mut app);
    assert_ne!(app.ui.selected_channel, Some(DM));
}

proptest! {
    #[test]
    fn arbitrary_link_never_panics(text in any::<String>()) {
        let _ = links::parse(&text);
        let _ = links::parse(&format!("fluxer://{text}"));
        let _ = links::parse(&format!("flaxative:{text}"));
    }

    #[test]
    fn arbitrary_link_through_the_store_never_panics(path in "[ -~]{0,64}") {
        let mut app = logged_in();
        let _ = app.apply(link(&format!("fluxer://{path}")));
        let _ = app.apply(second_launch(&format!("flaxative://channels/{path}")));
    }
}
