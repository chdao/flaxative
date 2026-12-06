//! What the profile form's tests share (Profile plan, Task 5): a logged-in store, the
//! instance's grants, picked files and the `UpdateProfile` requests a step emits.

#![allow(dead_code, reason = "each test binary uses part of it")]

use std::path::PathBuf;

use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::event::SettingsTab;
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::profile_edit::{ProfileAction, ProfileField};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, EffectId, UserAction,
};
use fluxer_proto::limits::LimitConfig;
use fluxer_proto::models::UserPatch;
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, UserPrivate, WellKnown};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../../fixtures/gateway/ready.json");

pub const MIB: u64 = 1024 * 1024;

/// A store with its settings loaded, logged in, after `READY`; the own user has a display
/// name, pronouns, a bio, an accent colour, an avatar and a banner.
pub fn app() -> App {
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
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    let mut ready: ReadyPayload = serde_json::from_value(frame["d"].clone()).expect("ready");
    ready.user.global_name = Some("Charlie".to_owned());
    ready.user.pronouns = Some("they/them".to_owned());
    ready.user.bio = Some("Hello there".to_owned());
    ready.user.accent_color = Some(0x0011_2233);
    ready.user.avatar = Some("6d0f3b1e".to_owned());
    ready.user.banner = Some("e47d52a8".to_owned());
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

/// The instance grants (or not) animated avatars and banners, with this size and bio limit.
pub fn grant(app: &mut App, animated_avatar: bool, banner: bool, avatar_max: u64, bio_max: u64) {
    let config: LimitConfig = serde_json::from_value(json!({ "rules": [
        { "id": "default", "limits": {
            "avatar_max_size": avatar_max,
            "feature_animated_avatar": u8::from(animated_avatar),
            "feature_animated_banner": u8::from(banner),
            "max_bio_length": bio_max
        } }
    ] }))
    .expect("limit document");
    app.session.limits = Some(Box::new(config));
}

pub fn me(app: &App) -> UserPrivate {
    app.session.user().expect("logged in").clone()
}

pub fn user(action: UserAction) -> CoreEvent {
    CoreEvent::User(action)
}

pub fn profile(action: ProfileAction) -> CoreEvent {
    user(UserAction::Profile(action))
}

/// Settings → Profile.
pub fn open_tab(app: &mut App) -> Vec<Effect> {
    app.apply(user(UserAction::OpenSettings(Some(SettingsTab::MyProfile))))
}

pub fn edit(app: &mut App, field: ProfileField) -> Vec<Effect> {
    app.apply(profile(ProfileAction::Edit(field)))
}

pub fn save(app: &mut App) -> Vec<Effect> {
    app.apply(profile(ProfileAction::Save))
}

/// One `UpdateProfile` request.
#[derive(Debug)]
pub struct Sent {
    pub id: EffectId,
    pub patch: UserPatch,
    pub avatar: Option<FileRef>,
    pub banner: Option<FileRef>,
    pub sudo: bool,
}

/// The `UpdateProfile` requests among `effects`.
pub fn sent(effects: &[Effect]) -> Vec<Sent> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req:
                    ApiRequest::UpdateProfile {
                        patch,
                        avatar,
                        banner,
                        sudo,
                    },
            } => Some(Sent {
                id: *id,
                patch: (**patch).clone(),
                avatar: avatar.clone(),
                banner: banner.clone(),
                sudo: sudo.is_some(),
            }),
            _ => None,
        })
        .collect()
}

/// Whether `effects` hold any request at all.
pub fn any_request(effects: &[Effect]) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::Api { .. }))
}

/// The one `UpdateProfile` of `effects`.
pub fn only_sent(effects: &[Effect]) -> Sent {
    let mut sent = sent(effects);
    assert_eq!(sent.len(), 1, "one UpdateProfile");
    sent.remove(0)
}

/// A file the user picked.
pub fn file(id: u64, name: &str, content_type: &str, size: u64) -> FileRef {
    FileRef {
        id,
        source: FileSource::Path(PathBuf::from(format!("/home/someone/{name}"))),
        name: name.to_owned(),
        size,
        content_type: content_type.to_owned(),
    }
}

pub fn png(id: u64) -> FileRef {
    file(id, "me.png", "image/png", 4096)
}

/// The server's answer to a save: the own user with `change` applied.
pub fn answer(app: &App, change: impl FnOnce(&mut UserPrivate)) -> CoreEvent {
    let mut user = me(app);
    change(&mut user);
    CoreEvent::Api(ApiResult::ProfileSaved(Box::new(user)))
}

/// Another device changed the own user.
pub fn user_update(app: &App, change: impl FnOnce(&mut UserPrivate)) -> CoreEvent {
    let mut user = me(app);
    change(&mut user);
    CoreEvent::Gateway(GatewayEvent::UserUpdate(Box::new(user)))
}
