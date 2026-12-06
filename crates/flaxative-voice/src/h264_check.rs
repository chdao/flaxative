//! Checks of an H.264 stream that need no GPU (#229): what a hardware encoder produced is
//! read back here before it is trusted, and checked again unit by unit while a share runs.
//!
//! Pure and platform-independent: the bitstream (Annex B NAL units, SPS, PPS, slice headers)
//! is parsed here, the level table is ITU-T H.264 Table A-1 as `webrtc-sys`'s
//! `include/livekit/h264_level.h` has it (#764; a Linux test checks the two agree), and
//! decoded pictures (from the software decoder the client links, FFmpeg) are compared with
//! [`flaxative_video::pattern::TestPattern`].
//!
//! What a stream must be ([`check_stream`]):
//!
//! - Annex B, every NAL unit with a valid header (forbidden bit clear, a known type);
//! - an SPS and a PPS before the first slice, the SPS of the expected size (cropping
//!   applied), the Baseline profile with CAVLC (what the pass-through announces,
//!   `profile-level-id=42e01f`), a level at least the lowest of Table A-1 for the size and
//!   frame rate;
//! - an IDR first, an IDR (with its SPS) at every frame a keyframe was asked for, one access
//!   unit per frame, each with slices whose headers make sense (first macroblock 0, a known
//!   PPS, a valid slice type, inside the picture);
//! - a total size consistent with the bitrate, within a wide margin.
//!
//! [`check_decoded`] then compares the decoded pictures with the pattern they encode.

use std::fmt;

use flaxative_video::pattern::{TestPattern, read_counter};
use flaxative_video::{FrameData, VideoFrame};

/// NAL unit types (ITU-T H.264 Table 7-1).
pub const NAL_SLICE: u8 = 1;
pub const NAL_IDR: u8 = 5;
pub const NAL_SEI: u8 = 6;
pub const NAL_SPS: u8 = 7;
pub const NAL_PPS: u8 = 8;
pub const NAL_AUD: u8 = 9;

/// The Baseline profile's `profile_idc` (Constrained Baseline is Baseline with
/// `constraint_set1_flag`).
pub const PROFILE_BASELINE: u8 = 66;

/// One row of Table A-1: `level_idc`, MaxMBPS, MaxFS, MaxBR (× 1000 bit/s, 1250 for High).
/// The same table as `webrtc-sys`'s `h264_level.h` (#764).
pub const LEVEL_LIMITS: [(u8, u64, u64, u64); 19] = [
    (10, 1485, 99, 64),
    (11, 3000, 396, 192),
    (12, 6000, 396, 384),
    (13, 11880, 396, 768),
    (20, 11880, 396, 2000),
    (21, 19800, 792, 4000),
    (22, 20250, 1620, 4000),
    (30, 40500, 1620, 10000),
    (31, 108_000, 3600, 14000),
    (32, 216_000, 5120, 20000),
    (40, 245_760, 8192, 20000),
    (41, 245_760, 8192, 50000),
    (42, 522_240, 8704, 50000),
    (50, 589_824, 22080, 135_000),
    (51, 983_040, 36864, 240_000),
    (52, 2_073_600, 36864, 240_000),
    (60, 4_177_920, 139_264, 240_000),
    (61, 8_355_840, 139_264, 480_000),
    (62, 16_711_680, 139_264, 800_000),
];

/// The lowest level of Table A-1 that admits a `width` × `height` stream at `fps` and
/// `max_bitrate_bps` (0: not limited by the bitrate), as a `level_idc`; 0 when none does.
/// `h264_minimum_level_idc` of `webrtc-sys` (#764), in Rust.
#[must_use]
pub fn minimum_level_idc(
    width: u32,
    height: u32,
    fps: f64,
    max_bitrate_bps: u64,
    high_profile: bool,
) -> u8 {
    let width_mbs = u64::from(width).div_ceil(16);
    let height_mbs = u64::from(height).div_ceil(16);
    let frame_mbs = width_mbs * height_mbs;
    let frame_rate = if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        1.0
    };
    let mbps = frame_mbs as f64 * frame_rate;
    let br_factor = if high_profile { 1250 } else { 1000 };
    for (level_idc, max_mbps, max_fs, max_br) in LEVEL_LIMITS {
        // As the C++: the square root of MaxFS × 8, truncated.
        let max_side_mbs = (max_fs as f64 * 8.0).sqrt() as u64;
        if frame_mbs > max_fs || width_mbs > max_side_mbs || height_mbs > max_side_mbs {
            continue;
        }
        if mbps > max_mbps as f64 {
            continue;
        }
        if max_bitrate_bps > max_br * br_factor {
            continue;
        }
        return level_idc;
    }
    0
}

