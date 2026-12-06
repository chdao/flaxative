//! WebP builders written from RFC 9649 (VP8L, the container) and RFC 6386 (VP8) by cosmetics
//! re-check 3, independent of the other tests' builders, so that a shared mistake cannot hide a hole.
#![allow(dead_code, clippy::all, clippy::pedantic)]

#[path = "coeff_probs.rs"]
mod coeff_probs;
use coeff_probs::COEFF_UPDATE_PROBS;

// ---------------------------------------------------------------------------------------------
// RIFF container
// ---------------------------------------------------------------------------------------------

/// A chunk with its pad byte.
pub fn chunk(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = chunk_nopad(tag, payload);
    if payload.len() % 2 == 1 {
        out.push(0);
    }
    out
}

/// A chunk without its pad byte (odd sizes stay odd).
pub fn chunk_nopad(tag: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 9);
    out.extend_from_slice(tag);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// A chunk header declaring `size` followed by `payload` (which may be shorter or longer).
pub fn chunk_declared(tag: &[u8; 4], size: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(tag);
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// "RIFF" size "WEBP" body, with the honest size.
pub fn riff(body: &[u8]) -> Vec<u8> {
    riff_sized(4 + body.len() as u32, body)
}

pub fn riff_sized(size: u32, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 12);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend_from_slice(body);
    out
}

pub fn u24(v: u32) -> [u8; 3] {
    let b = v.to_le_bytes();
    [b[0], b[1], b[2]]
}

pub const ALPHA: u8 = 0x10;
pub const ANIMATION: u8 = 0x02;

pub fn vp8x(flags: u8, w: u32, h: u32) -> Vec<u8> {
    let mut p = vec![flags, 0, 0, 0];
    p.extend_from_slice(&u24(w - 1));
    p.extend_from_slice(&u24(h - 1));
    chunk(b"VP8X", &p)
}

pub fn anim(bg: [u8; 4], loops: u16) -> Vec<u8> {
    let mut p = bg.to_vec();
    p.extend_from_slice(&loops.to_le_bytes());
    chunk(b"ANIM", &p)
}

/// ANMF payload (x, y in pixels, even), without the chunk header.
pub fn anmf_payload(x: u32, y: u32, w: u32, h: u32, dur: u32, flags: u8, sub: &[u8]) -> Vec<u8> {
    let mut p = Vec::new();
    p.extend_from_slice(&u24(x / 2));
    p.extend_from_slice(&u24(y / 2));
    p.extend_from_slice(&u24(w - 1));
    p.extend_from_slice(&u24(h - 1));
    p.extend_from_slice(&u24(dur));
    p.push(flags);
    p.extend_from_slice(sub);
    p
}

pub fn anmf(x: u32, y: u32, w: u32, h: u32, dur: u32, flags: u8, sub: &[u8]) -> Vec<u8> {
    chunk(b"ANMF", &anmf_payload(x, y, w, h, dur, flags, sub))
}

/// ANMF flag bits: bit 1 = do not blend, bit 0 = dispose to background.
pub const NO_BLEND: u8 = 0x02;
pub const DISPOSE: u8 = 0x01;

/// An animated extended file.
pub fn animation(flags: u8, w: u32, h: u32, loops: u16, frames: &[Vec<u8>]) -> Vec<u8> {
    let mut body = vp8x(flags | ANIMATION, w, h);
    body.extend(anim([0, 0, 0, 0], loops));
    for f in frames {
        body.extend_from_slice(f);
    }
    riff(&body)
}

/// An extended still with `chunks` after the VP8X chunk.
pub fn extended_still(flags: u8, w: u32, h: u32, chunks: &[u8]) -> Vec<u8> {
    let mut body = vp8x(flags, w, h);
    body.extend_from_slice(chunks);
    riff(&body)
}

// ---------------------------------------------------------------------------------------------
// VP8: boolean encoder (RFC 6386 section 7.3) and an all-skip key frame
// ---------------------------------------------------------------------------------------------

