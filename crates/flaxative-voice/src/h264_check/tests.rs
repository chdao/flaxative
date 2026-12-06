//! The stream checks against real H.264 streams made on this project's machines
//! (`tools/h264-fixtures/make.sh`: OpenH264, NVENC and VAAPI encoding the self-test's plan,
//! 6 frames of the pattern at 640x360, 30 fps, IDRs at 0 and 3) and deliberately broken
//! variants of them.

use super::*;

pub(crate) const OPENH264: &[u8] = include_bytes!("../../tests/fixtures/h264/openh264.h264");
pub(crate) const NVENC: &[u8] = include_bytes!("../../tests/fixtures/h264/nvenc.h264");
pub(crate) const VAAPI: &[u8] = include_bytes!("../../tests/fixtures/h264/vaapi.h264");

pub(crate) const FIXTURES: [(&str, &[u8]); 3] =
    [("openh264", OPENH264), ("nvenc", NVENC), ("vaapi", VAAPI)];

/// What the fixtures were made with.
pub(crate) fn fixture_expected() -> Expected {
    Expected {
        width: 640,
        height: 360,
        fps: 30,
        bitrate_bps: 1_000_000,
        frames: 6,
        keyframes: vec![3],
    }
}

/// A fixture's access units, each with its keyframe flag as an encoder would set it.
pub(crate) fn fixture_units(stream: &[u8]) -> Vec<(Vec<u8>, bool)> {
    access_units(stream)
        .into_iter()
        .map(|unit| {
            let idr = nal_units(&unit).iter().any(|nal| nal_type(nal) == NAL_IDR);
            (unit, idr)
        })
        .collect()
}

fn views(units: &[(Vec<u8>, bool)]) -> Vec<Unit<'_>> {
    units
        .iter()
        .map(|(data, keyframe)| Unit {
            data,
            keyframe: *keyframe,
        })
        .collect()
}

fn decode(units: &[(Vec<u8>, bool)]) -> Result<Vec<VideoFrame>, String> {
    let data: Vec<&[u8]> = units.iter().map(|(data, _)| data.as_slice()).collect();
    flaxative_media_playback::h264::decode_annex_b(&data).map_err(|error| error.to_string())
}

/// Rebuilds an access unit from NAL units (header byte first), with 4-byte start codes.
fn unit_of(nals: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for nal in nals {
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(nal);
    }
    out
}

/// `unit` with the NAL units `drop` returns true for left out.
fn without(unit: &[u8], drop: impl Fn(&[u8]) -> bool) -> Vec<u8> {
    let kept: Vec<&[u8]> = nal_units(unit)
        .into_iter()
        .filter(|nal| !drop(nal))
        .collect();
    unit_of(&kept)
}

/// `unit` with each NAL unit replaced by `map`'s answer.
fn mapped(unit: &[u8], mut map: impl FnMut(&[u8]) -> Vec<u8>) -> Vec<u8> {
    let nals: Vec<Vec<u8>> = nal_units(unit).into_iter().map(&mut map).collect();
    let refs: Vec<&[u8]> = nals.iter().map(Vec::as_slice).collect();
    unit_of(&refs)
}

/// Writes bits, Exp-Golomb codes included.
#[derive(Default)]
pub(crate) struct BitWriter {
    bytes: Vec<u8>,
    bits: u32,
}

impl BitWriter {
    pub(crate) fn bit(&mut self, bit: bool) {
        if self.bits.is_multiple_of(8) {
            self.bytes.push(0);
        }
        if bit {
            let last = self.bytes.len() - 1;
            self.bytes[last] |= 1 << (7 - self.bits % 8);
        }
        self.bits += 1;
    }

    pub(crate) fn bits(&mut self, value: u32, count: u32) {
        for i in (0..count).rev() {
            self.bit(value >> i & 1 == 1);
        }
    }

    pub(crate) fn ue(&mut self, value: u32) {
        let code = u64::from(value) + 1;
        let length = 64 - code.leading_zeros();
        self.bits(0, length - 1);
        for i in (0..length).rev() {
            self.bit(code >> i & 1 == 1);
        }
    }

