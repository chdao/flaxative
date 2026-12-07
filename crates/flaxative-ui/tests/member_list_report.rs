//! The row window a community's member list reports to the core (member list ranges spec
//! §5.3, §5.7; plan Task 9): the rows at the viewport's edges after the Activity section, and
//! the buffer, told once per change (`member_list::State::report`), again after a change of
//! channel and for a list that shrank or grew under the viewport, never for a group DM's list
//! or a closed one; and, through the shell's update, the core's ranges follow it.

use std::sync::Arc;

use flaxative_core::member_list::SETTLE_AFTER;
use flaxative_core::{App, CoreEvent, Effect, UserAction};
use flaxative_ui::screens::main::member_list::{self, MemberViewport, Reported};
use flaxative_ui::screens::main::{self, Members};
use fluxer_proto::Snowflake;
use fluxer_proto::gateway::MemberListRange;
use serde_json::{Value, json};

mod common;
use common::{GENERAL, GROUP_DM, GUILD, dispatch, user};

/// Another text channel of "Forked" (`dailyuse` READY's #off-topic).
const OFF_TOPIC: Snowflake = Snowflake(1_554_245_923_565_993_995);
/// The first generated member's user id; member `k` is `FIRST + k`.
const FIRST: u64 = 1_554_270_000_000_000_000;
/// The 6,000-row list: "Online" (2,998 members) at row 0, "Offline" (3,000) at row 2,999.
const SIX_THOUSAND: [(&str, u64); 2] = [("online", 2_998), ("offline", 3_000)];
/// The member list's height in the tests.
const HEIGHT: f32 = 800.0;

/// The item the server sends for `row` of `groups`: its group's, or member `k`'s (online in
/// every group but "offline"), playing "Game {row}" when `row` is in `games`.
fn item(groups: &[(&str, u64)], row: u64, games: &[u64]) -> Value {
    let mut header = 0;
    let mut before = 0;
    for (id, count) in groups {
        if row == header {
            return json!({"group": {"id": id, "count": count}});
        }
        if row <= header + count {
            let k = before + row - header - 1;
            let user_id = (FIRST + k).to_string();
            let status = if *id == "offline" {
                "offline"
            } else {
                "online"
            };
            let activities: Vec<Value> = if games.contains(&row) {
                vec![json!({"type": 0, "name": format!("Game {row}")})]
            } else {
                Vec::new()
            };
            return json!({"member": {
                "user": {
                    "id": user_id, "username": format!("member{k:05}"), "discriminator": "0000",
                    "global_name": format!("Member {k:05}"), "avatar": null,
                    "bot": false, "system": false, "flags": 0,
                },
                "nick": null, "avatar": null, "roles": [],
                "joined_at": "2026-10-02T18:04:11.000Z", "mute": false, "deaf": false,
                "presence": {
                    "user": {"id": user_id}, "status": status, "custom_status": null,
                    "activities": activities,
                },
            }});
        }
        header += count + 1;
        before += count;
    }
    panic!("row {row} is past the list");
}

/// The server's list of `channel` with `groups`, its rows 0–99 held (or fewer), the rows of
/// `games` playing.
fn list_update(app: &mut App, channel: Snowflake, groups: &[(&str, u64)], games: &[u64]) {
    let total: u64 = groups.iter().map(|(_, count)| count).sum();
    let rows = groups.iter().filter(|(_, count)| *count > 0).count() as u64 + total;
    let end = rows.min(100) - 1;
    let items: Vec<Value> = (0..=end).map(|row| item(groups, row, games)).collect();
    let frame = json!({
        "op": 0,
        "t": "GUILD_MEMBER_LIST_UPDATE",
        "d": {
            "guild_id": GUILD.0.to_string(),
            "id": channel.0.to_string(),
            "channel_id": channel.0.to_string(),
            "member_count": total,
            "online_count": total,
            "groups": groups
                .iter()
                .map(|(id, count)| json!({"id": id, "count": count}))
                .collect::<Vec<_>>(),
            "ops": [{"op": "SYNC", "range": [0, end], "items": items}],
        },
    });
    app.apply(CoreEvent::Gateway(dispatch(&frame.to_string())));
}

