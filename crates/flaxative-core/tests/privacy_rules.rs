//! The privacy rules and the data requests of the user settings (Settings plan Task 17; spec
//! §9): the flag arithmetic of the friend-request, call and group-chat rows, the "apply to
//! all communities" question, the voice-activity cooldown, the export's status and polling,
//! and the data-request wizard. The pure rules are checked against tables copied from the
//! original's handlers; the store is driven as the Privacy page will drive it.

use std::time::Duration;

use flaxative_core::admin::{AdminAction, SudoAction, SudoAnswer};
use flaxative_core::error::CoreError;
use flaxative_core::persist::{LocalSettings, PersistResult};
use flaxative_core::selectors::settings_pages;
use flaxative_core::settings::data_requests::{
    self, DataRequestAction, DateMode, ExportStatus, Kind, RequestKind, Scope, Step,
};
use flaxative_core::settings::privacy::{
    self, CustomGroup, DmAnswer, DmSenders, FriendSource, Permission, PrivacyAction,
    VOICE_ACTIVITY_COOLDOWN,
};
use flaxative_core::settings::{Private, SettingsAction};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreEvent, Effect, SettingsTab, UserAction,
};
use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::models::data_requests::{FilterScope, GuildFilterMode, Harvest, HarvestDownload};
use fluxer_proto::{
    FriendSourceFlags, GatewayEvent, GroupDmAddFlags, IncomingCallFlags, LoginResponse,
    ReadyPayload, Snowflake, Timestamp, WellKnown,
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::json;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");

/// The fixture's two communities ("Forked" and the other), lowest id first.
const GUILD_A: Snowflake = Snowflake(1_554_245_914_976_059_392);
const GUILD_B: Snowflake = Snowflake(1_554_245_914_976_059_393);

fn ready() -> ReadyPayload {
    let frame: serde_json::Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready")
}

/// A store logged in after `READY` with `ready`.
fn app_with(ready: ReadyPayload) -> App {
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
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app
}

fn fresh() -> App {
    app_with(ready())
}

/// A store whose user is in no community.
fn app_without_guilds() -> App {
    let mut ready = ready();
    ready.guilds.clear();
    app_with(ready)
}

fn privacy(app: &mut App, action: PrivacyAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::Privacy(action),
    )))
}

fn wizard(app: &mut App, action: DataRequestAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Settings(
        SettingsAction::DataRequest(action),
    )))
}

/// The settings writes among `effects`, with their `seq`.
fn writes(effects: &[Effect]) -> Vec<(u64, UserSettingsPatch)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req: ApiRequest::WriteUserSettings { seq, patch, .. },
                ..
            } => Some((*seq, (**patch).clone())),
            _ => None,
        })
        .collect()
}

/// The one request among `effects` that is not a settings write.
fn request(effects: &[Effect]) -> Option<(flaxative_core::EffectId, ApiRequest)> {
    let mut found = effects.iter().filter_map(|effect| match effect {
        Effect::Api { id, req } if !matches!(req, ApiRequest::WriteUserSettings { .. }) => {
            Some((*id, req.clone()))
        }
        _ => None,
    });
    let first = found.next();
    assert!(found.next().is_none(), "one request at most: {effects:?}");
    first
}

fn timers(effects: &[Effect]) -> Vec<(flaxative_core::TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

fn at(ms: i64) -> Timestamp {
    Timestamp::from_unix_millis(ms).expect("in range")
}

const HOUR_MS: i64 = 60 * 60 * 1000;
/// 2026-11-22T12:00:00Z.
const NOW_MS: i64 = 1_795_348_800_000;

fn calls(bits: u32) -> IncomingCallFlags {
    IncomingCallFlags::from_bits_retain(bits)
}

fn groups(bits: u32) -> GroupDmAddFlags {
    GroupDmAddFlags::from_bits_retain(bits)
}

fn http(status: u16, code: &str, message: &str) -> CoreError {
    CoreError::Http {
        status,
        code: Some(code.to_owned()),
        message: message.to_owned(),
    }
}

// --- Friend requests (`ConnectionsTab.tsx:303-318`) -------------------------------------

#[test]
fn everyone_forces_the_other_two_on_and_disabled() {
    let row = privacy::friend_requests(FriendSourceFlags::NO_RELATION);
    assert!(row.everyone);
    assert!(row.friends_of_friends && row.community_members, "read on");
    assert!(row.others_disabled);

    let row = privacy::friend_requests(FriendSourceFlags::MUTUAL_FRIENDS);
    assert!(!row.everyone && row.friends_of_friends && !row.community_members);
    assert!(!row.others_disabled);

    // Each switch toggles its own bit on the flags as shown (`handleFriendRequestToggle`):
    // turning "Everyone" off leaves the other bits as they were stored.
    let flags = FriendSourceFlags::NO_RELATION | FriendSourceFlags::MUTUAL_GUILDS;
    assert_eq!(
        privacy::friend_source(flags, FriendSource::Everyone, false),
        FriendSourceFlags::MUTUAL_GUILDS
    );
    assert_eq!(
        privacy::friend_source(
            FriendSourceFlags::MUTUAL_GUILDS,
            FriendSource::FriendsOfFriends,
            true
        ),
        FriendSourceFlags::MUTUAL_GUILDS | FriendSourceFlags::MUTUAL_FRIENDS
    );
    // Unknown bits stay.
    let unknown = FriendSourceFlags::from_bits_retain(1 << 9);
    assert_eq!(
        privacy::friend_source(unknown, FriendSource::CommunityMembers, true).bits(),
        (1 << 9) | 2
    );

    // Through the store: the write carries the new set.
    let mut app = fresh();
    let shown = settings_pages::friend_requests(&app);
    assert!(
        !shown.everyone,
        "the fixture has no member: the non-adult default 1|2"
    );
    let effects = privacy(
        &mut app,
        PrivacyAction::SetFriendSource {
            source: FriendSource::Everyone,
            on: true,
        },
    );
    let sent = writes(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].1,
        UserSettingsPatch {
            friend_source_flags: Some(FriendSourceFlags::from_bits_retain(7)),
            ..UserSettingsPatch::default()
        }
    );
    let shown = settings_pages::friend_requests(&app);
    assert!(shown.everyone && shown.others_disabled, "shown at once");
}