pub struct BoolEncoder {
    out: Vec<u8>,
    range: u32,
    bottom: u32,
    bit_count: i32,
}

impl BoolEncoder {
    pub fn new() -> Self {
        Self {
            out: Vec::new(),
            range: 255,
            bottom: 0,
            bit_count: 24,
        }
    }

    fn carry(&mut self) {
        let mut i = self.out.len();
        while i > 0 {
            i -= 1;
            if self.out[i] == 255 {
                self.out[i] = 0;
            } else {
                self.out[i] += 1;
                break;
            }
        }
    }

    pub fn put(&mut self, prob: u8, bit: bool) {
        let split = 1 + (((self.range - 1) * u32::from(prob)) >> 8);
        if bit {
            self.bottom = self.bottom.wrapping_add(split);
            self.range -= split;
        } else {
            self.range = split;
        }
        while self.range < 128 {
            self.range <<= 1;
            if self.bottom & (1 << 31) != 0 {
                self.carry();
            }
            self.bottom <<= 1;
            self.bit_count -= 1;
            if self.bit_count == 0 {
                self.out.push((self.bottom >> 24) as u8);
                self.bottom &= (1 << 24) - 1;
                self.bit_count = 8;
            }
        }
    }

    pub fn literal(&mut self, value: u32, bits: u32) {
        for i in (0..bits).rev() {
            self.put(128, (value >> i) & 1 == 1);
        }
    }

    pub fn flag(&mut self, bit: bool) {
        self.put(128, bit);
    }

    /// An optional signed value: flag, magnitude, sign.
    pub fn optional_signed(&mut self, value: i32, bits: u32) {
        if value == 0 {
            self.flag(false);
        } else {
            self.flag(true);
            self.literal(value.unsigned_abs(), bits);
            self.flag(value < 0);
        }
    }

    pub fn finish(mut self) -> Vec<u8> {
        for _ in 0..32 {
            self.put(128, false);
        }
        self.out
    }
}

#[derive(Clone, Debug)]
pub struct Vp8 {
    pub width: u16,
    pub height: u16,
    pub keyframe: bool,
    /// log2 of the token partitions (0..=3).
    pub log2_parts: u8,
    /// Sizes written in the partition size table (n - 1 of them); None = the real sizes.
    pub declared_part_sizes: Option<Vec<u32>>,
    /// Bytes of the token partitions actually present after the size table.
    pub token_bytes: usize,
    /// The first partition size written in the frame tag; None = the real one.
    pub declared_first_size: Option<u32>,
    pub segments: bool,
    pub segment_map: bool,
    pub filter_level: u8,
    pub filter_simple: bool,
    pub lf_adjust: bool,
    /// Macroblocks written (None = all of them).
    pub macroblocks: Option<usize>,
    /// Use B_PRED with 16 sub-modes per macroblock (more first-partition bits).
    pub bpred: bool,
    /// Size scale bits (upper 2 bits of the 16-bit size fields).
    pub scale: u16,
}

impl Vp8 {
    pub fn new(width: u16, height: u16) -> Self {
        Self {
            width,
            height,
            keyframe: true,
            log2_parts: 0,
            declared_part_sizes: None,
            token_bytes: 0,
            declared_first_size: None,
            segments: false,
            segment_map: false,
            filter_level: 0,
            filter_simple: false,
            lf_adjust: false,
            macroblocks: None,
            bpred: false,
            scale: 0,
        }
    }

