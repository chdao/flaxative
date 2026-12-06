//! The machine-wide speaker (read aloud plan Task 12, spec §4.1, §7.2, §7.6; Charles's Q2 and
//! his 2026-12-04 pre-render rule), driven with requests, actions and events: what it asks
//! the speech runtime to do.

use std::time::Duration;

use flaxative_core::client::AccountKey;
use flaxative_core::machine::MachineRequest;
use flaxative_core::read_aloud::chunk::FIRST_CHUNK;
use flaxative_core::read_aloud::machine::{
    Context, Item, Kind, MAX_WAITING, MODEL_WAIT, NaturalFailure, NaturalState, ReadAloud,
    ReadAloudRequest, Source, SpeechCommand, SpeechEngine, SpeechEvent,
};
use flaxative_core::read_aloud::voices::NarratorVoice;
use flaxative_core::settings::local::ReadAloudLocal;
use fluxer_proto::{Snowflake, Timestamp};

const A: AccountKey = AccountKey::FIRST;
const T0: i64 = 1_800_000_000_000;

fn b() -> AccountKey {
    AccountKey::from_stored(2).unwrap()
}

fn cx_at(millis: i64, settings: ReadAloudLocal) -> Context {
    Context {
        settings,
        now: Timestamp::from_unix_millis(millis).unwrap(),
    }
}

fn cx() -> Context {
    cx_at(T0, ReadAloudLocal::default())
}

fn system_cx() -> Context {
    cx_at(
        T0,
        ReadAloudLocal {
            natural_voice: false,
            ..ReadAloudLocal::default()
        },
    )
}

fn item(account: AccountKey, message: u64, kind: Kind, locale: &str) -> Item {
    Item {
        source: Source::Message {
            account,
            channel: Snowflake(7),
            message: Snowflake(message),
        },
        kind,
        text: format!("message number {message} says something"),
        locale: locale.to_owned(),
        rate: 1.0,
    }
}

fn tts(message: u64) -> Item {
    item(A, message, Kind::Tts, "en-US")
}

fn narration(message: u64) -> Item {
    item(
        A,
        message,
        Kind::Narration {
            current_channel_only: false,
        },
        "en-US",
    )
}

fn manual(message: u64) -> Item {
    Item {
        source: Source::Manual {
            account: A,
            message: Snowflake(message),
        },
        kind: Kind::Manual,
        ..tts(message)
    }
}

/// The ids of `Speak` commands.
fn spoken(commands: &[SpeechCommand]) -> Vec<u64> {
    commands
        .iter()
        .filter_map(|c| match c {
            SpeechCommand::Speak { id, .. } => Some(*id),
            _ => None,
        })
        .collect()
}

fn stopped(commands: &[SpeechCommand]) -> Vec<u64> {
    commands
        .iter()
        .filter_map(|c| match c {
            SpeechCommand::Stop { id } => Some(*id),
            _ => None,
        })
        .collect()
}

fn heard(speaker: &mut ReadAloud, item: Item, cx: &Context) -> Vec<SpeechCommand> {
    speaker.apply_request(ReadAloudRequest::Heard(item), cx)
}

/// A speaker with the natural voice ready.
fn ready() -> ReadAloud {
    let mut speaker = ReadAloud::default();
    speaker.on_event(SpeechEvent::NaturalReady, &cx());
    assert_eq!(*speaker.natural(), NaturalState::Ready);
    speaker
}

fn finish(speaker: &mut ReadAloud, id: u64) -> Vec<SpeechCommand> {
    speaker.on_event(SpeechEvent::Finished { id }, &cx())
}

// --- Queue (Q2) -------------------------------------------------------------------------

#[test]
fn two_tts_play_in_full_in_order() {
    let mut s = ready();
    let first = heard(&mut s, tts(1), &cx());
    assert_eq!(spoken(&first), vec![1]);
    let second = heard(&mut s, tts(2), &cx());
    assert!(
        spoken(&second).is_empty() && stopped(&second).is_empty(),
        "{second:?}"
    );
    assert_eq!(spoken(&finish(&mut s, 1)), vec![2]);
    assert!(finish(&mut s, 2).is_empty() || !s.is_busy());
    assert!(!s.is_busy());
}

