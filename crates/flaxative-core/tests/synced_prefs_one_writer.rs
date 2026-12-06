//! One writer of the synced preferences (#1212): the pickers' members (emoji and sticker use,
//! favourites, skin tone, GIF favourites, soundboard favourites) and the chat settings'
//! `sanitize_urls` go through the settings queue with the accessibility and privacy members,
//! so every write of the snapshot carries the base it was built on and none can revert
//! another. [`only_the_queue_writes_the_synced_preferences`] keeps it so.

use std::collections::VecDeque;
use std::time::Duration;

use flaxative_core::chat::{ChatSettingChange, EmojiRef};
use flaxative_core::settings::{PrefsChange, SettingsAction};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    UserAction,
};
use fluxer_proto::models::UserSettings;
use fluxer_proto::prefs::SyncedPreferences;
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, WellKnown};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const PREFS: &str = include_str!("../../../fixtures/prefs/synced_preferences.b64");

/// The expressions' debounce and the queue's spacing: the only timers this test fires.
const PREFS_DEBOUNCE: Duration = Duration::from_millis(1500);
const SPACING: Duration = Duration::from_millis(500);

fn logged_in_with(prefs: &str) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let mut ready = frame["d"].clone();
    ready["user_settings"]["synced_preferences"] = json!(prefs);
    let ready: ReadyPayload = serde_json::from_value(ready).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

fn decode(encoded: &str) -> SyncedPreferences {
    SyncedPreferences::decode(encoded).expect("snapshot")
}

/// What the account holds on a fake server that checks the base as the real one does
/// (`UserAccountSettingsService.ts:295-303`): a synced write that names a base is refused
/// with `SYNCED_PREFERENCES_CONFLICT` unless the base is the stored snapshot; one without a
/// base is taken as it is.
struct Server {
    prefs: String,
    /// Every synced write it received carried a base.
    hashless_writes: usize,
}

impl Server {
    fn take(&mut self, req: &ApiRequest) -> Option<Result<ApiResult, CoreError>> {
        match req {
            ApiRequest::WriteUserSettings {
                seq,
                patch,
                prefs_base,
            } => {
                if let Some(next) = &patch.synced_preferences {
                    match prefs_base {
                        Some(base) if base.0 != decode(&self.prefs).to_bytes() => {
                            return Some(Err(CoreError::Http {
                                status: 409,
                                code: Some("SYNCED_PREFERENCES_CONFLICT".to_owned()),
                                message: "conflict".to_owned(),
                            }));
                        }
                        Some(_) => {}
                        None => self.hashless_writes += 1,
                    }
                    next.clone().unwrap_or_default().clone_into(&mut self.prefs);
                }
                Some(Ok(ApiResult::UserSettingsWritten {
                    seq: *seq,
                    settings: Box::new(self.settings()),
                }))
            }
            ApiRequest::PatchUserSettings(patch) => {
                let next = patch.synced_preferences.as_ref()?;
                self.hashless_writes += 1;
                next.clone().unwrap_or_default().clone_into(&mut self.prefs);
                Some(Ok(ApiResult::UserSettingsPatched {
                    id: EffectId(0),
                    settings: Box::new(self.settings()),
                }))
            }
            ApiRequest::FetchUserSettings => Some(Ok(ApiResult::UserSettingsFetched(Box::new(
                self.settings(),
            )))),
            _ => None,
        }
    }

    fn settings(&self) -> UserSettings {
        UserSettings::from(json!({"synced_preferences": self.prefs}))
    }
}

/// The requests of `effects` the fake server answers, and the timers it fires.
fn collect(
    effects: Vec<Effect>,
    requests: &mut VecDeque<(EffectId, ApiRequest)>,
    timers: &mut VecDeque<CoreEvent>,
) {
    for effect in effects {
        match effect {
            Effect::Api { id, req } => requests.push_back((id, req)),
            Effect::Schedule { id, after } if after == SPACING || after == PREFS_DEBOUNCE => {
                timers.push_back(CoreEvent::Timer(id));
            }
            _ => {}
        }
    }
}

