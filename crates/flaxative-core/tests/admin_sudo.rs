//! The identity check, delete community and transfer ownership (Server administration plan,
//! Task 19; spec §3.9, §6.2 "Sudo", "Delete and transfer", §12).
//!
//! The original: `feat/platform/transport/RestTransport.ts` (`runWithSudoEscalation`),
//! `feat/auth/state/SudoPrompt.tsx`, `feat/auth/state/AuthSudo.ts`,
//! `feat/auth/components/modals/SudoVerificationModal.tsx`,
//! `feat/guild/components/modals/{GuildDeleteModal,TransferOwnershipModal}.tsx`.

use flaxative_core::admin::guild::{self, COMMUNITY_DELETED, TransferModel};
use flaxative_core::admin::sudo::{
    self, AUTHENTICATOR_CODE, CODE_PLACEHOLDER, ENTER_YOUR_PASSWORD, NO_METHODS_BODY,
    NO_METHODS_TITLE, PASSWORD, SUDO_DESCRIPTION, SudoModel, VERIFICATION_FAILED, VERIFY,
    VERIFY_ITS_YOU,
};
use flaxative_core::admin::{
    AdminAction, FieldEdit, FormAction, GuildTab, MemberAction, ModerationModal, SudoAction,
    SudoAnswer, SudoMethod, SudoPrompt,
};
use flaxative_core::chat::Confirm;
use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId,
    UserAction,
};
use fluxer_proto::models::GuildUpdateRequest;
use fluxer_proto::{
    GatewayEvent, Guild, GuildReadyData, LoginResponse, MfaLevel, Permissions, ReadyPayload,
    Snowflake, Timestamp, WellKnown,
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
/// The server's refusal (`api/middleware/SudoModeMiddleware.ts`).
const SUDO_REQUIRED: &str = include_str!("../../../fixtures/rest/error_sudo_required.json");
/// A wrong password (`api/auth/services/SudoVerificationService.ts`).
const SUDO_INVALID: &str = include_str!("../../../fixtures/rest/error_sudo_invalid.json");

/// The logged-in user (`ready.json`).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// The test community (the guild of `guild_update_admin.json`).
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
/// The other member: the owner when the user is not, the transfer's target when they are.
const OTHER: Snowflake = Snowflake(1_533_492_756_723_935_786);
/// The user's role; it holds what each test gives it.
const MY_ROLE: Snowflake = Snowflake(1_533_504_967_690_694_662);

const NOW: &str = "2026-11-15T12:00:00.000Z";
const SECRET: &str = "hunter2-very-secret";

fn frame(text: &str) -> Value {
    serde_json::from_str::<Value>(text).expect("fixture")["d"].clone()
}

/// A store that is logged in and has received `READY`; `mfa` is whether the account has
/// two-factor authentication.
fn ready_app(mfa: bool) -> App {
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
    app.notif_settings
        .set_clock(Clock::Fixed(NOW.parse().expect("timestamp")));
    let mut ready = frame(READY);
    ready["user"]["mfa_enabled"] = json!(mfa);
    let ready: ReadyPayload = serde_json::from_value(ready).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

#[derive(Clone, Debug)]
struct Setup {
    /// The user owns the community (and holds no role).
    owner: bool,
    /// What the user's role grants when they are not the owner.
    permissions: Permissions,
    /// The account has two-factor authentication.
    mfa: bool,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            owner: true,
            permissions: Permissions::empty(),
            mfa: false,
        }
    }
}

/// The guild object of the test community as `GUILD_UPDATE` carries it, owned by `owner`.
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

fn snapshot(setup: &Setup) -> GuildReadyData {
    let my_roles: Vec<String> = if setup.owner {
        Vec::new()
    } else {
        vec![MY_ROLE.0.to_string()]
    };
    let member = |id: Snowflake, name: &str, nick: Option<&str>, roles: Vec<String>| {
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
            "nick": nick,
            "avatar": null,
            "roles": roles,
            "joined_at": "2026-10-02T18:04:11.000Z",
            "mute": false,
            "deaf": false,
            "communication_disabled_until": null
        })
    };
    let role = |id: Snowflake, position: i32, permissions: Permissions| {
        json!({
            "id": id.0.to_string(),
            "name": format!("role-{}", id.0 % 1000),
            "color": 0,
            "position": position,
            "hoist_position": null,
            "permissions": permissions.bits().to_string(),
            "hoist": false,
            "mentionable": false,
            "icon": null,
            "unicode_emoji": null
        })
    };
    serde_json::from_value(json!({
        "id": GUILD.0.to_string(),
        "properties": guild_json(if setup.owner { ME } else { OTHER }),
        "roles": [
            role(GUILD, 0, Permissions::empty()),
            role(MY_ROLE, 1, setup.permissions),
        ],
        "members": [
            member(ME, "me", None, my_roles),
            member(OTHER, "grace", Some("Grace"), Vec::new()),
        ],
        "channels": [],
        "member_count": 2
    }))
    .expect("guild snapshot")
}