#[test]
fn eleventh_drops_oldest_waiting() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    for message in 2..=12 {
        heard(&mut s, tts(message), &cx());
    }
    assert_eq!(s.waiting(), MAX_WAITING);
    // Message 2 (the oldest waiting) was dropped: next to play is 3, with item id 3.
    let next = finish(&mut s, 1);
    assert_eq!(spoken(&next), vec![3]);
}

#[test]
fn stop_speaking_clears_queue_and_slot() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    heard(&mut s, tts(2), &cx());
    heard(&mut s, narration(3), &cx());
    let out = s.stop_all(&cx());
    assert_eq!(stopped(&out), vec![1]);
    assert!(!s.is_busy());
}

#[test]
fn tts_cuts_off_narration_and_narration_waits_behind_tts() {
    let mut s = ready();
    heard(&mut s, narration(1), &cx());
    let out = heard(&mut s, tts(2), &cx());
    assert_eq!(stopped(&out), vec![1]);
    assert_eq!(spoken(&out), vec![2]);
    let out = heard(&mut s, narration(3), &cx());
    assert!(spoken(&out).is_empty() && stopped(&out).is_empty());
    // A newer narration replaces the waiting one.
    heard(&mut s, narration(4), &cx());
    assert_eq!(spoken(&finish(&mut s, 2)), vec![4]);
}

#[test]
fn narration_interrupts_narration() {
    let mut s = ready();
    heard(&mut s, narration(1), &cx());
    let out = heard(&mut s, narration(2), &cx());
    assert_eq!((stopped(&out), spoken(&out)), (vec![1], vec![2]));
}

#[test]
fn sample_interrupts_and_queue_resumes() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    heard(&mut s, tts(2), &cx());
    let sample = Item {
        source: Source::Sample { account: A },
        ..manual(0)
    };
    let out = s.enqueue(sample, &cx());
    assert_eq!(stopped(&out), vec![1], "the playing /tts is dropped");
    assert!(s.sample_playing());
    let out = s.stop_sample(&cx());
    assert_eq!(spoken(&out), vec![2], "the waiting one plays next");
}

#[test]
fn leaving_panel_stops_sample_only() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    assert!(s.stop_sample(&cx()).is_empty(), "no sample: nothing stops");
    assert!(s.is_busy());
}

// --- Stops ------------------------------------------------------------------------------

#[test]
fn delete_waiting_removes_it_and_delete_playing_stops() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    heard(&mut s, tts(2), &cx());
    heard(&mut s, tts(3), &cx());
    let out = s.apply_request(
        ReadAloudRequest::Deleted {
            account: A,
            messages: vec![Snowflake(2)],
        },
        &cx(),
    );
    assert!(stopped(&out).is_empty());
    let out = s.apply_request(
        ReadAloudRequest::Deleted {
            account: A,
            messages: vec![Snowflake(1)],
        },
        &cx(),
    );
    assert_eq!((stopped(&out), spoken(&out)), (vec![1], vec![3]));
    // Another account's delete of the same id touches nothing.
    let out = s.apply_request(
        ReadAloudRequest::Deleted {
            account: b(),
            messages: vec![Snowflake(3)],
        },
        &cx(),
    );
    assert!(stopped(&out).is_empty());
}

#[test]
fn bulk_delete_including_playing() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    heard(&mut s, tts(2), &cx());
    let out = s.apply_request(
        ReadAloudRequest::Deleted {
            account: A,
            messages: vec![Snowflake(1), Snowflake(2)],
        },
        &cx(),
    );
    assert_eq!(stopped(&out), vec![1]);
    assert!(!s.is_busy());
}

#[test]
fn channel_switch_stops_only_current_channel_narration() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    let out = s.apply_request(
        ReadAloudRequest::ChannelSelected {
            account: A,
            channel: Some(Snowflake(99)),
        },
        &cx(),
    );
    assert!(stopped(&out).is_empty(), "a /tts survives the switch");
    let mut s = ready();
    heard(
        &mut s,
        item(
            A,
            5,
            Kind::Narration {
                current_channel_only: true,
            },
            "en-US",
        ),
        &cx(),
    );
    let out = s.apply_request(
        ReadAloudRequest::ChannelSelected {
            account: A,
            channel: Some(Snowflake(99)),
        },
        &cx(),
    );
    assert_eq!(stopped(&out), vec![1]);
}