/// Answers every request in the order sent, fires the queue's and the debounce's timers,
/// until nothing more is sent.
fn settle(
    app: &mut App,
    server: &mut Server,
    mut requests: VecDeque<(EffectId, ApiRequest)>,
    mut timers: VecDeque<CoreEvent>,
) {
    for _ in 0..50 {
        if let Some((id, req)) = requests.pop_front() {
            let Some(answer) = server.take(&req) else {
                continue;
            };
            let event = match answer {
                Ok(result) => CoreEvent::Api(result),
                Err(error) => CoreEvent::EffectFailed { id, error },
            };
            let effects = app.apply(event);
            collect(effects, &mut requests, &mut timers);
        } else if let Some(timer) = timers.pop_front() {
            let effects = app.apply(timer);
            collect(effects, &mut requests, &mut timers);
        } else {
            return;
        }
    }
    panic!("the writes did not settle");
}

/// The race of #1212: an accessibility switch goes through the queue, and a favourite emoji
/// is written while that write is on its way. Both PATCHes reach the server, the picker's
/// last. The server ends with both changes, and no synced write left without a base.
#[test]
fn a_picker_write_never_reverts_a_queue_write() {
    let mut app = logged_in_with(PREFS.trim());
    let mut server = Server {
        prefs: PREFS.trim().to_owned(),
        hashless_writes: 0,
    };
    let underline = decode(PREFS.trim()).accessibility.always_underline_links;
    let mut requests = VecDeque::new();
    let mut timers = VecDeque::new();

    // The switch: sent at once, built on the snapshot of `READY`.
    let effects = app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::WritePrefs(vec![PrefsChange::AlwaysUnderlineLinks(!underline)]),
    )));
    collect(effects, &mut requests, &mut timers);
    // A favourite while it is on its way; its debounce runs out before the answer.
    let rocket = EmojiRef::Unicode("🚀".to_owned());
    let key = app.chat.expressions.emoji_key(&rocket);
    let mut debounce = VecDeque::new();
    let effects = app.apply(CoreEvent::User(UserAction::ToggleFavoriteEmoji(rocket)));
    collect(effects, &mut VecDeque::new(), &mut debounce);
    for timer in debounce {
        let effects = app.apply(timer);
        collect(effects, &mut requests, &mut timers);
    }
    // The picker's write (if it left) is answered after the switch's: the worst order.
    settle(&mut app, &mut server, requests, timers);

    let stored = decode(&server.prefs);
    assert_eq!(
        stored.accessibility.always_underline_links, !underline,
        "the switch's write was reverted by the picker's"
    );
    assert!(
        stored.emoji_picker.favorite_emoji_ids.contains(&key),
        "the favourite was written"
    );
    assert_eq!(
        server.hashless_writes, 0,
        "every synced write names its base"
    );
    // And the client shows both.
    let shown = app.user_settings.queue.prefs().expect("readable");
    assert_eq!(shown.accessibility.always_underline_links, !underline);
    assert!(app.chat.expressions.favorite_emojis.contains(&key));
}

/// A refused picker write rolls back as before: the account keeps what it had, the local
/// change stays and goes again with the next write.
#[test]
fn a_refused_picker_write_keeps_the_local_change() {
    let mut app = logged_in_with(PREFS.trim());
    let rocket = EmojiRef::Unicode("🚀".to_owned());
    let key = app.chat.expressions.emoji_key(&rocket);
    let mut timers = VecDeque::new();
    let effects = app.apply(CoreEvent::User(UserAction::ToggleFavoriteEmoji(rocket)));
    collect(effects, &mut VecDeque::new(), &mut timers);
    let mut requests = VecDeque::new();
    // The queue's spacing after its send.
    let mut spacing = VecDeque::new();
    for timer in timers {
        let effects = app.apply(timer);
        collect(effects, &mut requests, &mut spacing);
    }
    let [(id, ApiRequest::WriteUserSettings { prefs_base, .. })] =
        requests.iter().collect::<Vec<_>>()[..]
    else {
        panic!("one queue write: {requests:?}");
    };
    assert!(prefs_base.is_some(), "built on the account's snapshot");
    app.apply(CoreEvent::EffectFailed {
        id: *id,
        error: CoreError::Http {
            status: 400,
            code: Some("INVALID_FORM_BODY".to_owned()),
            message: "Invalid form body".to_owned(),
        },
    });
    assert!(app.chat.expressions.favorite_emojis.contains(&key));
    // The next snapshot (unchanged) leaves the star, and it is written on top of it.
    let mut server = Server {
        prefs: PREFS.trim().to_owned(),
        hashless_writes: 0,
    };
    let mut requests = VecDeque::new();
    let mut timers = spacing;
    let effects = app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        server.settings(),
    )));
    collect(effects, &mut requests, &mut timers);
    settle(&mut app, &mut server, requests, timers);
    assert!(
        decode(&server.prefs)
            .emoji_picker
            .favorite_emoji_ids
            .contains(&key)
    );
    assert_eq!(server.hashless_writes, 0);
}