// --- Incoming calls (`CommunicationTab.tsx:96-123`) -------------------------------------

#[test]
fn each_caller_choice_produces_the_originals_bits() {
    use Permission::{Custom, Everyone, FriendsOnly, Nobody};
    // `resolveBaseValue`: nobody, then everyone, then friends only, else custom.
    let reading: &[(u32, Permission)] = &[
        (16, Nobody),
        (16 | 4, Nobody),
        (4, Everyone),
        (4 | 8, Everyone),
        (8, FriendsOnly),
        (8 | 1, FriendsOnly),
        (8 | 32, FriendsOnly),
        (1, Custom),
        (2, Custom),
        (1 | 2 | 32, Custom),
        (0, Custom),
        (32, Custom),
    ];
    for (bits, choice) in reading {
        assert_eq!(privacy::call_permission(calls(*bits)), *choice, "{bits}");
    }

    // `nextFlagsForBaseChange`: nobody, friends only and everyone are their bit alone;
    // custom keeps the custom bits shown, or friends of friends when there are none.
    let choices: &[(u32, Permission, u32)] = &[
        (8, Nobody, 16),
        (8 | 32, Nobody, 16),
        (16, FriendsOnly, 8),
        (1 | 2 | 32, FriendsOnly, 8),
        (8, Everyone, 4),
        (16 | 32, Everyone, 4),
        (8, Custom, 1),
        (16, Custom, 1),
        (4 | 32, Custom, 1),
        (2, Custom, 2),
        (1 | 2, Custom, 3),
        (1 | 2 | 32, Custom, 3),
        (8 | 2, Custom, 2),
    ];
    for (current, choice, expected) in choices {
        assert_eq!(
            privacy::call_choice(calls(*current), *choice).bits(),
            *expected,
            "{current} -> {choice:?}"
        );
    }

    // `nextFlagsForAdditiveToggle`: drop the three base bits, set or clear the switch's,
    // friends only when nothing is left.
    let toggles: &[(u32, CustomGroup, bool, u32)] = &[
        (1, CustomGroup::CommunityMembers, true, 3),
        (3, CustomGroup::FriendsOfFriends, false, 2),
        (2, CustomGroup::CommunityMembers, false, 8),
        (1, CustomGroup::FriendsOfFriends, false, 8),
        (3 | 32, CustomGroup::CommunityMembers, false, 1 | 32),
        (1 | 8, CustomGroup::CommunityMembers, true, 3),
    ];
    for (current, group, on, expected) in toggles {
        assert_eq!(
            privacy::call_custom(calls(*current), *group, *on).bits(),
            *expected,
            "{current} {group:?} {on}"
        );
    }

    // `handleIncomingCallModifierToggle`: the silent bit alone, everything else kept.
    assert_eq!(privacy::call_silent(calls(8), true).bits(), 40);
    assert_eq!(privacy::call_silent(calls(40), false).bits(), 8);
    assert_eq!(privacy::call_silent(calls(1 | 2), true).bits(), 35);

    // The rows of the choice list, in the original's order.
    assert_eq!(Permission::ALL, [Nobody, FriendsOnly, Custom, Everyone]);
}

#[test]
fn custom_with_no_bit_sets_friends_of_friends() {
    assert_eq!(
        privacy::call_choice(IncomingCallFlags::FRIENDS_ONLY, Permission::Custom),
        IncomingCallFlags::FRIENDS_OF_FRIENDS
    );
    assert_eq!(
        privacy::group_choice(GroupDmAddFlags::EVERYONE, Permission::Custom),
        GroupDmAddFlags::FRIENDS_OF_FRIENDS
    );
    // Through the store.
    let mut app = fresh();
    let effects = privacy(&mut app, PrivacyAction::SetCallers(Permission::Custom));
    assert_eq!(
        writes(&effects)[0].1.incoming_call_flags,
        Some(IncomingCallFlags::FRIENDS_OF_FRIENDS)
    );
    let row = settings_pages::incoming_calls(&app);
    assert_eq!(row.choice, Permission::Custom);
    assert!(row.custom_switches && row.friends_of_friends && !row.community_members);
}

#[test]
fn both_custom_off_falls_back_to_friends_only() {
    let flags = privacy::call_custom(calls(2), CustomGroup::CommunityMembers, false);
    assert_eq!(flags, IncomingCallFlags::FRIENDS_ONLY);
    assert_eq!(privacy::call_permission(flags), Permission::FriendsOnly);
    let flags = privacy::group_custom(groups(1), CustomGroup::FriendsOfFriends, false);
    assert_eq!(flags, GroupDmAddFlags::FRIENDS_ONLY);
    // As the original: with the silent bit on, nothing is "left" to fall back from, so the
    // write is the silent bit alone (custom with both switches off).
    let flags = privacy::call_custom(calls(2 | 32), CustomGroup::CommunityMembers, false);
    assert_eq!(flags.bits(), 32);
}