fn app_with(setup: &Setup) -> App {
    let mut app = ready_app(setup.mfa);
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        snapshot(setup),
    ))));
    app
}

fn admin(app: &mut App, action: AdminAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Admin(action)))
}

fn open(app: &mut App, tab: GuildTab) {
    admin(
        app,
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(tab),
        },
    );
    assert!(app.admin.guild_settings.is_some(), "settings open");
}

fn password(text: &str) -> SudoAnswer {
    SudoAnswer::Password(SecretString::from(text))
}

fn submit(app: &mut App, answer: SudoAnswer) -> Vec<Effect> {
    admin(app, AdminAction::Sudo(SudoAction::Submit(answer)))
}

/// The one REST call among `effects`.
fn one_call(effects: &[Effect]) -> (EffectId, &ApiRequest) {
    let calls: Vec<_> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, req } => Some((*id, req)),
            _ => None,
        })
        .collect();
    assert_eq!(calls.len(), 1, "one call in {effects:?}");
    calls[0]
}

fn no_call(effects: &[Effect]) {
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::Api { .. })),
        "no call expected in {effects:?}"
    );
}

/// The password carried by a replayed request, if any.
fn answer_of(req: &ApiRequest) -> Option<String> {
    let sudo = match req {
        ApiRequest::UpdateGuild { sudo, .. }
        | ApiRequest::DeleteGuild { sudo, .. }
        | ApiRequest::TransferOwnership { sudo, .. } => sudo.clone(),
        _ => None,
    }?;
    Some(match sudo {
        SudoAnswer::Password(secret) | SudoAnswer::Totp(secret) => {
            secret.expose_secret().to_owned()
        }
    })
}

/// A refusal shaped like `fixture` (`fluxer-api` lifts a verification field's code and
/// message out of the `INVALID_FORM_BODY`).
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

fn sudo_required(app: &mut App, id: EffectId) -> Vec<Effect> {
    fail(app, id, refusal(403, SUDO_REQUIRED))
}

fn wrong_password(app: &mut App, id: EffectId) -> Vec<Effect> {
    fail(app, id, refusal(400, SUDO_INVALID))
}

fn prompt(app: &App) -> &SudoPrompt {
    app.admin.sudo.prompt.as_ref().expect("identity check open")
}

fn model(app: &App) -> SudoModel {
    sudo::model(app).expect("identity check model")
}

/// "Delete community", confirmed: the request it sends.
fn delete_confirmed(app: &mut App) -> EffectId {
    let effects = admin(
        app,
        AdminAction::DeleteGuild {
            guild_id: GUILD,
            confirmed: true,
        },
    );
    let (id, req) = one_call(&effects);
    assert!(
        matches!(req, ApiRequest::DeleteGuild { guild_id, sudo: None } if *guild_id == GUILD),
        "{req:?}"
    );
    id
}

#[test]
fn sudo_required_opens_prompt_with_the_request() {
    let mut app = app_with(&Setup::default());
    let id = delete_confirmed(&mut app);
    assert!(app.admin.sudo.prompt.is_none());
    assert!(sudo::model(&app).is_none());

    let effects = sudo_required(&mut app, id);
    no_call(&effects);
    let prompt = prompt(&app);
    assert!(matches!(
        &*prompt.request,
        ApiRequest::DeleteGuild { guild_id, sudo: None } if *guild_id == GUILD
    ));
    assert_eq!(prompt.attempts, 0);
    assert_eq!(prompt.error, None);
    // Nothing is shown as failed while the identity check holds the request.
    assert_eq!(app.admin.error, None);
    let model = model(&app);
    assert_eq!(model.title, VERIFY_ITS_YOU);
    assert_eq!(model.description, SUDO_DESCRIPTION);
    assert_eq!(model.submit, Some(VERIFY));
    assert!(!model.submitting);
}