/// "Forked" with #general open and its list of `groups`.
fn list_app(groups: &[(&str, u64)], games: &[u64]) -> App {
    let mut app = common::cosmetics::cosmetics_app(&[]);
    list_update(&mut app, GENERAL, groups, games);
    app
}

/// The list state scrolled to `offset_y`, `height` high.
fn at(offset_y: f32, height: f32) -> member_list::State {
    let mut state = member_list::State::default();
    state.scrolled(MemberViewport { offset_y, height });
    state
}

/// What the shell tells the core after an update: the report of the list the screen shows.
fn report(app: &App, state: &mut member_list::State) -> Option<Reported> {
    let model = main::model_with(app, state);
    member_list::report_shown(app, model.members.as_ref(), state).map(told)
}

/// The window an action tells.
fn told(action: UserAction) -> Reported {
    match action {
        UserAction::MemberListViewport {
            guild_id,
            channel_id,
            first,
            last,
            buffer,
        } => Reported {
            guild_id,
            channel_id,
            first,
            last,
            buffer,
        },
        other => panic!("not a window: {other:?}"),
    }
}

/// The window `first`–`last` with `buffer` of `channel`'s list.
fn window(channel: Snowflake, first: u64, last: u64, buffer: u16) -> Reported {
    Reported {
        guild_id: GUILD,
        channel_id: channel,
        first,
        last,
        buffer,
    }
}

/// The first and last rows of a reported window.
fn rows(window: &Reported) -> (u64, u64) {
    (window.first, window.last)
}

/// The top of the 6,000-row list: row 0 the "Online" header (32 px), then 44 px slots; the
/// list's top padding is 0. 800 px down is in row 18's slot; the buffer is
/// `ceil(400 / 44)` = 10 rows.
#[test]
fn the_first_window_is_reported_once() {
    let app = list_app(&SIX_THOUSAND, &[]);
    let mut state = at(0.0, HEIGHT);
    assert_eq!(report(&app, &mut state), Some(window(GENERAL, 0, 18, 10)));
    assert_eq!(report(&app, &mut state), None);
}

#[test]
fn the_same_viewport_reports_nothing() {
    let mut app = list_app(&SIX_THOUSAND, &[]);
    let mut state = at(0.0, HEIGHT);
    assert!(report(&app, &mut state).is_some());
    // The scrollable reports the same viewport again, and the server sends the same rows.
    state.scrolled(MemberViewport {
        offset_y: 0.0,
        height: HEIGHT,
    });
    list_update(&mut app, GENERAL, &SIX_THOUSAND, &[]);
    assert_eq!(report(&app, &mut state), None);
}

#[test]
fn a_scroll_within_the_same_rows_reports_nothing() {
    let app = list_app(&SIX_THOUSAND, &[]);
    let mut state = at(10.0, HEIGHT);
    assert_eq!(report(&app, &mut state), Some(window(GENERAL, 0, 18, 10)));
    state.scrolled(MemberViewport {
        offset_y: 12.0,
        height: HEIGHT,
    });
    assert_eq!(report(&app, &mut state), None);
}

#[test]
fn a_scroll_to_other_rows_reports_them() {
    let app = list_app(&SIX_THOUSAND, &[]);
    let mut state = at(0.0, HEIGHT);
    assert!(report(&app, &mut state).is_some());
    // Row 2,500's slot starts at 32 + 2,499 × 44 = 109,988 px.
    state.scrolled(MemberViewport {
        offset_y: 109_990.0,
        height: HEIGHT,
    });
    assert_eq!(
        report(&app, &mut state),
        Some(window(GENERAL, 2_500, 2_518, 10))
    );
}

