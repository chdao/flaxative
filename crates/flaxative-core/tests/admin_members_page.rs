//! The members page (Server administration plan, Task 15; spec §3.5 "Members page", §6.2
//! "Members page"): one `POST /guilds/{id}/members-search` per change, a stale answer
//! dropped, the indexing poll, the rows, the pager, and the page as what the main area shows.
//!
//! The original: `feat/channel/components/GuildMembersPage.tsx` and
//! `feat/channel/components/guild_members_page/{GuildMembersPageShared,SearchApi,
//! MembersTableView,MembersTableToolbar,MembersTableHeaderRow,MemberTableRow,
//! MembersTableFooter,GuildMembersPageFormatting}.ts*`, `feat/ui/components/Pagination.tsx`.

use std::time::Duration;

use flaxative_core::admin::members::{
    self, MEMBERS_PAGE_PERMISSIONS, MembersPageState, PageButton, date_bounds, page_buttons,
};
use flaxative_core::admin::{
    AdminAction, DateFilter, GuildTab, MemberPageSort, MembersPageAction, SettingsTabRef,
};
use flaxative_core::event::{Dir, NavAction};
use flaxative_core::notif_settings::Clock;
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, EffectId, TimerId,
    UserAction,
};
use fluxer_proto::models::{MemberSearchRequest, MemberSearchResponse, MemberSort, SortOrder};
use fluxer_proto::{
    GatewayEvent, GuildReadyData, LoginResponse, Permissions, ReadyPayload, Snowflake, Timestamp,
    WellKnown,
};
use secrecy::SecretString;
use serde_json::{Value, json};
use url::Url;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const RESPONSE: &str = include_str!("../../../fixtures/rest/member_search_response.json");
const INDEXING: &str = include_str!("../../../fixtures/rest/member_search_indexing.json");

/// The logged-in user (Charlie), first row of `member_search_response.json`.
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// Ada, second row: not in the member cache, joined through an invite Charlie made.
const ADA: Snowflake = Snowflake(1_554_240_000_000_000_002);
/// A bot, third row: no join source.
const HELPER: Snowflake = Snowflake(1_554_240_000_000_000_006);
/// The test guild and its owner when the user is not.
const GUILD: Snowflake = Snowflake(1_533_494_601_170_563_073);
const OWNER: Snowflake = Snowflake(1_533_492_756_723_935_786);
/// The user's role, position 2 (Charlie's row has it).
const ACTOR_ROLE: Snowflake = Snowflake(1_533_504_967_690_694_662);
/// Position 3, coloured.
const ABOVE: Snowflake = Snowflake(1_533_500_000_000_000_003);
/// Position 1.
const BELOW: Snowflake = Snowflake(1_533_771_692_336_222_211);
/// The guild's two text channels, by position.
const GENERAL: Snowflake = Snowflake(1_533_494_601_170_563_100);
const RANDOM: Snowflake = Snowflake(1_533_494_601_170_563_101);

/// 2026-11-15T12:00:00Z.
const NOW: &str = "2026-11-15T12:00:00.000Z";

fn at(text: &str) -> Timestamp {
    text.parse().expect("timestamp")
}

fn now_seconds() -> i64 {
    at(NOW).unix_millis() / 1000
}

fn frame(text: &str) -> Value {
    serde_json::from_str::<Value>(text).expect("fixture")["d"].clone()
}

fn role(id: Snowflake, name: &str, color: u32, position: i32, permissions: Permissions) -> Value {
    json!({
        "id": id.0.to_string(),
        "name": name,
        "color": color,
        "position": position,
        "hoist_position": null,
        "permissions": permissions.bits().to_string(),
        "hoist": false,
        "mentionable": false,
        "icon": null,
        "unicode_emoji": null
    })
}

fn member_json(id: Snowflake, username: &str, global: Option<&str>, roles: &[Snowflake]) -> Value {
    json!({
        "user": {
            "id": id.0.to_string(),
            "username": username,
            "discriminator": "0000",
            "global_name": global,
            "avatar": null,
            "avatar_color": null,
            "bot": false,
            "system": false,
            "flags": 0
        },
        "nick": null,
        "avatar": null,
        "roles": roles.iter().map(|role| role.0.to_string()).collect::<Vec<_>>(),
        "joined_at": "2025-11-01T12:26:40.000Z",
        "mute": false,
        "deaf": false,
        "communication_disabled_until": null
    })
}

