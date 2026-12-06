//! The player: opening, frame order, seeking, looping, the end, the audio and monotonic clocks,
//! pause, rate, buffering, the player limit and shutdown. Every clip is generated in memory.

mod support;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use flaxative_media_playback::{MAX_PLAYERS, OpenOptions, PlaybackError, PlayerEvent, ffmpeg_info};
use support::clips::{ClipSpec, faststart, make_clip};
use support::{
    CountingSource, FakeAudio, SlowSource, VALUES_PER_SECOND, manual_time, open_bytes, open_source,
    paused, playing, serial,
};

/// How long a test waits for what it expects. It only bounds a hang, so it is generous for a
/// loaded or parallel CI runner; the waits end as soon as the thing arrives.
const LONG: Duration = Duration::from_secs(30);

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn ffmpeg_is_lgpl() {
    let info = ffmpeg_info();
    assert!(info.license.contains("LGPL"), "{info:?}");
    assert!(!info.license.contains("GPL version 3"), "{info:?}");
    assert!(!info.avcodec.is_empty() && !info.avformat.is_empty() && !info.avutil.is_empty());
}

#[test]
fn opens_a_generated_clip_and_reports_info() {
    let _serial = serial();
    let clip = make_clip(ClipSpec {
        audio_hz: Some(44_100),
        ..ClipSpec::video(64, 48, 30, 30)
    });
    let mut run = open_bytes(clip, paused(), Some(FakeAudio::manual()), None);
    let info = run.opened();
    assert_eq!((info.width, info.height), (64, 48));
    assert!(info.has_video && info.has_audio, "{info:?}");
    assert_eq!(info.video_codec, "mpeg4");
    assert_eq!(info.hardware, None);
    let duration = info.duration.expect("a duration");
    assert!(duration >= ms(950) && duration <= ms(1100), "{duration:?}");
}

#[test]
fn decodes_every_frame_in_order() {
    let _serial = serial();
    let frames = 24;
    let clip = make_clip(ClipSpec::video(64, 48, 30, frames));
    let time = manual_time();
    let mut run = open_bytes(clip, playing(), None, Some(time.clone()));
    run.opened();
    for n in 0..frames {
        assert!(
            run.frames.wait_counter(n, LONG),
            "frame {n} never came: {:?}",
            run.frames.counters()
        );
        time.advance(Duration::from_micros(1_000_000 / 30) + Duration::from_micros(1));
    }
    assert_eq!(run.frames.counters(), (0..frames).collect::<Vec<_>>());
    assert!(
        run.wait(LONG, |e| matches!(e, PlayerEvent::Ended))
            .is_some()
    );
}

#[test]
fn seek_lands_on_the_exact_frame() {
    let _serial = serial();
    let clip = make_clip(ClipSpec {
        gop: 30,
        ..ClipSpec::video(64, 48, 30, 90)
    });
    let mut run = open_bytes(clip, paused(), None, None);
    run.opened();
    // The paused player shows its first frame.
    assert!(run.frames.wait_len(1, LONG), "no first frame");
    run.player.seek(ms(1500));
    assert!(
        run.wait(LONG, |e| *e == PlayerEvent::Position(ms(1500)))
            .is_some(),
        "{:?}",
        run.seen
    );
    assert!(run.frames.wait_len(2, LONG), "no frame after the seek");
    assert_eq!(run.frames.counters()[1], 45);
    // Paused: nothing more comes.
    run.drain_for(ms(200));
    assert_eq!(run.frames.counters(), vec![0, 45]);
}

#[test]
fn paused_open_shows_the_first_frame_only() {
    let _serial = serial();
    let clip = make_clip(ClipSpec::video(64, 48, 30, 30));
    let mut run = open_bytes(clip, paused(), None, None);
    run.opened();
    assert!(
        run.frames.wait_len(1, LONG),
        "a paused player shows no picture until play or seek"
    );
    run.drain_for(ms(300));
    assert_eq!(run.frames.counters(), vec![0]);
    assert!(!run.saw(|e| *e == PlayerEvent::Ended), "{:?}", run.seen);
    // Playing goes on after it, without showing it twice.
    run.player.play();
    assert!(run.wait(LONG, |e| *e == PlayerEvent::Ended).is_some());
    let counters = run.frames.counters();
    assert_eq!(
        counters.iter().filter(|&&c| c == 0).count(),
        1,
        "{counters:?}"
    );
    assert_eq!(*counters.last().unwrap(), 29, "{counters:?}");
}

