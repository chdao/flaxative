//! Voice moderation from the participant menu (Voice plan, Task 20): community mute and
//! deafen, disconnecting a participant and moving them to another voice channel. Each is
//! one `PATCH /guilds/{gid}/members/{uid}` with only its voice fields, as the original's
//! `GuildMemberCommands.update` sends it (the runtime writes the JSON body). Driven through `App::apply` with the fixtures.

use flaxative_core::voice::{MemberModerationFailure, MemberVoiceChange, moderation_failure};
use flaxative_core::{
    ApiRequest, ApiResult, App, CoreConfig, CoreError, CoreEvent, Effect, EffectId, UserAction,
};
use fluxer_proto::{GatewayEvent, Snowflake};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

// Ids of `fixtures/gateway/ready.json`.
const CHARLIE: Snowflake = Snowflake(1_554_240_000_000_000_001);
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GENERAL: Snowflake = Snowflake(1_554_245_923_565_993_984);
const HANGOUT: Snowflake = Snowflake(1_554_245_927_860_961_280);
// Not in any fixture.
const NOWHERE: Snowflake = Snowflake(1_554_249_000_000_000_009);

fn logged_in_app() -> App {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charlie@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(
        serde_json::from_str(WELL_KNOWN).expect("well_known fixture"),
    )));
    app.apply(CoreEvent::Api(ApiResult::Login(
        serde_json::from_str(LOGIN_OK).expect("login_ok fixture"),
    )));
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    let ready = GatewayEvent::from_dispatch("READY", frame["d"].clone()).expect("READY");
    app.apply(CoreEvent::Gateway(ready));
    assert_eq!(app.session.user().map(|user| user.id), Some(CHARLIE));
    app
}

/// The member updates among the effects, in order.
fn member_updates(effects: &[Effect]) -> Vec<(Snowflake, Snowflake, MemberVoiceChange)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req:
                    ApiRequest::UpdateMemberVoice {
                        guild_id,
                        user_id,
                        change,
                    },
                ..
            } => Some((*guild_id, *user_id, change.clone())),
            _ => None,
        })
        .collect()
}

fn user(app: &mut App, action: UserAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(action))
}

#[test]
fn server_mute_patches_member() {
    let mut app = logged_in_app();
    let effects = user(
        &mut app,
        UserAction::ServerMute {
            guild_id: FORKED,
            user_id: ADA,
            muted: true,
        },
    );
    assert_eq!(
        member_updates(&effects),
        [(FORKED, ADA, MemberVoiceChange::Mute(true))]
    );
    let effects = user(
        &mut app,
        UserAction::ServerMute {
            guild_id: FORKED,
            user_id: ADA,
            muted: false,
        },
    );
    assert_eq!(
        member_updates(&effects),
        [(FORKED, ADA, MemberVoiceChange::Mute(false))]
    );
    // The answer changes nothing by itself: the gateway's VOICE_STATE_UPDATE does.
    let after = app.apply(CoreEvent::Api(ApiResult::MemberVoiceUpdated));
    assert!(member_updates(&after).is_empty());
}

#[test]
fn server_deafen_patches_member() {
    let mut app = logged_in_app();
    let effects = user(
        &mut app,
        UserAction::ServerDeafen {
            guild_id: FORKED,
            user_id: ADA,
            deafened: true,
        },
    );
    assert_eq!(
        member_updates(&effects),
        [(FORKED, ADA, MemberVoiceChange::Deaf(true))]
    );
}

#[test]
fn disconnect_user_sends_null_channel_with_connection() {
    let mut app = logged_in_app();
    let effects = user(
        &mut app,
        UserAction::DisconnectUser {
            guild_id: FORKED,
            user_id: ADA,
            connection_id: Some("brisk-marten".to_owned()),
        },
    );
    let change = MemberVoiceChange::Channel {
        channel_id: None,
        connection_id: Some("brisk-marten".to_owned()),
    };
    assert_eq!(member_updates(&effects), [(FORKED, ADA, change)]);
    // The user as a whole: no connection id at all.
    let effects = user(
        &mut app,
        UserAction::DisconnectUser {
            guild_id: FORKED,
            user_id: ADA,
            connection_id: None,
        },
    );
    assert_eq!(
        member_updates(&effects),
        [(
            FORKED,
            ADA,
            MemberVoiceChange::Channel {
                channel_id: None,
                connection_id: None,
            }
        )]
    );
}

#[test]
fn move_user_sends_the_voice_channel() {
    let mut app = logged_in_app();
    let effects = user(
        &mut app,
        UserAction::MoveUser {
            guild_id: FORKED,
            user_id: ADA,
            connection_id: Some("brisk-marten".to_owned()),
            channel_id: HANGOUT,
        },
    );
    let change = MemberVoiceChange::Channel {
        channel_id: Some(HANGOUT),
        connection_id: Some("brisk-marten".to_owned()),
    };
    assert_eq!(member_updates(&effects), [(FORKED, ADA, change)]);
}