#[test]
fn method_by_account_2fa() {
    // No 2FA: the password.
    let mut app = app_with(&Setup::default());
    let id = delete_confirmed(&mut app);
    sudo_required(&mut app, id);
    assert_eq!(prompt(&app).methods, vec![SudoMethod::Password]);
    let password_model = model(&app);
    assert_eq!(password_model.method, Some(SudoMethod::Password));
    assert_eq!(password_model.field_label, Some(PASSWORD));
    assert_eq!(password_model.placeholder, None);
    assert_eq!(password_model.unavailable, None);

    // An authenticator: the code (the password is not offered with a second factor).
    let mut app = app_with(&Setup {
        mfa: true,
        ..Setup::default()
    });
    let id = delete_confirmed(&mut app);
    sudo_required(&mut app, id);
    assert_eq!(prompt(&app).methods, vec![SudoMethod::Totp]);
    let code_model = model(&app);
    assert_eq!(code_model.method, Some(SudoMethod::Totp));
    assert_eq!(code_model.field_label, Some(AUTHENTICATOR_CODE));
    assert_eq!(code_model.placeholder, Some(CODE_PLACEHOLDER));
}

#[test]
fn no_method_text() {
    let mut app = app_with(&Setup::default());
    app.admin.sudo.prompt = Some(SudoPrompt {
        request: Box::new(ApiRequest::DeleteGuild {
            guild_id: GUILD,
            sudo: None,
        }),
        methods: Vec::new(),
        error: None,
        attempts: 0,
    });
    let model = model(&app);
    assert_eq!(model.method, None);
    assert_eq!(model.field_label, None);
    assert_eq!(model.unavailable, Some((NO_METHODS_TITLE, NO_METHODS_BODY)));
    // Only "Cancel" is offered.
    assert_eq!(model.submit, None);
    // A submit without a method sends nothing.
    no_call(&submit(&mut app, password(SECRET)));
}

#[test]
fn submit_replays_request_with_answer() {
    let mut app = app_with(&Setup::default());
    let effects = admin(
        &mut app,
        AdminAction::Member(MemberAction::OpenTransfer {
            guild_id: GUILD,
            user_id: OTHER,
        }),
    );
    no_call(&effects);
    let effects = admin(
        &mut app,
        AdminAction::Member(MemberAction::Transfer { confirmed: true }),
    );
    let (id, req) = one_call(&effects);
    assert!(matches!(
        req,
        ApiRequest::TransferOwnership { guild_id, new_owner_id, sudo: None }
            if *guild_id == GUILD && *new_owner_id == OTHER
    ));
    sudo_required(&mut app, id);

    // An empty answer is refused locally with the original's text.
    no_call(&submit(&mut app, password("  ")));
    assert_eq!(model(&app).error.as_deref(), Some(ENTER_YOUR_PASSWORD));

    let effects = submit(&mut app, password(SECRET));
    let (_, req) = one_call(&effects);
    assert!(matches!(
        req,
        ApiRequest::TransferOwnership { guild_id, new_owner_id, sudo: Some(_) }
            if *guild_id == GUILD && *new_owner_id == OTHER
    ));
    assert_eq!(answer_of(req).as_deref(), Some(SECRET));
    let model = model(&app);
    assert!(model.submitting);
    assert_eq!(model.error, None);

    // A second press while the answer is out sends nothing.
    no_call(&submit(&mut app, password(SECRET)));

    // The answer closes the identity check.
    let mut transferred = guild_json(OTHER);
    transferred["id"] = json!(GUILD.0.to_string());
    app.apply(CoreEvent::Api(ApiResult::OwnershipTransferred(Box::new(
        guild_of(transferred),
    ))));
    assert!(app.admin.sudo.prompt.is_none());
    assert_eq!(
        app.admin.toast.as_deref(),
        Some("Transferred ownership to Grace")
    );
    assert!(app.admin.moderation.is_none());
}

