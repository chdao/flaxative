//! What the overlay shows (Overlay plan, Task 4; spec §8.1-§8.2): the presenter over
//! hand-made status snapshots and a fake time — the rows and their marks, the row limit and
//! the promoted speaker, "only people speaking" with its linger, the join and leave notes,
//! the banner, the preview. Every name is made up.

use flaxative_core::media_urls::default_avatar_index;
use flaxative_core::overlay::{
    AvatarRef, Banner, DeafMark, HiddenBecause, LINGER_MS, MAX_NOTES, MAX_ROWS, MuteMark, NOTE_MS,
    NoteKind, OverlayCorner, OverlayFrame, OverlayList, OverlaySettings, OverlaySize, PREVIEW_MS,
    Presented, Presenter, PresenterInput, Verdict,
};
use fluxer_proto::Snowflake;
use fluxer_proto::status::{
    VoiceStatusChannel, VoiceStatusConnectionState, VoiceStatusParticipant, VoiceStatusPayload,
};
use proptest::prelude::*;

const ME: &str = "1000";

/// A participant with nothing set.
fn person(id: &str, name: &str) -> VoiceStatusParticipant {
    VoiceStatusParticipant {
        user_id: id.to_owned(),
        username: name.to_lowercase(),
        display_name: name.to_owned(),
        avatar_url: None,
        is_self: id == ME,
        speaking: false,
        self_mute: false,
        self_deaf: false,
        server_mute: false,
        server_deaf: false,
        camera_on: false,
        streaming: false,
    }
}

fn me() -> VoiceStatusParticipant {
    person(ME, "Me")
}

/// Ids 1001.. with names "User 01".. (sorted as the snapshot sorts them).
fn crowd(count: usize) -> Vec<VoiceStatusParticipant> {
    (1..=count)
        .map(|n| person(&(1000 + n).to_string(), &format!("User {n:02}")))
        .collect()
}

fn status_in(
    channel: &str,
    state: VoiceStatusConnectionState,
    participants: Vec<VoiceStatusParticipant>,
) -> VoiceStatusPayload {
    VoiceStatusPayload {
        connection_state: state,
        connected: state == VoiceStatusConnectionState::Connected,
        self_user_id: Some(ME.to_owned()),
        presence_status: Some("online".to_owned()),
        self_mute: false,
        self_deaf: false,
        self_video: false,
        self_stream: false,
        channel: Some(VoiceStatusChannel {
            guild_id: Some("900".to_owned()),
            guild_name: Some("Made-up guild".to_owned()),
            channel_id: channel.to_owned(),
            channel_name: Some("Lounge".to_owned()),
            participants,
        }),
        game: None,
    }
}

fn status(participants: Vec<VoiceStatusParticipant>) -> VoiceStatusPayload {
    status_in("800", VoiceStatusConnectionState::Connected, participants)
}

fn enabled() -> OverlaySettings {
    OverlaySettings {
        enabled: true,
        ..OverlaySettings::default()
    }
}

fn input_with(
    participants: Vec<VoiceStatusParticipant>,
    settings: OverlaySettings,
) -> PresenterInput {
    PresenterInput {
        status: Some(status(participants)),
        settings,
        verdict: Verdict::Shown,
        opaque: false,
    }
}

fn input(participants: Vec<VoiceStatusParticipant>) -> PresenterInput {
    input_with(participants, enabled())
}

fn frame(presented: &Presented) -> &OverlayFrame {
    presented.frame.as_ref().expect("a frame")
}

fn names(presented: &Presented) -> Vec<String> {
    presented
        .frame
        .as_ref()
        .map(|frame| frame.rows.iter().map(|row| row.name.clone()).collect())
        .unwrap_or_default()
}

fn notes(presented: &Presented) -> Vec<String> {
    presented
        .frame
        .as_ref()
        .map(|frame| {
            frame
                .notes
                .iter()
                .map(flaxative_core::overlay::OverlayNote::text)
                .collect()
        })
        .unwrap_or_default()
}

/// A presenter that has seen `participants` at time 0 (the call's first snapshot).
fn seen(participants: Vec<VoiceStatusParticipant>) -> Presenter {
    let mut presenter = Presenter::new();
    presenter.update(input(participants), 0);
    presenter
}

#[test]
fn constants_are_the_specs() {
    assert_eq!(MAX_ROWS, 10);
    assert_eq!(MAX_NOTES, 3);
    assert_eq!(LINGER_MS, 1500);
    assert_eq!(NOTE_MS, 4000);
    assert_eq!(PREVIEW_MS, 10_000);
}