#[test]
fn deafen_clears_automatic_keeps_manual() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    heard(&mut s, tts(2), &cx());
    let out = s.deafened(&cx());
    assert_eq!(stopped(&out), vec![1]);
    assert!(!s.is_busy());
    s.enqueue(manual(9), &cx());
    heard(&mut s, tts(3), &cx());
    let out = s.deafened(&cx());
    assert!(stopped(&out).is_empty(), "manual speech continues");
    assert_eq!(s.waiting(), 0);
}

#[test]
fn rate_or_voice_change_stops_current_queue_continues() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    heard(&mut s, tts(2), &cx());
    let out = s.apply_request(
        ReadAloudRequest::RateChanged {
            account: A,
            rate: 1.0,
        },
        &cx(),
    );
    assert_eq!((stopped(&out), spoken(&out)), (vec![1], vec![2]));
    let new = cx_at(
        T0,
        ReadAloudLocal {
            narrator_voice: Some(NarratorVoice::BmGeorge),
            ..ReadAloudLocal::default()
        },
    );
    heard(&mut s, tts(3), &cx());
    let out = s.settings_changed(&ReadAloudLocal::default(), &new, "en-US");
    assert_eq!(stopped(&out), vec![2]);
    assert_eq!(spoken(&out), vec![3]);
    assert!(out.contains(&SpeechCommand::PrepareNatural {
        voice: NarratorVoice::BmGeorge
    }));
}

#[test]
fn recent_or_waiting_id_not_queued() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    heard(&mut s, tts(2), &cx());
    heard(&mut s, tts(2), &cx());
    assert_eq!(s.waiting(), 1, "a waiting id is not queued again");
    finish(&mut s, 1);
    let again = heard(&mut s, tts(1), &cx());
    assert!(
        again.is_empty() && s.waiting() == 0,
        "spoken lately: ignored"
    );
}

// --- Engine (spec §7.6) -----------------------------------------------------------------

fn engine_of(commands: &[SpeechCommand]) -> Option<(SpeechEngine, Vec<String>)> {
    commands.iter().find_map(|c| match c {
        SpeechCommand::Speak { engine, chunks, .. } => Some((engine.clone(), chunks.clone())),
        _ => None,
    })
}

#[test]
fn english_ready_speaks_natural_140() {
    let mut s = ready();
    let mut long = tts(1);
    long.text = "word ".repeat(80);
    let out = heard(&mut s, long, &cx());
    let (engine, chunks) = engine_of(&out).unwrap();
    assert_eq!(engine, SpeechEngine::Natural(NarratorVoice::AfHeart));
    assert!(chunks[0].chars().count() <= FIRST_CHUNK);
    assert!(chunks[1..].iter().all(|c| c.chars().count() <= 140));
    assert!(chunks[1..].iter().any(|c| c.chars().count() > 100));
}

#[test]
fn not_ready_waits_then_system() {
    let mut s = ReadAloud::default();
    let mut long = tts(1);
    long.text = "word ".repeat(80);
    let out = heard(&mut s, long, &cx());
    assert_eq!(
        out,
        vec![
            SpeechCommand::PrepareNatural {
                voice: NarratorVoice::AfHeart
            },
            SpeechCommand::WaitForNatural {
                id: 1,
                after: MODEL_WAIT
            }
        ]
    );
    assert_eq!(MODEL_WAIT, Duration::from_secs(3));
    let out = s.on_event(SpeechEvent::WaitElapsed { id: 1 }, &cx());
    let (engine, chunks) = engine_of(&out).unwrap();
    assert_eq!(
        engine,
        SpeechEngine::System {
            locale: "en-US".to_owned()
        }
    );
    assert!(
        chunks[1..].iter().any(|c| c.chars().count() > 140),
        "180-character chunks"
    );
}