#[test]
fn secret_not_in_state_after_submit() {
    let mut app = app_with(&Setup::default());
    let id = delete_confirmed(&mut app);
    sudo_required(&mut app, id);
    let effects = submit(&mut app, password(SECRET));
    let (replay, req) = one_call(&effects);
    assert_eq!(answer_of(req).as_deref(), Some(SECRET));
    // The effect itself never prints the secret either.
    assert!(!format!("{effects:?}").contains(SECRET));
    assert!(
        !format!("{app:?}").contains(SECRET),
        "the store keeps the secret"
    );
    no_answer_kept(&app);

    // Still not after a refusal and a second answer.
    wrong_password(&mut app, replay);
    submit(&mut app, SudoAnswer::Totp(SecretString::from("424242")));
    let dump = format!("{app:?}");
    assert!(!dump.contains(SECRET));
    assert!(!dump.contains("424242"));
    no_answer_kept(&app);
}

/// `SudoAnswer`'s `Debug` hides the secret, so a dump cannot tell whether an answer is
/// kept: every request the store keeps must carry none.
fn no_answer_kept(app: &App) {
    let sudo = &app.admin.sudo;
    let mut kept = 0;
    for req in sudo.kept_requests() {
        kept += 1;
        assert!(answer_of(req).is_none(), "answer kept in {req:?}");
    }
    assert!(kept > 0, "the request out is kept");
    if let Some(prompt) = &sudo.prompt {
        assert!(
            answer_of(&prompt.request).is_none(),
            "answer kept in the prompt"
        );
    }
}

#[test]
fn wrong_password_reprompts_twice_then_fails() {
    let mut app = app_with(&Setup::default());
    let id = delete_confirmed(&mut app);
    sudo_required(&mut app, id);
    let message = refusal(400, SUDO_INVALID);
    let CoreError::Http { message, .. } = message else {
        unreachable!()
    };

    // The first and second wrong answers ask again, with the field's error.
    for attempt in 1..=2u8 {
        let (replay, _) = one_call(&submit(&mut app, password("wrong")));
        let effects = wrong_password(&mut app, replay);
        no_call(&effects);
        let prompt = prompt(&app);
        assert_eq!(prompt.attempts, attempt);
        assert_eq!(prompt.error.as_deref(), Some(message.as_str()));
        assert!(!model(&app).submitting);
        assert_eq!(app.admin.error, None);
    }

    // The third fails the action: the identity check closes and the failure shows.
    let (replay, _) = one_call(&submit(&mut app, password("wrong")));
    let effects = wrong_password(&mut app, replay);
    no_call(&effects);
    assert!(app.admin.sudo.prompt.is_none());
    assert_eq!(app.admin.error.as_deref(), Some(message.as_str()));

    // A refusal without a message of its own shows the original's fallback.
    let mut app = app_with(&Setup::default());
    let id = delete_confirmed(&mut app);
    sudo_required(&mut app, id);
    let (replay, _) = one_call(&submit(&mut app, password("wrong")));
    fail(
        &mut app,
        replay,
        CoreError::Http {
            status: 400,
            code: Some("INVALID_PASSWORD".to_owned()),
            message: String::new(),
        },
    );
    assert_eq!(prompt(&app).error.as_deref(), Some(VERIFICATION_FAILED));
}

#[test]
fn cancel_fails_quietly() {
    // A save held by the identity check: the form stops saving, keeps its draft, shows
    // nothing.
    let mut app = app_with(&Setup {
        mfa: true,
        ..Setup::default()
    });
    open(&mut app, GuildTab::Moderation);
    admin(
        &mut app,
        AdminAction::Form(FormAction::Edit(FieldEdit::RequireTwoFactor(true))),
    );
    let (id, _) = one_call(&admin(&mut app, AdminAction::Form(FormAction::Save)));
    sudo_required(&mut app, id);
    let effects = admin(&mut app, AdminAction::Sudo(SudoAction::Cancel));
    no_call(&effects);
    assert!(app.admin.sudo.prompt.is_none());
    let settings = app.admin.guild_settings.as_ref().expect("settings");
    assert!(!settings.moderation.saving);
    assert!(settings.moderation.dirty());
    assert_eq!(settings.moderation.error, None);
    assert_eq!(app.admin.error, None);

    // A held transfer: the modal stays, nothing is shown.
    let mut app = app_with(&Setup::default());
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
    assert!(transfer(&app).transferring);
    admin(&mut app, AdminAction::Sudo(SudoAction::Cancel));
    assert!(app.admin.sudo.prompt.is_none());
    assert_eq!(app.admin.error, None);
    assert!(!transfer(&app).transferring);

    // A held delete: nothing.
    let mut app = app_with(&Setup::default());
    let id = delete_confirmed(&mut app);
    sudo_required(&mut app, id);
    admin(&mut app, AdminAction::Sudo(SudoAction::Cancel));
    assert!(app.admin.sudo.prompt.is_none());
    assert_eq!(app.admin.error, None);
    assert_eq!(app.admin.toast, None);
}