#[test]
fn a_row_carries_the_snapshots_user() {
    let mut ada = person("1001", "Ada");
    ada.avatar_url = Some("https://media.example/avatars/1001/a.png".to_owned());
    let mut presenter = Presenter::new();
    let presented = presenter.update(input(vec![me(), ada, person("1002", "Grace")]), 0);
    let frame = frame(&presented);
    assert_eq!(frame.rows.len(), 3);
    let row = &frame.rows[0];
    assert_eq!((row.user_id.as_str(), row.name.as_str()), (ME, "Me"));
    assert!(row.is_self);
    assert_eq!(
        row.avatar,
        AvatarRef::Default(default_avatar_index(Snowflake(1000)))
    );
    assert_eq!(
        frame.rows[1].avatar,
        AvatarRef::Url("https://media.example/avatars/1001/a.png".to_owned())
    );
    assert!(!frame.rows[1].is_self);
    // The layout settings travel with the frame.
    assert_eq!(frame.corner, OverlayCorner::TopLeft);
    assert_eq!(frame.size, OverlaySize::Medium);
    assert_eq!(frame.opacity, 85);
    assert!(!frame.opaque);
    assert_eq!(frame.more, 0);
    assert!(frame.notes.is_empty());
    assert_eq!(frame.banner, None);
}

#[test]
fn rows_keep_snapshot_order_when_someone_speaks() {
    let people = vec![me(), person("1001", "Ada"), person("1002", "Grace")];
    let mut presenter = seen(people.clone());
    let mut speaking = people;
    speaking[2].speaking = true;
    let presented = presenter.update(input(speaking), 10);
    assert_eq!(names(&presented), ["Me", "Ada", "Grace"]);
    let frame = frame(&presented);
    assert!(frame.rows[2].speaking);
    assert!(!frame.rows[1].speaking);
}

#[test]
fn deaf_replaces_mute() {
    let mut ada = person("1001", "Ada");
    ada.self_mute = true;
    ada.self_deaf = true;
    let presented = Presenter::new().update(input(vec![ada]), 0);
    let row = &frame(&presented).rows[0];
    assert_eq!(row.deaf, DeafMark::Deafened);
    assert_eq!(row.mute, MuteMark::Unmuted, "at most one of the two");
}

#[test]
fn server_marks_win() {
    let mut ada = person("1001", "Ada");
    ada.self_mute = true;
    ada.server_mute = true;
    let mut grace = person("1002", "Grace");
    grace.self_deaf = true;
    grace.server_deaf = true;
    let mut alan = person("1003", "Alan");
    alan.server_mute = true;
    let presented = Presenter::new().update(input(vec![ada, grace, alan]), 0);
    let rows = &frame(&presented).rows;
    assert_eq!(
        (rows[0].mute, rows[0].deaf),
        (MuteMark::ServerMuted, DeafMark::Hearing)
    );
    assert_eq!(
        (rows[1].mute, rows[1].deaf),
        (MuteMark::Unmuted, DeafMark::ServerDeafened)
    );
    assert_eq!(rows[2].mute, MuteMark::ServerMuted);
}

#[test]
fn muted_never_speaks() {
    let mut ada = person("1001", "Ada");
    ada.self_mute = true;
    ada.speaking = true;
    let presented = Presenter::new().update(input(vec![ada]), 0);
    assert!(!frame(&presented).rows[0].speaking);
}

#[test]
fn live_beats_camera() {
    let mut ada = person("1001", "Ada");
    ada.streaming = true;
    ada.camera_on = true;
    ada.self_mute = true;
    let mut grace = person("1002", "Grace");
    grace.camera_on = true;
    let presented = Presenter::new().update(input(vec![ada, grace]), 0);
    let rows = &frame(&presented).rows;
    assert!(rows[0].live && !rows[0].camera, "LIVE, else the camera");
    assert_eq!(rows[0].mute, MuteMark::Muted, "two marks at most");
    assert!(!rows[1].live && rows[1].camera);
}

#[test]
fn media_marks_off_hides_both() {
    let mut ada = person("1001", "Ada");
    ada.streaming = true;
    let mut grace = person("1002", "Grace");
    grace.camera_on = true;
    grace.self_mute = true;
    let settings = OverlaySettings {
        media_marks: false,
        ..enabled()
    };
    let presented = Presenter::new().update(input_with(vec![ada, grace], settings), 0);
    let rows = &frame(&presented).rows;
    assert!(rows.iter().all(|row| !row.live && !row.camera));
    assert_eq!(rows[1].mute, MuteMark::Muted, "voice marks stay");
}