#[test]
fn silent_is_kept_across_choices_and_hidden_for_nobody() {
    // Kept by the custom switches and by its own switch.
    let custom = calls(1 | 32);
    assert!(
        privacy::call_custom(custom, CustomGroup::CommunityMembers, true)
            .contains(IncomingCallFlags::SILENT_EVERYONE)
    );
    assert!(privacy::calls(custom).silent);
    assert!(privacy::call_silent(custom, true).contains(IncomingCallFlags::SILENT_EVERYONE));
    // A new choice is written as the original's `nextFlagsForBaseChange` writes it: the
    // choice's bits alone, so the switch reads off afterwards (the server keeps a silent bit
    // only when it is sent, `normalizeIncomingCallFlags`).
    for choice in Permission::ALL {
        let next = privacy::call_choice(calls(8 | 32), choice);
        assert!(
            !next.contains(IncomingCallFlags::SILENT_EVERYONE),
            "{choice:?}"
        );
    }
    // Shown for every choice but nobody.
    for (bits, shown) in [
        (16 | 32, false),
        (8 | 32, true),
        (4 | 32, true),
        (1 | 32, true),
    ] {
        let row = privacy::calls(calls(bits));
        assert_eq!(row.silent_switch, shown, "{bits}");
        assert!(
            row.silent,
            "the bit is read whether or not the switch shows"
        );
    }
}

#[test]
fn group_flags_have_no_silent_bit() {
    use Permission::{Custom, Everyone, FriendsOnly, Nobody};
    let choices: &[(u32, Permission, u32)] = &[
        (8, Nobody, 16),
        (16, FriendsOnly, 8),
        (8, Everyone, 4),
        (8, Custom, 1),
        (1 | 2, Custom, 3),
        // An unknown bit 32 is not a silent bit here: a base choice drops it as any other.
        (8 | 32, Everyone, 4),
        (2 | 32, Custom, 2),
    ];
    for (current, choice, expected) in choices {
        assert_eq!(
            privacy::group_choice(groups(*current), *choice).bits(),
            *expected,
            "{current} -> {choice:?}"
        );
    }
    let toggles: &[(u32, CustomGroup, bool, u32)] = &[
        (1, CustomGroup::CommunityMembers, true, 3),
        (3, CustomGroup::FriendsOfFriends, false, 2),
        (2, CustomGroup::CommunityMembers, false, 8),
    ];
    for (current, group, on, expected) in toggles {
        assert_eq!(
            privacy::group_custom(groups(*current), *group, *on).bits(),
            *expected
        );
    }
    let row = privacy::groups(groups(16));
    assert_eq!(row.choice, Nobody);
    assert!(!row.custom_switches);
    let row = privacy::groups(groups(2));
    assert_eq!(row.choice, Custom);
    assert!(row.custom_switches && row.community_members && !row.friends_of_friends);
}

/// The server's normalisation of `incoming_call_flags` on write
/// (`UserAccountSettingsService.ts:431-441`, `normalizeIncomingCallFlags`).
fn normalise_calls(bits: u32) -> u32 {
    let silent = bits & 32;
    let mut out = bits;
    if out & 8 == 8 {
        out = 8 | silent;
    }
    if out & 16 == 16 {
        out = 16 | silent;
    }
    out
}

#[test]
fn the_servers_normalised_answer_is_what_is_shown() {
    // Another client stored friends only with a stray custom bit.
    let mut ready = ready();
    ready.user_settings.apply(&UserSettingsPatch {
        incoming_call_flags: Some(calls(8 | 1)),
        ..UserSettingsPatch::default()
    });
    let mut server = ready.user_settings.clone();
    let mut app = app_with(ready);
    assert_eq!(
        settings_pages::incoming_calls(&app).choice,
        Permission::FriendsOnly
    );
    let effects = privacy(&mut app, PrivacyAction::SetCallsSilent(true));
    let sent = writes(&effects);
    assert_eq!(sent.len(), 1);
    let (seq, patch) = &sent[0];
    let bits = patch.incoming_call_flags.expect("the calls member").bits();
    assert_eq!(bits, 8 | 1 | 32, "the original's toggle on the flags shown");
    assert_eq!(
        settings_pages::incoming_calls(&app).flags.bits(),
        41,
        "at once"
    );

    // The server stores its normalised value and answers with it.
    server.apply(&UserSettingsPatch {
        incoming_call_flags: Some(calls(normalise_calls(bits))),
        ..UserSettingsPatch::default()
    });
    app.apply(CoreEvent::Api(ApiResult::UserSettingsWritten {
        seq: *seq,
        settings: Box::new(server),
    }));
    let row = settings_pages::incoming_calls(&app);
    assert_eq!(row.flags.bits(), 40);
    assert_eq!(row.choice, Permission::FriendsOnly);
    assert!(row.silent);
}

// --- Direct messages from community members (`ConnectionsTab.tsx:94-191,242-294`) --------

#[test]
fn dm_switch_in_no_guild_sends_the_default_only() {
    let mut app = app_without_guilds();
    assert!(
        !settings_pages::direct_messages(&app).members,
        "missing reads as restricted, the non-adult default"
    );
    let effects = privacy(
        &mut app,
        PrivacyAction::SetDirectMessages {
            senders: DmSenders::Members,
            allow: true,
        },
    );
    assert!(settings_pages::direct_messages(&app).question.is_none());
    assert_eq!(
        writes(&effects)[0].1,
        UserSettingsPatch {
            default_guilds_restricted: Some(false),
            ..UserSettingsPatch::default()
        }
    );
    assert!(settings_pages::direct_messages(&app).members);
}