fn channel(id: Snowflake, name: &str, position: i32) -> Value {
    json!({
        "id": id.0.to_string(),
        "guild_id": GUILD.0.to_string(),
        "name": name,
        "topic": null,
        "type": 0,
        "position": position,
        "parent_id": null,
        "last_message_id": null,
        "last_pin_timestamp": null,
        "permission_overwrites": [],
        "nsfw": false,
        "rate_limit_per_user": 0
    })
}

/// The guild, with the user as its owner or holding `permissions` through [`ACTOR_ROLE`].
fn guild_snapshot(owner: bool, permissions: Permissions) -> GuildReadyData {
    serde_json::from_value(json!({
        "id": GUILD.0.to_string(),
        "properties": {
            "id": GUILD.0.to_string(),
            "name": "Forked",
            "icon": null,
            "banner": null,
            "owner_id": if owner { ME.0.to_string() } else { OWNER.0.to_string() },
            "system_channel_id": null,
            "system_channel_flags": 0,
            "afk_channel_id": null,
            "afk_timeout": 300,
            "features": [],
            "verification_level": 0,
            "mfa_level": 0,
            "explicit_content_filter": 0,
            "default_message_notifications": 0
        },
        "roles": [
            role(GUILD, "@everyone", 0, 0, Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES),
            role(ACTOR_ROLE, "Moderators", 0x00_3a_86_ff, 2, permissions),
            role(ABOVE, "Admins", 0x00_ff_00_6e, 3, Permissions::empty()),
            role(BELOW, "Members", 0, 1, Permissions::empty()),
        ],
        "members": [
            member_json(ME, "charlie", Some("Charlie"), &[ACTOR_ROLE]),
            member_json(OWNER, "owner", None, &[ABOVE]),
        ],
        "channels": [channel(GENERAL, "general", 0), channel(RANDOM, "random", 1)],
        "member_count": 28
    }))
    .expect("guild snapshot")
}

fn app_with(owner: bool, permissions: Permissions) -> App {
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
    app.notif_settings.set_clock(Clock::Fixed(at(NOW)));
    let ready: ReadyPayload = serde_json::from_value(frame(READY)).expect("ready payload");
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready))));
    app.apply(CoreEvent::Gateway(GatewayEvent::GuildCreate(Box::new(
        guild_snapshot(owner, permissions),
    ))));
    app.apply(CoreEvent::User(UserAction::SelectGuild(Some(GUILD))));
    app.apply(CoreEvent::User(UserAction::SelectChannel(RANDOM)));
    app
}

fn owner_app() -> App {
    app_with(true, Permissions::empty())
}

fn page_action(app: &mut App, action: MembersPageAction) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::MembersPage(action),
    )))
}

/// A search sent: its effect id, `seq` and body.
#[derive(Debug)]
struct Sent {
    id: EffectId,
    seq: u64,
    request: MemberSearchRequest,
}

fn searches(effects: &[Effect]) -> Vec<Sent> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req:
                    ApiRequest::SearchMembers {
                        guild_id,
                        seq,
                        request,
                    },
            } => {
                assert_eq!(*guild_id, GUILD);
                Some(Sent {
                    id: *id,
                    seq: *seq,
                    request: (**request).clone(),
                })
            }
            _ => None,
        })
        .collect()
}

fn one_search(effects: &[Effect]) -> Sent {
    let mut sent = searches(effects);
    assert_eq!(sent.len(), 1, "one search expected: {effects:?}");
    sent.remove(0)
}

fn timers(effects: &[Effect]) -> Vec<(TimerId, Duration)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Schedule { id, after } => Some((*id, *after)),
            _ => None,
        })
        .collect()
}

fn response(text: &str) -> MemberSearchResponse {
    serde_json::from_str(text).expect("search response fixture")
}

fn answer(app: &mut App, seq: u64, response: MemberSearchResponse) -> Vec<Effect> {
    app.apply(CoreEvent::Api(ApiResult::MembersFound {
        guild_id: GUILD,
        seq,
        response: Box::new(response),
    }))
}

/// Opens the page and answers its first search with `member_search_response.json`.
fn opened(app: &mut App) {
    let first = one_search(&page_action(
        app,
        MembersPageAction::Open { guild_id: GUILD },
    ));
    answer(app, first.seq, response(RESPONSE));
}