#[test]
fn show_self_off_removes_the_own_row() {
    let settings = OverlaySettings {
        show_self: false,
        ..enabled()
    };
    let presented = Presenter::new().update(
        input_with(vec![me(), person("1001", "Ada")], settings.clone()),
        0,
    );
    assert_eq!(names(&presented), ["Ada"]);
    // Alone in the call: nothing to show.
    let presented = Presenter::new().update(input_with(vec![me()], settings), 0);
    assert_eq!(presented.frame, None);
}

#[test]
fn ten_users_fit() {
    let presented = Presenter::new().update(input(crowd(10)), 0);
    let frame = frame(&presented);
    assert_eq!(frame.rows.len(), 10);
    assert_eq!(frame.more, 0);
}

#[test]
fn eleventh_user_becomes_plus_one() {
    let presented = Presenter::new().update(input(crowd(11)), 0);
    let frame = frame(&presented);
    assert_eq!(frame.rows.len(), 10);
    assert_eq!(frame.more, 1);
    assert_eq!(frame.more_text().as_deref(), Some("+1 more"));
    assert_eq!(frame.rows[9].name, "User 10");
    let presented = Presenter::new().update(input(crowd(13)), 0);
    assert_eq!(frame_more(&presented), 3);
    assert_eq!(
        Presenter::new()
            .update(input(crowd(3)), 0)
            .frame
            .expect("a frame")
            .more_text(),
        None
    );
}

fn frame_more(presented: &Presented) -> u16 {
    frame(presented).more
}

#[test]
fn hidden_speaker_takes_the_last_quiet_row() {
    let quiet = crowd(13);
    let mut presenter = seen(quiet.clone());
    // User 12 speaks: the last visible quiet row (User 10's) is theirs.
    let mut talking = quiet.clone();
    talking[11].speaking = true;
    let presented = presenter.update(input(talking.clone()), 100);
    let rows = &frame(&presented).rows;
    assert_eq!(rows.len(), 10);
    assert_eq!(rows[9].name, "User 12");
    assert!(rows[9].speaking);
    assert_eq!(frame_more(&presented), 3, "the count stays");
    assert_eq!(rows[8].name, "User 09", "the other rows do not move");

    // User 10 speaks too, while User 12 does: User 09's row is the last quiet one.
    talking[9].speaking = true;
    let presented = presenter.update(input(talking), 200);
    let shown = names(&presented);
    assert_eq!(&shown[8..], ["User 12", "User 10"]);

    // Both stop: User 12 keeps the row for the linger, then the order is restored.
    let presented = presenter.update(input(quiet.clone()), 300);
    assert_eq!(names(&presented)[8..], ["User 12", "User 10"]);
    assert_eq!(presented.next_deadline_ms, Some(300 + LINGER_MS));
    let presented = presenter.update(input(quiet), 300 + LINGER_MS);
    assert_eq!(names(&presented)[8..], ["User 09", "User 10"]);
    assert_eq!(presented.next_deadline_ms, None);
}

#[test]
fn speaking_only_lingers_1500ms_then_empties() {
    let settings = OverlaySettings {
        list: OverlayList::SpeakingOnly,
        ..enabled()
    };
    let people = vec![me(), person("1001", "Ada"), person("1002", "Grace")];
    let mut presenter = Presenter::new();
    let presented = presenter.update(input_with(people.clone(), settings.clone()), 0);
    assert_eq!(presented.frame, None, "nobody speaks");
    assert_eq!(presented.next_deadline_ms, None);

    let mut talking = people.clone();
    talking[1].speaking = true;
    let presented = presenter.update(input_with(talking, settings.clone()), 100);
    assert_eq!(names(&presented), ["Ada"]);
    assert!(frame(&presented).rows[0].speaking);

    // A pause: the row stays, unlit, for 1500 ms.
    let presented = presenter.update(input_with(people.clone(), settings.clone()), 400);
    assert_eq!(names(&presented), ["Ada"]);
    assert!(!frame(&presented).rows[0].speaking);
    assert_eq!(presented.next_deadline_ms, Some(400 + LINGER_MS));
    let presented = presenter.update(input_with(people.clone(), settings.clone()), 1899);
    assert_eq!(names(&presented), ["Ada"]);
    let presented = presenter.update(input_with(people, settings), 1900);
    assert_eq!(presented.frame, None);
    assert_eq!(presented.next_deadline_ms, None);
}