    /// The RBSP with its stop bit, emulation prevention added, after a NAL header.
    pub(crate) fn nal(mut self, header: u8) -> Vec<u8> {
        self.bit(true);
        let mut out = vec![header];
        let mut zeros = 0;
        for byte in self.bytes {
            if zeros >= 2 && byte <= 3 {
                out.push(3);
                zeros = 0;
            }
            zeros = if byte == 0 { zeros + 1 } else { 0 };
            out.push(byte);
        }
        out
    }
}

/// An SPS of `width` × `height` (cropped from whole macroblocks), Baseline unless
/// `profile_idc` says otherwise.
pub(crate) fn sps(width: u32, height: u32, profile_idc: u8, level_idc: u8) -> Vec<u8> {
    let mut w = BitWriter::default();
    w.bits(u32::from(profile_idc), 8);
    w.bits(0xc0, 8); // constraint_set0 and 1: Constrained Baseline
    w.bits(u32::from(level_idc), 8);
    w.ue(0); // seq_parameter_set_id
    if profile_idc == 100 {
        w.ue(1); // chroma_format_idc
        w.ue(0);
        w.ue(0);
        w.bit(false);
        w.bit(false);
    }
    w.ue(0); // log2_max_frame_num_minus4
    w.ue(2); // pic_order_cnt_type
    w.ue(1); // max_num_ref_frames
    w.bit(false);
    let (mbs_w, mbs_h) = (width.div_ceil(16), height.div_ceil(16));
    w.ue(mbs_w - 1);
    w.ue(mbs_h - 1);
    w.bit(true); // frame_mbs_only_flag
    w.bit(true); // direct_8x8_inference_flag
    let (crop_x, crop_y) = (mbs_w * 16 - width, mbs_h * 16 - height);
    w.bit(crop_x != 0 || crop_y != 0);
    if crop_x != 0 || crop_y != 0 {
        w.ue(0);
        w.ue(crop_x / 2);
        w.ue(0);
        w.ue(crop_y / 2);
    }
    w.bit(false); // vui_parameters_present_flag
    w.nal(0x67)
}

/// A PPS of id 0 for SPS 0.
pub(crate) fn pps(cabac: bool) -> Vec<u8> {
    let mut w = BitWriter::default();
    w.ue(0);
    w.ue(0);
    w.bit(cabac);
    w.bit(false);
    w.ue(0); // num_slice_groups_minus1
    w.ue(0);
    w.ue(0);
    w.bit(false);
    w.bits(0, 2);
    w.ue(0); // pic_init_qp_minus26 (se 0)
    w.ue(0);
    w.ue(0);
    w.bit(true);
    w.bit(false);
    w.bit(false);
    w.nal(0x68)
}

/// A slice header start (no data after it): IDR (I slice) or non-IDR (P slice).
pub(crate) fn slice(idr: bool, first_mb: u32) -> Vec<u8> {
    let mut w = BitWriter::default();
    w.ue(first_mb);
    w.ue(if idr { 7 } else { 5 });
    w.ue(0);
    w.bits(0, 4); // frame_num
    w.nal(if idr { 0x65 } else { 0x41 })
}

/// An access unit that passes the unit checks for `width` × `height`: SPS, PPS and an IDR
/// slice for a keyframe, a P slice otherwise. What the scripted encoders of the tests emit.
pub(crate) fn synthetic_unit(width: u32, height: u32, keyframe: bool) -> Vec<u8> {
    if keyframe {
        unit_of(&[&sps(width, height, 66, 40), &pps(false), &slice(true, 0)])
    } else {
        unit_of(&[&slice(false, 0)])
    }
}