    /// The VP8 bitstream (a VP8 chunk's payload): every macroblock DC-predicted and skipped.
    pub fn build(&self) -> Vec<u8> {
        let mut e = BoolEncoder::new();
        if self.keyframe {
            e.literal(0, 1); // colour space
            e.literal(0, 1); // clamping
        }
        e.flag(self.segments);
        if self.segments {
            e.flag(self.segment_map); // update map
            e.flag(true); // update data
            e.flag(true); // absolute values
            for i in 0..4 {
                e.optional_signed(10 * i, 7);
            }
            for i in 0..4 {
                e.optional_signed(5 * i, 6);
            }
            if self.segment_map {
                for _ in 0..3 {
                    e.flag(true);
                    e.literal(128, 8);
                }
            }
        }
        e.flag(self.filter_simple);
        e.literal(u32::from(self.filter_level), 6);
        e.literal(3, 3); // sharpness
        e.flag(self.lf_adjust);
        if self.lf_adjust {
            e.flag(true); // update
            for _ in 0..8 {
                e.flag(true);
                e.literal(7, 6);
                e.flag(true);
            }
        }
        e.literal(u32::from(self.log2_parts), 2);
        e.literal(40, 7); // y ac qi
        for _ in 0..5 {
            e.optional_signed(0, 4);
        }
        if !self.keyframe {
            // refresh golden, refresh altref, ... (the decoder refuses interframes here)
            e.flag(true);
            e.flag(true);
        }
        e.literal(0, 1); // refresh entropy probs
        for i in 0..4 {
            for j in 0..8 {
                for k in 0..3 {
                    for l in 0..11 {
                        e.put(COEFF_UPDATE_PROBS[i][j][k][l], false);
                    }
                }
            }
        }
        e.literal(1, 1); // mb_no_coeff_skip
        e.literal(1, 8); // prob_skip_false = 1: "skipped" is nearly free
        let mbw = usize::from(self.width).div_ceil(16);
        let mbh = usize::from(self.height).div_ceil(16);
        let count = self.macroblocks.unwrap_or(mbw * mbh);
        for m in 0..count {
            if self.segments && self.segment_map {
                // segment id tree, probs 128: id m % 4
                let id = (m % 4) as u32;
                e.put(128, id >= 2);
                e.put(128, id & 1 == 1);
            }
            e.put(1, true); // skipped
            if self.bpred {
                e.put(145, false); // B_PRED
                for _ in 0..16 {
                    // B_DC_PRED is the first leaf: bit 0 at the first node (prob varies; any
                    // prob encodes it, the decoder reads it with its own)
                    e.put(120, false);
                }
            } else {
                e.put(145, true);
                e.put(156, false);
                e.put(163, false); // DC_PRED
            }
            e.put(142, false); // chroma DC_PRED
        }
        let first = e.finish();
        let n = 1usize << self.log2_parts;
        let first_size = self.declared_first_size.unwrap_or(first.len() as u32);
        let tag = (first_size << 5) | (1 << 4) | u32::from(!self.keyframe);
        let mut out = Vec::new();
        out.extend_from_slice(&u24(tag));
        if self.keyframe {
            out.extend_from_slice(&[0x9d, 0x01, 0x2a]);
            out.extend_from_slice(&(self.width | (self.scale << 14)).to_le_bytes());
            out.extend_from_slice(&(self.height | (self.scale << 14)).to_le_bytes());
        }
        out.extend_from_slice(&first);
        let per = if n > 1 { self.token_bytes / n } else { 0 };
        if n > 1 {
            for i in 0..n - 1 {
                let size = match &self.declared_part_sizes {
                    Some(s) => s[i],
                    None => per as u32,
                };
                out.extend_from_slice(&u24(size));
            }
        }
        out.extend(std::iter::repeat(0u8).take(self.token_bytes));
        out
    }
}

/// A VP8 chunk.
pub fn vp8_chunk(v: &Vp8) -> Vec<u8> {
    chunk(b"VP8 ", &v.build())
}

// ---------------------------------------------------------------------------------------------
// VP8L: bit writer, prefix codes, images (RFC 9649 section 3)
// ---------------------------------------------------------------------------------------------

pub const CODE_LENGTH_ORDER: [usize; 19] = [
    17, 18, 0, 1, 2, 3, 4, 5, 16, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15,
];