#[test]
fn empty_frame_is_none() {
    let mut presenter = Presenter::new();
    let presented = presenter.update(input(Vec::new()), 0);
    assert_eq!(presented, Presented::default());
    // No channel at all.
    let mut nothing = input(Vec::new());
    nothing.status = None;
    assert_eq!(presenter.update(nothing, 10).frame, None);
}

#[test]
fn hidden_verdict_gives_no_frame() {
    let mut hidden = input(vec![me(), person("1001", "Ada")]);
    hidden.verdict = Verdict::Hidden(HiddenBecause::Focused);
    assert_eq!(Presenter::new().update(hidden, 0).frame, None);
}

#[test]
fn first_snapshot_makes_no_notes() {
    let mut presenter = Presenter::new();
    let presented = presenter.update(input(vec![me(), person("1001", "Ada")]), 0);
    assert!(notes(&presented).is_empty());
    // Moving to another channel is a first snapshot too.
    let presented = presenter.update(
        PresenterInput {
            status: Some(status_in(
                "801",
                VoiceStatusConnectionState::Connected,
                vec![me(), person("1002", "Grace")],
            )),
            ..input(Vec::new())
        },
        10,
    );
    assert!(notes(&presented).is_empty());
}

#[test]
fn join_and_leave_make_notes() {
    let mut presenter = seen(vec![me(), person("1001", "Ada")]);
    let presented = presenter.update(input(vec![me(), person("1002", "Grace")]), 50);
    assert_eq!(notes(&presented), ["Grace joined", "Ada left"]);
    let frame = frame(&presented);
    assert_eq!(frame.notes[0].kind, NoteKind::Joined);
    assert_eq!(frame.notes[1].kind, NoteKind::Left);
    assert_eq!(frame.notes[1].user_id, "1001");
    assert_eq!(presented.next_deadline_ms, Some(50 + NOTE_MS));
    // Switched off: no note.
    let settings = OverlaySettings {
        join_leave_notes: false,
        ..enabled()
    };
    let mut presenter = seen(vec![me()]);
    let presented = presenter.update(input_with(vec![me(), person("1001", "Ada")], settings), 5);
    assert!(notes(&presented).is_empty());
    assert_eq!(presented.next_deadline_ms, None);
}

#[test]
fn note_expires_after_4s() {
    let mut presenter = seen(vec![me()]);
    let people = vec![me(), person("1001", "Ada")];
    let presented = presenter.update(input(people.clone()), 1000);
    assert_eq!(notes(&presented), ["Ada joined"]);
    let presented = presenter.update(input(people.clone()), 1000 + NOTE_MS - 1);
    assert_eq!(notes(&presented), ["Ada joined"]);
    let presented = presenter.update(input(people), 1000 + NOTE_MS);
    assert!(notes(&presented).is_empty());
    assert_eq!(presented.next_deadline_ms, None);
}

#[test]
fn at_most_three_notes() {
    let mut presenter = seen(vec![me()]);
    let mut people = vec![me()];
    for (at, (id, name)) in [
        ("1001", "Ada"),
        ("1002", "Grace"),
        ("1003", "Alan"),
        ("1004", "Edsger"),
    ]
    .into_iter()
    .enumerate()
    {
        people.push(person(id, name));
        presenter.update(input(people.clone()), 100 * (at as u64 + 1));
    }
    let presented = presenter.update(input(people), 450);
    assert_eq!(
        notes(&presented),
        ["Grace joined", "Alan joined", "Edsger joined"],
        "the oldest gives way"
    );
}

#[test]
fn six_changes_at_once_make_no_notes() {
    let mut presenter = seen(vec![me()]);
    let mut people = vec![me()];
    people.extend(crowd(6));
    let presented = presenter.update(input(people.clone()), 100);
    assert!(notes(&presented).is_empty(), "a reconnect, not six joins");
    // Five is still notes (at most three shown).
    let mut presenter = seen(vec![me()]);
    let mut five = vec![me()];
    five.extend(crowd(5));
    assert_eq!(notes(&presenter.update(input(five), 100)).len(), MAX_NOTES);
}