#[test]
fn moderation_of_unknown_guild_or_non_voice_channel_sends_nothing() {
    let mut app = logged_in_app();
    let unknown_guild = user(
        &mut app,
        UserAction::ServerMute {
            guild_id: NOWHERE,
            user_id: ADA,
            muted: true,
        },
    );
    assert!(member_updates(&unknown_guild).is_empty());
    // A text channel, and a channel the client does not know.
    for channel_id in [GENERAL, NOWHERE] {
        let effects = user(
            &mut app,
            UserAction::MoveUser {
                guild_id: FORKED,
                user_id: ADA,
                connection_id: None,
                channel_id,
            },
        );
        assert!(member_updates(&effects).is_empty(), "{channel_id:?}");
    }
}

#[test]
fn moderation_needs_a_session() {
    let mut app = App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ));
    let effects = user(
        &mut app,
        UserAction::ServerDeafen {
            guild_id: FORKED,
            user_id: ADA,
            deafened: true,
        },
    );
    assert!(member_updates(&effects).is_empty());
}

/// The id of the one member update among the effects.
fn update_id(effects: &[Effect]) -> EffectId {
    let ids: Vec<EffectId> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::UpdateMemberVoice { .. },
            } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(ids.len(), 1, "{effects:?}");
    ids[0]
}

fn http(status: u16, code: Option<&str>) -> CoreError {
    CoreError::Http {
        status,
        code: code.map(str::to_owned),
        message: "refused".to_owned(),
    }
}

/// `VoiceMemberModerationFailedModal.tsx:13-62`: the code picks the title and body; any
/// other failure shows the action's label over the generic body.
#[test]
fn moderation_failure_modal_strings() {
    const GENERIC: &str = "Something went wrong. Please try again in a moment.";
    let mute = UserAction::ServerMute {
        guild_id: FORKED,
        user_id: ADA,
        muted: true,
    };
    let deafen = UserAction::ServerDeafen {
        guild_id: FORKED,
        user_id: ADA,
        deafened: true,
    };
    let disconnect = UserAction::DisconnectUser {
        guild_id: FORKED,
        user_id: ADA,
        connection_id: Some("ada-1".to_owned()),
    };
    let move_user = UserAction::MoveUser {
        guild_id: FORKED,
        user_id: ADA,
        connection_id: None,
        channel_id: HANGOUT,
    };
    let table = [
        (
            mute.clone(),
            http(403, Some("MISSING_PERMISSIONS")),
            MemberModerationFailure::MissingPermissions,
            "You can't do that",
            "You don't have permission to do this to this member.",
        ),
        (
            disconnect.clone(),
            http(400, Some("USER_NOT_IN_VOICE")),
            MemberModerationFailure::UserNotInVoice,
            "They left the call",
            "This member isn't connected to voice anymore.",
        ),
        (
            move_user.clone(),
            http(404, Some("UNKNOWN_MEMBER")),
            MemberModerationFailure::UnknownMember,
            "Member not found",
            "This member is no longer in the community. Refresh and try again.",
        ),
        (
            mute,
            http(500, None),
            MemberModerationFailure::Other,
            "Community mute",
            GENERIC,
        ),
        (
            deafen,
            CoreError::Network("offline".to_owned()),
            MemberModerationFailure::Other,
            "Community deafen",
            GENERIC,
        ),
        (
            disconnect,
            http(501, Some("CLIENT_NOT_WIRED")),
            MemberModerationFailure::Other,
            "Disconnect",
            GENERIC,
        ),
        (
            move_user,
            http(400, Some("SOMETHING_NEW")),
            MemberModerationFailure::Other,
            "Move to…",
            GENERIC,
        ),
    ];
    for (action, error, kind, title, body) in table {
        let mut app = logged_in_app();
        assert_eq!(moderation_failure(&app), None);
        let effects = user(&mut app, action.clone());
        let id = update_id(&effects);

        // Success shows nothing.
        let mut ok = app.clone();
        ok.apply(CoreEvent::Api(ApiResult::MemberVoiceUpdated));
        assert_eq!(moderation_failure(&ok), None);

        // Another request's failure is not this one's.
        app.apply(CoreEvent::EffectFailed {
            id: EffectId(id.0.wrapping_add(1_000)),
            error: error.clone(),
        });
        assert_eq!(moderation_failure(&app), None, "{action:?}");

        let effects = app.apply(CoreEvent::EffectFailed { id, error });
        assert!(effects.is_empty(), "{effects:?}");
        let modal = moderation_failure(&app).expect("a failure modal");
        assert_eq!(modal.kind, kind, "{action:?}");
        assert_eq!(modal.title, title, "{action:?}");
        assert_eq!(modal.body, body, "{action:?}");

        // Shown until dismissed; the request is forgotten.
        let effects = user(&mut app, UserAction::DismissModerationFailure);
        assert!(effects.is_empty(), "{effects:?}");
        assert_eq!(moderation_failure(&app), None);
    }
}