#[test]
fn a_resize_reports_the_new_buffer() {
    let app = list_app(&SIX_THOUSAND, &[]);
    let mut state = at(0.0, HEIGHT);
    assert!(report(&app, &mut state).is_some());
    // 790 px: the same rows, a buffer of ceil(395 / 44) = 9.
    state.scrolled(MemberViewport {
        offset_y: 0.0,
        height: 790.0,
    });
    assert_eq!(report(&app, &mut state), Some(window(GENERAL, 0, 18, 9)));
    // 1,000 px: more rows and a buffer of 12.
    state.scrolled(MemberViewport {
        offset_y: 0.0,
        height: 1_000.0,
    });
    assert_eq!(report(&app, &mut state), Some(window(GENERAL, 0, 23, 12)));
}

/// D7: the offset is kept across channels; the core's ranges went back to `[0, 99]`, so the
/// window is told again for the other list, and again on the way back.
#[test]
fn another_channel_reports_again_at_the_kept_offset() {
    let mut app = list_app(&SIX_THOUSAND, &[]);
    let mut state = at(109_990.0, HEIGHT);
    assert_eq!(
        report(&app, &mut state),
        Some(window(GENERAL, 2_500, 2_518, 10))
    );
    user(&mut app, UserAction::SelectChannel(OFF_TOPIC));
    list_update(&mut app, OFF_TOPIC, &SIX_THOUSAND, &[]);
    assert_eq!(
        report(&app, &mut state),
        Some(window(OFF_TOPIC, 2_500, 2_518, 10))
    );
    assert_eq!(report(&app, &mut state), None);
    user(&mut app, UserAction::SelectChannel(GENERAL));
    list_update(&mut app, GENERAL, &SIX_THOUSAND, &[]);
    assert_eq!(
        report(&app, &mut state),
        Some(window(GENERAL, 2_500, 2_518, 10))
    );
}

/// Spec §5.7: the list shrinks under the viewport; the window is its last screen. 202 rows:
/// "Online" (row 0) and its 100 members, "Offline" (row 101) and its 100; the content is
/// 2 × 32 + 200 × 44 + 8 (the bottom padding) = 8,872 px, its last screen from 8,072 px, in
/// row 184's slot.
#[test]
fn a_list_that_shrank_reports_its_last_screen() {
    let mut app = list_app(&SIX_THOUSAND, &[]);
    let mut state = at(1_000_000.0, HEIGHT);
    let (first, last) = rows(&report(&app, &mut state).expect("the first window"));
    assert_eq!(last, 5_999, "the last screen of 6,000 rows (first {first})");
    list_update(&mut app, GENERAL, &[("online", 100), ("offline", 100)], &[]);
    assert_eq!(
        report(&app, &mut state),
        Some(window(GENERAL, 184, 201, 10))
    );
}

#[test]
fn a_list_that_grew_reports_only_if_the_rows_changed() {
    // At the top, more members below change nothing shown.
    let mut app = list_app(&SIX_THOUSAND, &[]);
    let mut state = at(0.0, HEIGHT);
    assert!(report(&app, &mut state).is_some());
    list_update(
        &mut app,
        GENERAL,
        &[("online", 2_998), ("offline", 4_000)],
        &[],
    );
    assert_eq!(report(&app, &mut state), None);

    // At the last screen of a short list, the same offset shows other rows once it grew.
    let mut app = list_app(&[("online", 100), ("offline", 100)], &[]);
    let mut state = at(200_000.0, HEIGHT);
    assert_eq!(
        report(&app, &mut state),
        Some(window(GENERAL, 184, 201, 10))
    );
    list_update(&mut app, GENERAL, &SIX_THOUSAND, &[]);
    let (first, _) = rows(&report(&app, &mut state).expect("other rows"));
    assert!(first > 201, "the offset no longer clamped: {first}");
}

/// The Activity section is not rows: a viewport inside it reports row 0 for both; "Show all"
/// makes it taller, which pushes the rows down and changes the window.
#[test]
fn the_activity_section_is_taken_off() {
    let games = [2, 4, 6, 8, 10];
    let app = list_app(&SIX_THOUSAND, &games);
    let Some(Members::Community(list)) = main::model(&app).members else {
        panic!("the community's list");
    };
    let section = list.metrics(false).top;
    assert!(section > 100.0, "a tall Activity section: {section}");
    let mut state = at(0.0, 40.0);
    assert_eq!(report(&app, &mut state), Some(window(GENERAL, 0, 0, 1)));

    let mut state = at(0.0, HEIGHT);
    let collapsed = report(&app, &mut state).expect("the first window");
    state.set_activity_expanded(true);
    let expanded = report(&app, &mut state).expect("Show all moves the rows");
    assert!(
        rows(&expanded).1 < rows(&collapsed).1,
        "{collapsed:?} then {expanded:?}"
    );
}