/// The NAL units of an Annex B buffer (3- or 4-byte start codes), each from its header
/// byte on, trailing zero bytes of the next start code left out.
#[must_use]
pub fn nal_units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut units = Vec::with_capacity(starts.len());
    for (n, &start) in starts.iter().enumerate() {
        let mut end = starts.get(n + 1).map_or(data.len(), |next| next - 3);
        while end > start && data[end - 1] == 0 {
            end -= 1;
        }
        if end > start {
            units.push(&data[start..end]);
        }
    }
    units
}

/// The type of a NAL unit (its header's low five bits).
#[must_use]
pub fn nal_type(nal: &[u8]) -> u8 {
    nal.first().map_or(0, |header| header & 0x1f)
}

/// An Annex B byte stream (a whole file of an encoder) cut into access units: a new unit
/// starts at an access unit delimiter, SEI, SPS or PPS that follows a slice, and at a slice
/// whose first macroblock is 0 that follows a slice (ITU-T H.264 7.4.1.2.3). Each unit is
/// returned with 4-byte start codes.
#[must_use]
pub fn access_units(stream: &[u8]) -> Vec<Vec<u8>> {
    let mut units: Vec<Vec<u8>> = Vec::new();
    let mut current: Vec<u8> = Vec::new();
    let mut had_slice = false;
    for nal in nal_units(stream) {
        let kind = nal_type(nal);
        let is_slice = matches!(kind, NAL_SLICE | NAL_IDR);
        let starts_unit = had_slice
            && (matches!(kind, NAL_AUD | NAL_SEI | NAL_SPS | NAL_PPS | 14..=18)
                || (is_slice && first_mb_in_slice(nal) == Some(0)));
        if starts_unit && !current.is_empty() {
            units.push(std::mem::take(&mut current));
            had_slice = false;
        }
        current.extend_from_slice(&[0, 0, 0, 1]);
        current.extend_from_slice(nal);
        had_slice |= is_slice;
    }
    if !current.is_empty() {
        units.push(current);
    }
    units
}

/// The payload of a NAL unit after its header, emulation prevention bytes
/// (`00 00 03`) removed.
fn rbsp(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut zeros = 0;
    for &byte in nal.iter().skip(1) {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

/// Reads bits, Exp-Golomb codes included, from an RBSP.
struct Bits<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }

    fn bit(&mut self) -> Result<u32, String> {
        let byte = self
            .data
            .get(self.position / 8)
            .ok_or_else(|| "ends early".to_owned())?;
        let bit = (byte >> (7 - self.position % 8)) & 1;
        self.position += 1;
        Ok(u32::from(bit))
    }

    fn bits(&mut self, count: u32) -> Result<u32, String> {
        let mut value = 0;
        for _ in 0..count {
            value = (value << 1) | self.bit()?;
        }
        Ok(value)
    }

    fn flag(&mut self) -> Result<bool, String> {
        Ok(self.bit()? == 1)
    }

    /// `ue(v)`.
    fn ue(&mut self) -> Result<u32, String> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return Err("an Exp-Golomb code longer than 32 bits".to_owned());
            }
        }
        let rest = self.bits(zeros)?;
        Ok(((1u64 << zeros) - 1 + u64::from(rest)) as u32)
    }

    /// `se(v)`.
    fn se(&mut self) -> Result<i32, String> {
        let code = i64::from(self.ue()?);
        Ok(if code % 2 == 1 {
            ((code + 1) / 2) as i32
        } else {
            (-(code / 2)) as i32
        })
    }
}

/// What a sequence parameter set says (the fields the checks need).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sps {
    pub profile_idc: u8,
    /// `constraint_set0_flag` … `constraint_set5_flag` and the two reserved bits, as coded.
    pub constraint_flags: u8,
    pub level_idc: u8,
    pub id: u32,
    pub log2_max_frame_num: u32,
    pub frame_mbs_only: bool,
    /// In macroblocks.
    pub width_mbs: u32,
    pub height_mbs: u32,
    /// The picture size after cropping.
    pub width: u32,
    pub height: u32,
}

impl Sps {
    /// Macroblocks per picture.
    #[must_use]
    pub fn macroblocks(&self) -> u32 {
        self.width_mbs * self.height_mbs
    }
}

