//! The identity check's two owners (Profile plan, Task 6; spec §6.4): a held request knows
//! who sent it, and its resend, failure or abandonment goes back to that module only —
//! `admin::guild` for the community settings' three requests, `profile_edit` for a username
//! change. The three guild requests behave as before; a held guild write and a username
//! change in sequence never settle each other.

use flaxative_core::admin::guild::{self, TransferModel};
use flaxative_core::admin::{
    AdminAction, FieldEdit, FormAction, GuildTab, MemberAction, SudoAction, SudoAnswer,
};
use flaxative_core::profile_edit::username::USERNAME_UPDATED;
use flaxative_core::profile_edit::{ProfileAction, UsernameAction};
use flaxative_core::selectors::profile_edit as selectors;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    UserAction,
};
use fluxer_proto::{
    GatewayEvent, Guild, GuildReadyData, LoginResponse, Permissions, ReadyPayload, Snowflake,
    UserPrivate, WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const SUDO_REQUIRED: &str = include_str!("../../../fixtures/rest/error_sudo_required.json");
const SUDO_INVALID: &str = include_str!("../../../fixtures/rest/error_sudo_invalid.json");
const TAKEN: &str = include_str!("../../../fixtures/errors/profile_username_taken.json");

/// The logged-in user (`ready.json`).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The test community (the guild of `guild_update_admin.json`).
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
/// The other member, the transfer's target.
const OTHER: Snowflake = Snowflake(1_533_492_756_723_935_786);

fn frame(text: &str) -> Value {
    serde_json::from_str::<Value>(text).expect("fixture")["d"].clone()
}

fn guild_json(owner: Snowflake) -> Value {
    let mut guild = frame(include_str!(
        "../../../fixtures/gateway/guild_update_admin.json"
    ));
    guild["owner_id"] = json!(owner.0.to_string());
    guild["features"] = json!([]);
    guild["member_count"] = json!(2);
    guild
}

fn guild_of(value: Value) -> Guild {
    serde_json::from_value(value).expect("guild")
}

/// The test community, owned by the user.
fn snapshot() -> GuildReadyData {
    let member = |id: Snowflake, name: &str| {
        json!({
            "user": {
                "id": id.0.to_string(),
                "username": name,
                "discriminator": "0000",
                "global_name": null,
                "avatar": null,
                "avatar_color": null,
                "bot": false,
                "system": false,
                "flags": 0
            },
            "nick": null,
            "avatar": null,
            "roles": [],
            "joined_at": "2026-10-02T18:04:11.000Z",
            "mute": false,
            "deaf": false,
            "communication_disabled_until": null
        })
    };
    serde_json::from_value(json!({
        "id": GUILD.0.to_string(),
        "properties": guild_json(ME),
        "roles": [{
            "id": GUILD.0.to_string(),
            "name": "@everyone",
            "color": 0,
            "position": 0,
            "hoist_position": null,
            "permissions": Permissions::empty().bits().to_string(),
            "hoist": false,
            "mentionable": false,
            "icon": null,
            "unicode_emoji": null
        }],
        "members": [member(ME, "me"), member(OTHER, "grace")],
        "channels": [],
        "member_count": 2
    }))
    .expect("guild snapshot")
}

/// Logged in with two-factor authentication (so the moderation tab can require it), in the
/// test community, on an instance with unique usernames.
fn app() -> App {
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
    let mut ready = frame(READY);
    ready["user"]["mfa_enabled"] = json!(true);
    let ready: ReadyPayload = serde_json::from_value(ready).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        snapshot(),
    ))));
    app.session.unique_usernames = true;
    app
}

fn admin(app: &mut App, action: AdminAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Admin(action)))
}

fn username(app: &mut App, action: UsernameAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Profile(
        ProfileAction::Username(action),
    )))
}

fn code() -> SudoAnswer {
    SudoAnswer::Totp(SecretString::from("123456"))
}

fn submit(app: &mut App) -> Vec<Effect> {
    admin(app, AdminAction::Sudo(SudoAction::Submit(code())))
}

/// The one REST call among `effects`.
fn one_call(effects: &[Effect]) -> (EffectId, ApiRequest) {
    let calls: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(calls.len(), 1, "one call in {effects:?}");
    calls.into_iter().next().expect("one call")
}