fn transfer(app: &App) -> TransferModel {
    guild::transfer_model(app).expect("transfer modal")
}

#[test]
fn token_event_remembered_and_cleared_on_logout() {
    let mut app = app_with(&Setup::default());
    assert!(sudo::prompt_expected(&app));
    let now: Timestamp = NOW.parse().expect("timestamp");
    let later = Timestamp::from_unix_millis(now.unix_millis() + 270_000).expect("later");
    let effects = app.apply(CoreEvent::SudoToken { valid_until: later });
    assert!(effects.is_empty());
    assert_eq!(app.admin.sudo.token_valid_until, Some(later));
    assert!(!sudo::prompt_expected(&app));

    // Past its time it no longer counts.
    app.notif_settings.set_clock(Clock::Fixed(
        Timestamp::from_unix_millis(later.unix_millis() + 1).expect("after"),
    ));
    assert!(sudo::prompt_expected(&app));

    // The server asking again forgets it (`Sudo.invalidate`).
    app.notif_settings.set_clock(Clock::Fixed(now));
    let id = delete_confirmed(&mut app);
    sudo_required(&mut app, id);
    assert_eq!(app.admin.sudo.token_valid_until, None);

    // Logout clears everything.
    app.apply(CoreEvent::SudoToken { valid_until: later });
    app.apply(CoreEvent::User(UserAction::Logout));
    assert_eq!(app.admin.sudo.token_valid_until, None);
    assert!(app.admin.sudo.prompt.is_none());
}

#[test]
fn non_sudo_request_never_prompts() {
    let mut app = app_with(&Setup::default());
    // A request the identity check does not cover, refused with SUDO_MODE_REQUIRED.
    let effects = app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Member(
        MemberAction::Kick {
            guild_id: GUILD,
            user_id: OTHER,
            confirmed: true,
        },
    ))));
    let ids: Vec<EffectId> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api { id, .. } => Some(*id),
            _ => None,
        })
        .chain([EffectId(999_999)])
        .collect();
    for id in ids {
        sudo_required(&mut app, id);
        assert!(app.admin.sudo.prompt.is_none());
    }
    // A sudo-capable request's ordinary refusal does not prompt either.
    let id = delete_confirmed(&mut app);
    fail(
        &mut app,
        id,
        CoreError::Http {
            status: 403,
            code: Some("MISSING_PERMISSIONS".to_owned()),
            message: "Missing Permissions".to_owned(),
        },
    );
    assert!(app.admin.sudo.prompt.is_none());
    assert_eq!(app.admin.error.as_deref(), Some("Missing Permissions"));
}

#[test]
fn delete_guild_confirm_then_sudo_then_event() {
    // Not the owner: nothing.
    let mut app = app_with(&Setup {
        owner: false,
        permissions: Permissions::ADMINISTRATOR,
        ..Setup::default()
    });
    for confirmed in [false, true] {
        let effects = admin(
            &mut app,
            AdminAction::DeleteGuild {
                guild_id: GUILD,
                confirmed,
            },
        );
        assert!(effects.is_empty());
        assert_eq!(app.chat.confirm, None);
    }

    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    let effects = admin(
        &mut app,
        AdminAction::DeleteGuild {
            guild_id: GUILD,
            confirmed: false,
        },
    );
    assert!(effects.is_empty());
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::DeleteGuild { guild_id: GUILD })
    );
    let id = delete_confirmed(&mut app);
    assert_eq!(app.chat.confirm, None);
    // A second confirm while one is out sends nothing.
    no_call(&admin(
        &mut app,
        AdminAction::DeleteGuild {
            guild_id: GUILD,
            confirmed: true,
        },
    ));
    sudo_required(&mut app, id);
    let effects = submit(&mut app, password(SECRET));
    let (_, req) = one_call(&effects);
    assert!(matches!(req, ApiRequest::DeleteGuild { sudo: Some(_), .. }));

    app.apply(CoreEvent::Api(ApiResult::GuildDeleted { guild_id: GUILD }));
    assert!(app.admin.sudo.prompt.is_none());
    assert_eq!(app.admin.toast.as_deref(), Some(COMMUNITY_DELETED));
    // The guild goes away by its event, and the settings with it.
    assert!(app.guilds.by_id.contains_key(&GUILD));
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildDelete {
        id: GUILD,
        unavailable: false,
    }));
    assert!(!app.guilds.by_id.contains_key(&GUILD));
    assert!(app.admin.guild_settings.is_none());
}