#[test]
fn open_sends_first_search_with_defaults() {
    let mut app = owner_app();
    let effects = page_action(&mut app, MembersPageAction::Open { guild_id: GUILD });
    let sent = one_search(&effects);
    // `buildMemberSearchParams` with the defaults: page 1 of 25, newest first, no filter.
    assert_eq!(
        sent.request,
        MemberSearchRequest {
            limit: 25,
            offset: 0,
            sort_by: MemberSort::JoinedAt,
            sort_order: SortOrder::Desc,
            ..MemberSearchRequest::default()
        }
    );
    assert_eq!(
        serde_json::to_value(&sent.request).expect("body"),
        json!({"limit": 25, "offset": 0, "sort_by": "joinedAt", "sort_order": "desc"})
    );
    let model = members::page_model(&app).expect("the page is open");
    assert_eq!(model.state, MembersPageState::Loading);
    assert_eq!(model.toolbar.title, "Recent members");
    assert_eq!(model.toolbar.placeholder, "Search by username or ID");
    // Opening it again changes nothing and sends nothing.
    assert!(
        searches(&page_action(
            &mut app,
            MembersPageAction::Open { guild_id: GUILD }
        ))
        .is_empty()
    );
}

#[test]
fn query_debounced_300ms() {
    let mut app = owner_app();
    opened(&mut app);
    let first = page_action(&mut app, MembersPageAction::Query("a".to_owned()));
    assert!(searches(&first).is_empty());
    let [(t1, after)] = timers(&first)[..] else {
        panic!("one timer: {first:?}");
    };
    assert_eq!(after, Duration::from_millis(300));
    let second = page_action(&mut app, MembersPageAction::Query("ada".to_owned()));
    assert!(searches(&second).is_empty());
    let [(t2, _)] = timers(&second)[..] else {
        panic!("one timer: {second:?}");
    };
    // The field shows what is typed at once.
    assert_eq!(
        members::page_model(&app).expect("open").toolbar.query,
        "ada"
    );
    // The first edit's timer is superseded.
    assert!(searches(&app.apply(CoreEvent::Timer(t1))).is_empty());
    let sent = one_search(&app.apply(CoreEvent::Timer(t2)));
    assert_eq!(sent.request.query.as_deref(), Some("ada"));
    assert_eq!(sent.request.offset, 0);
    // Clearing it sends a search without `query`.
    let cleared = page_action(&mut app, MembersPageAction::Query(String::new()));
    let [(t3, _)] = timers(&cleared)[..] else {
        panic!("one timer: {cleared:?}");
    };
    assert_eq!(
        one_search(&app.apply(CoreEvent::Timer(t3))).request.query,
        None
    );
}