#[test]
fn apply_to_all_sends_every_guild_or_none() {
    // Blocking: every community the user is in now.
    let mut app = fresh();
    let effects = privacy(
        &mut app,
        PrivacyAction::SetDirectMessages {
            senders: DmSenders::Members,
            allow: false,
        },
    );
    assert!(writes(&effects).is_empty(), "the question first");
    let question = settings_pages::direct_messages(&app)
        .question
        .cloned()
        .expect("asked");
    assert_eq!(question.senders, DmSenders::Members);
    assert!(!question.allow);
    let effects = privacy(
        &mut app,
        PrivacyAction::AnswerDmQuestion(DmAnswer::ApplyToAll),
    );
    assert!(settings_pages::direct_messages(&app).question.is_none());
    assert_eq!(
        writes(&effects)[0].1,
        UserSettingsPatch {
            default_guilds_restricted: Some(true),
            restricted_guilds: Some(vec![GUILD_A, GUILD_B]),
            ..UserSettingsPatch::default()
        }
    );

    // Allowing: the empty list.
    let mut app = fresh();
    privacy(
        &mut app,
        PrivacyAction::SetDirectMessages {
            senders: DmSenders::Members,
            allow: true,
        },
    );
    let effects = privacy(
        &mut app,
        PrivacyAction::AnswerDmQuestion(DmAnswer::ApplyToAll),
    );
    assert_eq!(
        writes(&effects)[0].1,
        UserSettingsPatch {
            default_guilds_restricted: Some(false),
            restricted_guilds: Some(Vec::new()),
            ..UserSettingsPatch::default()
        }
    );
    let row = settings_pages::direct_messages(&app);
    assert!(row.members);

    // Closing the question changes nothing.
    let mut app = fresh();
    privacy(
        &mut app,
        PrivacyAction::SetDirectMessages {
            senders: DmSenders::Members,
            allow: true,
        },
    );
    let effects = privacy(&mut app, PrivacyAction::CloseDmQuestion);
    assert!(writes(&effects).is_empty());
    assert!(settings_pages::direct_messages(&app).question.is_none());
    assert!(!settings_pages::direct_messages(&app).members);
}

#[test]
fn skip_sends_the_default_only() {
    let mut app = fresh();
    privacy(
        &mut app,
        PrivacyAction::SetDirectMessages {
            senders: DmSenders::Members,
            allow: true,
        },
    );
    let effects = privacy(&mut app, PrivacyAction::AnswerDmQuestion(DmAnswer::Skip));
    assert_eq!(
        writes(&effects)[0].1,
        UserSettingsPatch {
            default_guilds_restricted: Some(false),
            ..UserSettingsPatch::default()
        }
    );
}

#[test]
fn bots_pair_is_separate() {
    let mut app = fresh();
    assert!(
        settings_pages::direct_messages(&app).bots,
        "bots are allowed when the member is missing"
    );
    privacy(
        &mut app,
        PrivacyAction::SetDirectMessages {
            senders: DmSenders::Bots,
            allow: false,
        },
    );
    let question = settings_pages::direct_messages(&app)
        .question
        .cloned()
        .expect("asked");
    assert_eq!(question.senders, DmSenders::Bots);
    let effects = privacy(
        &mut app,
        PrivacyAction::AnswerDmQuestion(DmAnswer::ApplyToAll),
    );
    assert_eq!(
        writes(&effects)[0].1,
        UserSettingsPatch {
            bot_default_guilds_restricted: Some(true),
            bot_restricted_guilds: Some(vec![GUILD_A, GUILD_B]),
            ..UserSettingsPatch::default()
        }
    );
    let row = settings_pages::direct_messages(&app);
    assert!(!row.bots);
    assert!(!row.members, "the members' switch is untouched");

    let mut app = app_without_guilds();
    let effects = privacy(
        &mut app,
        PrivacyAction::SetDirectMessages {
            senders: DmSenders::Bots,
            allow: false,
        },
    );
    assert_eq!(
        writes(&effects)[0].1,
        UserSettingsPatch {
            bot_default_guilds_restricted: Some(true),
            ..UserSettingsPatch::default()
        }
    );
}

// --- Voice activity (`ActiveNowTab.tsx:111-151`) -----------------------------------------

/// The user as the server sends it, with the last change of the sharing default.
fn user_update(app: &mut App, last_change: Option<Timestamp>) {
    let mut user = app.session.user().expect("logged in").clone();
    user.last_voice_activity_sharing_change_at = last_change;
    app.apply(CoreEvent::Gateway(GatewayEvent::UserUpdate(Box::new(user))));
}

#[test]
fn voice_activity_disabled_with_time_left_under_a_day() {
    assert_eq!(VOICE_ACTIVITY_COOLDOWN, Duration::from_secs(24 * 60 * 60));
    let mut app = fresh();
    let now = at(NOW_MS);
    let row = settings_pages::voice_activity(&app, now);
    assert!(row.sharing, "the default is on");
    assert!(!row.disabled);
    assert_eq!(row.time_left, None);

    user_update(&mut app, Some(at(NOW_MS - 3 * HOUR_MS)));
    let row = settings_pages::voice_activity(&app, now);
    assert!(row.disabled);
    assert_eq!(row.time_left, Some(Duration::from_secs(21 * 60 * 60)));
    let parts = privacy::remaining(row.time_left.expect("time left"));
    assert_eq!((parts.hours, parts.minutes, parts.seconds), (21, 0, 0));
    // A minute and a half before the end: `formatRemaining` counts whole seconds up.
    let row = settings_pages::voice_activity(&app, at(NOW_MS + 21 * HOUR_MS - 90_500));
    let parts = privacy::remaining(row.time_left.expect("time left"));
    assert_eq!((parts.hours, parts.minutes, parts.seconds), (0, 1, 31));

    // A day after the change it is free again.
    let row = settings_pages::voice_activity(&app, at(NOW_MS + 21 * HOUR_MS));
    assert!(!row.disabled);
    assert_eq!(row.time_left, None);

    // The switch asks first; the confirmation sends; the answer dates the change.
    let mut app = fresh();
    let effects = privacy(&mut app, PrivacyAction::AskVoiceActivity(false));
    assert!(
        request(&effects).is_none(),
        "nothing before the confirmation"
    );
    assert_eq!(
        settings_pages::voice_activity(&app, now).confirm,
        Some(false)
    );
    let effects = privacy(&mut app, PrivacyAction::ConfirmVoiceActivity { now });
    let (_, req) = request(&effects).expect("sent");
    assert!(matches!(
        req,
        ApiRequest::SetVoiceActivitySharing {
            share_voice_activity: false
        }
    ));
    let row = settings_pages::voice_activity(&app, now);
    assert!(row.disabled && row.submitting && row.confirm.is_none());
    let mut user = app.session.user().expect("logged in").clone();
    user.last_voice_activity_sharing_change_at = Some(now);
    app.apply(CoreEvent::Api(ApiResult::VoiceActivitySharingSet(
        Box::new(user),
    )));
    let row = settings_pages::voice_activity(&app, at(NOW_MS + HOUR_MS));
    assert!(!row.sharing, "the new value, before the settings event");
    assert!(row.disabled && !row.submitting);
    assert_eq!(row.time_left, Some(Duration::from_secs(23 * 60 * 60)));
    assert_eq!(
        app.admin.toast.as_deref(),
        Some("Voice activity sharing updated")
    );
}