#[derive(Default)]
pub struct Bits {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bits {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn put(&mut self, value: u32, bits: u32) {
        debug_assert!(bits <= 32);
        if bits == 0 {
            return;
        }
        self.acc |= (u64::from(value) & ((1u64 << bits) - 1)) << self.n;
        self.n += bits;
        while self.n >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.n -= 8;
        }
    }
    pub fn len_bytes(&self) -> usize {
        self.out.len()
    }
    pub fn finish(mut self) -> Vec<u8> {
        if self.n > 0 {
            self.out.push(self.acc as u8);
        }
        // the decoder's bit reader may read ahead
        self.out.extend_from_slice(&[0; 8]);
        self.out
    }
}

fn reverse(code: u32, len: u32) -> u32 {
    let mut r = 0;
    for i in 0..len {
        if code & (1 << i) != 0 {
            r |= 1 << (len - 1 - i);
        }
    }
    r
}

/// Canonical codes (code, length) of `lengths`, as RFC 9649 / deflate assign them.
pub fn canonical(lengths: &[u16]) -> Vec<(u32, u32)> {
    let max = *lengths.iter().max().unwrap_or(&0) as usize;
    let mut count = vec![0u32; max + 2];
    for &l in lengths {
        if l > 0 {
            count[l as usize] += 1;
        }
    }
    let mut next = vec![0u32; max + 2];
    let mut code = 0;
    for len in 1..=max {
        code = (code + count[len - 1]) << 1;
        if len == 1 {
            code = 0;
        }
        next[len] = code;
    }
    // recompute like deflate: code = (code + bl_count[bits-1]) << 1 with bl_count[0] = 0
    let mut code = 0u32;
    let mut next2 = vec![0u32; max + 2];
    for bits in 1..=max {
        let prev = if bits >= 2 { count[bits - 1] } else { 0 };
        code = (code + prev) << 1;
        next2[bits] = code;
    }
    let _ = next;
    lengths
        .iter()
        .map(|&l| {
            if l == 0 {
                (0, 0)
            } else {
                let c = next2[l as usize];
                next2[l as usize] += 1;
                (c, u32::from(l))
            }
        })
        .collect()
}

/// A prefix code as written and as used to write symbols.
#[derive(Clone, Debug)]
pub enum Code {
    /// Simple code, one symbol: no bits per symbol.
    Single(u16),
    /// Simple code, two symbols (both < 256): one bit per symbol.
    Two(u16, u16),
    /// Normal code with these lengths (the rest of the alphabet zero, via max_symbol). The
    /// code-length code is 16 symbols of 4 bits.
    Lengths(Vec<u16>),
    /// Normal code: the first `count` symbols at length 8 (count must be 256), from a code-length
    /// code with one symbol (no bits per length).
    Flat8,
    /// Raw: write these lengths with a code-length code whose lengths are given (may be
    /// over-subscribed or incomplete on purpose); not usable to write symbols.
    Raw {
        clc: [u16; 19],
        lengths: Vec<u16>,
        max_symbol: Option<u16>,
    },
}

impl Code {
    fn lengths(&self, alphabet: u16) -> Vec<u16> {
        match self {
            Code::Lengths(l) => l.clone(),
            Code::Flat8 => vec![8; 256],
            _ => vec![0; alphabet as usize],
        }
    }
}

fn max_symbol_field(b: &mut Bits, count: usize, alphabet: u16) {
    if count < alphabet as usize {
        b.put(1, 1);
        let v = (count - 2) as u32;
        let need = 32 - v.leading_zeros().min(32);
        let mut k = 0;
        while 2 + 2 * k < need.max(2) {
            k += 1;
        }
        b.put(k, 3);
        b.put(v, 2 + 2 * k);
    } else {
        b.put(0, 1);
    }
}