#[test]
fn each_filter_sort_page_change_sends_one_search() {
    let mut app = owner_app();
    opened(&mut app);
    // 28 members, 25 a page: two pages.
    let to_page_2 = one_search(&page_action(&mut app, MembersPageAction::Page(1)));
    assert_eq!(
        (to_page_2.request.limit, to_page_2.request.offset),
        (25, 25)
    );
    answer(&mut app, to_page_2.seq, response(RESPONSE));
    assert_eq!(app.admin.members_page.as_ref().expect("open").page, 1);
    // The page shown, or one past the last, sends nothing.
    assert!(searches(&page_action(&mut app, MembersPageAction::Page(1))).is_empty());
    assert!(searches(&page_action(&mut app, MembersPageAction::Page(2))).is_empty());

    // A filter, the sort or the size goes back to the first page.
    let roles = one_search(&page_action(
        &mut app,
        MembersPageAction::SetRoles(vec![ACTOR_ROLE]),
    ));
    assert_eq!(roles.request.role_ids, vec![ACTOR_ROLE]);
    assert_eq!(roles.request.offset, 0);
    answer(&mut app, roles.seq, response(RESPONSE));

    let joined = one_search(&page_action(
        &mut app,
        MembersPageAction::SetJoined(DateFilter::Past7d),
    ));
    assert_eq!(
        joined.request.joined_at_gte,
        Some(now_seconds() - 7 * 86_400)
    );
    assert_eq!(joined.request.joined_at_lte, None);
    assert_eq!(joined.request.role_ids, vec![ACTOR_ROLE]);
    answer(&mut app, joined.seq, response(RESPONSE));

    let sort = one_search(&page_action(
        &mut app,
        MembersPageAction::Sort(MemberPageSort::Oldest),
    ));
    assert_eq!(sort.request.sort_order, SortOrder::Asc);
    assert_eq!(sort.request.sort_by, MemberSort::JoinedAt);
    answer(&mut app, sort.seq, response(RESPONSE));

    let size = one_search(&page_action(&mut app, MembersPageAction::PageSize(12)));
    assert_eq!((size.request.limit, size.request.offset), (12, 0));
    answer(&mut app, size.seq, response(RESPONSE));
    // 28 at 12 a page: page 3 is the last.
    let last = one_search(&page_action(&mut app, MembersPageAction::Page(2)));
    assert_eq!(last.request.offset, 24);
    answer(&mut app, last.seq, response(RESPONSE));

    // The same value again, or a size the original does not offer, sends nothing.
    assert!(searches(&page_action(&mut app, MembersPageAction::PageSize(12))).is_empty());
    assert!(searches(&page_action(&mut app, MembersPageAction::PageSize(30))).is_empty());
    assert!(
        searches(&page_action(
            &mut app,
            MembersPageAction::Sort(MemberPageSort::Oldest)
        ))
        .is_empty()
    );
    assert!(
        searches(&page_action(
            &mut app,
            MembersPageAction::SetRoles(vec![ACTOR_ROLE])
        ))
        .is_empty()
    );
    // At most ten roles reach the server.
    let many: Vec<Snowflake> = (0..12).map(|n| Snowflake(1_000 + n)).collect();
    let capped = one_search(&page_action(&mut app, MembersPageAction::SetRoles(many)));
    assert_eq!(
        capped.request.role_ids.len(),
        MemberSearchRequest::ROLE_IDS_MAX
    );
}

#[test]
fn stale_answer_dropped() {
    let mut app = owner_app();
    let first = one_search(&page_action(
        &mut app,
        MembersPageAction::Open { guild_id: GUILD },
    ));
    let second = one_search(&page_action(
        &mut app,
        MembersPageAction::Sort(MemberPageSort::Oldest),
    ));
    assert_ne!(first.seq, second.seq);
    // The first answer arrives late: dropped, still loading.
    answer(&mut app, first.seq, response(RESPONSE));
    assert_eq!(
        members::page_model(&app).expect("open").state,
        MembersPageState::Loading
    );
    // So is the failure of the first request.
    app.apply(CoreEvent::EffectFailed {
        id: first.id,
        error: CoreError::Network("reset".to_owned()),
    });
    assert_eq!(
        members::page_model(&app).expect("open").state,
        MembersPageState::Loading
    );
    answer(&mut app, second.seq, response(RESPONSE));
    let model = members::page_model(&app).expect("open");
    assert_eq!(model.state, MembersPageState::Rows);
    assert_eq!(model.rows.len(), 3);
    // An answer for another guild or a closed page does nothing either.
    page_action(&mut app, MembersPageAction::Close);
    answer(&mut app, second.seq, response(RESPONSE));
    assert!(app.admin.members_page.is_none());

    // A failure of the current request shows the original's text.
    let again = one_search(&page_action(
        &mut app,
        MembersPageAction::Open { guild_id: GUILD },
    ));
    app.apply(CoreEvent::EffectFailed {
        id: again.id,
        error: CoreError::Network("reset".to_owned()),
    });
    assert_eq!(
        members::page_model(&app).expect("open").state,
        MembersPageState::Failed(
            "Something went wrong loading members. Try again later.".to_owned()
        )
    );
}