#[test]
fn ready_within_wait_speaks_natural() {
    let mut s = ReadAloud::default();
    heard(&mut s, tts(1), &cx());
    s.on_event(SpeechEvent::Progress { done: 5, total: 10 }, &cx());
    assert_eq!(*s.natural(), NaturalState::Fetching { done: 5, total: 10 });
    s.on_event(
        SpeechEvent::Progress {
            done: 10,
            total: 10,
        },
        &cx(),
    );
    assert_eq!(*s.natural(), NaturalState::Loading);
    let out = s.on_event(SpeechEvent::NaturalReady, &cx());
    assert!(matches!(
        engine_of(&out),
        Some((SpeechEngine::Natural(_), _))
    ));
    // The wait's end, later, changes nothing.
    assert!(
        s.on_event(SpeechEvent::WaitElapsed { id: 1 }, &cx())
            .is_empty()
    );
}

#[test]
fn first_chunk_failure_falls_back_to_system() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    let out = s.on_event(
        SpeechEvent::Failed {
            id: 1,
            first_chunk: true,
        },
        &cx(),
    );
    assert!(matches!(
        engine_of(&out),
        Some((SpeechEngine::System { .. }, _))
    ));
    assert!(s.is_busy());
}

#[test]
fn later_chunk_failure_ends_item() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    heard(&mut s, tts(2), &cx());
    let out = s.on_event(
        SpeechEvent::Failed {
            id: 1,
            first_chunk: false,
        },
        &cx(),
    );
    assert_eq!(spoken(&out), vec![2]);
}

#[test]
fn failed_load_retries_after_five_minutes() {
    let mut s = ReadAloud::default();
    heard(&mut s, tts(1), &cx());
    s.on_event(SpeechEvent::NaturalFailed(NaturalFailure::Download), &cx());
    finish(&mut s, 1);
    let at = |millis| cx_at(T0 + millis, ReadAloudLocal::default());
    let out = heard(&mut s, tts(2), &at(299_000));
    assert!(
        !out.iter()
            .any(|c| matches!(c, SpeechCommand::PrepareNatural { .. }))
    );
    assert!(matches!(
        engine_of(&out),
        Some((SpeechEngine::System { .. }, _))
    ));
    finish(&mut s, 2);
    let out = heard(&mut s, tts(3), &at(300_000));
    assert!(
        out.iter()
            .any(|c| matches!(c, SpeechCommand::PrepareNatural { .. })),
        "{out:?}"
    );
}

#[test]
fn french_locale_speaks_system_fr() {
    let mut s = ready();
    let out = heard(&mut s, item(A, 1, Kind::Tts, "fr"), &cx());
    assert_eq!(
        engine_of(&out).unwrap().0,
        SpeechEngine::System {
            locale: "fr".to_owned()
        }
    );
}

#[test]
fn en_gb_unknown_voice_uses_emma() {
    let mut s = ready();
    let unknown = cx_at(
        T0,
        ReadAloudLocal {
            narrator_voice: None,
            ..ReadAloudLocal::default()
        },
    );
    let out = heard(&mut s, item(A, 1, Kind::Tts, "en-GB"), &unknown);
    assert_eq!(
        engine_of(&out).unwrap().0,
        SpeechEngine::Natural(NarratorVoice::BfEmma)
    );
}

#[test]
fn natural_off_unloads_and_switching_on_prefetches() {
    let mut s = ready();
    let off = ReadAloudLocal {
        natural_voice: false,
        ..ReadAloudLocal::default()
    };
    let out = s.settings_changed(&ReadAloudLocal::default(), &cx_at(T0, off), "en-US");
    assert_eq!(out, vec![SpeechCommand::UnloadNatural]);
    assert_eq!(*s.natural(), NaturalState::Off);
    let out = s.settings_changed(&off, &cx(), "en-US");
    assert_eq!(
        out,
        vec![SpeechCommand::PrepareNatural {
            voice: NarratorVoice::AfHeart
        }]
    );
    // Nothing at startup: a new speaker asks for nothing.
    assert_eq!(*ReadAloud::default().natural(), NaturalState::Idle);
}