#[test]
fn delete_guild_flashes_when_form_dirty() {
    let mut app = app_with(&Setup::default());
    open(&mut app, GuildTab::Overview);
    admin(
        &mut app,
        AdminAction::Form(FormAction::Edit(FieldEdit::Name("Renamed".to_owned()))),
    );
    let flash = app.admin.guild_settings.as_ref().expect("settings").flash;
    let effects = admin(
        &mut app,
        AdminAction::DeleteGuild {
            guild_id: GUILD,
            confirmed: false,
        },
    );
    assert!(effects.is_empty());
    assert_eq!(app.chat.confirm, None);
    assert_eq!(
        app.admin.guild_settings.as_ref().expect("settings").flash,
        flash + 1
    );
    // Once reset, it asks.
    admin(&mut app, AdminAction::Form(FormAction::Reset));
    admin(
        &mut app,
        AdminAction::DeleteGuild {
            guild_id: GUILD,
            confirmed: false,
        },
    );
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::DeleteGuild { guild_id: GUILD })
    );
}

#[test]
fn transfer_updates_owner_and_regates_settings() {
    // Only the owner, for another member who is not a bot.
    let mut app = app_with(&Setup {
        owner: false,
        permissions: Permissions::ADMINISTRATOR,
        ..Setup::default()
    });
    admin(
        &mut app,
        AdminAction::Member(MemberAction::OpenTransfer {
            guild_id: GUILD,
            user_id: OTHER,
        }),
    );
    assert!(app.admin.moderation.is_none());

    let mut app = app_with(&Setup::default());
    admin(
        &mut app,
        AdminAction::Member(MemberAction::OpenTransfer {
            guild_id: GUILD,
            user_id: ME,
        }),
    );
    assert!(app.admin.moderation.is_none());

    open(&mut app, GuildTab::Overview);
    admin(
        &mut app,
        AdminAction::Member(MemberAction::OpenTransfer {
            guild_id: GUILD,
            user_id: OTHER,
        }),
    );
    assert_eq!(
        app.admin.moderation,
        Some(ModerationModal::Transfer {
            guild_id: GUILD,
            user_id: OTHER,
        })
    );
    let model = transfer(&app);
    assert_eq!(model.title, "Transfer community ownership");
    assert_eq!(model.name, "Grace");
    assert_eq!(
        model.body,
        "You are about to transfer ownership of this community to Grace. This action is \
         irreversible and you will lose all owner privileges."
    );
    assert_eq!(model.cancel, "Cancel");
    assert_eq!(model.confirm, "Transfer ownership");
    assert!(!model.transferring);

    // Without `confirmed` it asks with the store's confirm.
    no_call(&admin(
        &mut app,
        AdminAction::Member(MemberAction::Transfer { confirmed: false }),
    ));
    assert_eq!(
        app.chat.confirm,
        Some(Confirm::TransferOwnership {
            guild_id: GUILD,
            user_id: OTHER,
        })
    );
    let effects = admin(
        &mut app,
        AdminAction::Member(MemberAction::Transfer { confirmed: true }),
    );
    one_call(&effects);
    assert_eq!(app.chat.confirm, None);
    assert!(transfer(&app).transferring);

    // The answer, then the event: the owner changes and the settings, which the user
    // only saw as the owner, close.
    let mut transferred = guild_json(OTHER);
    transferred["id"] = json!(GUILD.0.to_string());
    app.apply(CoreEvent::Api(ApiResult::OwnershipTransferred(Box::new(
        guild_of(transferred.clone()),
    ))));
    assert!(app.admin.moderation.is_none());
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildUpdate(Box::new(
        guild_of(transferred),
    ))));
    assert_eq!(app.guilds.by_id[&GUILD].guild.owner_id, OTHER);
    assert!(app.admin.guild_settings.is_none());
    assert!(guild::settings_model(&app).is_none());

    // A refusal shows the original's text and keeps the modal.
    let mut app = app_with(&Setup::default());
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
    fail(
        &mut app,
        id,
        CoreError::Http {
            status: 400,
            code: Some("UNKNOWN_MEMBER".to_owned()),
            message: "Unknown member".to_owned(),
        },
    );
    assert_eq!(
        app.admin.error.as_deref(),
        Some("Ownership could not be transferred to Grace at this time.")
    );
    assert!(!transfer(&app).transferring);
}