pub fn write_code(b: &mut Bits, code: &Code, alphabet: u16) {
    match code {
        Code::Single(s) => {
            b.put(1, 1);
            b.put(0, 1);
            if *s < 2 {
                b.put(0, 1);
                b.put(u32::from(*s), 1);
            } else {
                b.put(1, 1);
                b.put(u32::from(*s), 8);
            }
        }
        Code::Two(s0, s1) => {
            b.put(1, 1);
            b.put(1, 1);
            b.put(1, 1);
            b.put(u32::from(*s0), 8);
            b.put(u32::from(*s1), 8);
        }
        Code::Lengths(lengths) => {
            b.put(0, 1);
            b.put(15, 4);
            for &sym in &CODE_LENGTH_ORDER {
                b.put(if sym < 16 { 4 } else { 0 }, 3);
            }
            max_symbol_field(b, lengths.len(), alphabet);
            for &l in lengths {
                b.put(reverse(u32::from(l), 4), 4);
            }
        }
        Code::Flat8 => {
            b.put(0, 1);
            b.put(8, 4); // 12 code-length code lengths
            for &sym in &CODE_LENGTH_ORDER[..12] {
                b.put(if sym == 8 { 1 } else { 0 }, 3);
            }
            max_symbol_field(b, 256, alphabet);
        }
        Code::Raw {
            clc,
            lengths,
            max_symbol,
        } => {
            b.put(0, 1);
            b.put(15, 4);
            for &sym in &CODE_LENGTH_ORDER {
                b.put(u32::from(clc[sym]), 3);
            }
            let codes = canonical(&clc[..]);
            match max_symbol {
                Some(m) => max_symbol_field(b, *m as usize, alphabet),
                None => b.put(0, 1),
            }
            for &l in lengths {
                let (c, len) = codes[l as usize];
                b.put(reverse(c, len), len);
            }
        }
    }
}

/// The five codes of one group, with what is needed to write symbols.
#[derive(Clone, Debug)]
pub struct Group {
    pub codes: [Code; 5],
}

impl Group {
    pub fn single(g: u16, r: u16, bl: u16, a: u16) -> Self {
        Group {
            codes: [
                Code::Single(g),
                Code::Single(r),
                Code::Single(bl),
                Code::Single(a),
                Code::Single(0),
            ],
        }
    }
}

pub fn alphabets(cache_bits: u32) -> [u16; 5] {
    let cache = if cache_bits > 0 {
        1u16 << cache_bits
    } else {
        0
    };
    [256 + 24 + cache, 256, 256, 256, 40]
}

pub fn write_group(b: &mut Bits, g: &Group, cache_bits: u32) {
    let a = alphabets(cache_bits);
    for i in 0..5 {
        write_code(b, &g.codes[i], a[i]);
    }
}

/// Writes symbol `s` with code `c`.
pub fn emit(b: &mut Bits, c: &Code, s: u16, alphabet: u16) {
    match c {
        Code::Single(_) => {}
        Code::Two(s0, _) => b.put(u32::from(s != *s0), 1),
        // canonical codes of 256 symbols at length 8: symbol s has code s
        Code::Flat8 => b.put(reverse(u32::from(s), 8), 8),
        _ => {
            let codes = canonical(&c.lengths(alphabet));
            let (code, len) = codes[s as usize];
            assert!(len > 0, "symbol {s} has no code");
            b.put(reverse(code, len), len);
        }
    }
}

pub fn literal(b: &mut Bits, g: &Group, cache_bits: u32, px: [u8; 4]) {
    let a = alphabets(cache_bits);
    let [r, gr, bl, al] = px;
    emit(b, &g.codes[0], u16::from(gr), a[0]);
    emit(b, &g.codes[1], u16::from(r), a[1]);
    emit(b, &g.codes[2], u16::from(bl), a[2]);
    emit(b, &g.codes[3], u16::from(al), a[3]);
}

/// A prefix code value (length or distance) to (prefix, extra bits count, extra value).
pub fn prefix_of(value: u32) -> (u16, u32, u32) {
    // value >= 1
    if value <= 4 {
        return ((value - 1) as u16, 0, 0);
    }
    let v = value - 1;
    let highest = 31 - v.leading_zeros();
    let second = (v >> (highest - 1)) & 1;
    let extra = highest - 1;
    let prefix = 2 * highest + second;
    (prefix as u16, extra, v & ((1 << extra) - 1))
}