/// One second of a 440 Hz stereo tone as a 48 kHz 16-bit WAV file: audio only.
fn wav_tone() -> Vec<u8> {
    let samples: Vec<i16> = (0..48_000)
        .flat_map(|i| {
            let v = ((i as f64 * 440.0 * std::f64::consts::TAU / 48_000.0).sin() * 8000.0) as i16;
            [v, v]
        })
        .collect();
    let data_len = (samples.len() * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_len as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&2u16.to_le_bytes()); // channels
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend_from_slice(&(48_000u32 * 4).to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for v in samples {
        wav.extend_from_slice(&v.to_le_bytes());
    }
    wav
}

#[test]
fn audio_only_without_an_output_is_an_error() {
    let _serial = serial();
    let mut run = open_bytes(wav_tone(), playing(), None, None);
    let event = run.wait(LONG, |e| {
        matches!(e, PlayerEvent::Error(_) | PlayerEvent::Ended)
    });
    assert!(
        matches!(
            event,
            Some(PlayerEvent::Error(PlaybackError::Unsupported(_)))
        ),
        "{event:?} after {:?}",
        run.seen
    );
    assert!(
        !run.saw(|e| matches!(e, PlayerEvent::Opened(_))),
        "{:?}",
        run.seen
    );

    // With an output the same file plays.
    let audio = FakeAudio::realtime();
    let mut run = open_bytes(wav_tone(), playing(), Some(audio), None);
    let info = run.opened();
    assert!(info.has_audio && !info.has_video, "{info:?}");
}

#[test]
fn seek_backwards_after_the_end() {
    let _serial = serial();
    let clip = make_clip(ClipSpec::video(64, 48, 30, 15));
    let mut run = open_bytes(clip, playing(), None, None);
    run.opened();
    assert!(run.wait(LONG, |e| *e == PlayerEvent::Ended).is_some());
    let before = run.frames.len();
    run.player.seek(ms(200));
    assert!(
        run.wait(LONG, |e| *e == PlayerEvent::Position(ms(200)))
            .is_some()
    );
    assert!(run.frames.wait_len(before + 1, LONG));
    assert_eq!(run.frames.counters()[before], 6);
    // Ended leaves the player paused, as a browser does; play goes on from the seek.
    run.player.play();
    assert!(run.wait(LONG, |e| *e == PlayerEvent::Ended).is_some());
    assert_eq!(*run.frames.counters().last().unwrap(), 14);
}

#[test]
fn loop_restarts_without_ended() {
    let _serial = serial();
    let clip = make_clip(ClipSpec::video(64, 48, 30, 10));
    let options = OpenOptions {
        looping: true,
        ..playing()
    };
    let mut run = open_bytes(clip, options, None, None);
    run.opened();
    run.drain_for(ms(1500));
    assert!(!run.saw(|e| *e == PlayerEvent::Ended), "{:?}", run.seen);
    let counters = run.frames.counters();
    let restarts = counters.windows(2).filter(|w| w[1] < w[0]).count();
    assert!(restarts >= 2, "{counters:?}");
    assert!(run.saw(|e| *e == PlayerEvent::Position(Duration::ZERO)));
}

#[test]
fn ended_without_loop() {
    let _serial = serial();
    let clip = make_clip(ClipSpec::video(64, 48, 30, 10));
    let mut run = open_bytes(clip, playing(), None, None);
    run.opened();
    assert!(run.wait(LONG, |e| *e == PlayerEvent::Ended).is_some());
    run.drain_for(ms(300));
    assert_eq!(
        run.seen
            .iter()
            .filter(|e| **e == PlayerEvent::Ended)
            .count(),
        1
    );
    assert_eq!(
        *run.frames.counters().last().unwrap(),
        9,
        "{:?} {:?}",
        run.frames.counters(),
        run.seen
    );
}

#[test]
fn audio_is_48k_stereo_i16() {
    let _serial = serial();
    let clip = make_clip(ClipSpec {
        audio_hz: Some(44_100),
        ..ClipSpec::video(64, 48, 30, 30)
    });
    let audio = FakeAudio::realtime();
    let mut run = open_bytes(clip, playing(), Some(audio.clone()), None);
    run.opened();
    assert!(run.wait(LONG, |e| *e == PlayerEvent::Ended).is_some());
    let values = audio.pushed_values();
    assert_eq!(values.len() % 2, 0, "interleaved stereo");
    let seconds = values.len() as f64 / VALUES_PER_SECOND as f64;
    assert!((0.95..=1.08).contains(&seconds), "{seconds} s of audio");
    // The 440 Hz tone at a quarter of full scale, on both channels.
    let peak_left = values
        .iter()
        .step_by(2)
        .map(|v| v.unsigned_abs())
        .max()
        .unwrap();
    let peak_right = values
        .iter()
        .skip(1)
        .step_by(2)
        .map(|v| v.unsigned_abs())
        .max()
        .unwrap();
    for peak in [peak_left, peak_right] {
        assert!((6_000..=10_500).contains(&peak), "peak {peak}");
    }
}

#[test]
fn video_follows_the_audio_clock() {
    let _serial = serial();
    let clip = make_clip(ClipSpec {
        audio_hz: Some(48_000),
        ..ClipSpec::video(64, 48, 30, 60)
    });
    let audio = FakeAudio::manual();
    let mut run = open_bytes(clip, playing(), Some(audio.clone()), None);
    run.opened();
    // The audio has not played: only the first frame is due.
    run.drain_for(ms(300));
    assert_eq!(run.frames.counters(), vec![0]);
    // Half a second played: frames up to 0.5 s + 10 ms, none ahead of the clock.
    audio.set_played(ms(500));
    assert!(
        run.frames.wait_counter(15, LONG),
        "{:?}",
        run.frames.counters()
    );
    run.drain_for(ms(200));
    assert!(
        run.frames.counters().iter().all(|&c| c <= 15),
        "{:?}",
        run.frames.counters()
    );
    // The clock jumps to 1.5 s: frames older than 1.46 s are late and dropped.
    let before = run.frames.len();
    audio.set_played(ms(1500));
    assert!(
        run.frames.wait_counter(45, LONG),
        "{:?}",
        run.frames.counters()
    );
    let after = run.frames.counters()[before..].to_vec();
    assert!(after.iter().all(|&c| (44..=45).contains(&c)), "{after:?}");
}

#[test]
fn pause_stops_frames_and_pauses_audio() {
    let _serial = serial();
    let clip = make_clip(ClipSpec {
        audio_hz: Some(48_000),
        ..ClipSpec::video(64, 48, 30, 60)
    });
    let audio = FakeAudio::manual();
    let mut run = open_bytes(clip, playing(), Some(audio.clone()), None);
    run.opened();
    audio.set_played(ms(300));
    assert!(run.frames.wait_counter(9, LONG));
    run.player.pause();
    run.drain_for(ms(100));
    assert!(audio.paused.load(Ordering::SeqCst));
    let count = run.frames.len();
    audio.set_played(ms(1000));
    run.drain_for(ms(300));
    assert_eq!(run.frames.len(), count, "{:?}", run.frames.counters());
    run.player.play();
    assert!(
        run.frames.wait_counter(30, LONG),
        "{:?}",
        run.frames.counters()
    );
    assert!(!audio.paused.load(Ordering::SeqCst));
}

#[test]
fn no_audio_uses_the_monotonic_clock() {
    let _serial = serial();
    let clip = make_clip(ClipSpec::video(64, 48, 30, 60));
    let time = manual_time();
    let mut run = open_bytes(clip, playing(), None, Some(time.clone()));
    run.opened();
    run.drain_for(ms(300));
    assert_eq!(run.frames.counters(), vec![0], "the clock has not moved");
    time.advance(ms(500));
    assert!(
        run.frames.wait_counter(15, LONG),
        "{:?}",
        run.frames.counters()
    );
    run.drain_for(ms(100));
    assert!(run.frames.counters().iter().all(|&c| c <= 15));
    // The clock stops while paused.
    run.player.pause();
    run.drain_for(ms(100));
    time.advance(ms(1000));
    run.drain_for(ms(200));
    assert!(
        run.frames.counters().iter().all(|&c| c <= 15),
        "{:?}",
        run.frames.counters()
    );
    run.player.play();
    run.drain_for(ms(50));
    time.advance(ms(100));
    assert!(
        run.frames.wait_counter(18, LONG),
        "{:?}",
        run.frames.counters()
    );
    run.drain_for(ms(100));
    assert!(
        run.frames.counters().iter().all(|&c| c <= 18),
        "{:?}",
        run.frames.counters()
    );
}

#[test]
fn rate_two_halves_the_wall_time() {
    let _serial = serial();
    let clip = make_clip(ClipSpec::video(64, 48, 30, 60));
    let time = manual_time();
    let options = OpenOptions {
        rate: 2.0,
        ..playing()
    };
    let mut run = open_bytes(clip, options, None, Some(time.clone()));
    run.opened();
    // The clock starts at the first frame: advancing it before that frame is out would be
    // lost (a slow runner, CI run 279).
    assert!(
        run.frames.wait_counter(0, LONG),
        "{:?}",
        run.frames.counters()
    );
    time.advance(ms(500));
    assert!(
        run.frames.wait_counter(30, LONG),
        "{:?}",
        run.frames.counters()
    );
    run.drain_for(ms(100));
    assert!(
        run.frames.counters().iter().all(|&c| c <= 30),
        "{:?}",
        run.frames.counters()
    );
    // And back to normal speed from where it is.
    run.player.set_rate(1.0);
    run.drain_for(ms(100));
    time.advance(ms(500));
    assert!(
        run.frames.wait_counter(45, LONG),
        "{:?}",
        run.frames.counters()
    );
    run.drain_for(ms(100));
    assert!(
        run.frames.counters().iter().all(|&c| c <= 45),
        "{:?}",
        run.frames.counters()
    );
}

#[test]
fn downscales_above_max_size_keeping_aspect() {
    let _serial = serial();
    let clip = make_clip(ClipSpec::video(64, 48, 30, 5));
    let options = OpenOptions {
        max_size: (32, 32),
        ..paused()
    };
    let mut run = open_bytes(clip, options, None, None);
    run.opened();
    run.player.seek(Duration::ZERO);
    assert!(run.frames.wait_len(1, LONG));
    let frame = &run.frames.all()[0];
    assert_eq!((frame.width, frame.height), (32, 24));
    assert_eq!(frame.format(), flaxative_video::PixelFormat::I420);
    assert_eq!(frame.validate(), Ok(()));
}

#[test]
fn truncated_file_is_an_error_not_a_panic() {
    let _serial = serial();
    let clip = make_clip(ClipSpec::video(64, 48, 30, 30));
    for cut in [clip.len() / 2, 100, 8] {
        let mut run = open_bytes(clip[..cut].to_vec(), playing(), None, None);
        let event = run.wait(LONG, |e| {
            matches!(e, PlayerEvent::Error(_) | PlayerEvent::Ended)
        });
        assert!(
            matches!(event, Some(PlayerEvent::Error(_))),
            "cut at {cut}: {event:?} after {:?}",
            run.seen
        );
    }
    // A faststart file cut short opens (its index is whole), plays what is there, then ends
    // in an error rather than `Ended`: its index names samples past the end of the bytes.
    let fast = faststart(&clip);
    let mut run = open_bytes(fast[..fast.len() * 2 / 3].to_vec(), playing(), None, None);
    let event = run.wait(LONG, |e| {
        matches!(e, PlayerEvent::Error(_) | PlayerEvent::Ended)
    });
    assert!(
        matches!(event, Some(PlayerEvent::Error(PlaybackError::Decode(_)))),
        "{event:?} after {:?}",
        run.seen
    );
    assert!(
        run.saw(|e| matches!(e, PlayerEvent::Opened(_))),
        "{:?}",
        run.seen
    );
    // The whole faststart file still ends normally.
    let mut run = open_bytes(fast, playing(), None, None);
    let event = run.wait(LONG, |e| {
        matches!(e, PlayerEvent::Error(_) | PlayerEvent::Ended)
    });
    assert_eq!(event, Some(PlayerEvent::Ended), "{:?}", run.seen);
}

#[test]
fn garbage_is_an_error() {
    let _serial = serial();
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let garbage: Vec<u8> = (0..20_000)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect();
    for bytes in [garbage, Vec::new(), b"\0\0\0\x18ftypmp42".to_vec()] {
        let mut run = open_bytes(bytes, playing(), None, None);
        let event = run.wait(LONG, |e| {
            matches!(e, PlayerEvent::Error(_) | PlayerEvent::Opened(_))
        });
        assert!(
            matches!(
                event,
                Some(PlayerEvent::Error(
                    PlaybackError::Open(_) | PlaybackError::Unsupported(_)
                ))
            ),
            "{event:?}"
        );
    }
}

#[test]
fn faststart_mp4_opens_reading_only_the_head() {
    let _serial = serial();
    let clip = faststart(&make_clip(ClipSpec::video(320, 240, 30, 900)));
    let len = clip.len() as u64;
    let source = CountingSource::new(clip);
    let mut run = open_source(source.clone(), paused(), None, None);
    let info = run.opened();
    assert!(info.duration.unwrap() >= ms(29_900));
    run.drain_for(ms(200));
    let read = source.max_end.load(Ordering::SeqCst);
    assert!(read < len / 3, "read {read} of {len} bytes");
}

#[test]
fn slow_source_reports_buffering() {
    let _serial = serial();
    let clip = faststart(&make_clip(ClipSpec::video(320, 240, 30, 900)));
    let stall_from = clip.len() as u64 / 3;
    let source = SlowSource::new(clip, stall_from, ms(600));
    let time = manual_time();
    let mut run = open_source(source, playing(), None, Some(time.clone()));
    run.opened();
    // Run the clock forward until the player reads past `stall_from`.
    let start = Instant::now();
    while !run.saw(|e| *e == PlayerEvent::Buffering(true)) && start.elapsed() < LONG {
        time.advance(ms(500));
        run.drain_for(ms(20));
    }
    assert!(
        run.saw(|e| *e == PlayerEvent::Buffering(true)),
        "{:?}",
        run.seen
    );
    assert!(
        run.wait(LONG, |e| *e == PlayerEvent::Buffering(false))
            .is_some(),
        "{:?}",
        run.seen
    );
}

#[test]
fn ninth_player_is_refused() {
    let _serial = serial();
    let clip = make_clip(ClipSpec::video(64, 48, 30, 5));
    let mut runs: Vec<_> = (0..MAX_PLAYERS)
        .map(|_| open_bytes(clip.clone(), paused(), None, None))
        .collect();
    for run in &mut runs {
        run.opened();
    }
    let mut ninth = open_bytes(clip.clone(), paused(), None, None);
    let event = ninth.wait(LONG, |_| true);
    assert_eq!(
        event,
        Some(PlayerEvent::Error(PlaybackError::Unsupported(
            "too many players".into()
        )))
    );
    drop(ninth);
    // Closing one makes room again.
    runs.pop();
    let mut again = open_bytes(clip, paused(), None, None);
    again.opened();
}

#[test]
fn drop_joins_threads_quickly() {
    let _serial = serial();
    let clip = make_clip(ClipSpec {
        audio_hz: Some(48_000),
        ..ClipSpec::video(64, 48, 30, 90)
    });
    let audio = FakeAudio::manual();
    let mut run = open_bytes(clip, playing(), Some(audio.clone()), None);
    run.opened();
    audio.set_played(ms(200));
    assert!(
        run.frames.wait_len(2, LONG),
        "{:?} {:?}",
        run.frames.counters(),
        run.seen
    );
    let start = Instant::now();
    drop(run.player);
    let took = start.elapsed();
    assert!(took < ms(200), "drop took {took:?}");
    // The audio output is no longer referenced by a player thread.
    assert_eq!(Arc::strong_count(&audio), 1);
}

/// A file whose sound ends long before its pictures (#469): once the sound has played, the
/// demuxer does not queue the rest of the video in memory (it stops at its cap, far from the
/// end of the file), and the video does not freeze on the stopped sound: it follows the wall
/// clock from there.
#[test]
fn sound_ending_first_neither_queues_all_video_nor_freezes_it() {
    let _serial = serial();
    let clip = faststart(&make_clip(ClipSpec {
        audio_hz: Some(48_000),
        audio_frames: Some(15),
        ..ClipSpec::video(320, 240, 30, 900)
    }));
    let len = clip.len() as u64;
    let source = CountingSource::new(clip);
    let audio = FakeAudio::manual();
    let time = manual_time();
    let mut run = open_source(
        source.clone(),
        playing(),
        Some(audio.clone()),
        Some(time.clone()),
    );
    run.opened();
    // The half second of sound plays; the video follows it to its last frame.
    audio.set_played(ms(500));
    assert!(
        run.frames.wait_counter(14, LONG),
        "{:?}",
        run.frames.counters()
    );
    run.drain_for(ms(300));
    let read = source.max_end.load(Ordering::SeqCst);
    assert!(read < len / 2, "read {read} of {len} bytes");
    // The wall clock moves the video on, frame by frame, while the file is still far from read.
    for n in 16..60 {
        time.advance(Duration::from_micros(1_000_000 / 30) + Duration::from_micros(1));
        assert!(
            run.frames.wait_counter(n, LONG),
            "frame {n} never came: {:?}",
            run.frames.counters()
        );
    }
    assert!(source.max_end.load(Ordering::SeqCst) < len);
    assert!(!run.saw(|e| *e == PlayerEvent::Ended), "{:?}", run.seen);
}