fn refusal(status: u16, fixture: &str) -> CoreError {
    let body: Value = serde_json::from_str(fixture).expect("error fixture");
    let (code, message) = match body["errors"].get(0) {
        Some(entry) => (&entry["code"], &entry["message"]),
        None => (&body["code"], &body["message"]),
    };
    CoreError::Http {
        status,
        code: code.as_str().map(str::to_owned),
        message: message.as_str().unwrap_or_default().to_owned(),
    }
}

fn fail(app: &mut App, id: EffectId, error: CoreError) -> Vec<Effect> {
    app.apply(CoreEvent::EffectFailed { id, error })
}

fn sudo_required(app: &mut App, id: EffectId) {
    fail(app, id, refusal(403, SUDO_REQUIRED));
}

fn held(app: &App) -> &ApiRequest {
    &app.admin
        .sudo
        .prompt
        .as_ref()
        .expect("identity check open")
        .request
}

fn transfer(app: &App) -> TransferModel {
    guild::transfer_model(app).expect("transfer modal")
}

/// The moderation tab's 2FA requirement, saved: the save's id.
fn moderation_save(app: &mut App) -> EffectId {
    admin(
        app,
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Moderation),
        },
    );
    admin(
        app,
        AdminAction::Form(FormAction::Edit(FieldEdit::RequireTwoFactor(true))),
    );
    let (id, req) = one_call(&admin(app, AdminAction::Form(FormAction::Save)));
    assert!(matches!(&req, ApiRequest::UpdateGuild { sudo: None, .. }));
    id
}

fn moderation_saving(app: &App) -> bool {
    app.admin
        .guild_settings
        .as_ref()
        .expect("settings")
        .moderation
        .saving
}

/// "Change username" to `name`, submitted: the request's id.
fn username_change(app: &mut App, name: &str) -> EffectId {
    username(app, UsernameAction::Open);
    username(app, UsernameAction::Edit(name.to_owned()));
    let (id, req) = one_call(&username(app, UsernameAction::Submit));
    assert!(matches!(&req, ApiRequest::UpdateProfile { sudo: None, .. }));
    id
}

fn username_saving(app: &App) -> bool {
    selectors::username(app).expect("the modal is open").saving
}

fn renamed(app: &App, name: &str) -> UserPrivate {
    let mut user = app.session.user().expect("logged in").clone();
    user.username = name.to_owned();
    user
}

#[test]
fn guild_requests_still_resume_in_admin() {
    // The guild save: held, answered, settled by its answer.
    let mut app = app();
    let id = moderation_save(&mut app);
    sudo_required(&mut app, id);
    assert!(moderation_saving(&app));
    let (_, req) = one_call(&submit(&mut app));
    assert!(matches!(
        &req,
        ApiRequest::UpdateGuild { sudo: Some(_), .. }
    ));
    let mut saved = guild_json(ME);
    saved["mfa_level"] = json!(1);
    app.apply(CoreEvent::Api(ApiResult::GuildUpdated(Box::new(guild_of(
        saved,
    )))));
    assert!(app.admin.sudo.prompt.is_none());
    assert!(!moderation_saving(&app));
    assert_eq!(app.admin.toast.as_deref(), Some("Community updated"));
    assert_eq!(
        app.profile_edit.username, None,
        "the profile is not involved"
    );

    // The transfer: held, answered with a wrong code three times, failed in its modal.
    let mut app = self::app();
    admin(
        &mut app,
        AdminAction::Member(MemberAction::OpenTransfer {
            guild_id: GUILD,
            user_id: OTHER,
        }),
    );
    let (id, _) = one_call(&admin(
        &mut app,
        AdminAction::Member(MemberAction::Transfer { confirmed: true }),
    ));
    sudo_required(&mut app, id);
    for _ in 0..3 {
        let (replay, req) = one_call(&submit(&mut app));
        assert!(matches!(&req, ApiRequest::TransferOwnership { .. }));
        fail(&mut app, replay, refusal(400, SUDO_INVALID));
    }
    assert!(app.admin.sudo.prompt.is_none());
    assert!(!transfer(&app).transferring);

    // The delete: held, then cancelled quietly.
    let mut app = self::app();
    let (id, _) = one_call(&admin(
        &mut app,
        AdminAction::DeleteGuild {
            guild_id: GUILD,
            confirmed: true,
        },
    ));
    sudo_required(&mut app, id);
    assert!(matches!(held(&app), ApiRequest::DeleteGuild { .. }));
    admin(&mut app, AdminAction::Sudo(SudoAction::Cancel));
    assert!(app.admin.sudo.prompt.is_none());
    assert_eq!(app.admin.error, None);
    assert_eq!(app.admin.toast, None);
    // ...and answered: the answer deletes it.
    let mut app = self::app();
    let (id, _) = one_call(&admin(
        &mut app,
        AdminAction::DeleteGuild {
            guild_id: GUILD,
            confirmed: true,
        },
    ));
    sudo_required(&mut app, id);
    let (_, req) = one_call(&submit(&mut app));
    assert!(matches!(
        &req,
        ApiRequest::DeleteGuild { sudo: Some(_), .. }
    ));
    app.apply(CoreEvent::Api(ApiResult::GuildDeleted { guild_id: GUILD }));
    assert!(app.admin.sudo.prompt.is_none());
    assert_eq!(app.admin.toast.as_deref(), Some("Community deleted"));
}