/// The same race with "Remove tracking parameters from links" (#1212): its write is in the
/// queue's batch, built on the newest snapshot with its base, and the switch's change stays.
#[test]
fn a_sanitize_urls_write_never_reverts_a_queue_write() {
    let mut app = logged_in_with(PREFS.trim());
    let mut server = Server {
        prefs: PREFS.trim().to_owned(),
        hashless_writes: 0,
    };
    let start = decode(PREFS.trim());
    let underline = start.accessibility.always_underline_links;
    let mut requests = VecDeque::new();
    let mut timers = VecDeque::new();
    let effects = app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::WritePrefs(vec![PrefsChange::AlwaysUnderlineLinks(!underline)]),
    )));
    collect(effects, &mut requests, &mut timers);
    // While it is on its way.
    let effects = app.apply(CoreEvent::User(UserAction::SetChatSetting(
        ChatSettingChange::SanitizeUrls(!start.sanitize_urls),
    )));
    assert!(
        flaxative_core::chat::settings::display(&app).sanitize_urls != start.sanitize_urls,
        "shown at once"
    );
    collect(effects, &mut requests, &mut timers);
    settle(&mut app, &mut server, requests, timers);

    let stored = decode(&server.prefs);
    assert_eq!(
        stored.accessibility.always_underline_links, !underline,
        "the switch's write was reverted by the chat setting's"
    );
    assert_eq!(stored.sanitize_urls, !start.sanitize_urls);
    assert_eq!(
        server.hashless_writes, 0,
        "every synced write names its base"
    );
    assert_eq!(
        flaxative_core::chat::settings::display(&app).sanitize_urls,
        !start.sanitize_urls
    );
}

/// No code outside the settings queue can put `synced_preferences` in a settings write
/// (#1212): the client crates' sources, test modules aside, set the member (a struct field,
/// an assignment or a JSON key) only in `settings/queue.rs`, and no other writer touches the
/// snapshot. Reading it (`synced_preferences()`, `has_synced_preferences()`) is fine.
#[test]
fn only_the_queue_writes_the_synced_preferences() {
    fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("a source directory") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for dir in [
        "crates/flaxative-core/src",
        "crates/flaxative-ui/src",
        "crates/flaxative-platform/src",
        "apps/flaxative/src",
    ] {
        sources(&root.join(dir), &mut files);
    }
    assert!(files.len() > 100, "the sources were found: {}", files.len());
    let queue = root.join("crates/flaxative-core/src/settings/queue.rs");
    let mut writers = Vec::new();
    for file in &files {
        let text = std::fs::read_to_string(file).expect("readable source");
        // Test modules write snapshots to set up their scenarios.
        let text = text.split("#[cfg(test)]").next().unwrap_or_default();
        for (index, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            let mut rest = code;
            while let Some(at) = rest.find("synced_preferences") {
                let after = &rest[at + "synced_preferences".len()..];
                let after = after.strip_prefix('"').unwrap_or(after).trim_start();
                let sets = after.starts_with(':') && !after.starts_with("::")
                    || after.starts_with('=') && !after.starts_with("==");
                if sets && file.canonicalize().ok() != queue.canonicalize().ok() {
                    writers.push(format!("{}:{}: {}", file.display(), index + 1, line.trim()));
                }
                rest = after;
            }
        }
    }
    assert!(
        writers.is_empty(),
        "synced_preferences is written outside the settings queue:\n{}",
        writers.join("\n")
    );
}