#[test]
fn minimum_level_follows_table_a1() {
    // The cases of `webrtc-sys`'s `h264_level::tests` (#764), against the Rust port.
    let table: &[(u32, u32, f64, u64, u8)] = &[
        (1280, 720, 30.0, 6_000_000, 31),
        (1280, 720, 60.0, 6_000_000, 32),
        (1920, 1080, 30.0, 6_000_000, 40),
        (1920, 1080, 60.0, 6_000_000, 42),
        (1920, 1046, 60.0, 6_000_000, 42),
        (2560, 1440, 30.0, 6_000_000, 50),
        (2560, 1440, 60.0, 6_000_000, 51),
        (3840, 2160, 30.0, 6_000_000, 51),
        (3840, 2160, 60.0, 6_000_000, 52),
        (7680, 4320, 30.0, 6_000_000, 60),
        (176, 144, 15.0, 64_000, 10),
        (352, 288, 30.0, 384_000, 13),
        (1920, 1080, 30.0, 20_000_000, 40),
        (1920, 1080, 30.0, 20_000_001, 41),
        (1920, 1080, 30.0, 50_000_001, 50),
        (1920, 1080, 60.0, 0, 42),
        (1920, 1080, 0.0, 0, 40),
        (4096, 64, 1.0, 0, 40),
        (64, 4096, 1.0, 0, 40),
        (16384, 16384, 60.0, 0, 0),
        (1920, 1080, 30.0, 900_000_000, 0),
    ];
    for &(width, height, fps, bps, expected) in table {
        assert_eq!(
            minimum_level_idc(width, height, fps, bps, false),
            expected,
            "{width}x{height}@{fps} {bps} bit/s"
        );
    }
    assert_eq!(minimum_level_idc(1920, 1080, 30.0, 25_000_000, true), 40);
    assert_eq!(minimum_level_idc(1920, 1080, 30.0, 25_000_000, false), 41);
}