#[test]
fn nothing_is_reported_for_a_group_dm_or_a_closed_list() {
    // A closed list; opened again, the window is told again (the core forgot it).
    let mut app = list_app(&SIX_THOUSAND, &[]);
    let mut state = at(0.0, HEIGHT);
    assert!(report(&app, &mut state).is_some());
    user(&mut app, UserAction::ToggleMemberList);
    assert_eq!(report(&app, &mut state), None);
    assert_eq!(state.reported(), None);
    user(&mut app, UserAction::ToggleMemberList);
    assert_eq!(report(&app, &mut state), Some(window(GENERAL, 0, 18, 10)));

    // A group DM's list.
    let mut app = common::textchat_app(None);
    user(&mut app, UserAction::SelectChannel(GROUP_DM));
    let model = main::model_with(&app, &state);
    assert!(
        matches!(model.members, Some(Members::GroupDm(_))),
        "a group DM's list"
    );
    assert_eq!(report(&app, &mut state), None);
}

/// Reads no sound file.
struct NoFiles;

impl flaxative_ui::files::SoundFileReader for NoFiles {
    fn read(
        &self,
        _path: std::path::PathBuf,
        _max_bytes: usize,
    ) -> iced::futures::future::BoxFuture<
        'static,
        Result<flaxative_core::voice::SoundBytes, flaxative_ui::files::FileError>,
    > {
        Box::pin(async { Err(flaxative_ui::files::FileError::Unsupported) })
    }
}

/// Through the shell's update: a scroll to row 2,500 is told to the core once, and once its
/// ranges settle the page shown is desired.
#[test]
fn the_report_reaches_the_core() {
    use flaxative_ui::UiMessage;
    use flaxative_ui::app::{Services, TestDaemon};
    use flaxative_ui::shell::WindowSystem;
    use tokio::sync::{mpsc, watch};

    let (_snapshots, snapshots) =
        watch::channel(flaxative_ui::testing::solo(list_app(&SIX_THOUSAND, &[])));
    let (events, mut received) = mpsc::channel(256);
    let services = Services::new(Arc::new(NoFiles), flaxative_video::FrameBus::new());
    let mut daemon = TestDaemon::boot(snapshots, events, services, WindowSystem::X11);
    let scroll = UiMessage::Main(main::Message::MemberListScrolled(MemberViewport {
        offset_y: 109_990.0,
        height: HEIGHT,
    }));
    daemon.update(scroll.clone());
    daemon.update(scroll);
    let mut windows = Vec::new();
    while let Ok(event) = received.try_recv() {
        if let Some(CoreEvent::User(action @ UserAction::MemberListViewport { .. })) =
            flaxative_ui::testing::account_event(event)
        {
            windows.push(told(action));
        }
    }
    let expected = window(GENERAL, 2_500, 2_518, 10);
    assert_eq!(
        windows.iter().filter(|action| **action == expected).count(),
        1,
        "{windows:?}"
    );
    assert_eq!(windows.last(), Some(&expected), "{windows:?}");

    let mut app = list_app(&SIX_THOUSAND, &[]);
    let effects = app.apply(CoreEvent::User(expected.action()));
    let settle = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Schedule { id, after } if *after == SETTLE_AFTER => Some(*id),
            _ => None,
        })
        .expect("the ranges settle");
    app.apply(CoreEvent::Timer(settle));
    let desired = app.member_lists.desired(GUILD);
    assert!(
        (2_490..=2_528).all(|row| flaxative_core::member_list::ranges::contains(desired, row)),
        "the rows shown and their buffer: {desired:?}"
    );
    assert!(desired.contains(&MemberListRange(0, 99)), "{desired:?}");
}