/// Skips a scaling list (7.3.2.1.1.1).
fn skip_scaling_list(bits: &mut Bits<'_>, size: u32) -> Result<(), String> {
    let (mut last, mut next) = (8i32, 8i32);
    for _ in 0..size {
        if next != 0 {
            let delta = bits.se()?;
            next = (last + delta + 256) % 256;
        }
        last = if next == 0 { last } else { next };
    }
    Ok(())
}

/// Parses an SPS NAL unit (header byte included).
pub fn parse_sps(nal: &[u8]) -> Result<Sps, String> {
    if nal_type(nal) != NAL_SPS {
        return Err("not an SPS".to_owned());
    }
    let data = rbsp(nal);
    let mut bits = Bits::new(&data);
    let profile_idc = bits.bits(8)? as u8;
    let constraint_flags = bits.bits(8)? as u8;
    let level_idc = bits.bits(8)? as u8;
    let id = bits.ue()?;
    if id > 31 {
        return Err(format!("seq_parameter_set_id {id}"));
    }
    let mut chroma_format_idc = 1;
    if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma_format_idc = bits.ue()?;
        if chroma_format_idc > 3 {
            return Err(format!("chroma_format_idc {chroma_format_idc}"));
        }
        if chroma_format_idc == 3 {
            bits.flag()?;
        }
        bits.ue()?; // bit_depth_luma_minus8
        bits.ue()?; // bit_depth_chroma_minus8
        bits.flag()?; // qpprime_y_zero_transform_bypass_flag
        if bits.flag()? {
            let lists = if chroma_format_idc == 3 { 12 } else { 8 };
            for list in 0..lists {
                if bits.flag()? {
                    skip_scaling_list(&mut bits, if list < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    let log2_max_frame_num = bits.ue()? + 4;
    if log2_max_frame_num > 16 {
        return Err(format!("log2_max_frame_num {log2_max_frame_num}"));
    }
    match bits.ue()? {
        0 => {
            let log2_max_poc_lsb = bits.ue()? + 4;
            if log2_max_poc_lsb > 16 {
                return Err(format!("log2_max_pic_order_cnt_lsb {log2_max_poc_lsb}"));
            }
        }
        1 => {
            bits.flag()?;
            bits.se()?;
            bits.se()?;
            let cycle = bits.ue()?;
            if cycle > 255 {
                return Err(format!("num_ref_frames_in_pic_order_cnt_cycle {cycle}"));
            }
            for _ in 0..cycle {
                bits.se()?;
            }
        }
        2 => {}
        other => return Err(format!("pic_order_cnt_type {other}")),
    }
    let ref_frames = bits.ue()?;
    if ref_frames > 16 {
        return Err(format!("max_num_ref_frames {ref_frames}"));
    }
    bits.flag()?; // gaps_in_frame_num_value_allowed_flag
    let width_mbs = bits.ue()? + 1;
    let height_map_units = bits.ue()? + 1;
    let frame_mbs_only = bits.flag()?;
    if !frame_mbs_only {
        bits.flag()?; // mb_adaptive_frame_field_flag
    }
    bits.flag()?; // direct_8x8_inference_flag
    let height_mbs = height_map_units * if frame_mbs_only { 1 } else { 2 };
    if width_mbs > 1024 || height_mbs > 1024 {
        return Err(format!("{width_mbs}x{height_mbs} macroblocks"));
    }
    let (mut crop_left, mut crop_right, mut crop_top, mut crop_bottom) = (0, 0, 0, 0);
    if bits.flag()? {
        crop_left = bits.ue()?;
        crop_right = bits.ue()?;
        crop_top = bits.ue()?;
        crop_bottom = bits.ue()?;
    }
    // 4:2:0 crops in units of 2 pixels, 2 rows (4 for field coding); monochrome in 1.
    let (unit_x, unit_y) = match chroma_format_idc {
        0 => (1, if frame_mbs_only { 1 } else { 2 }),
        1 => (2, if frame_mbs_only { 2 } else { 4 }),
        2 => (2, if frame_mbs_only { 1 } else { 2 }),
        _ => (1, if frame_mbs_only { 1 } else { 2 }),
    };
    let full_width = width_mbs * 16;
    let full_height = height_mbs * 16;
    let crop_x = (crop_left + crop_right).saturating_mul(unit_x);
    let crop_y = (crop_top + crop_bottom).saturating_mul(unit_y);
    if crop_x >= full_width || crop_y >= full_height {
        return Err("cropped to nothing".to_owned());
    }
    Ok(Sps {
        profile_idc,
        constraint_flags,
        level_idc,
        id,
        log2_max_frame_num,
        frame_mbs_only,
        width_mbs,
        height_mbs,
        width: full_width - crop_x,
        height: full_height - crop_y,
    })
}

/// What a picture parameter set says (the fields the checks need).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pps {
    pub id: u32,
    pub sps_id: u32,
    /// CABAC, which the Baseline profile does not allow.
    pub cabac: bool,
}

/// Parses a PPS NAL unit (header byte included).
pub fn parse_pps(nal: &[u8]) -> Result<Pps, String> {
    if nal_type(nal) != NAL_PPS {
        return Err("not a PPS".to_owned());
    }
    let data = rbsp(nal);
    let mut bits = Bits::new(&data);
    let id = bits.ue()?;
    let sps_id = bits.ue()?;
    if id > 255 || sps_id > 31 {
        return Err(format!(
            "pic_parameter_set_id {id}, seq_parameter_set_id {sps_id}"
        ));
    }
    let cabac = bits.flag()?;
    Ok(Pps { id, sps_id, cabac })
}

/// `first_mb_in_slice` of a slice NAL unit, `None` if it cannot be read.
#[must_use]
pub fn first_mb_in_slice(nal: &[u8]) -> Option<u32> {
    let data = rbsp(nal.get(..nal.len().min(16))?);
    Bits::new(&data).ue().ok()
}

/// The start of a slice header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SliceHeader {
    pub first_mb: u32,
    /// 0–9 (5–9: every slice of the picture has this type).
    pub slice_type: u32,
    pub pps_id: u32,
}

impl SliceHeader {
    /// An I (or SI) slice.
    #[must_use]
    pub fn intra(&self) -> bool {
        matches!(self.slice_type % 5, 2 | 4)
    }
}

/// Parses the start of a slice NAL unit's header.
pub fn parse_slice_header(nal: &[u8]) -> Result<SliceHeader, String> {
    if !matches!(nal_type(nal), NAL_SLICE | NAL_IDR) {
        return Err("not a slice".to_owned());
    }
    let data = rbsp(nal.get(..nal.len().min(32)).unwrap_or(nal));
    let mut bits = Bits::new(&data);
    let first_mb = bits.ue()?;
    let slice_type = bits.ue()?;
    let pps_id = bits.ue()?;
    if slice_type > 9 {
        return Err(format!("slice_type {slice_type}"));
    }
    Ok(SliceHeader {
        first_mb,
        slice_type,
        pps_id,
    })
}

/// Whether a NAL unit's header is valid: forbidden bit clear, a type that exists (1–21,
/// not the reserved 16–18 in a stream of this profile), `nal_ref_idc` nonzero where the
/// type requires it and zero where it forbids it.
fn header_problem(nal: &[u8]) -> Option<String> {
    let header = *nal.first()?;
    if header & 0x80 != 0 {
        return Some("forbidden_zero_bit set".to_owned());
    }
    let kind = header & 0x1f;
    let ref_idc = header >> 5;
    match kind {
        0 | 16..=18 | 22..=31 => Some(format!("NAL unit type {kind}")),
        NAL_IDR | NAL_SPS | NAL_PPS if ref_idc == 0 => {
            Some(format!("NAL unit type {kind} with nal_ref_idc 0"))
        }
        NAL_SEI | NAL_AUD | 10..=12 if ref_idc != 0 => {
            Some(format!("NAL unit type {kind} with nal_ref_idc {ref_idc}"))
        }
        _ => None,
    }
}

/// What a stream must look like: the encoder's settings and the frames it was given.
#[derive(Clone, Debug, PartialEq)]
pub struct Expected {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_bps: u32,
    /// Frames encoded (and so access units expected, one each).
    pub frames: usize,
    /// The frames a keyframe was asked for besides the first.
    pub keyframes: Vec<usize>,
}

/// One access unit as it came out of an encoder.
#[derive(Clone, Copy, Debug)]
pub struct Unit<'a> {
    pub data: &'a [u8],
    /// The encoder said it is a keyframe.
    pub keyframe: bool,
}

/// Why a stream was rejected; [`CheckFailure::check`] names the check for the logs.
#[derive(Clone, Debug, PartialEq)]
pub enum CheckFailure {
    /// The encoder returned an error.
    Encoder(String),
    /// It did not finish within the self-test's bound.
    Timeout {
        after_ms: u64,
    },
    /// Fewer access units than frames.
    MissingFrames {
        got: usize,
        want: usize,
    },
    /// Not Annex B, or a NAL unit header that cannot be.
    Garbage {
        unit: usize,
        reason: String,
    },
    MissingSps {
        unit: usize,
    },
    MissingPps {
        unit: usize,
    },
    BadSps(String),
    BadPps(String),
    WrongResolution {
        got: (u32, u32),
        want: (u32, u32),
    },
    /// Not Baseline, or CABAC, under the pass-through's Constrained Baseline.
    Profile {
        profile_idc: u8,
        cabac: bool,
    },
    /// Below the lowest level of Table A-1 for the size and frame rate (#764), or no level.
    Level {
        got: u8,
        need: u8,
    },
    /// The first access unit is not an IDR.
    FirstNotIdr,
    /// No IDR where a keyframe was asked for.
    NoKeyframeOnRequest {
        frame: usize,
    },
    /// The encoder's keyframe flag and the NAL units disagree.
    KeyframeFlag {
        unit: usize,
    },
    /// An access unit without a slice.
    MissingSlices {
        unit: usize,
    },
    /// A slice header that makes no sense for the stream.
    BadSlice {
        unit: usize,
        reason: String,
    },
    /// Far more bytes than the bitrate allows.
    Size {
        bytes: usize,
        limit: usize,
    },
    /// The software decoder refused the stream.
    Decode(String),
    /// Fewer decoded pictures than frames.
    DecodedFrames {
        got: usize,
        want: usize,
    },
    /// A decoded picture is not the pattern frame it encodes.
    Picture {
        frame: usize,
        reason: String,
    },
    /// No output for too long while frames went in (mid-share).
    Stalled {
        ms: u64,
    },
}

impl CheckFailure {
    /// A short name of the check that failed, for the logs and the acceptance checklist.
    #[must_use]
    pub fn check(&self) -> &'static str {
        match self {
            Self::Encoder(_) => "encoder-error",
            Self::Timeout { .. } => "timeout",
            Self::MissingFrames { .. } => "frame-count",
            Self::Garbage { .. } => "nal-syntax",
            Self::MissingSps { .. } => "sps-present",
            Self::MissingPps { .. } => "pps-present",
            Self::BadSps(_) => "sps-syntax",
            Self::BadPps(_) => "pps-syntax",
            Self::WrongResolution { .. } => "resolution",
            Self::Profile { .. } => "profile",
            Self::Level { .. } => "level",
            Self::FirstNotIdr => "idr-first",
            Self::NoKeyframeOnRequest { .. } => "keyframe-on-request",
            Self::KeyframeFlag { .. } => "keyframe-flag",
            Self::MissingSlices { .. } => "slices",
            Self::BadSlice { .. } => "slice-header",
            Self::Size { .. } => "size-vs-bitrate",
            Self::Decode(_) => "decode",
            Self::DecodedFrames { .. } => "decoded-frame-count",
            Self::Picture { .. } => "picture",
            Self::Stalled { .. } => "stall",
        }
    }
}