#[test]
fn indexing_retries_after_5s() {
    let mut app = owner_app();
    let first = one_search(&page_action(
        &mut app,
        MembersPageAction::Open { guild_id: GUILD },
    ));
    let effects = answer(&mut app, first.seq, response(INDEXING));
    let [(retry, after)] = timers(&effects)[..] else {
        panic!("one retry timer: {effects:?}");
    };
    assert_eq!(after, Duration::from_secs(5));
    let model = members::page_model(&app).expect("open");
    assert_eq!(model.state, MembersPageState::Indexing);
    assert!(
        model.toolbar.disabled,
        "search and sort are off while indexing"
    );
    // The retry is the same search again.
    let again = one_search(&app.apply(CoreEvent::Timer(retry)));
    assert_eq!(again.request, first.request);
    assert_ne!(again.seq, first.seq);
    let effects = answer(&mut app, again.seq, response(INDEXING));
    let [(retry, _)] = timers(&effects)[..] else {
        panic!("indexing goes on polling: {effects:?}");
    };
    let third = one_search(&app.apply(CoreEvent::Timer(retry)));
    let effects = answer(&mut app, third.seq, response(RESPONSE));
    assert!(timers(&effects).is_empty(), "done indexing: no more polls");
    assert_eq!(
        members::page_model(&app).expect("open").state,
        MembersPageState::Rows
    );
    // A retry timer that fires after the page closed does nothing.
    let resized = one_search(&page_action(&mut app, MembersPageAction::PageSize(50)));
    let effects = answer(&mut app, resized.seq, response(INDEXING));
    let [(late, _)] = timers(&effects)[..] else {
        panic!("one retry timer: {effects:?}");
    };
    page_action(&mut app, MembersPageAction::Close);
    assert!(searches(&app.apply(CoreEvent::Timer(late))).is_empty());
}

#[test]
fn date_filter_bounds() {
    let now = at(NOW);
    let s = now_seconds();
    let hour = 3600;
    let day = 86_400;
    for (filter, gte) in [
        (DateFilter::PastHour, s - hour),
        (DateFilter::Past24h, s - 24 * hour),
        (DateFilter::Past7d, s - 7 * day),
        (DateFilter::Past2w, s - 14 * day),
        (DateFilter::Past3w, s - 21 * day),
        (DateFilter::Past4w, s - 28 * day),
        (DateFilter::Past3m, s - 90 * day),
    ] {
        assert_eq!(date_bounds(filter, now), (Some(gte), None), "{filter:?}");
    }
    assert_eq!(date_bounds(DateFilter::Any, now), (None, None));
    assert_eq!(
        date_bounds(
            DateFilter::Custom {
                from: Some(1_763_078_400),
                to: Some(1_763_164_800)
            },
            now
        ),
        (Some(1_763_078_400), Some(1_763_164_800))
    );
    assert_eq!(
        date_bounds(
            DateFilter::Custom {
                from: None,
                to: Some(1_763_164_800)
            },
            now
        ),
        (None, Some(1_763_164_800))
    );
    // The custom range reaches the request as `joined_at_gte`/`joined_at_lte`.
    let mut app = owner_app();
    opened(&mut app);
    let sent = one_search(&page_action(
        &mut app,
        MembersPageAction::SetJoined(DateFilter::Custom {
            from: Some(1_763_078_400),
            to: Some(1_763_164_800),
        }),
    ));
    assert_eq!(sent.request.joined_at_gte, Some(1_763_078_400));
    assert_eq!(sent.request.joined_at_lte, Some(1_763_164_800));
    // The filter's labels, in the original's order.
    let labels: Vec<&str> = members::JOINED_FILTERS
        .iter()
        .map(|(_, label)| *label)
        .collect();
    assert_eq!(
        labels,
        [
            "All",
            "Past 1 hour",
            "Past 24 hours",
            "Past 7 days",
            "Past 2 weeks",
            "Past 3 weeks",
            "Past 4 weeks",
            "Past 3 months",
        ]
    );
    assert_eq!(members::CUSTOM_RANGE, "Custom range...");
}

fn numbers(buttons: &[PageButton]) -> Vec<Option<u32>> {
    buttons
        .iter()
        .map(|button| match button {
            PageButton::Page { index, .. } => Some(index + 1),
            PageButton::Ellipsis => None,
        })
        .collect()
}