#[test]
fn system_voice_when_natural_off() {
    let mut s = ReadAloud::default();
    let out = heard(&mut s, tts(1), &system_cx());
    assert!(matches!(
        engine_of(&out),
        Some((SpeechEngine::System { .. }, _))
    ));
}

// --- Pre-render (Charles, 2026-12-04) -----------------------------------------------------

fn prerenders(commands: &[SpeechCommand]) -> Vec<u64> {
    commands
        .iter()
        .filter_map(|c| match c {
            SpeechCommand::Prerender { id, .. } => Some(*id),
            _ => None,
        })
        .collect()
}

fn drops(commands: &[SpeechCommand]) -> Vec<u64> {
    commands
        .iter()
        .filter_map(|c| match c {
            SpeechCommand::DropPrerender { id } => Some(*id),
            _ => None,
        })
        .collect()
}

#[test]
fn next_tts_first_chunk_is_prerendered_and_dropped_when_it_leaves() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    let out = heard(&mut s, tts(2), &cx());
    assert_eq!(prerenders(&out), vec![2]);
    let SpeechCommand::Prerender { chunk, .. } = out
        .iter()
        .find(|c| matches!(c, SpeechCommand::Prerender { .. }))
        .unwrap()
    else {
        unreachable!()
    };
    assert!(chunk.chars().count() <= FIRST_CHUNK);
    // A third waits behind: nothing more is rendered (only the next one).
    assert!(prerenders(&heard(&mut s, tts(3), &cx())).is_empty());
    // 2 plays: its pre-render is used, 3 is rendered next.
    let out = finish(&mut s, 1);
    assert_eq!(
        (spoken(&out), drops(&out), prerenders(&out)),
        (vec![2], vec![], vec![3])
    );
    // 3 deleted while waiting: dropped.
    let out = s.apply_request(
        ReadAloudRequest::Deleted {
            account: A,
            messages: vec![Snowflake(3)],
        },
        &cx(),
    );
    assert_eq!(drops(&out), vec![3]);
    // Stop speaking drops what was rendered.
    heard(&mut s, tts(4), &cx());
    let out = s.stop_all(&cx());
    assert_eq!(drops(&out), vec![4]);
}

#[test]
fn prerender_dropped_by_the_cap_and_replaced_for_narration() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    for message in 2..=11 {
        heard(&mut s, tts(message), &cx());
    }
    // 2 was rendered; the 12th drops 2 from the queue, so 3 is rendered instead.
    let out = heard(&mut s, tts(12), &cx());
    assert_eq!((drops(&out), prerenders(&out)), (vec![2], vec![3]));

    // The narration slot is rendered when it is next, and replaced with a newer narration.
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    let out = heard(&mut s, narration(2), &cx());
    assert_eq!(prerenders(&out), vec![2]);
    let out = heard(&mut s, narration(3), &cx());
    assert_eq!((drops(&out), prerenders(&out)), (vec![2], vec![3]));
    // A /tts arriving goes before it: the narration's render is dropped.
    let out = heard(&mut s, tts(4), &cx());
    assert_eq!((drops(&out), prerenders(&out)), (vec![3], vec![4]));
    // Deafen clears the queue: the render goes too.
    let out = s.deafened(&cx());
    assert_eq!(drops(&out), vec![4]);
}

// --- Review Focus ------------------------------------------------------------------------

#[test]
fn every_failure_frees_the_speaker() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    s.on_event(
        SpeechEvent::Failed {
            id: 1,
            first_chunk: false,
        },
        &cx(),
    );
    assert!(!s.is_busy());
    let mut s = ReadAloud::default();
    heard(&mut s, tts(1), &cx());
    let out = s.on_event(SpeechEvent::NaturalFailed(NaturalFailure::Runtime), &cx());
    assert!(matches!(
        engine_of(&out),
        Some((SpeechEngine::System { .. }, _))
    ));
    finish(&mut s, 1);
    assert!(!s.is_busy());
    // An unknown id's end changes nothing.
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    assert!(finish(&mut s, 42).is_empty());
    assert!(s.is_busy());
}