impl fmt::Display for CheckFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: ", self.check())?;
        match self {
            Self::Encoder(error) => write!(f, "the encoder failed: {error}"),
            Self::Timeout { after_ms } => write!(f, "no result after {after_ms} ms"),
            Self::MissingFrames { got, want } => {
                write!(f, "{got} access units for {want} frames")
            }
            Self::Garbage { unit, reason } => write!(f, "unit {unit}: {reason}"),
            Self::MissingSps { unit } => write!(f, "unit {unit} has no SPS"),
            Self::MissingPps { unit } => write!(f, "unit {unit} has no PPS"),
            Self::BadSps(reason) => write!(f, "unreadable SPS: {reason}"),
            Self::BadPps(reason) => write!(f, "unreadable PPS: {reason}"),
            Self::WrongResolution { got, want } => write!(
                f,
                "the SPS says {}x{}, the encoder was opened for {}x{}",
                got.0, got.1, want.0, want.1
            ),
            Self::Profile { profile_idc, cabac } => write!(
                f,
                "profile_idc {profile_idc}{}, the pass-through announces Constrained Baseline",
                if *cabac { " with CABAC" } else { "" }
            ),
            Self::Level { got, need } => {
                write!(f, "level_idc {got}, the size and frame rate need {need}")
            }
            Self::FirstNotIdr => write!(f, "the first access unit is not an IDR"),
            Self::NoKeyframeOnRequest { frame } => {
                write!(f, "no IDR at frame {frame}, where one was asked for")
            }
            Self::KeyframeFlag { unit } => {
                write!(f, "unit {unit}: keyframe flag and NAL units disagree")
            }
            Self::MissingSlices { unit } => write!(f, "unit {unit} has no slice"),
            Self::BadSlice { unit, reason } => write!(f, "unit {unit}: {reason}"),
            Self::Size { bytes, limit } => write!(f, "{bytes} bytes, at most {limit} expected"),
            Self::Decode(error) => write!(f, "the software decoder refused it: {error}"),
            Self::DecodedFrames { got, want } => {
                write!(f, "{got} pictures decoded of {want}")
            }
            Self::Picture { frame, reason } => write!(f, "picture {frame}: {reason}"),
            Self::Stalled { ms } => write!(f, "no output for {ms} ms while frames went in"),
        }
    }
}

