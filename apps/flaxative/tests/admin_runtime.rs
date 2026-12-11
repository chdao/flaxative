//! The server administration runtime (Server administration 22) against an in-process
//! `DevServer` playing `fixtures/scenarios/serveradmin.toml`.
//!
//! Requests the store already emits (the Overview save, a member's role, a channel drop) go
//! through the whole runtime: action, request, answer and gateway event back in the store.
//! The others are made with [`admin_rt::perform`], the function the runtime routes them to,
//! with a signed-in client and a [`SudoTokens`] on a fake clock; the devserver records every
//! body it accepted and the sudo token each carried. Nothing here needs a display or leaves
//! the loopback interface.

#![cfg(feature = "devserver")]

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flaxative::admin_rt::{self, Clock, Report, SUDO_TOKEN_LIFETIME, SudoTokens};
use flaxative::record::{REDACTED, REST_FILE, Recorder};
use flaxative::upload_rt::{FileReader, UploadReader};
use flaxative::{AppSnapshot, Config, Handle, Runtime, VoiceBackend};
use flaxative_audio::NullHost;
use flaxative_core::admin::{
    AdminAction, ChannelMove, FieldEdit, FormAction, GuildTab, MemberAction, MoveTarget, SudoAnswer,
};
use flaxative_core::chat::{FileRef, FileSource};
use flaxative_core::{ApiRequest, ApiResult, App, Auth, CoreEvent, UserAction};
use flaxative_platform::Paths;
use flaxative_voice::FakeRoom;
use fluxer_api::{ApiClient, ApiError};
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer, MFA_CODE};
use fluxer_proto::models::{
    BanCreateRequest, ChannelPosition, ChannelUpdateRequest, GuildUpdateRequest,
    MemberSearchRequest, MemberUpdateRequest, PermissionOverwrite, RoleCreateRequest, RolePosition,
    RoleUpdateRequest,
};
use fluxer_proto::{LoginRequest, LoginResponse, MfaLevel, Permissions, Snowflake, Timestamp};
use secrecy::SecretString;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use uuid::Uuid;

const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
const GRACE: Snowflake = Snowflake(1_554_240_000_000_000_004);
const MALLORY: Snowflake = Snowflake(1_554_240_000_000_000_006);
const LINUS: Snowflake = Snowflake(1_554_240_000_000_000_007);
const SPAMFARM: Snowflake = Snowflake(1_554_240_000_000_000_201);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const LOBBY: Snowflake = Snowflake(1_554_245_919_271_026_688);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const HANGOUT: Snowflake = Snowflake(1_554_245_923_565_993_994);
const OFF_TOPIC: Snowflake = Snowflake(1_554_245_923_565_993_995);
const HELPERS: Snowflake = Snowflake(1_554_245_932_155_928_580);
const MEMBERS: Snowflake = Snowflake(1_554_245_932_155_928_590);
const STEP: Duration = Duration::from_secs(30);

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn password(value: &str) -> SudoAnswer {
    SudoAnswer::Password(SecretString::from(value.to_owned()))
}

fn totp(value: &str) -> SudoAnswer {
    SudoAnswer::Totp(SecretString::from(value.to_owned()))
}

/// The wall clock as a timestamp.
fn now() -> Timestamp {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_millis();
    Timestamp::from_unix_millis(i64::try_from(millis).expect("in range")).expect("in range")
}

fn is_sudo_required(result: &Result<ApiResult, ApiError>) -> bool {
    matches!(result, Err(error) if error.is_sudo_required())
}

// ---------------------------------------------------------------------------------------
// `admin_rt::perform` with a signed-in client

/// A devserver, a client signed in to it, and the runtime's sudo token holder on a clock the
/// test moves.
struct Direct {
    server: DevServer,
    client: ApiClient,
    files: FileReader,
    tokens: SudoTokens,
    now: Arc<Mutex<Instant>>,
    /// What the holder told the store.
    reported: Arc<Mutex<Vec<CoreEvent>>>,
}

impl Direct {
    async fn start(scenario: &str) -> Self {
        Self::start_with(scenario, |api| api).await
    }

    /// `wrap` sees the client before it signs in is used (`--record`'s observer).
    async fn start_with(scenario: &str, wrap: impl FnOnce(ApiClient) -> ApiClient) -> Self {
        let server = DevServer::spawn(&fixtures(), scenario);
        let api = ApiClient::new(server.instance_url.clone(), Uuid::nil());
        let LoginResponse::Ok(session) = api
            .login(&LoginRequest {
                login: DEMO_LOGIN.to_owned(),
                password: DEMO_PASSWORD.to_owned(),
            })
            .await
            .expect("the demo login")
        else {
            panic!("the demo login asked for MFA");
        };
        let client = wrap(api).with_token(SecretString::from(session.token));
        let now = Arc::new(Mutex::new(Instant::now()));
        let clock: Clock = {
            let now = Arc::clone(&now);
            Arc::new(move || *now.lock().unwrap())
        };
        Self {
            server,
            client,
            files: FileReader::default(),
            tokens: SudoTokens::with_clock(clock),
            now,
            reported: Arc::default(),
        }
    }

