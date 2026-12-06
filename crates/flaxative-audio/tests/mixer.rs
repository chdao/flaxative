//! Playback mixer tests on synthetic frames (Voice spec §6 "Mixer"): no sound card.

use flaxative_audio::{FRAME_LEN, Frame, Mixer, SourceId};

/// A stereo 10 ms frame with every sample at `value`.
fn constant(value: i16) -> Frame {
    Frame::stereo(vec![value; FRAME_LEN * 2])
}

fn remote(identity: &str) -> SourceId {
    SourceId::Remote(identity.to_owned())
}

/// A mixer that plays a source from its first queued frame, so that every test can reason
/// about exact frames.
fn mixer_without_prefill() -> Mixer {
    let mut mixer = Mixer::new();
    mixer.set_prefill_ms(0);
    mixer
}

fn mix(mixer: &mut Mixer) -> Frame {
    let mut out = Frame::silence(2);
    mixer.mix(&mut out);
    out
}

#[test]
fn mixer_sums_sources_with_gain_and_soft_clips() {
    let mut mixer = mixer_without_prefill();

    // Two quiet sources add up sample by sample, each scaled by its own gain.
    mixer.set_gain(remote("alice"), 0.5);
    mixer.push(remote("alice"), constant(8_000));
    mixer.push(remote("bob"), constant(2_000));
    let out = mix(&mut mixer);
    assert_eq!(out.channels, 2);
    assert_eq!(out.samples.len(), FRAME_LEN * 2);
    assert!(
        out.samples.iter().all(|&s| (s - 6_000).abs() <= 1),
        "8000 x 0.5 + 2000 x 1.0 should be 6000, got {}",
        out.samples[0]
    );

    // A mono source plays on both channels.
    mixer.push(remote("alice"), Frame::mono(vec![8_000; FRAME_LEN]));
    let out = mix(&mut mixer);
    assert_eq!(out.samples.len(), FRAME_LEN * 2);
    assert!(out.samples.iter().all(|&s| (s - 4_000).abs() <= 1));

    // A sum beyond full scale is soft-clipped, not wrapped and not hard-limited: it stays
    // below full scale and above the clipper's knee (0.8).
    mixer.set_gain(remote("alice"), 1.0);
    mixer.push(remote("alice"), constant(20_000));
    mixer.push(remote("bob"), constant(20_000));
    let out = mix(&mut mixer);
    let knee = (0.8 * 32_768.0) as i16;
    assert!(
        out.samples.iter().all(|&s| s > knee && s < i16::MAX),
        "soft clip keeps the sum between the knee and full scale, got {}",
        out.samples[0]
    );

    // A gain above 1 boosts (per-user volume goes up to 4x) and is clipped the same way.
    mixer.set_gain(remote("bob"), 4.0);
    mixer.push(remote("bob"), constant(2_000));
    let out = mix(&mut mixer);
    assert!(out.samples.iter().all(|&s| (s - 8_000).abs() <= 1));

    // Nothing queued: silence, and the sources stay registered until removed.
    let out = mix(&mut mixer);
    assert!(out.samples.iter().all(|&s| s == 0));
    assert!(mixer.has_sources());
    mixer.remove(&remote("alice"));
    mixer.remove(&remote("bob"));
    assert!(!mixer.has_sources());
}

#[test]
fn mixer_drops_backlog_beyond_120ms() {
    let mut mixer = mixer_without_prefill();

    // 200 ms arrive at once (a stalled network path catching up): frame n holds the value n.
    for n in 1..=20 {
        mixer.push(remote("alice"), constant(n * 100));
    }
    assert_eq!(mixer.queued_ms(&remote("alice")), 120);

    // Only the newest 120 ms are played: frames 9 to 20, in order.
    for n in 9..=20 {
        let out = mix(&mut mixer);
        assert!(
            out.samples.iter().all(|&s| s == n * 100),
            "expected frame {n}, got a frame of {}",
            out.samples[0]
        );
    }
    assert!(mix(&mut mixer).samples.iter().all(|&s| s == 0));
}

#[test]
fn mixer_waits_for_the_prefill_and_rebuffers_after_an_underrun() {
    let mut mixer = Mixer::new();
    mixer.set_prefill_ms(20);

    // One frame is not enough to start: playing it now would leave a gap right after it.
    mixer.push(remote("alice"), constant(1_000));
    assert!(mix(&mut mixer).samples.iter().all(|&s| s == 0));
    mixer.push(remote("alice"), constant(1_000));
    assert!(mix(&mut mixer).samples.iter().all(|&s| s == 1_000));
    assert!(mix(&mut mixer).samples.iter().all(|&s| s == 1_000));

    // The queue ran dry: the source buffers again before it resumes.
    assert!(mix(&mut mixer).samples.iter().all(|&s| s == 0));
    mixer.push(remote("alice"), constant(1_000));
    assert!(mix(&mut mixer).samples.iter().all(|&s| s == 0));
}

#[test]
fn mixer_reports_peak_levels_per_source_before_gain() {
    let mut mixer = mixer_without_prefill();
    mixer.set_gain(remote("alice"), 0.0);
    mixer.push(remote("alice"), constant(16_384));
    mixer.push(remote("bob"), constant(1_638));
    mixer.push(SourceId::MicTest, constant(3_277));
    mix(&mut mixer);

    let levels = mixer.take_levels();
    let level = |id: &SourceId| {
        levels
            .iter()
            .find(|(source, _)| source == id)
            .map(|(_, rms)| *rms)
    };
    // The level is the source's own, so a participant turned down to 0 % still lights up.
    assert!((level(&remote("alice")).unwrap() - 0.5).abs() < 1e-3);
    assert!((level(&remote("bob")).unwrap() - 0.05).abs() < 1e-3);
    assert!((level(&SourceId::MicTest).unwrap() - 0.1).abs() < 1e-3);

    // Taking the levels resets them.
    mix(&mut mixer);
    assert!(mixer.take_levels().iter().all(|(_, rms)| *rms == 0.0));
}

#[test]
fn mixer_tolerates_malformed_frames() {
    let mut mixer = mixer_without_prefill();
    mixer.push(
        remote("alice"),
        Frame {
            samples: vec![1; 7],
            channels: 0,
        },
    );
    mixer.push(
        remote("alice"),
        Frame {
            samples: vec![500; 9],
            channels: 4,
        },
    );
    mixer.push(remote("alice"), Frame::stereo(vec![500; 3]));
    mixer.set_gain(remote("alice"), f32::NAN);
    mixer.set_gain(remote("bob"), -3.0);
    mixer.push(remote("bob"), constant(10_000));

    let mut short = Frame::mono(vec![7; 5]);
    mixer.mix(&mut short);
    assert_eq!(short.channels, 2);
    assert_eq!(short.samples.len(), FRAME_LEN * 2);
    // Alice: two whole 4-channel sample frames, then one whole stereo one, at the default
    // gain; Bob is silenced by his negative gain.
    assert_eq!(short.samples[..6], [500; 6]);
    assert!(short.samples[6..].iter().all(|&s| s == 0));
}
