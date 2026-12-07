//! Community profiles plan Task 4 (#1092; spec §8.1): the community profile's types, actions
//! and ports. `OpenCommunityProfile` opens the Profile tab; the page's actions do nothing off
//! the tab (the reducer's behaviour is Task 6's, `community_profile_reducer.rs`).

use std::path::PathBuf;

use flaxative_core::admin::form::ImageValue;
use flaxative_core::chat::port::{FileRef, FileSource};
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::profile_edit::community::{
    AssetChoice, AssetMode, CommunityDraft, CommunityField, CommunityFieldErrors, ProfileScope,
};
use flaxative_core::profile_edit::limits::per_guild_profiles;
use flaxative_core::profile_edit::{ProfileAction, ProfileEdit};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, SettingsTab, UserAction,
    strip_flag_fields, strip_personal_fields, strip_switch_fields, strip_tag_fields,
};
use fluxer_proto::limits::LimitConfig;
use fluxer_proto::models::{MemberProfilePatch, MemberUpdateRequest};
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, WellKnown};
use secrecy::SecretString;
use serde_json::json;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// A text that must never appear in a `Debug` output.
const MARK: &str = "ZZ-SECRET-MARK";

/// The first community of the READY fixture.
const GUILD: Snowflake = Snowflake(1_554_245_914_976_059_392);

/// A logged-in store whose account has `traits`.
fn app(traits: &[&str]) -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.example").expect("instance URL"),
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
    ready.user.traits = traits.iter().map(|t| (*t).to_owned()).collect();
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

/// A snapshot-format document (each rule lists its values as they are).
fn snapshot(rules: serde_json::Value) -> Box<LimitConfig> {
    Box::new(serde_json::from_value(json!({ "rules": rules })).expect("limit document"))
}

fn marked_file() -> FileRef {
    FileRef {
        id: 7,
        source: FileSource::Path(PathBuf::from(format!("/home/someone/{MARK}/avatar.png"))),
        name: "avatar.png".to_owned(),
        size: 1234,
        content_type: "image/png".to_owned(),
    }
}

fn marked_draft() -> CommunityDraft {
    CommunityDraft {
        nick: format!("{MARK} nick"),
        pronouns: format!("{MARK} pronouns"),
        bio: format!("{MARK} bio"),
        accent_color: Some(0x00ab_cdef),
        avatar: AssetChoice::Custom(ImageValue::Picked(marked_file())),
        banner: AssetChoice::Custom(ImageValue::Server(Some("a_0123456789abcdef".to_owned()))),
    }
}

fn request() -> ApiRequest {
    ApiRequest::UpdateOwnMemberProfile {
        guild_id: GUILD,
        patch: Box::new(MemberProfilePatch {
            nick: Some(Some(format!("{MARK} nick"))),
            bio: Some(Some(format!("{MARK} bio"))),
            pronouns: Some(Some(format!("{MARK} pronouns"))),
            avatar: Some(Some(format!("data:image/png;base64,{MARK}"))),
            ..MemberProfilePatch::default()
        }),
        avatar: Some(marked_file()),
        banner: None,
    }
}

#[test]
fn debug_hides_the_texts() {
    let errors = CommunityFieldErrors {
        nick: Some(format!("{MARK} is taken")),
        pronouns: Some(format!("{MARK} pronouns")),
        bio: Some(format!("{MARK} bio")),
        accent_color: Some(format!("{MARK} colour")),
        avatar: Some(format!("{MARK} avatar")),
        banner: Some(format!("{MARK} banner")),
    };
    let fields = [
        CommunityField::Nick(format!("{MARK} nick")),
        CommunityField::Pronouns(format!("{MARK} pronouns")),
        CommunityField::Bio(format!("{MARK} bio")),
        CommunityField::Avatar(marked_file()),
        CommunityField::Banner(marked_file()),
    ];
    let mut outputs = vec![
        format!("{:?}", marked_draft()),
        format!("{errors:?}"),
        format!("{:?}", request()),
        format!(
            "{:?}",
            Effect::Api {
                id: flaxative_core::EffectId(1),
                req: request()
            }
        ),
    ];
    for field in fields {
        outputs.push(format!("{field:?}"));
        outputs.push(format!("{:?}", ProfileAction::Community(field.clone())));
        outputs.push(format!(
            "{:?}",
            UserAction::Profile(ProfileAction::Community(field))
        ));
    }
    for output in &outputs {
        assert!(!output.contains(MARK), "leaked: {output}");
        assert!(!output.contains("base64"), "leaked: {output}");
    }
    // The lengths are there.
    assert!(outputs[0].contains(&format!("<{} bytes>", MARK.len() + " nick".len())));
    assert!(outputs[1].contains(&format!("<{} bytes>", MARK.len() + " is taken".len())));
}

#[test]
fn asset_choice_modes() {
    assert_eq!(AssetChoice::default(), AssetChoice::Inherit);
    assert_eq!(AssetChoice::Inherit.mode(), AssetMode::Inherit);
    assert_eq!(AssetChoice::Unset.mode(), AssetMode::Unset);
    assert_eq!(
        AssetChoice::Custom(ImageValue::Server(Some("0123".to_owned()))).mode(),
        AssetMode::Custom
    );
    assert_eq!(
        AssetChoice::Custom(ImageValue::Picked(marked_file())).mode(),
        AssetMode::Custom
    );
    assert_eq!(
        AssetChoice::Custom(ImageValue::Server(None)).mode(),
        AssetMode::Custom
    );
}

