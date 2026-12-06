//! Decoding: the vendored H.264, VP9 and AV1 fixtures, the colour conversion to BT.601 limited,
//! and the hardware preference.

mod support;

use std::time::Duration;

use flaxative_media_playback::{HwPreference, OpenOptions, PlayerEvent, hardware_decoders};
use flaxative_video::convert::bgra_to_i420;
use flaxative_video::{FrameData, VideoFrame};
use support::clips::{Matrix, make_flat_clip};
use support::{FakeAudio, fixture, open_bytes, paused, playing, serial};

const LONG: Duration = Duration::from_secs(10);

#[test]
fn decodes_h264_vp9_av1_fixtures() {
    let _serial = serial();
    for (name, codec, has_audio) in [
        ("h264_aac_64x64.mp4", "h264", true),
        ("vp9_opus_64x64.webm", "vp9", true),
        ("av1_64x64.webm", "av1", false),
    ] {
        let audio = FakeAudio::realtime();
        let mut run = open_bytes(fixture(name), playing(), Some(audio.clone()), None);
        let info = run.opened();
        assert_eq!(info.video_codec, codec, "{name}");
        assert_eq!((info.width, info.height), (64, 64), "{name}");
        assert_eq!(info.has_audio, has_audio, "{name}");
        assert!(info.has_video, "{name}");
        assert!(
            run.wait(LONG, |e| matches!(
                e,
                PlayerEvent::Ended | PlayerEvent::Error(_)
            )) == Some(PlayerEvent::Ended),
            "{name}: {:?}",
            run.seen
        );
        let frames = run.frames.all();
        assert!(frames.len() >= 5, "{name}: {} frames", frames.len());
        for frame in &frames {
            assert_eq!((frame.width, frame.height), (64, 64), "{name}");
            assert_eq!(frame.validate(), Ok(()), "{name}");
        }
        if has_audio {
            let seconds = audio.pushed_values().len() as f64 / support::VALUES_PER_SECOND as f64;
            assert!(
                (0.9..=1.1).contains(&seconds),
                "{name}: {seconds} s of audio"
            );
        }
    }
}

/// Limited-range Y'CbCr of an sRGB colour under the matrix with luma weights `kr`, `kb`.
fn ycbcr(rgb: [u8; 3], kr: f64, kb: f64) -> [u8; 3] {
    let [r, g, b] = rgb.map(|c| f64::from(c) / 255.0);
    let y = kr * r + (1.0 - kr - kb) * g + kb * b;
    let cb = (b - y) / (2.0 * (1.0 - kb));
    let cr = (r - y) / (2.0 * (1.0 - kr));
    [16.0 + 219.0 * y, 128.0 + 224.0 * cb, 128.0 + 224.0 * cr].map(|v| v.round() as u8)
}

fn centre(frame: &VideoFrame) -> [u8; 3] {
    let FrameData::I420 { y, u, v, strides } = &frame.data else {
        panic!("expected I420, got {:?}", frame.format());
    };
    let (x, row) = (frame.width as usize / 2, frame.height as usize / 2);
    [
        y[row * strides[0] as usize + x],
        u[row / 2 * strides[1] as usize + x / 2],
        v[row / 2 * strides[2] as usize + x / 2],
    ]
}

#[test]
fn bt709_input_comes_out_bt601_limited() {
    let _serial = serial();
    let rgb = [40, 200, 60];
    // What the shader expects for this colour: libyuv's BT.601 limited range.
    let bgra = VideoFrame::bgra(2, 2, 0, [rgb[2], rgb[1], rgb[0], 255].repeat(4));
    let expected = centre(&bgra_to_i420(&bgra).unwrap());
    let bt709 = ycbcr(rgb, 0.2126, 0.0722);
    assert!(
        bt709.iter().zip(expected).any(|(a, b)| a.abs_diff(b) > 8),
        "the colour must tell the matrices apart: {bt709:?} vs {expected:?}"
    );
    for (matrix, yuv) in [
        (Matrix::Bt709, bt709),
        (Matrix::Bt601, ycbcr(rgb, 0.299, 0.114)),
    ] {
        let mut run = open_bytes(make_flat_clip(64, 64, 3, yuv, matrix), paused(), None, None);
        run.opened();
        run.player.seek(Duration::ZERO);
        assert!(run.frames.wait_len(1, LONG));
        let got = centre(&run.frames.all()[0]);
        for (plane, (g, e)) in got.iter().zip(expected).enumerate() {
            assert!(
                g.abs_diff(e) <= 2,
                "{matrix:?} plane {plane}: got {got:?}, want {expected:?}"
            );
        }
    }
}

#[test]
fn hardware_off_uses_software() {
    let _serial = serial();
    let options = OpenOptions {
        hardware: HwPreference::Off,
        ..paused()
    };
    let mut run = open_bytes(fixture("h264_aac_64x64.mp4"), options, None, None);
    assert_eq!(run.opened().hardware, None);
}

/// Whatever the machine has, a player with `Auto` opens, decodes and plays to the end.
///
/// The frames are counted while paused, one per seek (a landing frame is shown whatever the
/// clock says): played in real time, a loaded machine drops frames that come too late, and
/// a hardware decoder takes long to start (VAAPI up to about 1.2 s), so a count of frames
/// played was not a fair test (#1382).
#[test]
fn hardware_probe_never_panics() {
    let _serial = serial();
    let kinds = hardware_decoders();
    let options = OpenOptions {
        hardware: HwPreference::Auto,
        ..paused()
    };
    let mut run = open_bytes(
        fixture("h264_aac_64x64.mp4"),
        options,
        Some(FakeAudio::realtime()),
        None,
    );
    let info = run.opened();
    if let Some(kind) = info.hardware {
        assert!(kinds.contains(&kind), "{kind:?} not in {kinds:?}");
    }
    // The paused player shows its first frame; each seek lands on another.
    assert!(
        run.frames.wait_len(1, LONG),
        "no first frame: {:?}",
        run.seen
    );
    for (index, millis) in [200, 400, 600, 800].into_iter().enumerate() {
        run.player.seek(Duration::from_millis(millis));
        assert!(
            run.frames.wait_len(index + 2, LONG),
            "no frame after the seek to {millis} ms: {:?}",
            run.seen
        );
    }
    for frame in run.frames.all() {
        assert_eq!((frame.width, frame.height), (64, 64));
        assert_eq!(frame.validate(), Ok(()));
    }
    run.player.play();
    assert_eq!(
        run.wait(LONG, |e| matches!(
            e,
            PlayerEvent::Ended | PlayerEvent::Error(_)
        )),
        Some(PlayerEvent::Ended),
        "{:?}",
        run.seen
    );
}