#[test]
fn logout_drops_that_accounts_items() {
    let mut s = ready();
    heard(&mut s, item(b(), 1, Kind::Tts, "en-US"), &cx());
    heard(&mut s, tts(2), &cx());
    heard(&mut s, item(b(), 3, Kind::Tts, "en-US"), &cx());
    let out = s.apply_request(ReadAloudRequest::LoggedOut(b()), &cx());
    assert_eq!((stopped(&out), spoken(&out)), (vec![1], vec![2]));
    assert_eq!(s.waiting(), 0);
}

#[test]
fn flood_stays_bounded() {
    let mut s = ready();
    let mut speaks = 0;
    for message in 1..=200 {
        speaks += spoken(&heard(&mut s, tts(message), &cx())).len();
        speaks += spoken(&heard(&mut s, narration(1000 + message), &cx())).len();
        assert!(s.waiting() <= MAX_WAITING);
    }
    assert_eq!(speaks, 1, "one item plays; nothing else is started");
    assert_eq!(s.waiting(), MAX_WAITING);
}

#[test]
fn item_and_command_debug_carry_no_text() {
    let mut secret = tts(1);
    secret.text = "secret words".to_owned();
    let debug = format!("{secret:?}");
    assert!(
        !debug.contains("secret") && !debug.contains("words"),
        "{debug}"
    );
    assert_eq!(debug, "Item(tts, 12 chars)");
    let request = MachineRequest::ReadAloud(ReadAloudRequest::Heard(secret.clone()));
    assert!(!format!("{request:?}").contains("secret"));
    let mut s = ReadAloud::default();
    let out = heard(&mut s, secret, &system_cx());
    let debug = format!("{out:?}");
    assert!(
        !debug.contains("secret") && !debug.contains("words"),
        "{debug}"
    );
}

/// Review M3: waiting items take the account's new speed; the first chunk rendered at the old
/// one is dropped and rendered again at the new one.
#[test]
fn waiting_items_follow_a_speed_change() {
    let mut s = ready();
    heard(&mut s, tts(1), &cx());
    let out = heard(&mut s, tts(2), &cx());
    assert_eq!(prerenders(&out), vec![2]);
    // Another account's item keeps its speed.
    heard(&mut s, item(b(), 3, Kind::Tts, "en-US"), &cx());
    let out = s.apply_request(
        ReadAloudRequest::RateChanged {
            account: A,
            rate: 1.5,
        },
        &cx(),
    );
    // Item 1 (playing) stops and 2 starts at the new speed.
    let rate_of = |out: &[SpeechCommand], wanted: u64| {
        out.iter().find_map(|c| match c {
            SpeechCommand::Speak { id, rate, .. } if *id == wanted => Some(*rate),
            _ => None,
        })
    };
    assert_eq!(rate_of(&out, 2), Some(1.5), "{out:?}");
    let out = finish(&mut s, 2);
    assert_eq!(rate_of(&out, 3), Some(1.0), "{out:?}");

    // A change while one waits behind the playing item: its pre-render is replaced.
    let mut s = ready();
    heard(&mut s, item(b(), 1, Kind::Tts, "en-US"), &cx());
    heard(&mut s, tts(2), &cx());
    let out = s.apply_request(
        ReadAloudRequest::RateChanged {
            account: A,
            rate: 0.5,
        },
        &cx(),
    );
    assert_eq!(drops(&out), vec![2], "{out:?}");
    assert!(
        out.iter().any(|c| matches!(
            c,
            SpeechCommand::Prerender { id: 2, rate, .. } if (*rate - 0.5).abs() < f64::EPSILON
        )),
        "{out:?}"
    );
    let out = finish(&mut s, 1);
    assert_eq!(rate_of(&out, 2), Some(0.5), "{out:?}");
}

/// Review M2: another voice's table failing while the natural voice is ready leaves it ready.
#[test]
fn a_table_failure_while_ready_keeps_the_voice() {
    let mut s = ready();
    s.on_event(SpeechEvent::NaturalFailed(NaturalFailure::Download), &cx());
    assert_eq!(*s.natural(), NaturalState::Ready);
    let out = heard(&mut s, tts(1), &cx());
    assert!(
        matches!(
            engine_of(&out),
            Some((SpeechEngine::Natural(NarratorVoice::AfHeart), _))
        ),
        "{out:?}"
    );
}