#[test]
fn cooldown_refusal_shows_retry_after() {
    // Another device changed the default an hour ago while the confirmation was open: the
    // server refuses with no `retry_after`, and the time left is counted from the change.
    let mut app = fresh();
    let now = at(NOW_MS);
    privacy(&mut app, PrivacyAction::AskVoiceActivity(false));
    user_update(&mut app, Some(at(NOW_MS - HOUR_MS)));
    let effects = privacy(&mut app, PrivacyAction::ConfirmVoiceActivity { now });
    let (id, _) = request(&effects).expect("sent");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: http(
            400,
            "VOICE_ACTIVITY_SHARING_ON_COOLDOWN",
            "You can only update your voice activity sharing default once every 24 hours.",
        ),
    });
    let row = settings_pages::voice_activity(&app, now);
    assert!(row.disabled && !row.submitting);
    assert_eq!(row.time_left, Some(Duration::from_secs(23 * 60 * 60)));
    assert!(row.sharing, "unchanged");
    assert_eq!(
        app.admin.toast.as_deref(),
        Some("Couldn't update voice activity sharing right now")
    );

    // A wait the server names is preferred, counted from the send.
    let mut app = fresh();
    privacy(&mut app, PrivacyAction::AskVoiceActivity(false));
    let effects = privacy(&mut app, PrivacyAction::ConfirmVoiceActivity { now });
    let (id, _) = request(&effects).expect("sent");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::RateLimited {
            retry_after: Duration::from_secs(90),
        },
    });
    let row = settings_pages::voice_activity(&app, at(NOW_MS + 30_000));
    assert_eq!(row.time_left, Some(Duration::from_secs(60)));
    let row = settings_pages::voice_activity(&app, at(NOW_MS + 90_000));
    assert!(!row.disabled);
}

// --- Export (`DataExportTab.tsx:24,88-171`) ----------------------------------------------

fn harvest(status: &str, progress: u8) -> Harvest {
    serde_json::from_value(json!({
        "harvest_id": "1554245914976059400",
        "status": status,
        "created_at": "2026-11-22T11:00:00.000Z",
        "started_at": null,
        "completed_at": null,
        "failed_at": null,
        "file_size": null,
        "progress_percent": progress,
        "progress_step": null,
        "error_message": null,
        "download_url_expires_at": null,
        "expires_at": if status == "completed" { json!("2026-11-29T11:00:00.000Z") } else { json!(null) },
    }))
    .expect("harvest")
}

fn open_settings(app: &mut App, tab: SettingsTab) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::OpenSettings(Some(tab))))
}

#[test]
fn export_polls_only_while_pending_and_open() {
    let mut app = fresh();
    // Opening the page asks for the latest export.
    let effects = open_settings(&mut app, SettingsTab::PrivacySafety);
    assert!(matches!(
        request(&effects),
        Some((_, ApiRequest::FetchLatestHarvest))
    ));
    // Pending: asked again in ten seconds.
    let effects = app.apply(CoreEvent::Api(ApiResult::LatestHarvest(Some(Box::new(
        harvest("pending", 0),
    )))));
    let polls = timers(&effects);
    assert_eq!(polls.len(), 1);
    assert_eq!(polls[0].1, data_requests::POLL_INTERVAL);
    assert_eq!(data_requests::POLL_INTERVAL, Duration::from_secs(10));
    let row = settings_pages::data_export(&app, at(NOW_MS));
    assert!(!row.can_request, "the button is off while an export runs");
    assert_eq!(row.status, Some(ExportStatus::InProgress { percent: 0 }));
    let effects = app.apply(CoreEvent::Timer(polls[0].0));
    assert!(matches!(
        request(&effects),
        Some((_, ApiRequest::FetchLatestHarvest))
    ));
    let effects = app.apply(CoreEvent::Api(ApiResult::LatestHarvest(Some(Box::new(
        harvest("processing", 42),
    )))));
    let poll = timers(&effects)[0].0;
    assert_eq!(
        settings_pages::data_export(&app, at(NOW_MS)).status,
        Some(ExportStatus::InProgress { percent: 42 })
    );

    // Leaving the page stops the polling: the timer firing asks nothing.
    open_settings(&mut app, SettingsTab::Appearance);
    let effects = app.apply(CoreEvent::Timer(poll));
    assert!(request(&effects).is_none());

    // Back on the page: asked again; finished: no more polling.
    let effects = open_settings(&mut app, SettingsTab::PrivacySafety);
    assert!(matches!(
        request(&effects),
        Some((_, ApiRequest::FetchLatestHarvest))
    ));
    let effects = app.apply(CoreEvent::Api(ApiResult::LatestHarvest(Some(Box::new(
        harvest("completed", 100),
    )))));
    assert!(timers(&effects).is_empty());
    let row = settings_pages::data_export(&app, at(NOW_MS));
    assert!(row.can_request);
    assert!(matches!(row.status, Some(ExportStatus::Ready { .. })));
    // Seven days on, the export has expired.
    let row = settings_pages::data_export(&app, at(NOW_MS + 8 * 24 * HOUR_MS));
    assert_eq!(row.status, Some(ExportStatus::Expired));

    // A pending answer that arrives after the page closed schedules nothing.
    let mut app = fresh();
    open_settings(&mut app, SettingsTab::PrivacySafety);
    app.apply(CoreEvent::User(UserAction::CloseSettings));
    let effects = app.apply(CoreEvent::Api(ApiResult::LatestHarvest(Some(Box::new(
        harvest("pending", 0),
    )))));
    assert!(timers(&effects).is_empty());
    // Never asked for: no status line.
    let mut app = fresh();
    open_settings(&mut app, SettingsTab::PrivacySafety);
    app.apply(CoreEvent::Api(ApiResult::LatestHarvest(None)));
    let row = settings_pages::data_export(&app, at(NOW_MS));
    assert_eq!(row.status, None);
    assert!(row.can_request);
}