#[test]
fn scope_defaults_to_global() {
    assert_eq!(ProfileScope::default(), ProfileScope::Global);
    let edit = ProfileEdit::default();
    assert_eq!(edit.scope, ProfileScope::Global);
    assert_eq!(edit.community, None);
    assert_eq!(app(&[]).profile_edit.scope, ProfileScope::Global);
}

#[test]
fn per_guild_profiles_resolves_with_traits() {
    // Off without a document.
    let mut app_ = app(&[]);
    app_.session.limits = None;
    assert!(!per_guild_profiles(&app_.session));

    // The fixture document does not set the key: its default, 0.
    let fixture = app(&["premium"]);
    assert!(fixture.session.limits.is_some());
    assert!(!per_guild_profiles(&fixture.session));

    // On with the key at 1, off at 0.
    let mut on = app(&[]);
    on.session.limits = Some(snapshot(json!([
        { "id": "default", "limits": { "feature_per_guild_profiles": 1 } }
    ])));
    assert!(per_guild_profiles(&on.session));
    let mut off = app(&[]);
    off.session.limits = Some(snapshot(json!([
        { "id": "default", "limits": { "feature_per_guild_profiles": 0 } }
    ])));
    assert!(!per_guild_profiles(&off.session));

    // On only for a trait the account has (compared without case).
    let rules = json!([
        { "id": "premium", "filters": { "traits": ["premium"] },
          "limits": { "feature_per_guild_profiles": 1 } }
    ]);
    let mut premium = app(&["Premium"]);
    premium.session.limits = Some(snapshot(rules.clone()));
    assert!(per_guild_profiles(&premium.session));
    let mut other = app(&["staff"]);
    other.session.limits = Some(snapshot(rules));
    assert!(!per_guild_profiles(&other.session));
}

#[test]
fn request_is_classified_like_update_own_member() {
    let own = ApiRequest::UpdateOwnMember {
        guild_id: GUILD,
        request: Box::new(MemberUpdateRequest::default()),
    };
    let profile = request();
    assert_eq!(profile.is_cosmetics(), own.is_cosmetics());
    assert_eq!(
        profile.needs_personal_nameplates(),
        own.needs_personal_nameplates()
    );
    assert_eq!(profile.needs_guild_tags(), own.needs_guild_tags());
    assert_eq!(profile.is_sudo_capable(), own.is_sudo_capable());
    // No gate takes anything out of it.
    type Strip = fn(&mut ApiRequest, bool) -> bool;
    let strips: [Strip; 4] = [
        strip_personal_fields,
        strip_flag_fields,
        strip_tag_fields,
        strip_switch_fields,
    ];
    for strip in strips {
        let (mut a, mut b) = (own.clone(), profile.clone());
        assert_eq!(strip(&mut b, false), strip(&mut a, false));
        let (
            ApiRequest::UpdateOwnMemberProfile {
                guild_id,
                patch,
                avatar,
                banner,
            },
            ApiRequest::UpdateOwnMemberProfile {
                patch: whole,
                avatar: file,
                ..
            },
        ) = (b, request())
        else {
            panic!("the request changed kind");
        };
        assert_eq!(
            (guild_id, patch, avatar, banner),
            (GUILD, whole, file, None)
        );
    }
}

#[test]
fn open_community_profile_opens_the_tab() {
    let mut app = app(&[]);
    assert_eq!(app.ui.settings, None);
    app.apply(CoreEvent::User(UserAction::OpenCommunityProfile(GUILD)));
    assert_eq!(app.ui.settings, Some(SettingsTab::MyProfile));
    assert_eq!(app.ui.last_settings_tab, SettingsTab::MyProfile);
}

/// Off the Profile tab, the page's new actions move nothing and ask for nothing.
#[test]
fn nothing_else_moves() {
    let mut app = app(&[]);
    let before = app.profile_edit.clone();
    let actions = [
        UserAction::Profile(ProfileAction::SelectScope(ProfileScope::Community(GUILD))),
        UserAction::Profile(ProfileAction::SelectScope(ProfileScope::Global)),
        UserAction::Profile(ProfileAction::Community(CommunityField::Nick(
            "n".to_owned(),
        ))),
        UserAction::Profile(ProfileAction::Community(CommunityField::AvatarMode(
            AssetMode::Unset,
        ))),
        UserAction::Profile(ProfileAction::Community(CommunityField::Banner(
            marked_file(),
        ))),
        UserAction::Profile(ProfileAction::RetryCommunity),
    ];
    for action in actions {
        let effects = app.apply(CoreEvent::User(action.clone()));
        assert_eq!(
            app.profile_edit, before,
            "{action:?} moved the profile state"
        );
        assert!(
            !effects
                .iter()
                .any(|effect| matches!(effect, Effect::Api { .. })),
            "{action:?} asked the server: {effects:?}"
        );
    }
}