#[test]
fn page_buttons_window_of_7() {
    // `buildPaginationRange(current, total, 7)`, page numbers from 1, `None` an ellipsis.
    assert!(page_buttons(0, 1).is_empty(), "no pager for one page");
    assert_eq!(
        numbers(&page_buttons(0, 5)),
        [Some(1), Some(2), Some(3), Some(4), Some(5)]
    );
    assert_eq!(numbers(&page_buttons(0, 7)).len(), 7);
    assert_eq!(
        numbers(&page_buttons(0, 20)),
        [
            Some(1),
            Some(2),
            Some(3),
            Some(4),
            Some(5),
            Some(6),
            None,
            Some(20)
        ]
    );
    assert_eq!(
        numbers(&page_buttons(9, 20)),
        [
            Some(1),
            None,
            Some(8),
            Some(9),
            Some(10),
            Some(11),
            Some(12),
            None,
            Some(20)
        ]
    );
    assert_eq!(
        numbers(&page_buttons(19, 20)),
        [
            Some(1),
            None,
            Some(15),
            Some(16),
            Some(17),
            Some(18),
            Some(19),
            Some(20)
        ]
    );
    // Exactly one button is the current page.
    let buttons = page_buttons(9, 20);
    let current: Vec<_> = buttons
        .iter()
        .filter(|button| matches!(button, PageButton::Page { current: true, .. }))
        .collect();
    assert_eq!(
        current,
        [&PageButton::Page {
            index: 9,
            current: true
        }]
    );
    // The page model: two pages of 25 for 28 members, and the footer.
    let mut app = owner_app();
    opened(&mut app);
    let model = members::page_model(&app).expect("open");
    assert_eq!(numbers(&model.pages), [Some(1), Some(2)]);
    assert_eq!(model.total, 28);
    assert_eq!(model.page_size, 25);
    assert!(model.footer);
    assert_eq!(
        model.toolbar.subtitle.as_deref(),
        Some("Showing 3 of 28 total members")
    );
}

#[test]
fn row_fields_and_join_method_texts() {
    let mut app = owner_app();
    opened(&mut app);
    let model = members::page_model(&app).expect("open");
    let headers: Vec<&str> = model.columns.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(
        headers,
        [
            "Name",
            "Member since",
            "Joined Fluxer",
            "Join method",
            "Roles"
        ]
    );
    let [charlie, ada, helper] = &model.rows[..] else {
        panic!("three rows: {:?}", model.rows);
    };

    assert_eq!(charlie.user, ME);
    assert_eq!(charlie.name, "Charlie");
    assert!(charlie.owner, "the owner's crown");
    assert_eq!(charlie.join_method, "Community creator");
    assert_eq!(charlie.join_method_tooltip, None);
    assert_eq!(
        charlie
            .roles
            .iter()
            .map(|chip| (chip.role, chip.name.as_str(), chip.color))
            .collect::<Vec<_>>(),
        [(ACTOR_ROLE, "Moderators", 0x00_3a_86_ff)]
    );
    assert_eq!(charlie.more, 0);
    // Joined 2025-11-01, a year ago; the account from its id.
    assert_eq!(charlie.joined, "1 year ago");
    assert_eq!(
        charlie.joined_at,
        Timestamp::from_unix_millis(1_762_000_000_000).expect("time")
    );
    assert_eq!(charlie.created_at, ME.timestamp());

    assert_eq!(ada.user, ADA);
    assert_eq!(ada.name, "Ada L.");
    // The store knows Ada (READY's users): her tag is the store's, as `user.tag` comes first
    // there; the search's discriminator is for users the store does not have (the bot).
    let stored = app.users.get(ADA).expect("Ada is in READY's users");
    assert_eq!(
        ada.tag,
        flaxative_core::selectors::profile::user_tag(stored, app.session.unique_usernames)
    );
    assert!(!ada.owner);
    assert_eq!(ada.join_method, "Invite (Xk3mQ9aB)");
    assert_eq!(
        ada.join_method_tooltip.as_deref(),
        Some("Invited by Charlie")
    );
    assert!(ada.roles.is_empty());
    // Joined 1763100000 s, 2025-11-14T06:00Z: a year ago at 2026-11-15.
    assert_eq!(ada.joined, "1 year ago");

    assert_eq!(helper.name, "helper");
    assert_eq!(helper.tag, "helper#0001");
    assert!(helper.bot);
    // No join source (the server sends `null` without MANAGE_GUILD): the original's default.
    assert_eq!(helper.join_method, "Invite");

    // Each join source, as `MemberTableRow.tsx`.
    use fluxer_proto::models::JoinSourceType as J;
    for (source, code, text) in [
        (Some(J::Creator), None, "Community creator"),
        (Some(J::InstantInvite), Some("abc"), "Invite (abc)"),
        (Some(J::InstantInvite), None, "Invite"),
        (Some(J::VanityUrl), None, "Vanity URL"),
        (Some(J::BotInvite), None, "Bot invite"),
        (Some(J::AdminForceAdd), None, "Platform admin"),
        (Some(J::Discovery), None, "Explore"),
        (Some(J::Unknown(42)), None, "Invite"),
        (None, None, "Invite"),
    ] {
        assert_eq!(members::join_method_text(source, code), text, "{source:?}");
    }

    // Recent times count minutes and hours (`formatRecentOrFallback`).
    let now = at(NOW);
    let ago = |seconds: i64| {
        Timestamp::from_unix_millis(now.unix_millis() - seconds * 1000).expect("time")
    };
    assert_eq!(members::recent_or_relative(ago(10), now), "1 minute ago");
    assert_eq!(
        members::recent_or_relative(ago(5 * 60), now),
        "5 minutes ago"
    );
    assert_eq!(members::recent_or_relative(ago(3600), now), "1 hour ago");
    assert_eq!(
        members::recent_or_relative(ago(23 * 3600), now),
        "23 hours ago"
    );
    assert_eq!(
        members::recent_or_relative(ago(3 * 86_400), now),
        "3 days ago"
    );
    assert_eq!(
        members::recent_or_relative(ago(60 * 86_400), now),
        "2 months ago"
    );

    // A member with several roles: the highest first, the others counted.
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("GUILD_MEMBER_UPDATE", {
            let mut member =
                member_json(ME, "charlie", Some("Charlie"), &[BELOW, ACTOR_ROLE, ABOVE]);
            member["guild_id"] = json!(GUILD.0.to_string());
            member
        })
        .expect("member update"),
    ));
    let model = members::page_model(&app).expect("open");
    let charlie = &model.rows[0];
    assert_eq!(
        charlie
            .roles
            .iter()
            .map(|chip| chip.role)
            .collect::<Vec<_>>(),
        [ABOVE, ACTOR_ROLE, BELOW]
    );
    assert_eq!(charlie.more, 2);
    assert_eq!(charlie.name_color, Some(0x00_ff_00_6e));

    // The row's menu is the member menu of the guild.
    let menu = members::row_menu(&app, ADA);
    assert!(
        menu.groups
            .iter()
            .flatten()
            .any(|item| item.id.as_str() == "copy-user-id"),
        "{menu:?}"
    );
}