#[test]
fn mfa_level_save_goes_through_sudo() {
    let mut app = app_with(&Setup {
        mfa: true,
        ..Setup::default()
    });
    open(&mut app, GuildTab::Moderation);
    admin(
        &mut app,
        AdminAction::Form(FormAction::Edit(FieldEdit::RequireTwoFactor(true))),
    );
    let effects = admin(&mut app, AdminAction::Form(FormAction::Save));
    let (id, req) = one_call(&effects);
    let ApiRequest::UpdateGuild { request, .. } = req else {
        panic!("{req:?}")
    };
    let sent = (**request).clone();
    assert_eq!(
        sent,
        GuildUpdateRequest {
            mfa_level: Some(MfaLevel::Elevated),
            ..GuildUpdateRequest::default()
        }
    );
    sudo_required(&mut app, id);
    assert_eq!(prompt(&app).methods, vec![SudoMethod::Totp]);
    let effects = submit(&mut app, SudoAnswer::Totp(SecretString::from("123456")));
    let (_, req) = one_call(&effects);
    let ApiRequest::UpdateGuild {
        guild_id,
        request,
        icon,
        banner,
        sudo: Some(SudoAnswer::Totp(_)),
    } = req
    else {
        panic!("{req:?}")
    };
    // Replayed unchanged, plus the answer.
    assert_eq!(*guild_id, GUILD);
    assert_eq!(**request, sent);
    assert!(icon.is_none() && banner.is_none());
    assert!(
        app.admin
            .guild_settings
            .as_ref()
            .expect("settings")
            .moderation
            .saving
    );

    let mut saved = guild_json(ME);
    saved["mfa_level"] = json!(1);
    app.apply(CoreEvent::Api(ApiResult::GuildUpdated(Box::new(guild_of(
        saved,
    )))));
    assert!(app.admin.sudo.prompt.is_none());
    let settings = app.admin.guild_settings.as_ref().expect("settings");
    assert!(!settings.moderation.saving);
    assert!(!settings.moderation.dirty());
    assert_eq!(app.admin.toast.as_deref(), Some("Community updated"));
}

#[test]
fn second_refusal_replaces_the_held_request() {
    // A moderation save waits for the identity check when a transfer is refused too: the
    // save is given up quietly and the prompt now holds the transfer, which the answer
    // replays and a cancel ends.
    let mut app = app_with(&Setup {
        mfa: true,
        ..Setup::default()
    });
    open(&mut app, GuildTab::Moderation);
    admin(
        &mut app,
        AdminAction::Form(FormAction::Edit(FieldEdit::RequireTwoFactor(true))),
    );
    let (save, _) = one_call(&admin(&mut app, AdminAction::Form(FormAction::Save)));
    sudo_required(&mut app, save);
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

    let settings = app.admin.guild_settings.as_ref().expect("settings");
    assert!(
        !settings.moderation.saving,
        "the replaced save stops saving"
    );
    assert_eq!(settings.moderation.error, None);
    assert!(matches!(
        *prompt(&app).request,
        ApiRequest::TransferOwnership { .. }
    ));
    assert!(transfer(&app).transferring);

    let effects = submit(&mut app, SudoAnswer::Totp(SecretString::from("123456")));
    let (replay, req) = one_call(&effects);
    assert!(
        matches!(req, ApiRequest::TransferOwnership { .. }),
        "{req:?}"
    );
    // The answer for the transfer is refused three times: the transfer fails, loudly.
    wrong_password(&mut app, replay);
    for _ in 0..2 {
        let (replay, _) = one_call(&submit(
            &mut app,
            SudoAnswer::Totp(SecretString::from("123456")),
        ));
        wrong_password(&mut app, replay);
    }
    assert!(app.admin.sudo.prompt.is_none());
    assert!(!transfer(&app).transferring);
}