/// Writes a backward reference: length and distance code (a "distance code" value, plane-coded:
/// value > 120 means a linear distance of value - 120).
pub fn backref(b: &mut Bits, g: &Group, cache_bits: u32, length: u32, dist_code: u32) {
    let a = alphabets(cache_bits);
    let (lp, le, lv) = prefix_of(length);
    emit(b, &g.codes[0], 256 + lp, a[0]);
    b.put(lv, le);
    let (dp, de, dv) = prefix_of(dist_code);
    emit(b, &g.codes[4], dp, a[4]);
    b.put(dv, de);
}

/// A sub-image stream (transform data, colour table, entropy image): no colour cache, one
/// group, and `pixels` written as literals (each must have a code in `group`).
pub fn sub_image(b: &mut Bits, group: &Group, pixels: &[[u8; 4]]) {
    b.put(0, 1); // no colour cache
    write_group(b, group, 0);
    for &p in pixels {
        literal(b, group, 0, p);
    }
}

pub fn vp8l_header(b: &mut Bits, w: u32, h: u32, alpha: bool) {
    b.put(0x2f, 8);
    b.put(w - 1, 14);
    b.put(h - 1, 14);
    b.put(u32::from(alpha), 1);
    b.put(0, 3);
}

/// A VP8L file body (chunk payload) of a uniform colour from single-symbol codes: no bits per
/// pixel, so any size is a few bytes.
pub fn vp8l_uniform(w: u32, h: u32, px: [u8; 4]) -> Vec<u8> {
    let mut b = Bits::new();
    vp8l_header(&mut b, w, h, px[3] != 255);
    b.put(0, 1); // no transform
    b.put(0, 1); // no colour cache
    b.put(0, 1); // no meta image
    let [r, g, bl, a] = px;
    write_group(
        &mut b,
        &Group::single(u16::from(g), u16::from(r), u16::from(bl), u16::from(a)),
        0,
    );
    b.finish()
}

/// The lossless payload of an ALPH chunk (no header byte) of a uniform alpha.
pub fn alph_lossless_uniform(alpha: u8) -> Vec<u8> {
    let mut b = Bits::new();
    b.put(0, 1); // no transform
    b.put(0, 1); // no colour cache
    b.put(0, 1); // no meta image
    write_group(&mut b, &Group::single(u16::from(alpha), 0, 0, 0), 0);
    b.finish()
}

/// A deep code: lengths 1, 2, ..., 9, 10, 10 for symbols 0..11 (a complete code whose table is
/// 1024 entries).
pub fn deep_lengths() -> Vec<u16> {
    let mut l: Vec<u16> = (1..=10).collect();
    l.push(10);
    l
}

/// A complete code over the whole alphabet with maximal (15) lengths where possible: big table
/// and big tree. `count` symbols: lengths 1..=k then the rest of the Kraft budget at 15.
pub fn widest_lengths(count: usize) -> Vec<u16> {
    // 1, 2, ..., 9 use 1 - 2^-9; the rest 2^-9 = 64 codes of 15 bits.
    let mut l: Vec<u16> = (1..=9).collect();
    l.extend(std::iter::repeat(15).take(64));
    assert!(l.len() <= count);
    l
}

/// The main-image group with deep codes in every one of its five codes (green over 11 symbols,
/// red, blue, alpha over 11, distance over 11).
pub fn deep_group() -> Group {
    let d = Code::Lengths(deep_lengths());
    Group {
        codes: [d.clone(), d.clone(), d.clone(), d.clone(), d],
    }
}

/// The entropy-image group: green and red flat 8-bit codes (any group index), blue and alpha
/// single.
pub fn entropy_group() -> Group {
    Group {
        codes: [
            Code::Flat8,
            Code::Flat8,
            Code::Single(0),
            Code::Single(0),
            Code::Single(0),
        ],
    }
}