#[test]
fn member_events_update_rows() {
    let mut app = owner_app();
    opened(&mut app);
    // Ada's nickname and roles change elsewhere.
    let mut ada = member_json(ADA, "ada", None, &[BELOW]);
    ada["nick"] = json!("Countess");
    ada["guild_id"] = json!(GUILD.0.to_string());
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch("GUILD_MEMBER_UPDATE", ada).expect("member update"),
    ));
    let model = members::page_model(&app).expect("open");
    let row = model.rows.iter().find(|row| row.user == ADA).expect("Ada");
    assert_eq!(row.name, "Countess");
    assert_eq!(
        row.roles.iter().map(|chip| chip.role).collect::<Vec<_>>(),
        [BELOW]
    );
    // The bot is kicked: its row goes.
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch(
            "GUILD_MEMBER_REMOVE",
            json!({"guild_id": GUILD.0.to_string(), "user": {"id": HELPER.0.to_string()}}),
        )
        .expect("member remove"),
    ));
    let model = members::page_model(&app).expect("open");
    assert_eq!(
        model.rows.iter().map(|row| row.user).collect::<Vec<_>>(),
        [ME, ADA]
    );
    // Events of another guild change nothing.
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch(
            "GUILD_MEMBER_REMOVE",
            json!({"guild_id": "1554245914976059392", "user": {"id": ADA.0.to_string()}}),
        )
        .expect("member remove"),
    ));
    assert_eq!(members::page_model(&app).expect("open").rows.len(), 2);
}

#[test]
fn settings_members_row_opens_page() {
    let mut app = owner_app();
    app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: None,
        },
    )));
    assert!(app.admin.guild_settings.is_some());
    let effects = app.apply(CoreEvent::User(UserAction::Admin(AdminAction::SelectTab(
        SettingsTabRef::Guild(GuildTab::Members),
    ))));
    assert!(app.admin.guild_settings.is_none(), "the settings close");
    let sent = one_search(&effects);
    assert_eq!(sent.request.offset, 0);
    // The page is what the main area shows: the guild selected, no channel.
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, None);
    assert!(members::page_model(&app).is_some());
    // From a menu row too.
    page_action(&mut app, MembersPageAction::Close);
    let effects = app.apply(CoreEvent::User(UserAction::Admin(
        AdminAction::OpenGuildSettings {
            guild_id: GUILD,
            tab: Some(GuildTab::Members),
        },
    )));
    one_search(&effects);
}