#[test]
fn no_note_for_self() {
    let mut presenter = seen(vec![person("1001", "Ada")]);
    let presented = presenter.update(input(vec![me(), person("1001", "Ada")]), 100);
    assert!(notes(&presented).is_empty());
    let presented = presenter.update(input(vec![person("1001", "Ada")]), 200);
    assert!(notes(&presented).is_empty());
}

#[test]
fn a_note_alone_maps_in_speaking_only_mode() {
    let settings = OverlaySettings {
        list: OverlayList::SpeakingOnly,
        ..enabled()
    };
    let mut presenter = Presenter::new();
    presenter.update(input_with(vec![me()], settings.clone()), 0);
    let presented = presenter.update(input_with(vec![me(), person("1001", "Ada")], settings), 10);
    assert!(names(&presented).is_empty());
    assert_eq!(notes(&presented), ["Ada joined"]);
}

#[test]
fn banner_while_reconnecting() {
    let mut presenter = seen(vec![me(), person("1001", "Ada")]);
    let reconnecting = PresenterInput {
        status: Some(status_in(
            "800",
            VoiceStatusConnectionState::Reconnecting,
            vec![me(), person("1001", "Ada")],
        )),
        ..input(Vec::new())
    };
    let presented = presenter.update(reconnecting, 100);
    let frame = frame(&presented);
    assert_eq!(frame.banner, Some(Banner::Reconnecting));
    assert_eq!(Banner::Reconnecting.text(), "Reconnecting…");
    assert_eq!(names(&presented), ["Me", "Ada"], "over the last known rows");
    let presented = presenter.update(input(vec![me(), person("1001", "Ada")]), 200);
    assert_eq!(self::frame(&presented).banner, None);
}

#[test]
fn preview_shows_samples_for_10s_even_outside_a_call() {
    let mut presenter = Presenter::new();
    let outside = PresenterInput {
        status: None,
        settings: enabled(),
        verdict: Verdict::Hidden(HiddenBecause::NotInCall),
        opaque: false,
    };
    assert_eq!(presenter.update(outside.clone(), 0).frame, None);
    presenter.preview(1000);
    let presented = presenter.update(outside.clone(), 1000);
    let frame = frame(&presented);
    assert_eq!(frame.rows.len(), 5);
    assert_eq!(frame.rows.iter().filter(|row| row.speaking).count(), 1);
    assert_eq!(
        frame
            .rows
            .iter()
            .filter(|row| row.mute == MuteMark::Muted)
            .count(),
        1
    );
    assert_eq!(frame.rows.iter().filter(|row| row.live).count(), 1);
    assert_eq!(presented.next_deadline_ms, Some(1000 + PREVIEW_MS));
    // In the chosen corner, also when the overlay is off.
    let corner = PresenterInput {
        settings: OverlaySettings {
            corner: OverlayCorner::BottomRight,
            ..OverlaySettings::default()
        },
        verdict: Verdict::Hidden(HiddenBecause::Disabled),
        ..outside.clone()
    };
    let presented = presenter.update(corner, 5000);
    assert_eq!(self::frame(&presented).corner, OverlayCorner::BottomRight);
    // Ten seconds later it ends.
    let presented = presenter.update(outside.clone(), 1000 + PREVIEW_MS);
    assert_eq!(presented, Presented::default());
    // Not without a back end.
    presenter.preview(20_000);
    let none = PresenterInput {
        verdict: Verdict::Hidden(HiddenBecause::NoBackend),
        ..outside
    };
    assert_eq!(presenter.update(none, 20_000).frame, None);
}

#[test]
fn identical_input_gives_equal_frame_and_no_deadline() {
    let mut ada = person("1001", "Ada");
    ada.self_mute = true;
    let people = vec![me(), ada, person("1002", "Grace")];
    let mut presenter = Presenter::new();
    let first = presenter.update(input(people.clone()), 0);
    let second = presenter.update(input(people), 5000);
    assert_eq!(first, second);
    assert!(first.frame.is_some());
    assert_eq!(second.next_deadline_ms, None);
}

#[test]
fn opaque_and_layout_change_the_frame() {
    let people = vec![me()];
    let mut presenter = Presenter::new();
    let plain = presenter.update(input(people.clone()), 0);
    let mut opaque = input(people.clone());
    opaque.opaque = true;
    let opaque = presenter.update(opaque, 1);
    assert_ne!(plain, opaque);
    assert!(frame(&opaque).opaque);
    let settings = OverlaySettings {
        size: OverlaySize::Large,
        opacity: 30,
        ..enabled()
    };
    let presented = presenter.update(input_with(people, settings), 2);
    assert_eq!(frame(&presented).size, OverlaySize::Large);
    assert_eq!(frame(&presented).opacity, 30);
}