#[test]
fn two_owners_never_cross() {
    // A guild save waits for the identity check; a username change is refused too: the
    // save is given up quietly, the prompt holds the username change, and its answer
    // settles the username modal only.
    let mut app = app();
    let save = moderation_save(&mut app);
    sudo_required(&mut app, save);
    let change = username_change(&mut app, "ada_l");
    sudo_required(&mut app, change);
    assert!(matches!(held(&app), ApiRequest::UpdateProfile { .. }));
    assert!(!moderation_saving(&app), "the replaced save stops saving");
    assert_eq!(app.admin.error, None, "quietly");
    assert!(username_saving(&app), "the username change is held");
    let (replay, req) = one_call(&submit(&mut app));
    assert!(matches!(
        &req,
        ApiRequest::UpdateProfile { sudo: Some(_), .. }
    ));
    assert!(username_saving(&app));
    // The answer of the resend refused: the modal shows it; nothing reaches the guild.
    fail(&mut app, replay, refusal(400, TAKEN));
    assert_eq!(app.admin.error, None);
    let model = selectors::username(&app).expect("open");
    assert_eq!(
        model.error.as_deref(),
        Some("This username is already taken.")
    );
    // Sent again, answered: the modal closes with its toast.
    let change = one_call(&username(&mut app, UsernameAction::Submit)).0;
    sudo_required(&mut app, change);
    one_call(&submit(&mut app));
    let user = renamed(&app, "ada_l");
    app.apply(CoreEvent::Api(ApiResult::ProfileSaved(Box::new(user))));
    assert!(selectors::username(&app).is_none());
    assert_eq!(app.admin.toast.as_deref(), Some(USERNAME_UPDATED));

    // The other way round: a username change waits; a guild save is refused too. The
    // username change is given up quietly (the modal stays, without an error), and the
    // guild save's answer settles the guild form only.
    let mut app = self::app();
    let change = username_change(&mut app, "ada_l");
    sudo_required(&mut app, change);
    assert!(username_saving(&app));
    let save = moderation_save(&mut app);
    sudo_required(&mut app, save);
    assert!(matches!(held(&app), ApiRequest::UpdateGuild { .. }));
    let model = selectors::username(&app).expect("the modal stays");
    assert!(!model.saving, "the replaced username change stops saving");
    assert_eq!(model.error, None, "quietly");
    assert!(moderation_saving(&app));
    let (_, req) = one_call(&submit(&mut app));
    assert!(matches!(
        &req,
        ApiRequest::UpdateGuild { sudo: Some(_), .. }
    ));
    let mut saved = guild_json(ME);
    saved["mfa_level"] = json!(1);
    app.apply(CoreEvent::Api(ApiResult::GuildUpdated(Box::new(guild_of(
        saved,
    )))));
    assert!(!moderation_saving(&app));
    assert_eq!(app.admin.toast.as_deref(), Some("Community updated"));
    let model = selectors::username(&app).expect("the modal stays");
    assert!(!model.saving);
    assert_eq!(model.error, None);

    // A guild save held, cancelled: the username modal is untouched.
    let mut app = self::app();
    username(&mut app, UsernameAction::Open);
    let save = moderation_save(&mut app);
    sudo_required(&mut app, save);
    admin(&mut app, AdminAction::Sudo(SudoAction::Cancel));
    assert!(!moderation_saving(&app));
    let model = selectors::username(&app).expect("open");
    assert!(!model.saving);
    assert_eq!(model.error, None);
}