/// What a stream that passed looked like (logged with the self-test's result).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamReport {
    pub profile_idc: u8,
    pub constraint_flags: u8,
    pub level_idc: u8,
    pub width: u32,
    pub height: u32,
    pub units: usize,
    pub bytes: usize,
    /// The access units that are IDRs.
    pub keyframes: Vec<usize>,
}

/// The parameter sets seen so far in a stream, and the checks every access unit gets (also
/// while a share runs, see [`UnitChecker`]).
#[derive(Clone, Debug, Default)]
struct Parameters {
    /// The parameter sets in force, by id.
    sps: Vec<Sps>,
    pps: Vec<Pps>,
    /// Every SPS and PPS seen, for the profile and level checks.
    seen_sps: Vec<Sps>,
    seen_pps: Vec<Pps>,
}

impl Parameters {
    /// Reads the parameter sets of one unit and checks its NAL headers and slices; returns
    /// the unit's NAL types.
    fn unit(&mut self, index: usize, data: &[u8]) -> Result<Vec<u8>, CheckFailure> {
        let garbage = |reason: String| CheckFailure::Garbage {
            unit: index,
            reason,
        };
        if !(data.starts_with(&[0, 0, 1]) || data.starts_with(&[0, 0, 0, 1])) {
            return Err(garbage("does not start with a start code".to_owned()));
        }
        let nals = nal_units(data);
        if nals.is_empty() {
            return Err(garbage("no NAL unit".to_owned()));
        }
        let mut types = Vec::with_capacity(nals.len());
        let mut first_slice = true;
        for nal in nals {
            if let Some(reason) = header_problem(nal) {
                return Err(garbage(reason));
            }
            let kind = nal_type(nal);
            types.push(kind);
            match kind {
                NAL_SPS => {
                    let sps = parse_sps(nal).map_err(CheckFailure::BadSps)?;
                    self.sps.retain(|known| known.id != sps.id);
                    self.sps.push(sps.clone());
                    self.seen_sps.push(sps);
                }
                NAL_PPS => {
                    let pps = parse_pps(nal).map_err(CheckFailure::BadPps)?;
                    self.pps.retain(|known| known.id != pps.id);
                    self.pps.push(pps.clone());
                    self.seen_pps.push(pps);
                }
                NAL_SLICE | NAL_IDR => {
                    let bad = |reason: String| CheckFailure::BadSlice {
                        unit: index,
                        reason,
                    };
                    let header = parse_slice_header(nal).map_err(&bad)?;
                    if self.pps.is_empty() {
                        return Err(CheckFailure::MissingPps { unit: index });
                    }
                    if self.sps.is_empty() {
                        return Err(CheckFailure::MissingSps { unit: index });
                    }
                    let Some(pps) = self.pps.iter().find(|pps| pps.id == header.pps_id) else {
                        return Err(bad(format!(
                            "refers to PPS {}, not in the stream",
                            header.pps_id
                        )));
                    };
                    let Some(sps) = self.sps.iter().find(|sps| sps.id == pps.sps_id) else {
                        return Err(CheckFailure::MissingSps { unit: index });
                    };
                    if header.first_mb >= sps.macroblocks() {
                        return Err(bad(format!(
                            "first_mb_in_slice {} of a {}-macroblock picture",
                            header.first_mb,
                            sps.macroblocks()
                        )));
                    }
                    if first_slice && header.first_mb != 0 {
                        return Err(bad(format!(
                            "the first slice starts at macroblock {}",
                            header.first_mb
                        )));
                    }
                    if kind == NAL_IDR && !header.intra() {
                        return Err(bad(format!("IDR slice of type {}", header.slice_type)));
                    }
                    first_slice = false;
                }
                _ => {}
            }
        }
        if !types
            .iter()
            .any(|kind| matches!(*kind, NAL_SLICE | NAL_IDR))
        {
            return Err(CheckFailure::MissingSlices { unit: index });
        }
        Ok(types)
    }
}