#[test]
fn download_link_is_not_kept() {
    let mut app = fresh();
    open_settings(&mut app, SettingsTab::PrivacySafety);
    app.apply(CoreEvent::Api(ApiResult::LatestHarvest(Some(Box::new(
        harvest("completed", 100),
    )))));
    let effects = wizard(&mut app, DataRequestAction::DownloadExport);
    let (_, req) = request(&effects).expect("asked for the link");
    let ApiRequest::FetchHarvestDownload { harvest_id } = req else {
        panic!("not the download: {req:?}");
    };
    assert_eq!(harvest_id, Snowflake(1_554_245_914_976_059_400));
    assert!(settings_pages::data_export(&app, at(NOW_MS)).downloading);

    let link = "https://example.org/EXAMPLE-EXPORT-LINK?signature=made-up";
    let download: HarvestDownload = serde_json::from_value(json!({
        "download_url": link,
        "expires_at": "2026-11-29T11:00:00.000Z",
    }))
    .expect("download");
    assert_eq!(download.download_url.expose_secret(), link);
    let effects = app.apply(CoreEvent::Api(ApiResult::HarvestDownload {
        harvest_id,
        download,
    }));
    let opened: Vec<&Url> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::OpenUrl(url) => Some(url),
            _ => None,
        })
        .collect();
    assert_eq!(opened.len(), 1, "opened in the browser");
    assert_eq!(opened[0].as_str(), link);
    assert!(!settings_pages::data_export(&app, at(NOW_MS)).downloading);
    let state = format!("{:?}", app.user_settings);
    assert!(!state.contains("EXAMPLE-EXPORT-LINK"), "{state}");
    assert!(
        app.admin
            .toast
            .as_deref()
            .is_none_or(|toast| !toast.contains("EXAMPLE"))
    );

    // A link that is not one: the original's error, nothing opened.
    wizard(&mut app, DataRequestAction::DownloadExport);
    let download: HarvestDownload = serde_json::from_value(json!({
        "download_url": "not a link",
        "expires_at": "2026-11-29T11:00:00.000Z",
    }))
    .expect("download");
    let effects = app.apply(CoreEvent::Api(ApiResult::HarvestDownload {
        harvest_id,
        download,
    }));
    assert!(
        !effects
            .iter()
            .any(|effect| matches!(effect, Effect::OpenUrl(_)))
    );
    assert_eq!(
        app.admin.toast.as_deref(),
        Some("Could not download your data export")
    );
}

// --- The data-request wizard (`DataRequestModal.tsx:54-56,436-556`) ---------------------

fn open_wizard(app: &mut App, kind: RequestKind) {
    wizard(app, DataRequestAction::OpenWizard(kind));
}

fn draft(app: &App) -> &data_requests::Wizard {
    settings_pages::data_request_wizard(app).expect("the wizard is open")
}

#[test]
fn wizard_steps_and_their_two_validations() {
    let mut app = fresh();
    open_wizard(&mut app, RequestKind::Delete);
    assert_eq!(draft(&app).step, Step::Scope);
    assert_eq!(draft(&app).scope, Scope::Selected);
    assert_eq!(
        data_requests::scope_choices(RequestKind::Delete),
        [Scope::Selected, Scope::InaccessibleOnly]
    );
    assert_eq!(
        data_requests::scope_choices(RequestKind::Export),
        [Scope::Everything, Scope::Custom]
    );
    assert_eq!(
        draft(&app).visible_steps(),
        vec![
            Step::Scope,
            Step::Kinds,
            Step::Communities,
            Step::When,
            Step::Confirm
        ]
    );
    wizard(&mut app, DataRequestAction::Next);
    assert_eq!(draft(&app).step, Step::Kinds);

    // One kind at least.
    for kind in Kind::ALL {
        wizard(&mut app, DataRequestAction::SetKind { kind, on: false });
    }
    assert!(draft(&app).needs_inclusion());
    assert!(!draft(&app).can_continue());
    wizard(&mut app, DataRequestAction::Next);
    assert_eq!(draft(&app).step, Step::Kinds, "Next refused");
    // Without communities, their step goes.
    wizard(
        &mut app,
        DataRequestAction::SetKind {
            kind: Kind::GroupDms,
            on: true,
        },
    );
    assert!(draft(&app).can_continue());
    assert_eq!(
        draft(&app).visible_steps(),
        vec![Step::Scope, Step::Kinds, Step::When, Step::Confirm]
    );
    wizard(&mut app, DataRequestAction::Next);
    assert_eq!(draft(&app).step, Step::When);

    // Start before end, in a custom range only.
    wizard(
        &mut app,
        DataRequestAction::SetStart(Private(Some(at(NOW_MS)))),
    );
    wizard(
        &mut app,
        DataRequestAction::SetEnd(Private(Some(at(NOW_MS)))),
    );
    assert!(
        !draft(&app).date_range_error(),
        "all time ignores the dates"
    );
    wizard(&mut app, DataRequestAction::SetDateMode(DateMode::Custom));
    assert!(draft(&app).date_range_error(), "equal is not earlier");
    wizard(&mut app, DataRequestAction::Next);
    assert_eq!(draft(&app).step, Step::When, "Next refused");
    wizard(
        &mut app,
        DataRequestAction::SetEnd(Private(Some(at(NOW_MS + 1)))),
    );
    assert!(!draft(&app).date_range_error());
    wizard(&mut app, DataRequestAction::SetEnd(Private(None)));
    assert!(!draft(&app).date_range_error(), "an open end is fine");
    wizard(&mut app, DataRequestAction::Next);
    assert_eq!(draft(&app).step, Step::Confirm);
    wizard(&mut app, DataRequestAction::Back);
    wizard(&mut app, DataRequestAction::Back);
    assert_eq!(draft(&app).step, Step::Kinds);
    wizard(&mut app, DataRequestAction::CloseWizard);
    assert!(settings_pages::data_request_wizard(&app).is_none());
}