/// A VP8L image (header included when `header` is Some((w, h))) whose meta image names
/// `groups` distinct groups (indices spread over 0..65536 with `stride`), each a deep group,
/// over a main image of `w` x `h` with meta bits `bits`. The main-image pixels are written as
/// literals of group-specific codes only when `pixels` is true; otherwise the stream ends after
/// the codes (decoders that run out of budget never get there).
pub fn many_groups(
    w: u32,
    h: u32,
    bits: u32,
    groups: u32,
    stride: u32,
    header: bool,
    pixels: bool,
) -> Vec<u8> {
    let mut b = Bits::new();
    if header {
        vp8l_header(&mut b, w, h, true);
    }
    b.put(0, 1); // no transform
    b.put(0, 1); // no colour cache
    b.put(1, 1); // meta image
    b.put(bits - 2, 3);
    let ew = w.div_ceil(1 << bits);
    let eh = h.div_ceil(1 << bits);
    let mut entropy = Vec::new();
    for i in 0..ew * eh {
        let idx = ((i % groups) * stride) & 0xffff;
        entropy.push([(idx >> 8) as u8, (idx & 0xff) as u8, 0, 0]);
    }
    sub_image(&mut b, &entropy_group(), &entropy);
    let max_index = entropy
        .iter()
        .map(|p| (u32::from(p[0]) << 8) | u32::from(p[1]))
        .max()
        .unwrap();
    let dg = deep_group();
    let sg = Group::single(0, 0, 0, 255);
    let mut used = std::collections::HashSet::new();
    for p in &entropy {
        used.insert((u32::from(p[0]) << 8) | u32::from(p[1]));
    }
    for gi in 0..=max_index {
        // the groups named carry deep codes; the others single codes
        if used.contains(&gi) {
            write_group(&mut b, &dg, 0);
        } else {
            write_group(&mut b, &sg, 0);
        }
    }
    if pixels {
        // every pixel a literal (0..10 values), in its block's group
        for y in 0..h {
            for x in 0..w {
                let e = entropy[((y >> bits) * ew + (x >> bits)) as usize];
                let gi = (u32::from(e[0]) << 8) | u32::from(e[1]);
                let g = if used.contains(&gi) { &dg } else { &sg };
                literal(
                    &mut b,
                    g,
                    0,
                    [((x + y) % 11) as u8, (x % 11) as u8, (y % 11) as u8, 10],
                );
            }
        }
    }
    b.finish()
}

/// A VP8L image with every transform at `size_bits` (predictor, colour, subtract green, colour
/// indexing with `palette` entries), colour cache `cache_bits`, and pixels: palette indices.
pub fn all_transforms(w: u32, h: u32, size_bits: u32, palette: u32, cache_bits: u32) -> Vec<u8> {
    let mut b = Bits::new();
    vp8l_header(&mut b, w, h, true);
    let bw = w.div_ceil(1 << size_bits);
    let bh = h.div_ceil(1 << size_bits);
    // predictor: every block mode 11 (select)
    b.put(1, 1);
    b.put(0, 2);
    b.put(size_bits - 2, 3);
    sub_image(
        &mut b,
        &Group::single(11, 0, 0, 0),
        &vec![[0, 11, 0, 0]; (bw * bh) as usize],
    );
    // colour transform
    b.put(1, 1);
    b.put(1, 2);
    b.put(size_bits - 2, 3);
    sub_image(
        &mut b,
        &Group::single(3, 5, 7, 0),
        &vec![[5, 3, 7, 0]; (bw * bh) as usize],
    );
    // subtract green
    b.put(1, 1);
    b.put(2, 2);
    // colour indexing
    b.put(1, 1);
    b.put(3, 2);
    b.put(palette - 1, 8);
    let pal = Group {
        codes: [
            Code::Flat8,
            Code::Flat8,
            Code::Flat8,
            Code::Flat8,
            Code::Single(0),
        ],
    };
    let entries: Vec<[u8; 4]> = (0..palette)
        .map(|i| [i as u8, (i * 3) as u8, (i * 7) as u8, 1])
        .collect();
    sub_image(&mut b, &pal, &entries);
    b.put(0, 1); // end of transforms
    let packed_w = match palette {
        0..=2 => w.div_ceil(8),
        3..=4 => w.div_ceil(4),
        5..=16 => w.div_ceil(2),
        _ => w,
    };
    // main image of packed_w x h
    if cache_bits > 0 {
        b.put(1, 1);
        b.put(cache_bits, 4);
    } else {
        b.put(0, 1);
    }
    b.put(0, 1); // no meta
    let g = Group {
        codes: [
            Code::Flat8,
            Code::Single(0),
            Code::Single(0),
            Code::Single(0),
            Code::Single(0),
        ],
    };
    write_group(&mut b, &g, cache_bits);
    for i in 0..packed_w * h {
        literal(&mut b, &g, cache_bits, [0, (i % 251) as u8, 0, 0]);
    }
    b.finish()
}