/// The checks of [`check_stream`] that need no look at the whole stream, one access unit at
/// a time: what a share applies to every unit its hardware encoder hands over, so a stream
/// a receiver would reject switches the share to another encoder (#229).
#[derive(Clone, Debug)]
pub struct UnitChecker {
    width: u32,
    height: u32,
    parameters: Parameters,
    units: usize,
}

impl UnitChecker {
    /// For a stream of `width` × `height`.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            parameters: Parameters::default(),
            units: 0,
        }
    }

    /// Checks the next access unit: NAL syntax, parameter sets of the right size, slices
    /// with sensible headers, the first unit and every unit flagged as a keyframe an IDR
    /// with its SPS.
    pub fn check(&mut self, unit: Unit<'_>) -> Result<(), CheckFailure> {
        let index = self.units;
        self.units += 1;
        let types = self.parameters.unit(index, unit.data)?;
        let idr = types.contains(&NAL_IDR);
        if index == 0 && !idr {
            return Err(CheckFailure::FirstNotIdr);
        }
        if unit.keyframe != idr {
            return Err(CheckFailure::KeyframeFlag { unit: index });
        }
        if idr && !types.contains(&NAL_SPS) {
            return Err(CheckFailure::MissingSps { unit: index });
        }
        for sps in &self.parameters.sps {
            if (sps.width, sps.height) != (self.width, self.height) {
                return Err(CheckFailure::WrongResolution {
                    got: (sps.width, sps.height),
                    want: (self.width, self.height),
                });
            }
        }
        Ok(())
    }
}

