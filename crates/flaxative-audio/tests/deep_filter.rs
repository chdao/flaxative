//! DeepFilterNet (#868): it loads from the model compiled into the binary, processes the
//! chain's 48 kHz 10 ms frames (mono and stereo), lowers noise, and when it cannot start the
//! chain says why and RNNoise carries on.

use std::f32::consts::TAU;
use std::time::{Duration, Instant};

use flaxative_audio::denoise::DenoiseProcessor;
use flaxative_audio::{
    CaptureChain, ChainConfig, DeepFilter, DeepFilterError, DenoiseStatus, Denoiser, FRAME_LEN,
    Frame, SAMPLE_RATE,
};

/// Deterministic white noise of RMS `rms`.
fn noise(seed: &mut u64, rms: f32, len: usize) -> Vec<f32> {
    let peak = rms * 3f32.sqrt();
    (0..len)
        .map(|_| {
            *seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let unit = (*seed >> 40) as f32 / (1u64 << 24) as f32;
            (unit * 2.0 - 1.0) * peak
        })
        .collect()
}

fn energy(samples: &[f32]) -> f64 {
    samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum()
}

/// The model compiled into the binary is DeepFilterNet3's ONNX archive as the original
/// ships it (`deepfilternet3/DeepFilterNet3_onnx.tar.gz`, same SHA-256 in its NOTICE.md).
#[test]
fn the_model_is_compiled_in() {
    let model = DeepFilter::model();
    assert_eq!(&model[..2], &[0x1f, 0x8b], "a gzip archive");
    assert_eq!(model.len(), 7_983_136, "DeepFilterNet3_onnx.tar.gz");
}

#[test]
fn deep_filter_starts_and_lowers_white_noise() {
    let mut filter = DeepFilter::new(1).expect("DeepFilterNet starts with the bundled model");
    assert_eq!(filter.channels(), 1);
    let mut seed = 7;
    let (mut before, mut after) = (0.0, 0.0);
    let mut worst = Duration::ZERO;
    for index in 0..300 {
        let input = noise(&mut seed, 0.02, FRAME_LEN);
        let mut frame = input.clone();
        let started = Instant::now();
        filter.process(&mut frame).expect("a frame runs");
        worst = worst.max(started.elapsed());
        assert!(frame.iter().all(|s| s.is_finite()));
        if index >= 100 {
            before += energy(&input);
            after += energy(&frame);
        }
    }
    let reduction_db = 10.0 * (before / after.max(1e-12)).log10();
    eprintln!(
        "DeepFilterNet: loaded in {:?}, slowest frame {worst:?}, white noise down {reduction_db:.1} dB",
        filter.load_time()
    );
    assert!(
        reduction_db > 10.0,
        "white noise should drop by more than 10 dB (the limit is 30), got {reduction_db:.1} dB"
    );
}

#[test]
fn deep_filter_keeps_a_tone_through_noise() {
    // Not silence: a 300 Hz tone (in the voice band) mixed with soft noise comes through.
    let mut filter = DeepFilter::new(1).expect("starts");
    let mut seed = 3;
    let (mut before, mut after) = (0.0, 0.0);
    for index in 0..300 {
        let mut frame: Vec<f32> = noise(&mut seed, 0.002, FRAME_LEN)
            .into_iter()
            .enumerate()
            .map(|(n, s)| {
                let t = (index * FRAME_LEN + n) as f32 / SAMPLE_RATE as f32;
                s + 0.2 * (TAU * 300.0 * t).sin()
            })
            .collect();
        let input = frame.clone();
        filter.process(&mut frame).expect("a frame runs");
        if index >= 100 {
            before += energy(&input);
            after += energy(&frame);
        }
    }
    assert!(
        after > before * 0.05,
        "the tone must not be removed: {after} of {before}"
    );
}

#[test]
fn deep_filter_runs_stereo_frames() {
    let mut filter = DeepFilter::new(2).expect("starts with two channels");
    let mut seed = 11;
    for _ in 0..20 {
        let mut frame = noise(&mut seed, 0.05, FRAME_LEN * 2);
        filter.process(&mut frame).expect("a stereo frame runs");
        assert!(frame.iter().all(|s| s.is_finite()));
    }
    // A buffer of the wrong size is left alone.
    let mut short = vec![0.5; FRAME_LEN];
    filter.process(&mut short).expect("ignored");
    assert_eq!(short, vec![0.5; FRAME_LEN]);
}

#[test]
fn a_broken_model_says_why() {
    static NOT_A_MODEL: &[u8] = b"this is not a gzip archive";
    let error = DeepFilter::with_model(NOT_A_MODEL, 1).expect_err("cannot start");
    assert!(
        matches!(
            error,
            DeepFilterError::Model(_) | DeepFilterError::Crashed(_)
        ),
        "{error:?}"
    );
    assert!(
        error.to_string().starts_with("its model could not be read")
            || error.to_string().starts_with("it crashed while loading"),
        "{error}"
    );
}