#[test]
fn when_step_only_for_delete_or_custom_export() {
    let mut app = fresh();
    open_wizard(&mut app, RequestKind::Export);
    assert_eq!(draft(&app).scope, Scope::Everything);
    assert_eq!(
        draft(&app).visible_steps(),
        vec![Step::Scope, Step::Confirm]
    );
    wizard(&mut app, DataRequestAction::SetScope(Scope::Custom));
    assert_eq!(
        draft(&app).visible_steps(),
        vec![
            Step::Scope,
            Step::Kinds,
            Step::Communities,
            Step::When,
            Step::Confirm
        ]
    );
    // A scope of the other kind is not taken.
    wizard(
        &mut app,
        DataRequestAction::SetScope(Scope::InaccessibleOnly),
    );
    assert_eq!(draft(&app).scope, Scope::Custom);

    let mut app = fresh();
    open_wizard(&mut app, RequestKind::Delete);
    wizard(
        &mut app,
        DataRequestAction::SetScope(Scope::InaccessibleOnly),
    );
    assert_eq!(
        draft(&app).visible_steps(),
        vec![Step::Scope, Step::When, Step::Confirm]
    );
    // The kinds' check belongs to a custom scope only.
    for kind in Kind::ALL {
        wizard(&mut app, DataRequestAction::SetKind { kind, on: false });
    }
    assert!(!draft(&app).needs_inclusion());
}

#[test]
fn filter_matches_the_originals_body() {
    let start = at(NOW_MS - 24 * HOUR_MS);
    let end = at(NOW_MS);

    // Custom export: the selected kinds, the communities kept out, the range.
    let mut app = fresh();
    open_wizard(&mut app, RequestKind::Export);
    wizard(&mut app, DataRequestAction::SetScope(Scope::Custom));
    wizard(
        &mut app,
        DataRequestAction::SetKind {
            kind: Kind::ClosedDms,
            on: false,
        },
    );
    wizard(
        &mut app,
        DataRequestAction::SetGuild {
            guild_id: Private(GUILD_B),
            on: true,
        },
    );
    wizard(
        &mut app,
        DataRequestAction::SetGuild {
            guild_id: Private(GUILD_A),
            on: true,
        },
    );
    wizard(
        &mut app,
        DataRequestAction::SetGuild {
            guild_id: Private(GUILD_A),
            on: false,
        },
    );
    wizard(&mut app, DataRequestAction::SetDateMode(DateMode::Custom));
    wizard(&mut app, DataRequestAction::SetStart(Private(Some(start))));
    wizard(&mut app, DataRequestAction::SetEnd(Private(Some(end))));
    let filter = draft(&app).filter(FilterScope::Selected);
    assert_eq!(
        serde_json::to_value(&filter).expect("filter"),
        json!({
            "scope": "selected",
            "include_dms": true,
            "include_dms_closed": false,
            "include_group_dms": true,
            "include_guilds": true,
            "guild_filter_mode": "exclude",
            "excluded_guild_ids": [GUILD_B.to_string()],
            "included_guild_ids": [],
            "start_date": "2026-11-21T12:00:00.000Z",
            "end_date": "2026-11-22T12:00:00.000Z",
        })
    );
    assert_eq!(format!("{filter:?}"), "MessageFilter");
    assert_eq!(format!("{:?}", draft(&app)), "Wizard");
    // The include-only list is sent only in its mode, and the range only when custom.
    wizard(
        &mut app,
        DataRequestAction::SetGuildFilterMode(GuildFilterMode::IncludeOnly),
    );
    wizard(
        &mut app,
        DataRequestAction::SetGuild {
            guild_id: Private(GUILD_A),
            on: true,
        },
    );
    wizard(&mut app, DataRequestAction::SetDateMode(DateMode::AllTime));
    let body = serde_json::to_value(draft(&app).filter(FilterScope::Selected)).expect("filter");
    assert_eq!(body["guild_filter_mode"], json!("include_only"));
    assert_eq!(body["excluded_guild_ids"], json!([]));
    assert_eq!(body["included_guild_ids"], json!([GUILD_A.to_string()]));
    assert_eq!(body["start_date"], json!(null));
    assert_eq!(body["end_date"], json!(null));
    // Communities off: no list at all.
    wizard(
        &mut app,
        DataRequestAction::SetKind {
            kind: Kind::Communities,
            on: false,
        },
    );
    let body = serde_json::to_value(draft(&app).filter(FilterScope::Selected)).expect("filter");
    assert_eq!(body["include_guilds"], json!(false));
    assert_eq!(body["included_guild_ids"], json!([]));

    // "Only places I can't access anymore": no kinds, communities on, no lists.
    let mut app = fresh();
    open_wizard(&mut app, RequestKind::Delete);
    wizard(
        &mut app,
        DataRequestAction::SetGuild {
            guild_id: Private(GUILD_A),
            on: true,
        },
    );
    wizard(
        &mut app,
        DataRequestAction::SetScope(Scope::InaccessibleOnly),
    );
    let ApiRequest::BulkDeleteMyMessages { filter, .. } = draft(&app).request() else {
        panic!("a deletion");
    };
    assert_eq!(
        serde_json::to_value(&*filter).expect("filter"),
        json!({
            "scope": "inaccessible_only",
            "include_dms": false,
            "include_dms_closed": false,
            "include_group_dms": false,
            "include_guilds": true,
            "guild_filter_mode": "exclude",
            "excluded_guild_ids": [],
            "included_guild_ids": [],
            "start_date": null,
            "end_date": null,
        })
    );

    // "Everything": the plain export, no filter.
    let mut app = fresh();
    open_wizard(&mut app, RequestKind::Export);
    assert!(matches!(
        draft(&app).request(),
        ApiRequest::RequestHarvest { filter: None }
    ));
}