/// The most bytes `expected` may produce: four times what the bitrate allows for the
/// frames, plus a quarter of a raw picture per keyframe (the first frames of a CBR encoder
/// overshoot, and an IDR of a still picture is large), and at least 64 KiB.
fn size_limit(expected: &Expected, keyframes: usize) -> usize {
    let budget = u64::from(expected.bitrate_bps) / 8 * expected.frames as u64
        / u64::from(expected.fps.max(1));
    let raw = u64::from(expected.width) * u64::from(expected.height) * 3 / 2;
    let limit = 4 * budget + keyframes as u64 * raw / 4;
    usize::try_from(limit.max(64 * 1024)).unwrap_or(usize::MAX)
}

/// How many frames after the one asked on a keyframe may come.
pub const KEYFRAME_SLACK: usize = 2;

/// Checks the access units an encoder produced for `expected` (module docs). Units past
/// `expected.frames` (frames given to flush a buffering encoder) are checked for syntax
/// too but not counted.
pub fn check_stream(units: &[Unit<'_>], expected: &Expected) -> Result<StreamReport, CheckFailure> {
    if units.len() < expected.frames {
        return Err(CheckFailure::MissingFrames {
            got: units.len(),
            want: expected.frames,
        });
    }
    let mut checker = UnitChecker::new(expected.width, expected.height);
    let mut keyframes = Vec::new();
    for (index, unit) in units.iter().enumerate() {
        checker.check(*unit)?;
        if nal_units(unit.data)
            .iter()
            .any(|nal| nal_type(nal) == NAL_IDR)
        {
            keyframes.push(index);
        }
    }
    let parameters = &checker.parameters;
    let Some(first_sps) = parameters.seen_sps.first() else {
        return Err(CheckFailure::MissingSps { unit: 0 });
    };
    let cabac = parameters.seen_pps.iter().any(|pps| pps.cabac);
    for sps in &parameters.seen_sps {
        if sps.profile_idc != PROFILE_BASELINE || cabac {
            return Err(CheckFailure::Profile {
                profile_idc: sps.profile_idc,
                cabac,
            });
        }
    }
    let need = minimum_level_idc(
        expected.width,
        expected.height,
        f64::from(expected.fps),
        0,
        false,
    );
    for sps in &parameters.seen_sps {
        let known = LEVEL_LIMITS
            .iter()
            .any(|(level, ..)| *level == sps.level_idc)
            // Level 1b of the High profiles' coding (level_idc 9).
            || sps.level_idc == 9;
        if !known || (need != 0 && sps.level_idc < need) {
            return Err(CheckFailure::Level {
                got: sps.level_idc,
                need,
            });
        }
    }
    let sps = first_sps;
    // At the frame asked on, or within the next [`KEYFRAME_SLACK`]: Microsoft's software
    // encoder makes it one frame late (#888, seen on the Windows CI runner), which a viewer
    // waiting for a keyframe cannot tell from on time.
    for &frame in &expected.keyframes {
        if frame < expected.frames
            && !keyframes
                .iter()
                .any(|index| (frame..=frame + KEYFRAME_SLACK).contains(index))
        {
            return Err(CheckFailure::NoKeyframeOnRequest { frame });
        }
    }
    let counted = &units[..expected.frames];
    let bytes: usize = counted.iter().map(|unit| unit.data.len()).sum();
    let counted_keyframes = keyframes
        .iter()
        .filter(|index| **index < expected.frames)
        .count();
    let limit = size_limit(expected, counted_keyframes);
    if bytes > limit {
        return Err(CheckFailure::Size { bytes, limit });
    }
    Ok(StreamReport {
        profile_idc: sps.profile_idc,
        constraint_flags: sps.constraint_flags,
        level_idc: sps.level_idc,
        width: sps.width,
        height: sps.height,
        units: expected.frames,
        bytes,
        keyframes,
    })
}

/// The largest mean difference of a decoded plane from the pattern, in 8-bit steps. The
/// pattern's cells and bars are flat, so a working encoder at any sensible bitrate stays
/// far below; garbage, a shifted or a wrong picture is far above.
pub const MAX_MEAN_DIFFERENCE: f64 = 12.0;

/// The mean absolute difference of two planes of `width` × `height` bytes.
fn mean_difference(
    a: &[u8],
    a_stride: usize,
    b: &[u8],
    b_stride: usize,
    width: usize,
    height: usize,
) -> Option<f64> {
    let mut total = 0u64;
    for row in 0..height {
        let a = a.get(row * a_stride..row * a_stride + width)?;
        let b = b.get(row * b_stride..row * b_stride + width)?;
        total += a
            .iter()
            .zip(b)
            .map(|(x, y)| u64::from(x.abs_diff(*y)))
            .sum::<u64>();
    }
    Some(total as f64 / (width * height).max(1) as f64)
}

/// Compares decoded pictures with the pattern frames 0, 1, … they encode: each of the
/// expected size, showing its own frame number, and each plane within
/// [`MAX_MEAN_DIFFERENCE`] of the pattern's.
pub fn check_decoded(pictures: &[VideoFrame], expected: &Expected) -> Result<(), CheckFailure> {
    if pictures.len() < expected.frames {
        return Err(CheckFailure::DecodedFrames {
            got: pictures.len(),
            want: expected.frames,
        });
    }
    let pattern = TestPattern::new(expected.width, expected.height);
    for (frame, picture) in pictures.iter().take(expected.frames).enumerate() {
        let bad = |reason: String| CheckFailure::Picture { frame, reason };
        if (picture.width, picture.height) != (expected.width, expected.height) {
            return Err(bad(format!("{}x{}", picture.width, picture.height)));
        }
        let shown = read_counter(picture);
        if shown != u32::try_from(frame).ok() {
            return Err(bad(format!("shows frame {shown:?}")));
        }
        let original = pattern.frame(frame as u32);
        let (
            FrameData::I420 {
                y: py,
                u: pu,
                v: pv,
                strides: ps,
            },
            FrameData::I420 {
                y: oy,
                u: ou,
                v: ov,
                strides: os,
            },
        ) = (&picture.data, &original.data)
        else {
            return Err(bad("not I420".to_owned()));
        };
        let (w, h) = (expected.width as usize, expected.height as usize);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        for (name, (a, a_stride), (b, b_stride), pw, ph) in [
            ("Y", (py, ps[0]), (oy, os[0]), w, h),
            ("U", (pu, ps[1]), (ou, os[1]), cw, ch),
            ("V", (pv, ps[2]), (ov, os[2]), cw, ch),
        ] {
            let difference = mean_difference(a, a_stride as usize, b, b_stride as usize, pw, ph)
                .ok_or_else(|| bad(format!("{name} plane too small")))?;
            if difference > MAX_MEAN_DIFFERENCE {
                return Err(bad(format!(
                    "{name} differs by {difference:.1} on average (at most {MAX_MEAN_DIFFERENCE})"
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