/// A VP8L image whose meta image names `groups` groups spread over the 16-bit index space with
/// `stride` (index = (i * stride + offset) & 0xffff), each named group a distinct colour (single
/// codes; every third one a two-symbol code so pixels take bits), unnamed groups grey. A wrong
/// renumbering shows as wrong colours. With `alpha_chunk` the header is left out (ALPH payload).
pub fn colour_groups(
    w: u32,
    h: u32,
    bits: u32,
    groups: u32,
    stride: u32,
    offset: u32,
    alpha_chunk: bool,
) -> Vec<u8> {
    let mut b = Bits::new();
    if !alpha_chunk {
        vp8l_header(&mut b, w, h, true);
    }
    b.put(0, 1);
    b.put(0, 1);
    b.put(1, 1);
    b.put(bits - 2, 3);
    let ew = w.div_ceil(1 << bits);
    let eh = h.div_ceil(1 << bits);
    let mut entropy = Vec::new();
    for i in 0..ew * eh {
        let idx = ((i % groups) * stride + offset) & 0xffff;
        entropy.push([(idx >> 8) as u8, (idx & 0xff) as u8, 0, 0]);
    }
    sub_image(&mut b, &entropy_group(), &entropy);
    let max_index = entropy
        .iter()
        .map(|p| (u32::from(p[0]) << 8) | u32::from(p[1]))
        .max()
        .unwrap();
    let mut used = std::collections::HashSet::new();
    for p in &entropy {
        used.insert((u32::from(p[0]) << 8) | u32::from(p[1]));
    }
    let group_of = |gi: u32| -> Group {
        if used.contains(&gi) {
            let g = (gi & 0xff) as u16;
            let r = (gi >> 8) as u16;
            if gi % 3 == 0 {
                Group {
                    codes: [
                        Code::Two(g, (g + 1) % 256),
                        Code::Single(r),
                        Code::Two(7, 9),
                        Code::Single(255),
                        Code::Single(0),
                    ],
                }
            } else {
                Group::single(g, r, (gi % 251) as u16, 255)
            }
        } else {
            Group::single(0xEE, 0xEE, 0xEE, 0x11)
        }
    };
    let all: Vec<Group> = (0..=max_index).map(group_of).collect();
    for g in &all {
        write_group(&mut b, g, 0);
    }
    for y in 0..h {
        for x in 0..w {
            let e = entropy[((y >> bits) * ew + (x >> bits)) as usize];
            let gi = (u32::from(e[0]) << 8) | u32::from(e[1]);
            let g = &all[gi as usize];
            let gs = match &g.codes[0] {
                Code::Two(a, c) => {
                    if (x ^ y) & 1 == 0 {
                        *a
                    } else {
                        *c
                    }
                }
                Code::Single(a) => *a,
                _ => 0,
            };
            let bs = match &g.codes[2] {
                Code::Two(a, c) => {
                    if x % 3 == 0 {
                        *a
                    } else {
                        *c
                    }
                }
                Code::Single(a) => *a,
                _ => 0,
            };
            let rs = match &g.codes[1] {
                Code::Single(a) => *a,
                _ => 0,
            };
            literal(&mut b, g, 0, [rs as u8, gs as u8, bs as u8, 255]);
        }
    }
    b.finish()
}