fn sudo_required() -> CoreError {
    http(
        403,
        fluxer_proto::errors::SUDO_MODE_REQUIRED,
        "Sudo mode required",
    )
}

#[test]
fn delete_sends_nothing_before_confirm_then_sudo() {
    let mut app = fresh();
    open_wizard(&mut app, RequestKind::Delete);
    // Every step and every change before the confirmation sends nothing.
    let mut sent = Vec::new();
    sent.extend(wizard(&mut app, DataRequestAction::Submit));
    for _ in 0..4 {
        sent.extend(wizard(&mut app, DataRequestAction::Next));
        if draft(&app).step != Step::Confirm {
            sent.extend(wizard(&mut app, DataRequestAction::Submit));
        }
    }
    assert!(request(&sent).is_none(), "{sent:?}");
    assert_eq!(draft(&app).step, Step::Confirm);

    // The confirmation sends through the identity check.
    let effects = wizard(&mut app, DataRequestAction::Submit);
    let (id, req) = request(&effects).expect("sent");
    assert!(matches!(
        req,
        ApiRequest::BulkDeleteMyMessages { sudo: None, .. }
    ));
    assert!(draft(&app).submitting());
    assert!(
        request(&wizard(&mut app, DataRequestAction::Submit)).is_none(),
        "once"
    );
    app.apply(CoreEvent::EffectFailed {
        id,
        error: sudo_required(),
    });
    assert!(app.admin.sudo.prompt.is_some(), "the identity check asks");
    let effects = app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Sudo(
        SudoAction::Submit(SudoAnswer::Password(SecretString::from("EXAMPLE-PASSWORD"))),
    ))));
    let (_, req) = request(&effects).expect("sent again");
    assert!(matches!(
        req,
        ApiRequest::BulkDeleteMyMessages { sudo: Some(_), .. }
    ));
    app.apply(CoreEvent::Api(ApiResult::MessagesDeletionRequested));
    assert!(
        settings_pages::data_request_wizard(&app).is_none(),
        "closed"
    );
    assert_eq!(
        app.admin.toast.as_deref(),
        Some("We'll process this as soon as possible. You'll get a DM from us when it's done.")
    );

    // Cancelled identity check: the wizard stays, ready to try again.
    let mut app = fresh();
    open_wizard(&mut app, RequestKind::Delete);
    for _ in 0..4 {
        wizard(&mut app, DataRequestAction::Next);
    }
    let effects = wizard(&mut app, DataRequestAction::Submit);
    let (id, _) = request(&effects).expect("sent");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: sudo_required(),
    });
    app.apply(CoreEvent::User(UserAction::Admin(AdminAction::Sudo(
        SudoAction::Cancel,
    ))));
    assert!(!draft(&app).submitting());
    assert_eq!(draft(&app).step, Step::Confirm);

    // A refusal: the server's message, the wizard stays.
    let effects = wizard(&mut app, DataRequestAction::Submit);
    let (id, _) = request(&effects).expect("sent");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: http(400, "INVALID_FORM_BODY", "Too many communities"),
    });
    assert!(!draft(&app).submitting());
    assert_eq!(app.admin.toast.as_deref(), Some("Too many communities"));

    // The export sends no identity check and asks for the status after it.
    let mut app = fresh();
    open_settings(&mut app, SettingsTab::PrivacySafety);
    app.apply(CoreEvent::Api(ApiResult::LatestHarvest(None)));
    open_wizard(&mut app, RequestKind::Export);
    wizard(&mut app, DataRequestAction::Next);
    let effects = wizard(&mut app, DataRequestAction::Submit);
    assert!(matches!(
        request(&effects),
        Some((_, ApiRequest::RequestHarvest { filter: None }))
    ));
    let created = serde_json::from_value(json!({
        "harvest_id": "1554245914976059400",
        "status": "pending",
        "created_at": "2026-11-22T11:00:00.000Z",
    }))
    .expect("created");
    let effects = app.apply(CoreEvent::Api(ApiResult::HarvestRequested(created)));
    assert!(matches!(
        request(&effects),
        Some((_, ApiRequest::FetchLatestHarvest))
    ));
    assert!(settings_pages::data_request_wizard(&app).is_none());
    assert_eq!(
        app.admin.toast.as_deref(),
        Some(
            "We'll process this as soon as possible. Check back here to download your archive when it's ready."
        )
    );
}

#[test]
fn data_request_communities_are_by_name() {
    let app = fresh();
    let guilds = settings_pages::data_request_guilds(&app);
    assert_eq!(guilds.len(), 2);
    assert!(
        guilds.windows(2).all(|pair| pair[0].1 <= pair[1].1),
        "{guilds:?}"
    );
}