/// One step of an arbitrary run: who of 14 users is there, who speaks, marks, the state.
#[derive(Clone, Debug)]
struct Step {
    advance: u64,
    present: u16,
    speaking: u16,
    muted: u16,
    channel: u8,
    state: u8,
    shown: bool,
    speaking_only: bool,
    show_self: bool,
    preview: bool,
}

fn step() -> impl Strategy<Value = Step> {
    (
        0u64..3000,
        any::<u16>(),
        any::<u16>(),
        any::<u16>(),
        0u8..3,
        0u8..4,
        any::<bool>(),
        any::<bool>(),
        any::<bool>(),
        prop::bool::weighted(0.05),
    )
        .prop_map(
            |(
                advance,
                present,
                speaking,
                muted,
                channel,
                state,
                shown,
                speaking_only,
                show_self,
                preview,
            )| {
                Step {
                    advance,
                    present,
                    speaking,
                    muted,
                    channel,
                    state,
                    shown,
                    speaking_only,
                    show_self,
                    preview,
                }
            },
        )
}

fn step_input(step: &Step) -> PresenterInput {
    let mut people: Vec<VoiceStatusParticipant> = (0..14u16)
        .filter(|bit| step.present & (1 << bit) != 0)
        .map(|bit| {
            let mut someone = person(&(1000 + u32::from(bit)).to_string(), &format!("U{bit:02}"));
            someone.speaking = step.speaking & (1 << bit) != 0;
            someone.self_mute = step.muted & (1 << bit) != 0;
            someone.streaming = bit % 5 == 0;
            someone
        })
        .collect();
    people.sort_by(|a, b| b.is_self.cmp(&a.is_self).then(a.user_id.cmp(&b.user_id)));
    let state = [
        VoiceStatusConnectionState::Disconnected,
        VoiceStatusConnectionState::Connecting,
        VoiceStatusConnectionState::Connected,
        VoiceStatusConnectionState::Reconnecting,
    ][usize::from(step.state)];
    let status = (step.channel > 0).then(|| status_in(&step.channel.to_string(), state, people));
    PresenterInput {
        status,
        settings: OverlaySettings {
            list: if step.speaking_only {
                OverlayList::SpeakingOnly
            } else {
                OverlayList::Everyone
            },
            show_self: step.show_self,
            ..enabled()
        },
        verdict: if step.shown {
            Verdict::Shown
        } else {
            Verdict::Hidden(HiddenBecause::Toggled)
        },
        opaque: false,
    }
}

/// Plays `steps`, checking the bounds after each; returns the presenter, the time and the
/// last input.
fn play(steps: &[Step]) -> (Presenter, u64, PresenterInput) {
    let mut presenter = Presenter::new();
    let mut now = 0;
    let mut last = step_input(&steps[0]);
    for step in steps {
        now += step.advance;
        if step.preview {
            presenter.preview(now);
        }
        last = step_input(step);
        let presented = presenter.update(last.clone(), now);
        if let Some(frame) = &presented.frame {
            assert!(frame.rows.len() <= MAX_ROWS);
            assert!(frame.notes.len() <= MAX_NOTES);
            assert!(!(frame.rows.is_empty() && frame.notes.is_empty() && frame.banner.is_none()));
        }
        if let Some(deadline) = presented.next_deadline_ms {
            assert!(deadline > now, "a deadline is in the future");
        }
    }
    (presenter, now, last)
}

proptest! {
    #[test]
    fn any_sequence_never_panics_and_stays_bounded(steps in prop::collection::vec(step(), 1..40)) {
        play(&steps);
    }

    #[test]
    fn deadlines_end_when_input_stops(steps in prop::collection::vec(step(), 1..40)) {
        let (mut presenter, mut now, last) = play(&steps);
        let mut presented = presenter.update(last.clone(), now);
        let mut wakes = 0;
        while let Some(deadline) = presented.next_deadline_ms {
            wakes += 1;
            prop_assert!(wakes <= 40, "deadlines keep coming");
            now = deadline;
            presented = presenter.update(last.clone(), now);
        }
        // And once they end, the same input stays put.
        let again = presenter.update(last, now + 60_000);
        prop_assert_eq!(again, presented);
    }
}