    async fn perform(&self, req: ApiRequest) -> Result<ApiResult, ApiError> {
        let reported = Arc::clone(&self.reported);
        let report: Report = Arc::new(move |event| reported.lock().unwrap().push(event));
        let files: &dyn UploadReader = &self.files;
        admin_rt::perform(&self.client, files, &self.tokens.scope(Some(report)), req).await
    }

    async fn ok(&self, req: ApiRequest) -> ApiResult {
        self.perform(req).await.expect("the request succeeds")
    }

    fn advance(&self, by: Duration) {
        *self.now.lock().unwrap() += by;
    }

    /// The last request the server accepted.
    fn last(&self) -> fluxer_devserver::RecordedRequest {
        self.server
            .admin_script()
            .recorded()
            .pop()
            .expect("a recorded request")
    }

    fn token_reports(&self) -> Vec<Timestamp> {
        self.reported
            .lock()
            .unwrap()
            .iter()
            .filter_map(|event| match event {
                CoreEvent::SudoToken { valid_until } => Some(*valid_until),
                _ => None,
            })
            .collect()
    }
}

fn mfa_on() -> Box<GuildUpdateRequest> {
    Box::new(GuildUpdateRequest {
        mfa_level: Some(MfaLevel::Elevated),
        ..GuildUpdateRequest::default()
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn role_create_edit_reorder_round_trip() {
    let direct = Direct::start("serveradmin").await;
    let ApiResult::RoleCreated { guild_id, role } = direct
        .ok(ApiRequest::CreateRole {
            guild_id: FORKED,
            request: RoleCreateRequest::named("Testers".to_owned()),
        })
        .await
    else {
        panic!("not a created role");
    };
    assert_eq!((guild_id, role.name.as_str()), (FORKED, "Testers"));
    assert_eq!(direct.last().body, json!({"name": "Testers"}));

    let update = RoleUpdateRequest {
        name: Some("QA".to_owned()),
        color: Some(0x00ff_8800),
        hoist: Some(true),
        ..RoleUpdateRequest::default()
    };
    let ApiResult::RoleUpdated { role: updated, .. } = direct
        .ok(ApiRequest::UpdateRole {
            guild_id: FORKED,
            role_id: role.id,
            request: update.clone(),
        })
        .await
    else {
        panic!("not an updated role");
    };
    assert_eq!(updated.name, "QA");
    assert!(updated.hoist);
    let last = direct.last();
    assert_eq!(
        last.path,
        format!("/api/v1/guilds/{FORKED}/roles/{}", role.id)
    );
    assert_eq!(last.body, serde_json::to_value(&update).unwrap());

    let positions = vec![
        RolePosition {
            id: role.id,
            position: 1,
        },
        RolePosition {
            id: MEMBERS,
            position: 2,
        },
    ];
    assert!(matches!(
        direct
            .ok(ApiRequest::UpdateRolePositions {
                guild_id: FORKED,
                positions: positions.clone(),
            })
            .await,
        ApiResult::RolePositionsUpdated { guild_id } if guild_id == FORKED
    ));
    assert_eq!(
        direct.last().body,
        serde_json::to_value(&positions).unwrap()
    );

    assert!(matches!(
        direct
            .ok(ApiRequest::DeleteRole {
                guild_id: FORKED,
                role_id: role.id,
            })
            .await,
        ApiResult::RoleDeleted { role_id, .. } if role_id == role.id
    ));
    assert_eq!(direct.last().method, "DELETE");
}

#[tokio::test(flavor = "multi_thread")]
async fn channel_edit_and_overwrites_round_trip() {
    let direct = Direct::start("serveradmin").await;
    let update = ChannelUpdateRequest {
        name: Some("Board Games".to_owned()),
        topic: Some(Some("Dice and cards".to_owned())),
        rate_limit_per_user: Some(30),
        ..ChannelUpdateRequest::default()
    };
    let ApiResult::ChannelUpdated(channel) = direct
        .ok(ApiRequest::UpdateChannel {
            channel_id: GENERAL,
            request: Box::new(update.clone()),
        })
        .await
    else {
        panic!("not an updated channel");
    };
    assert_eq!(channel.name.as_deref(), Some("board-games"));
    assert_eq!(channel.topic.as_deref(), Some("Dice and cards"));
    assert_eq!(direct.last().body, serde_json::to_value(&update).unwrap());

    // The whole override list, replaced.
    let overwrites = vec![PermissionOverwrite {
        id: HELPERS,
        kind: 0,
        allow: Permissions::SEND_MESSAGES,
        deny: Permissions::ADD_REACTIONS,
    }];
    let ApiResult::ChannelUpdated(channel) = direct
        .ok(ApiRequest::UpdateChannel {
            channel_id: GENERAL,
            request: Box::new(ChannelUpdateRequest {
                permission_overwrites: Some(overwrites.clone()),
                ..ChannelUpdateRequest::default()
            }),
        })
        .await
    else {
        panic!("not an updated channel");
    };
    assert_eq!(channel.permission_overwrites, overwrites);
    assert_eq!(
        direct.last().body,
        json!({"permission_overwrites": serde_json::to_value(&overwrites).unwrap()})
    );

    // The follower count and the voice regions are read too.
    assert!(matches!(
        direct
            .ok(ApiRequest::FetchFollowerStats {
                channel_id: GENERAL
            })
            .await,
        ApiResult::FollowerStats { channel_id, .. } if channel_id == GENERAL
    ));
    let ApiResult::RtcRegions { regions, .. } = direct
        .ok(ApiRequest::FetchRtcRegions {
            channel_id: HANGOUT,
        })
        .await
    else {
        panic!("not the regions");
    };
    assert!(!regions.is_empty());
}

/// The forum "ideas" of the scenario.
const IDEAS: Snowflake = Snowflake(1_554_245_923_565_993_991);

/// A forum's Overview fields and its tag editor's three routes (forum settings parity):
/// the PATCH stores the forum fields, the 18+ and content warning, and the tags are created,
/// renamed and deleted one at a time, each answer the forum as it is now.
#[tokio::test(flavor = "multi_thread")]
async fn forum_settings_and_tags_round_trip() {
    use fluxer_proto::models::{DefaultReaction, ForumTagRequest};
    use fluxer_proto::{ContentWarningLevel, ForumLayout, ForumSortOrder};
    let direct = Direct::start("serveradmin").await;
    let update = ChannelUpdateRequest {
        topic: Some(Some("g".repeat(2000))),
        default_reaction_emoji: Some(Some(DefaultReaction {
            emoji_id: None,
            emoji_name: Some("🔥".to_owned()),
        })),
        default_sort_order: Some(ForumSortOrder::CreationTime),
        default_forum_layout: Some(ForumLayout::Grid),
        flags: Some(0),
        default_auto_archive_duration: Some(10_080),
        default_thread_rate_limit_per_user: Some(60),
        nsfw_override: Some(Some(true)),
        content_warning_level: Some(ContentWarningLevel::ContentWarning),
        content_warning_text: Some(Some("Spoilers.".to_owned())),
        ..ChannelUpdateRequest::default()
    };
    let ApiResult::ChannelUpdated(forum) = direct
        .ok(ApiRequest::UpdateChannel {
            channel_id: IDEAS,
            request: Box::new(update.clone()),
        })
        .await
    else {
        panic!("not an updated channel");
    };
    assert_eq!(direct.last().body, serde_json::to_value(&update).unwrap());
    assert_eq!(forum.topic.as_ref().map(String::len), Some(2000));
    assert_eq!(
        forum
            .default_reaction_emoji
            .as_ref()
            .and_then(|emoji| emoji.emoji_name.as_deref()),
        Some("🔥")
    );
    assert_eq!(forum.default_sort_order, Some(ForumSortOrder::CreationTime));
    assert_eq!(forum.default_forum_layout, Some(ForumLayout::Grid));
    assert_eq!(forum.flags, 0, "REQUIRE_TAG cleared");
    assert_eq!(forum.default_auto_archive_duration, Some(10_080));
    assert_eq!(forum.default_thread_rate_limit_per_user, Some(60));
    assert_eq!(forum.nsfw_override, Some(true));
    assert_eq!(
        forum.content_warning_level,
        ContentWarningLevel::ContentWarning
    );
    assert_eq!(forum.content_warning_text.as_deref(), Some("Spoilers."));
    let tags_before = forum.available_tags.len();

    let tag = ForumTagRequest {
        name: "Question".to_owned(),
        moderated: true,
        emoji_id: None,
        emoji_name: Some("❓".to_owned()),
    };
    let ApiResult::ForumTagsChanged(forum) = direct
        .ok(ApiRequest::CreateForumTag {
            channel_id: IDEAS,
            tag: tag.clone(),
        })
        .await
    else {
        panic!("not the forum");
    };
    assert_eq!(direct.last().method, "POST");
    assert_eq!(direct.last().body, serde_json::to_value(&tag).unwrap());
    assert_eq!(forum.available_tags.len(), tags_before + 1);
    let created = forum.available_tags.last().expect("the new tag").clone();
    assert_eq!(created.name, "Question");
    assert!(created.moderated);

    let ApiResult::ForumTagsChanged(forum) = direct
        .ok(ApiRequest::UpdateForumTag {
            channel_id: IDEAS,
            tag_id: created.id,
            tag: ForumTagRequest {
                name: "Questions".to_owned(),
                ..ForumTagRequest::default()
            },
        })
        .await
    else {
        panic!("not the forum");
    };
    assert_eq!(direct.last().method, "PUT");
    let renamed = forum
        .available_tags
        .iter()
        .find(|tag| tag.id == created.id)
        .expect("still there");
    assert_eq!(renamed.name, "Questions");
    assert_eq!(renamed.emoji(), None);

    let ApiResult::ForumTagsChanged(forum) = direct
        .ok(ApiRequest::DeleteForumTag {
            channel_id: IDEAS,
            tag_id: created.id,
        })
        .await
    else {
        panic!("not the forum");
    };
    assert_eq!(direct.last().method, "DELETE");
    assert_eq!(forum.available_tags.len(), tags_before);
}

#[tokio::test(flavor = "multi_thread")]
async fn timeout_kick_ban_round_trip() {
    let direct = Direct::start("serveradmin").await;
    let until = Timestamp::from_unix_millis(now().unix_millis() + 60 * 60 * 1000).unwrap();
    let request = MemberUpdateRequest {
        communication_disabled_until: Some(Some(until)),
        timeout_reason: Some("Cool down".to_owned()),
        ..MemberUpdateRequest::default()
    };
    let ApiResult::MemberUpdated { guild_id, member } = direct
        .ok(ApiRequest::UpdateMember {
            guild_id: FORKED,
            user_id: LINUS,
            request: Box::new(request.clone()),
        })
        .await
    else {
        panic!("not an updated member");
    };
    assert_eq!((guild_id, member.user.id()), (FORKED, LINUS));
    assert!(member.communication_disabled_until.is_some());
    assert_eq!(direct.last().body, serde_json::to_value(&request).unwrap());

    // The user's own nickname goes to `@me`.
    let ApiResult::OwnMemberUpdated { member, .. } = direct
        .ok(ApiRequest::UpdateOwnMember {
            guild_id: FORKED,
            request: Box::new(MemberUpdateRequest::nick("Chuck")),
        })
        .await
    else {
        panic!("not the own member");
    };
    assert_eq!(member.nick.as_deref(), Some("Chuck"));
    assert_eq!(
        direct.last().path,
        format!("/api/v1/guilds/{FORKED}/members/@me")
    );

    assert!(matches!(
        direct
            .ok(ApiRequest::KickMember {
                guild_id: FORKED,
                user_id: MALLORY,
            })
            .await,
        ApiResult::MemberKicked { user_id, .. } if user_id == MALLORY
    ));
    assert!(
        direct
            .server
            .admin_script()
            .member(FORKED, MALLORY)
            .is_none()
    );

    let ban = BanCreateRequest {
        delete_message_seconds: 86_400,
        reason: Some("Spamming".to_owned()),
        ban_duration_seconds: 3_600,
    };
    assert!(matches!(
        direct
            .ok(ApiRequest::BanMember {
                guild_id: FORKED,
                user_id: LINUS,
                request: ban.clone(),
            })
            .await,
        ApiResult::MemberBanned { user_id, .. } if user_id == LINUS
    ));
    assert_eq!(direct.last().body, serde_json::to_value(&ban).unwrap());

    // A refusal is the server's code, not a 501.
    let refused = direct
        .perform(ApiRequest::KickMember {
            guild_id: FORKED,
            user_id: ME,
        })
        .await
        .expect_err("nobody kicks themselves");
    assert!(
        matches!(&refused, ApiError::Http { status, .. } if *status != 501),
        "{refused:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn bans_and_invites_lists() {
    let direct = Direct::start("serveradmin").await;
    let ApiResult::Bans { guild_id, bans } =
        direct.ok(ApiRequest::FetchBans { guild_id: FORKED }).await
    else {
        panic!("not the bans");
    };
    assert_eq!((guild_id, bans.len()), (FORKED, 3));
    assert!(matches!(
        direct
            .ok(ApiRequest::UnbanMember {
                guild_id: FORKED,
                user_id: SPAMFARM,
            })
            .await,
        ApiResult::MemberUnbanned { user_id, .. } if user_id == SPAMFARM
    ));
    let ApiResult::Bans { bans, .. } = direct.ok(ApiRequest::FetchBans { guild_id: FORKED }).await
    else {
        panic!("not the bans");
    };
    assert_eq!(bans.len(), 2);

    let ApiResult::GuildInvites { invites, .. } = direct
        .ok(ApiRequest::FetchGuildInvites { guild_id: FORKED })
        .await
    else {
        panic!("not the invites");
    };
    assert_eq!(invites.len(), 3);
    assert!(matches!(
        direct
            .ok(ApiRequest::DeleteInvite {
                code: "Hq7mPz2K".to_owned(),
            })
            .await,
        ApiResult::InviteDeleted { code } if code == "Hq7mPz2K"
    ));
    let ApiResult::GuildInvites { invites, .. } = direct
        .ok(ApiRequest::FetchGuildInvites { guild_id: FORKED })
        .await
    else {
        panic!("not the invites");
    };
    assert_eq!(invites.len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn members_search_round_trip() {
    let direct = Direct::start("serveradmin").await;
    let request = MemberSearchRequest::default();
    let ApiResult::MembersFound {
        guild_id,
        seq,
        response,
    } = direct
        .ok(ApiRequest::SearchMembers {
            guild_id: FORKED,
            seq: 7,
            request: Box::new(request.clone()),
        })
        .await
    else {
        panic!("not a search answer");
    };
    assert_eq!(
        (guild_id, seq),
        (FORKED, 7),
        "the sequence number comes back"
    );
    assert_eq!(response.members.len(), 25);
    assert_eq!(response.total_result_count, 40);
    let last = direct.last();
    assert_eq!(last.path, format!("/api/v1/guilds/{FORKED}/members-search"));
    assert_eq!(last.body, serde_json::to_value(&request).unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn delete_guild_asks_sudo_then_succeeds() {
    let direct = Direct::start("serveradmin").await;
    let first = direct
        .perform(ApiRequest::DeleteGuild {
            guild_id: FORKED,
            sudo: None,
        })
        .await;
    assert!(is_sudo_required(&first), "{first:?}");
    assert!(!direct.tokens.holds());
    assert!(direct.token_reports().is_empty());

    // A wrong password is the field's error, and no token.
    let wrong = direct
        .perform(ApiRequest::DeleteGuild {
            guild_id: FORKED,
            sudo: Some(password("not it")),
        })
        .await
        .expect_err("a wrong password");
    assert!(wrong.is_sudo_verification_failure(), "{wrong:?}");
    assert!(!direct.tokens.holds());

    // The same request with the password: the body carries it, and the answer's token is
    // kept and reported to the store.
    let before = now();
    assert!(matches!(
        direct
            .ok(ApiRequest::DeleteGuild {
                guild_id: FORKED,
                sudo: Some(password(DEMO_PASSWORD)),
            })
            .await,
        ApiResult::GuildDeleted { guild_id } if guild_id == FORKED
    ));
    let last = direct.last();
    assert_eq!(last.path, format!("/api/v1/guilds/{FORKED}/delete"));
    assert_eq!(last.body, json!({"password": DEMO_PASSWORD}));
    assert!(direct.tokens.holds());
    let reports = direct.token_reports();
    assert_eq!(reports.len(), 1);
    let lifetime = reports[0].unix_millis() - before.unix_millis();
    assert!(
        (269_000..=272_000).contains(&lifetime),
        "valid for 4.5 minutes: {lifetime} ms"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn second_sudo_action_within_4_5_minutes_is_not_asked() {
    let direct = Direct::start("serveradmin").await;
    direct.server.admin_script().set_account_has_2fa(true);
    // Requiring 2FA for moderators, answered with the authenticator.
    let ApiResult::GuildUpdated(guild) = direct
        .ok(ApiRequest::UpdateGuild {
            guild_id: FORKED,
            request: mfa_on(),
            icon: None,
            banner: None,
            sudo: Some(totp(MFA_CODE)),
        })
        .await
    else {
        panic!("not an updated guild");
    };
    assert_eq!(guild.mfa_level, MfaLevel::Elevated);
    assert_eq!(
        direct.last().body,
        json!({"mfa_level": 1, "mfa_method": "totp", "mfa_code": MFA_CODE})
    );
    assert!(direct.tokens.holds(), "a token is held");

    // Four minutes later, deleting the community asks nothing: the token goes along.
    direct.advance(Duration::from_secs(240));
    assert!(matches!(
        direct
            .ok(ApiRequest::DeleteGuild {
                guild_id: FORKED,
                sudo: None,
            })
            .await,
        ApiResult::GuildDeleted { .. }
    ));
    let last = direct.last();
    assert_eq!(last.body, json!({}));
    assert!(last.sudo_token.is_some(), "the held token was sent");
    // The answer's token replaced the held one, from now.
    assert_eq!(direct.token_reports().len(), 2);
    direct.advance(SUDO_TOKEN_LIFETIME - Duration::from_secs(1));
    assert!(direct.tokens.holds(), "renewed by the second answer");
}

#[tokio::test(flavor = "multi_thread")]
async fn token_dropped_after_expiry_and_on_logout() {
    let direct = Direct::start("serveradmin").await;
    direct.server.admin_script().set_account_has_2fa(true);
    direct
        .ok(ApiRequest::UpdateGuild {
            guild_id: FORKED,
            request: mfa_on(),
            icon: None,
            banner: None,
            sudo: Some(totp(MFA_CODE)),
        })
        .await;
    assert!(direct.tokens.holds());

    // 4.5 minutes on, the token is not sent and the server asks again.
    direct.advance(SUDO_TOKEN_LIFETIME);
    assert!(!direct.tokens.holds());
    let asked = direct
        .perform(ApiRequest::DeleteGuild {
            guild_id: FORKED,
            sudo: None,
        })
        .await;
    assert!(is_sudo_required(&asked), "{asked:?}");

    // A fresh token, then the session ends: dropped, and a request of the old session
    // answered afterwards brings none back.
    let old_session = direct.tokens.scope(None);
    direct
        .ok(ApiRequest::TransferOwnership {
            guild_id: FORKED,
            new_owner_id: GRACE,
            sudo: Some(totp(MFA_CODE)),
        })
        .await;
    assert!(direct.tokens.holds());
    direct.tokens.end_session();
    assert!(!direct.tokens.holds());
    let files: &dyn UploadReader = &direct.files;
    let late = admin_rt::perform(
        &direct.client,
        files,
        &old_session,
        ApiRequest::TransferOwnership {
            guild_id: FORKED,
            new_owner_id: ME,
            sudo: Some(totp(MFA_CODE)),
        },
    )
    .await;
    // Grace owns it now: refused either way, and nothing is kept.
    assert!(late.is_err());
    assert!(!direct.tokens.holds());
}

#[tokio::test(flavor = "multi_thread")]
async fn record_file_has_no_password_code_or_token() {
    const WRONG: &str = "hunter2-not-the-password";
    let dir = tempfile::tempdir().expect("temp dir");
    let recorder = Arc::new(Recorder::create(dir.path()).expect("recorder"));
    let tap = Arc::clone(&recorder);
    // The runtime's own wiring of `--record` (`Executor::client`).
    let direct = Direct::start_with("serveradmin", move |api| {
        api.with_observer(Arc::new(move |exchange| {
            tap.rest_exchange(
                exchange.method,
                exchange.url,
                exchange.request_body,
                exchange.status,
                exchange.response_body,
            );
        }))
    })
    .await;
    let wrong = direct
        .perform(ApiRequest::DeleteGuild {
            guild_id: FORKED,
            sudo: Some(password(WRONG)),
        })
        .await;
    assert!(wrong.is_err());
    // A code answer (an authenticator on the account) gets a token…
    direct.server.admin_script().set_account_has_2fa(true);
    direct
        .ok(ApiRequest::UpdateGuild {
            guild_id: FORKED,
            request: mfa_on(),
            icon: None,
            banner: None,
            sudo: Some(totp(MFA_CODE)),
        })
        .await;
    assert!(direct.tokens.holds());
    // …which goes along with the next one, answered with the password as well.
    direct.server.admin_script().set_account_has_2fa(false);
    direct
        .ok(ApiRequest::TransferOwnership {
            guild_id: FORKED,
            new_owner_id: GRACE,
            sudo: Some(password(DEMO_PASSWORD)),
        })
        .await;
    let sent = direct
        .server
        .admin_script()
        .recorded()
        .into_iter()
        .filter_map(|request| request.sudo_token)
        .collect::<Vec<_>>();
    drop(direct);

    let text = std::fs::read_to_string(dir.path().join(REST_FILE)).expect("the recording");
    assert!(
        !text.contains(WRONG),
        "the wrong password is in the recording"
    );
    for token in &sent {
        assert!(
            !text.contains(token.as_str()),
            "a sudo token is in the recording"
        );
    }
    let mut verifications = 0;
    for line in text.lines() {
        let line: Value = serde_json::from_str(line).expect("a JSON line");
        for field in ["password", "mfa_code"] {
            if let Some(value) = line["request"].get(field) {
                assert_eq!(value, REDACTED, "{field} recorded");
                verifications += 1;
            }
        }
    }
    assert!(verifications >= 3, "the answers were sent and redacted");
}

#[tokio::test(flavor = "multi_thread")]
async fn no_request_answers_501() {
    let direct = Direct::start("serveradmin").await;
    let requests = vec![
        ApiRequest::FetchBans { guild_id: FORKED },
        ApiRequest::FetchGuildInvites { guild_id: FORKED },
        ApiRequest::FetchRtcRegions {
            channel_id: HANGOUT,
        },
        ApiRequest::FetchFollowerStats {
            channel_id: GENERAL,
        },
        ApiRequest::SearchMembers {
            guild_id: FORKED,
            seq: 1,
            request: Box::default(),
        },
        ApiRequest::UpdateGuild {
            guild_id: FORKED,
            request: Box::new(GuildUpdateRequest {
                name: Some("Forked".to_owned()),
                ..GuildUpdateRequest::default()
            }),
            icon: None,
            banner: None,
            sudo: None,
        },
        ApiRequest::CreateRole {
            guild_id: FORKED,
            request: RoleCreateRequest::named("New role".to_owned()),
        },
        ApiRequest::UpdateRole {
            guild_id: FORKED,
            role_id: HELPERS,
            request: RoleUpdateRequest {
                mentionable: Some(true),
                ..RoleUpdateRequest::default()
            },
        },
        ApiRequest::UpdateRolePositions {
            guild_id: FORKED,
            positions: vec![RolePosition {
                id: MEMBERS,
                position: 1,
            }],
        },
        ApiRequest::UpdateChannel {
            channel_id: GENERAL,
            request: Box::new(ChannelUpdateRequest {
                rate_limit_per_user: Some(5),
                ..ChannelUpdateRequest::default()
            }),
        },
        ApiRequest::UpdateChannelPositions {
            guild_id: FORKED,
            positions: vec![ChannelPosition::moved(
                OFF_TOPIC,
                Some(LOBBY),
                Some(GENERAL),
                1,
            )],
        },
        ApiRequest::UpdateMember {
            guild_id: FORKED,
            user_id: LINUS,
            request: Box::new(MemberUpdateRequest::nick("Lin")),
        },
        ApiRequest::UpdateOwnMember {
            guild_id: FORKED,
            request: Box::new(MemberUpdateRequest::nick("Me")),
        },
        ApiRequest::AddMemberRole {
            guild_id: FORKED,
            user_id: LINUS,
            role_id: MEMBERS,
        },
        ApiRequest::RemoveMemberRole {
            guild_id: FORKED,
            user_id: LINUS,
            role_id: MEMBERS,
        },
        ApiRequest::UnbanMember {
            guild_id: FORKED,
            user_id: SPAMFARM,
        },
        ApiRequest::DeleteInvite {
            code: "tmpVisit".to_owned(),
        },
        ApiRequest::DeleteRole {
            guild_id: FORKED,
            role_id: MEMBERS,
        },
        ApiRequest::KickMember {
            guild_id: FORKED,
            user_id: MALLORY,
        },
        ApiRequest::BanMember {
            guild_id: FORKED,
            user_id: LINUS,
            request: BanCreateRequest::default(),
        },
        ApiRequest::TransferOwnership {
            guild_id: FORKED,
            new_owner_id: GRACE,
            sudo: None,
        },
        ApiRequest::DeleteGuild {
            guild_id: FORKED,
            sudo: None,
        },
    ];
    assert_eq!(
        requests.len(),
        22,
        "every request of Server administration 9a"
    );
    for req in requests {
        let name = format!("{req:?}");
        assert!(admin_rt::handles(&req), "not routed to admin_rt: {name}");
        match direct.perform(req).await {
            Ok(_) => {}
            Err(ApiError::Http { status, code, .. }) => assert!(
                status != 501 && code.as_deref() != Some("CLIENT_NOT_WIRED"),
                "{name} answered {status} {code:?}"
            ),
            Err(error) => panic!("{name}: {error}"),
        }
    }
    // A request of another area is not this module's.
    assert!(!admin_rt::handles(&ApiRequest::FetchRelationships));
}

// ---------------------------------------------------------------------------------------
// The whole runtime

struct Rig {
    events: mpsc::Sender<CoreEvent>,
    handle: Handle,
    dir: tempfile::TempDir,
}

impl Rig {
    fn start(scenario: &str) -> Rig {
        let dir = tempfile::tempdir().expect("temp dir");
        let (room, _room_control) = FakeRoom::new();
        let (host, audio) = NullHost::new();
        let config = Config {
            devserver: Some(scenario.to_owned()),
            ..Config::default()
        };
        let (events, _applied, handle) =
            Runtime::new(config, Paths::under(&dir.path().join("home")))
                .with_voice_backend(VoiceBackend::paced_null(room, host, audio))
                .start();
        Rig {
            events,
            handle,
            dir,
        }
    }

    async fn wait_for(&self, what: &str, condition: impl Fn(&App) -> bool) -> AppSnapshot {
        let mut snapshots = self.handle.snapshots();
        let snapshot = tokio::time::timeout(STEP, snapshots.wait_for(|app| condition(app)))
            .await
            .unwrap_or_else(|_| panic!("timed out waiting for: {what}"))
            .unwrap_or_else(|_| panic!("the runtime stopped while waiting for: {what}"));
        AppSnapshot::clone(&snapshot)
    }

    async fn send(&self, action: AdminAction) {
        self.events
            .send(CoreEvent::User(UserAction::Admin(action)))
            .await
            .expect("the runtime is running");
    }

    async fn logged_in(&self) -> AppSnapshot {
        self.wait_for("login and READY", |app| {
            matches!(app.session.auth, Auth::LoggedIn { .. })
                && app.guilds.by_id.contains_key(&FORKED)
        })
        .await
    }

    fn recorded(&self) -> Vec<fluxer_devserver::RecordedRequest> {
        self.handle
            .admin_script()
            .expect("the devserver runs")
            .recorded()
    }

    async fn open_overview(&self) {
        self.send(AdminAction::OpenGuildSettings {
            guild_id: FORKED,
            tab: Some(GuildTab::Overview),
        })
        .await;
        self.wait_for("community settings open", |app| {
            app.admin.guild_settings.is_some()
        })
        .await;
    }
}

fn guild_name(app: &App) -> Option<&str> {
    app.guilds
        .by_id
        .get(&FORKED)
        .map(|record| record.guild.name.as_str())
}

#[tokio::test(flavor = "multi_thread")]
async fn guild_overview_save_round_trip() {
    let rig = Rig::start("serveradmin");
    rig.logged_in().await;
    rig.open_overview().await;
    rig.send(AdminAction::Form(FormAction::Edit(FieldEdit::Name(
        "Forked & Friends".to_owned(),
    ))))
    .await;
    rig.send(AdminAction::Form(FormAction::Save)).await;
    rig.wait_for("the new name in the store", |app| {
        guild_name(app) == Some("Forked & Friends")
    })
    .await;
    let last = rig.recorded().pop().expect("the PATCH");
    assert_eq!(last.method, "PATCH");
    assert_eq!(last.path, format!("/api/v1/guilds/{FORKED}"));
    assert_eq!(
        last.body,
        json!({"name": "Forked & Friends"}),
        "only the changed field"
    );
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn icon_sent_as_data_uri() {
    let rig = Rig::start("serveradmin");
    let app = rig.logged_in().await;
    let icon_before = app.guilds.by_id[&FORKED].guild.icon.clone();
    let path = rig.dir.path().join("icon.png");
    image::RgbaImage::from_pixel(128, 128, image::Rgba([30, 120, 200, 255]))
        .save(&path)
        .expect("write the icon");
    let size = std::fs::metadata(&path).expect("icon").len();
    let icon = FileRef {
        id: 1,
        source: FileSource::Path(path),
        name: "icon.png".to_owned(),
        size,
        content_type: "image/png".to_owned(),
    };
    rig.open_overview().await;
    rig.send(AdminAction::Form(FormAction::Edit(FieldEdit::Icon(Some(
        icon,
    )))))
    .await;
    rig.send(AdminAction::Form(FormAction::Save)).await;
    rig.wait_for("a new icon in the store", |app| {
        app.guilds
            .by_id
            .get(&FORKED)
            .is_some_and(|record| record.guild.icon.is_some() && record.guild.icon != icon_before)
    })
    .await;
    let last = rig.recorded().pop().expect("the PATCH");
    let sent = last.body["icon"].as_str().expect("an icon string");
    assert!(sent.starts_with("data:image/png;base64,"), "{sent:.40}");
    rig.handle.shutdown().await;
}

fn member_roles(app: &App, user: Snowflake) -> Vec<Snowflake> {
    app.guilds
        .by_id
        .get(&FORKED)
        .and_then(|record| record.members.get(&user))
        .map(|member| member.roles.clone())
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn member_role_toggle_round_trip() {
    let rig = Rig::start("serveradmin");
    let app = rig.logged_in().await;
    assert!(!member_roles(&app, ME).contains(&HELPERS));
    let toggle = || {
        AdminAction::Member(MemberAction::ToggleRole {
            guild_id: FORKED,
            user_id: ME,
            role_id: HELPERS,
        })
    };
    rig.send(toggle()).await;
    rig.wait_for("Helpers given", |app| {
        member_roles(app, ME).contains(&HELPERS)
    })
    .await;
    let last = rig.recorded().pop().expect("the PUT");
    assert_eq!(
        (last.method.as_str(), last.path.as_str()),
        (
            "PUT",
            format!("/api/v1/guilds/{FORKED}/members/{ME}/roles/{HELPERS}").as_str()
        )
    );
    rig.send(toggle()).await;
    rig.wait_for("Helpers taken", |app| {
        !member_roles(app, ME).contains(&HELPERS)
    })
    .await;
    assert_eq!(rig.recorded().pop().expect("the DELETE").method, "DELETE");
    rig.handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn channel_move_round_trip() {
    let rig = Rig::start("serveradmin");
    let app = rig.logged_in().await;
    assert_ne!(app.channels.by_id[&OFF_TOPIC].parent_id, Some(LOBBY));
    rig.send(AdminAction::MoveChannel(ChannelMove {
        channel: OFF_TOPIC,
        target: MoveTarget::After(GENERAL),
    }))
    .await;
    rig.wait_for("#off-topic in Lobby", |app| {
        app.channels.by_id[&OFF_TOPIC].parent_id == Some(LOBBY) && app.admin.reorder.is_none()
    })
    .await;
    let last = rig.recorded().pop().expect("the PATCH");
    assert_eq!(last.path, format!("/api/v1/guilds/{FORKED}/channels"));
    let elements = last.body.as_array().expect("an array");
    assert_eq!(elements.len(), 1, "one element, as the original");
    assert_eq!(elements[0]["id"], OFF_TOPIC.to_string());
    assert_eq!(elements[0]["parent_id"], LOBBY.to_string());
    rig.handle.shutdown().await;
}