#[test]
fn page_closes_without_permission() {
    // Any one of the six permissions the server asks opens it.
    for permission in MEMBERS_PAGE_PERMISSIONS.iter() {
        let mut app = app_with(false, permission);
        let effects = page_action(&mut app, MembersPageAction::Open { guild_id: GUILD });
        assert_eq!(searches(&effects).len(), 1, "{permission:?}");
    }
    assert_eq!(MEMBERS_PAGE_PERMISSIONS.iter().count(), 6);
    // None of them: nothing.
    let mut app = app_with(
        false,
        Permissions::CHANGE_NICKNAME | Permissions::MANAGE_CHANNELS,
    );
    let effects = page_action(&mut app, MembersPageAction::Open { guild_id: GUILD });
    assert!(searches(&effects).is_empty());
    assert!(app.admin.members_page.is_none());
    assert_eq!(app.ui.selected_channel, Some(RANDOM));

    // The role that gave it loses it: the page closes and the channel comes back.
    let mut app = app_with(false, Permissions::KICK_MEMBERS);
    opened(&mut app);
    let mut role = role(ACTOR_ROLE, "Moderators", 0, 2, Permissions::CHANGE_NICKNAME);
    let event = GatewayEvent::from_dispatch(
        "GUILD_ROLE_UPDATE",
        json!({"guild_id": GUILD.0.to_string(), "role": role.take()}),
    )
    .expect("role update");
    app.apply(CoreEvent::Gateway(event));
    assert!(app.admin.members_page.is_none());
    assert_eq!(app.ui.selected_guild, Some(GUILD));
    assert_eq!(app.ui.selected_channel, Some(RANDOM));

    // The guild goes away.
    let mut app = owner_app();
    opened(&mut app);
    app.apply(CoreEvent::Gateway(
        GatewayEvent::from_dispatch(
            "GUILD_DELETE",
            json!({"id": GUILD.0.to_string(), "unavailable": false}),
        )
        .expect("guild delete"),
    ));
    assert!(app.admin.members_page.is_none());
}

#[test]
fn channel_navigation_leaves_page() {
    // Selecting a channel.
    let mut app = owner_app();
    opened(&mut app);
    assert_eq!(app.ui.selected_channel, None);
    app.apply(CoreEvent::User(UserAction::SelectChannel(GENERAL)));
    assert!(app.admin.members_page.is_none());
    assert_eq!(app.ui.selected_channel, Some(GENERAL));

    // A channel key: from the page, Alt+↓ goes to the first channel.
    let mut app = owner_app();
    opened(&mut app);
    app.apply(CoreEvent::User(UserAction::Navigate(NavAction::Channel(
        Dir::Next,
    ))));
    assert!(app.admin.members_page.is_none());
    assert_eq!(app.ui.selected_channel, Some(GENERAL));

    // Alt+← goes back to the channel the page was opened from.
    let mut app = owner_app();
    opened(&mut app);
    app.apply(CoreEvent::User(UserAction::Navigate(NavAction::History(
        Dir::Previous,
    ))));
    assert!(app.admin.members_page.is_none());
    assert_eq!(app.ui.selected_channel, Some(RANDOM));

    // A click on the guild: its last channel.
    let mut app = owner_app();
    opened(&mut app);
    app.apply(CoreEvent::User(UserAction::OpenGuild(GUILD)));
    assert!(app.admin.members_page.is_none());
    assert_eq!(app.ui.selected_channel, Some(RANDOM));

    // The DMs.
    let mut app = owner_app();
    opened(&mut app);
    app.apply(CoreEvent::User(UserAction::SelectGuild(None)));
    assert!(app.admin.members_page.is_none());
    assert_eq!(app.ui.selected_guild, None);

    // Close goes back to the channel.
    let mut app = owner_app();
    opened(&mut app);
    page_action(&mut app, MembersPageAction::Close);
    assert!(app.admin.members_page.is_none());
    assert_eq!(app.ui.selected_channel, Some(RANDOM));
}