/// The Rust table is the C++ one of the vendored `webrtc-sys` (the shared table of #764),
/// checked on a grid of sizes, rates and bitrates (Linux: `webrtc-sys` is a dependency
/// there only).
#[cfg(target_os = "linux")]
#[test]
fn minimum_level_is_the_one_webrtc_sys_uses() {
    use webrtc_sys::h264_level::ffi_tests::h264_minimum_level_idc as cpp;
    for width in [
        176, 640, 1280, 1366, 1920, 2560, 3440, 3840, 4096, 7680, 8192,
    ] {
        for height in [144, 360, 720, 768, 1046, 1080, 1440, 2160, 4320] {
            for fps in [0.0, 5.0, 15.0, 30.0, 60.0, 120.0, 144.0] {
                for bps in [0, 1_000_000, 6_000_000, 20_000_001, 60_000_000] {
                    for high in [false, true] {
                        assert_eq!(
                            minimum_level_idc(width, height, fps, bps, high),
                            cpp(width, height, fps, bps, high),
                            "{width}x{height}@{fps} {bps} high={high}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn written_parameter_sets_read_back() {
    for (width, height) in [(640, 360), (1920, 1080), (1920, 1046), (2560, 1440), (2, 2)] {
        let parsed = parse_sps(&sps(width, height, 66, 42)).unwrap();
        assert_eq!((parsed.width, parsed.height), (width, height));
        assert_eq!(parsed.profile_idc, 66);
        assert_eq!(parsed.level_idc, 42);
    }
    let high = parse_sps(&sps(1280, 720, 100, 31)).unwrap();
    assert_eq!(
        (high.width, high.height, high.profile_idc),
        (1280, 720, 100)
    );
    assert!(parse_pps(&pps(true)).unwrap().cabac);
    assert!(!parse_pps(&pps(false)).unwrap().cabac);
    let header = parse_slice_header(&slice(true, 0)).unwrap();
    assert!(header.intra());
    assert_eq!(header.first_mb, 0);
    assert!(!parse_slice_header(&slice(false, 7)).unwrap().intra());
}

#[test]
fn access_units_are_one_per_frame() {
    for (name, stream) in FIXTURES {
        let units = fixture_units(stream);
        assert_eq!(units.len(), 6, "{name}");
        let keyframes: Vec<usize> = (0..units.len()).filter(|&i| units[i].1).collect();
        assert_eq!(keyframes, [0, 3], "{name}");
    }
}

/// Every real encoder's stream passes the stream checks, decodes in FFmpeg's software
/// decoder and shows the pattern frames it encodes.
#[test]
fn real_streams_pass() {
    let expected = fixture_expected();
    for (name, stream) in FIXTURES {
        let units = fixture_units(stream);
        let report = check_stream(&views(&units), &expected)
            .unwrap_or_else(|failure| panic!("{name}: {failure}"));
        assert_eq!(report.profile_idc, 66, "{name}");
        assert_eq!(report.level_idc, 30, "{name}");
        assert_eq!((report.width, report.height), (640, 360), "{name}");
        assert_eq!(report.keyframes, [0, 3], "{name}");
        let pictures = decode(&units).unwrap_or_else(|error| panic!("{name}: {error}"));
        check_decoded(&pictures, &expected).unwrap_or_else(|failure| panic!("{name}: {failure}"));
    }
}

#[test]
fn missing_sps_is_rejected() {
    for (name, stream) in FIXTURES {
        let mut units = fixture_units(stream);
        units[0].0 = without(&units[0].0, |nal| nal_type(nal) == NAL_SPS);
        let failure = check_stream(&views(&units), &fixture_expected()).unwrap_err();
        assert_eq!(failure, CheckFailure::MissingSps { unit: 0 }, "{name}");
        // A later keyframe without its SPS: a viewer joining there cannot start.
        let mut units = fixture_units(stream);
        units[3].0 = without(&units[3].0, |nal| nal_type(nal) == NAL_SPS);
        let failure = check_stream(&views(&units), &fixture_expected()).unwrap_err();
        assert_eq!(failure, CheckFailure::MissingSps { unit: 3 }, "{name}");
    }
}

#[test]
fn missing_pps_is_rejected() {
    let mut units = fixture_units(NVENC);
    units[0].0 = without(&units[0].0, |nal| nal_type(nal) == NAL_PPS);
    assert_eq!(
        check_stream(&views(&units), &fixture_expected()).unwrap_err(),
        CheckFailure::MissingPps { unit: 0 }
    );
}

#[test]
fn wrong_resolution_is_rejected() {
    for (name, stream) in FIXTURES {
        let units = fixture_units(stream);
        let expected = Expected {
            width: 1280,
            height: 720,
            ..fixture_expected()
        };
        assert_eq!(
            check_stream(&views(&units), &expected).unwrap_err(),
            CheckFailure::WrongResolution {
                got: (640, 360),
                want: (1280, 720)
            },
            "{name}"
        );
        // Off by the two rows of #838's 1046 → 1044.
        let expected = Expected {
            height: 362,
            ..fixture_expected()
        };
        assert!(matches!(
            check_stream(&views(&units), &expected),
            Err(CheckFailure::WrongResolution { .. })
        ));
    }
}

#[test]
fn a_stream_without_an_idr_first_is_rejected() {
    for (name, stream) in FIXTURES {
        // The first IDR lost: the stream starts on a P frame (its parameter sets kept in
        // front, as an encoder that sends them with every frame would).
        let mut units = fixture_units(stream);
        units[0].0 = mapped(&units[0].0, |nal| {
            if nal_type(nal) == NAL_IDR {
                let mut p = nal.to_vec();
                p[0] = (p[0] & 0xe0) | NAL_SLICE;
                p
            } else {
                nal.to_vec()
            }
        });
        units[0].1 = false;
        assert_eq!(
            check_stream(&views(&units), &fixture_expected()).unwrap_err(),
            CheckFailure::FirstNotIdr,
            "{name}"
        );
        // Or the stream begins at frame 1.
        let units: Vec<_> = fixture_units(stream).into_iter().skip(1).collect();
        let expected = Expected {
            frames: 5,
            keyframes: vec![],
            ..fixture_expected()
        };
        assert!(
            matches!(
                check_stream(&views(&units), &expected),
                Err(CheckFailure::MissingPps { unit: 0 } | CheckFailure::FirstNotIdr)
            ),
            "{name}"
        );
    }
}

#[test]
fn a_keyframe_request_not_honoured_is_rejected() {
    for (name, stream) in FIXTURES {
        let units = fixture_units(stream);
        // The fixtures have their second IDR at frame 3; asking for one at 4 is not met.
        let expected = Expected {
            keyframes: vec![4],
            ..fixture_expected()
        };
        assert_eq!(
            check_stream(&views(&units), &expected).unwrap_err(),
            CheckFailure::NoKeyframeOnRequest { frame: 4 },
            "{name}"
        );
    }
}

#[test]
fn a_keyframe_flag_that_lies_is_rejected() {
    let mut units = fixture_units(OPENH264);
    units[1].1 = true;
    assert_eq!(
        check_stream(&views(&units), &fixture_expected()).unwrap_err(),
        CheckFailure::KeyframeFlag { unit: 1 }
    );
}

#[test]
fn too_few_frames_are_rejected() {
    let units: Vec<_> = fixture_units(NVENC).into_iter().take(4).collect();
    assert_eq!(
        check_stream(&views(&units), &fixture_expected()).unwrap_err(),
        CheckFailure::MissingFrames { got: 4, want: 6 }
    );
}

/// Slices whose bytes are noise after a valid NAL header: the syntax checks or, at the
/// latest, the decoder and the picture comparison reject them.
#[test]
fn garbage_slices_are_rejected() {
    let expected = fixture_expected();
    for (name, stream) in FIXTURES {
        for seed in [1u32, 7, 99, 12345] {
            let mut units = fixture_units(stream);
            let mut state = seed;
            for (unit, _) in &mut units {
                *unit = mapped(unit, |nal| {
                    if !matches!(nal_type(nal), NAL_SLICE | NAL_IDR) {
                        return nal.to_vec();
                    }
                    let mut noisy = vec![nal[0]];
                    for _ in 1..nal.len() {
                        state ^= state << 13;
                        state ^= state >> 17;
                        state ^= state << 5;
                        // No zero bytes: they could make start codes.
                        noisy.push((state as u8) | 1);
                    }
                    noisy
                });
            }
            let rejected = match check_stream(&views(&units), &expected) {
                Err(_) => true,
                Ok(_) => match decode(&units) {
                    Err(_) => true,
                    Ok(pictures) => check_decoded(&pictures, &expected).is_err(),
                },
            };
            assert!(rejected, "{name}, seed {seed}: garbage slices passed");
        }
    }
}

#[test]
fn invalid_nal_headers_are_rejected() {
    let mut units = fixture_units(VAAPI);
    // The forbidden bit.
    units[2].0 = mapped(&units[2].0, |nal| {
        let mut nal = nal.to_vec();
        nal[0] |= 0x80;
        nal
    });
    assert!(matches!(
        check_stream(&views(&units), &fixture_expected()),
        Err(CheckFailure::Garbage { unit: 2, .. })
    ));
    // Not Annex B at all (length-prefixed output never rewritten).
    let mut units = fixture_units(OPENH264);
    units[1].0[3] = 9;
    assert!(matches!(
        check_stream(&views(&units), &fixture_expected()),
        Err(CheckFailure::Garbage { unit: 1, .. })
    ));
}

#[test]
fn a_level_too_low_for_the_size_is_rejected() {
    for (name, stream) in FIXTURES {
        let mut units = fixture_units(stream);
        // 640x360 at 30 fps needs level 3.0; the SPS says 2.1.
        units[0].0 = mapped(&units[0].0, |nal| {
            let mut nal = nal.to_vec();
            if nal_type(&nal) == NAL_SPS {
                nal[3] = 21;
            }
            nal
        });
        assert_eq!(
            check_stream(&views(&units), &fixture_expected()).unwrap_err(),
            CheckFailure::Level { got: 21, need: 30 },
            "{name}"
        );
        // The same stream claimed for 60 fps: 3.0 is too low (3.1 needed).
        let units = fixture_units(stream);
        let expected = Expected {
            fps: 60,
            ..fixture_expected()
        };
        assert_eq!(
            check_stream(&views(&units), &expected).unwrap_err(),
            CheckFailure::Level { got: 30, need: 31 },
            "{name}"
        );
    }
}

#[test]
fn a_profile_other_than_baseline_or_cabac_is_rejected() {
    let unit = |profile: u8, cabac: bool| {
        unit_of(&[&sps(640, 360, profile, 30), &pps(cabac), &slice(true, 0)])
    };
    let expected = Expected {
        frames: 1,
        keyframes: vec![],
        ..fixture_expected()
    };
    let check = |data: &[u8]| {
        check_stream(
            &[Unit {
                data,
                keyframe: true,
            }],
            &expected,
        )
    };
    assert!(check(&unit(66, false)).is_ok());
    assert_eq!(
        check(&unit(100, false)).unwrap_err(),
        CheckFailure::Profile {
            profile_idc: 100,
            cabac: false
        }
    );
    assert_eq!(
        check(&unit(66, true)).unwrap_err(),
        CheckFailure::Profile {
            profile_idc: 66,
            cabac: true
        }
    );
}

#[test]
fn far_too_many_bytes_for_the_bitrate_are_rejected() {
    let mut units = fixture_units(NVENC);
    // 300 KB of filler data in one frame of a 1 Mbit/s stream (the limit for 6 frames with
    // two keyframes is 64 KiB here).
    let mut filler = vec![0x0c];
    filler.extend(std::iter::repeat_n(0xff, 300_000));
    filler.push(0x80);
    let mut unit = units[2].0.clone();
    unit.extend_from_slice(&[0, 0, 0, 1]);
    unit.extend_from_slice(&filler);
    units[2].0 = unit;
    assert!(matches!(
        check_stream(&views(&units), &fixture_expected()),
        Err(CheckFailure::Size { .. })
    ));
    // The limit is wide: 8 times the fixtures' own size still passes.
    assert!(size_limit(&fixture_expected(), 2) >= 8 * NVENC.len());
}

#[test]
fn pictures_out_of_order_or_wrong_are_rejected() {
    let expected = fixture_expected();
    let mut pictures = decode(&fixture_units(OPENH264)).unwrap();
    pictures.swap(1, 2);
    assert!(matches!(
        check_decoded(&pictures, &expected),
        Err(CheckFailure::Picture { frame: 1, .. })
    ));
    let pictures = decode(&fixture_units(OPENH264)).unwrap();
    assert_eq!(
        check_decoded(&pictures[..4], &expected),
        Err(CheckFailure::DecodedFrames { got: 4, want: 6 })
    );
    // A picture of the right counter with the bars elsewhere: frame 0 shown as frame 0 but
    // with the chroma of another pattern.
    let mut pictures = decode(&fixture_units(NVENC)).unwrap();
    if let FrameData::I420 { u, .. } = &mut pictures[0].data {
        *u = vec![0u8; u.len()].into();
    }
    assert!(matches!(
        check_decoded(&pictures, &expected),
        Err(CheckFailure::Picture { frame: 0, .. })
    ));
}

#[test]
fn the_unit_checker_follows_a_running_stream() {
    for (name, stream) in FIXTURES {
        let mut checker = UnitChecker::new(640, 360);
        for (index, (data, keyframe)) in fixture_units(stream).iter().enumerate() {
            checker
                .check(Unit {
                    data,
                    keyframe: *keyframe,
                })
                .unwrap_or_else(|failure| panic!("{name} unit {index}: {failure}"));
        }
    }
    // The synthetic units of the scripted encoders pass too.
    let mut checker = UnitChecker::new(1280, 720);
    for keyframe in [true, false, false, true, false] {
        checker
            .check(Unit {
                data: &synthetic_unit(1280, 720, keyframe),
                keyframe,
            })
            .unwrap();
    }
    // A unit of another size mid-stream is rejected.
    assert!(matches!(
        checker.check(Unit {
            data: &synthetic_unit(1920, 1080, true),
            keyframe: true,
        }),
        Err(CheckFailure::WrongResolution { .. })
    ));
}

#[test]
fn failures_name_their_check() {
    let failure = CheckFailure::NoKeyframeOnRequest { frame: 3 };
    assert_eq!(failure.check(), "keyframe-on-request");
    assert_eq!(
        failure.to_string(),
        "keyframe-on-request: no IDR at frame 3, where one was asked for"
    );
    assert_eq!(CheckFailure::Timeout { after_ms: 1500 }.check(), "timeout");
}