/// Polls the chain's status until `done` accepts it (DeepFilterNet loads on its own thread).
fn wait_for(chain: &mut CaptureChain, done: impl Fn(&DenoiseStatus) -> bool) -> DenoiseStatus {
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut last = None;
    while Instant::now() < deadline {
        let mut frame = Frame::mono(vec![100; FRAME_LEN]);
        chain.process(&mut frame);
        if let Some(status) = chain.take_denoise_status() {
            if done(&status) {
                return status;
            }
            last = Some(status);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("no status in time; last {last:?}");
}

#[test]
fn the_chain_runs_rnnoise_until_deep_filter_is_ready() {
    let mut chain = CaptureChain::new(ChainConfig {
        denoise: Denoiser::DeepFilter,
        gate: None,
        input_volume_percent: 100.0,
        stereo: false,
    });
    let first = chain.take_denoise_status().expect("the first status");
    assert!(
        first
            == DenoiseStatus::Starting {
                requested: Denoiser::DeepFilter,
                standing_in: Denoiser::Rnnoise,
            }
            || first == DenoiseStatus::Running(Denoiser::DeepFilter),
        "{first:?}"
    );
    let status = wait_for(&mut chain, |status| {
        matches!(
            status,
            DenoiseStatus::Running(_) | DenoiseStatus::Failed { .. }
        )
    });
    assert_eq!(status, DenoiseStatus::Running(Denoiser::DeepFilter));
    assert_eq!(chain.take_denoise_status(), None, "reported once");
}

#[test]
fn a_deep_filter_that_cannot_start_falls_back_to_rnnoise_and_says_why() {
    let mut processor = DenoiseProcessor::deep_filter_from(1, || {
        Err(DeepFilterError::Network("no Conv operator".to_owned()))
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        let mut frame = vec![0.01; FRAME_LEN];
        processor.process(&mut frame);
        match processor.take_status() {
            Some(DenoiseStatus::Failed { .. }) | None
                if matches!(processor.status(), DenoiseStatus::Failed { .. }) =>
            {
                break processor.status().clone();
            }
            _ => {}
        }
        assert!(Instant::now() < deadline, "no answer from the loader");
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(
        status,
        DenoiseStatus::Failed {
            requested: Denoiser::DeepFilter,
            standing_in: Denoiser::Rnnoise,
            reason: "its neural network could not be set up (no Conv operator)".to_owned(),
        }
    );
    // RNNoise carries on: a frame of noise is processed, not left as it was.
    let mut seed = 5;
    let input = noise(&mut seed, 0.05, FRAME_LEN);
    let mut changed = false;
    for _ in 0..20 {
        let mut frame = input.clone();
        processor.process(&mut frame);
        changed |= frame != input;
    }
    assert!(changed, "RNNoise stands in");
}

/// #910: the warm-up runs every network the first frames of a call run (the encoder, both
/// decoders) more than once, on the thread that then cleans the call, so the first frame of
/// sound does not pay for tract's first runs. The original's silent warm-up ran none.
#[test]
fn the_warm_up_runs_every_network() {
    for channels in [1, 2] {
        let filter = DeepFilter::new(channels).expect("starts");
        let runs = filter.warm_up_runs();
        assert!(
            runs.encoder >= 3 && runs.gains >= 3 && runs.deep_filter >= 3,
            "{channels} channels: {runs:?}"
        );
        assert!(runs.frames <= 200, "{runs:?}");
    }
}

/// #910: the stand-in for a late frame is the input delayed as DeepFilterNet delays it, so
/// the delay it reports must be the one it has: 3 frames (its 2-frame lookahead and the
/// 10 ms overlap of its transform). Measured on white noise, which its 30 dB limit lets
/// through at -30 dB: the output follows the input best at that lag.
#[test]
fn the_reported_delay_is_the_real_one() {
    let mut filter = DeepFilter::new(1).expect("starts");
    assert_eq!(filter.delay_frames(), 3);
    let mut seed = 99;
    let (mut input, mut output) = (Vec::new(), Vec::new());
    for _ in 0..60 {
        let frame = noise(&mut seed, 0.05, FRAME_LEN);
        let mut processed = frame.clone();
        filter.process(&mut processed).expect("runs");
        input.extend(frame);
        output.extend(processed);
    }
    let skip = 10 * FRAME_LEN;
    let correlation = |lag: usize| -> f64 {
        (skip..output.len())
            .map(|n| f64::from(output[n]) * f64::from(input[n - lag]))
            .sum()
    };
    let best = (0..6 * FRAME_LEN)
        .max_by(|&a, &b| correlation(a).total_cmp(&correlation(b)))
        .expect("lags");
    assert!(
        best.abs_diff(filter.delay_frames() * FRAME_LEN) <= 2,
        "the output follows the input {best} samples later"
    );
}
