//! The hostile cases of cosmetics re-check 3, built with `builders.rs`: every layout of re-checks 1 to 3 (and the "f:" ones, which fill a budget or a canvas).
#![allow(dead_code, clippy::all)]
use super::builders::*;

pub fn hostile_cases() -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<(String, Vec<u8>)> = Vec::new();
    let mut lying = Vp8::new(16383, 16383);
    lying.token_bytes = 16;
    let lying_vp8 = lying.build();
    // recheck 1: VP8X still 640x128 with a lying VP8; ANMF 64x64 with a lying VP8
    v.push((
        "r1 still 640x128, VP8 says 16383^2".into(),
        extended_still(0, 640, 128, &chunk(b"VP8 ", &lying_vp8)),
    ));
    v.push((
        "r1 anim 640x128, ANMF 64x64 VP8 says 16383^2".into(),
        animation(
            0,
            640,
            128,
            0,
            &[
                anmf(0, 0, 64, 64, 100, 0, &chunk(b"VP8 ", &lying_vp8)),
                anmf(0, 0, 64, 64, 100, 0, &chunk(b"VP8 ", &lying_vp8)),
            ],
        ),
    ));
    let lying_l = vp8l_uniform(16384, 16384, [1, 2, 3, 4]);
    v.push((
        "r1 still 640x128, VP8L says 16384^2".into(),
        extended_still(ALPHA, 640, 128, &chunk(b"VP8L", &lying_l)),
    ));
    v.push((
        "r1 anim ANMF 64x64 VP8L says 16384^2".into(),
        animation(
            ALPHA,
            640,
            128,
            0,
            &[
                anmf(0, 0, 64, 64, 100, 0, &chunk(b"VP8L", &lying_l)),
                anmf(0, 0, 64, 64, 100, 0, &chunk(b"VP8L", &lying_l)),
            ],
        ),
    ));
    // ALPH then lying VP8 in a frame
    let mut alph = vec![0x00u8];
    alph.extend(vec![255u8; 64 * 64]);
    let mut sub = chunk(b"ALPH", &alph);
    sub.extend(chunk(b"VP8 ", &lying_vp8));
    v.push((
        "r1 anim ALPH + VP8 says 16383^2".into(),
        animation(
            ALPHA,
            640,
            128,
            0,
            &[
                anmf(0, 0, 64, 64, 100, 0, &sub),
                anmf(0, 0, 64, 64, 100, 0, &sub),
            ],
        ),
    ));
    // ALPH then VP8L (tag not VP8) in a frame
    let mut sub2 = chunk(b"ALPH", &alph);
    sub2.extend(chunk(b"VP8L", &lying_l));
    v.push((
        "anim ALPH + VP8L".into(),
        animation(
            ALPHA,
            640,
            128,
            0,
            &[
                anmf(0, 0, 64, 64, 100, 0, &sub2),
                anmf(0, 0, 64, 64, 100, 0, &sub2),
            ],
        ),
    ));

    // recheck 2 finding 1: a VP8 chunk after the RIFF end (still); an ANMF after it (animated)
    {
        let mut body = vp8x(0, 640, 128);
        let size = 4 + body.len() as u32;
        body.extend(chunk(b"VP8 ", &lying_vp8));
        v.push((
            "r2.1 still, VP8 after RIFF end".into(),
            riff_sized(size, &body),
        ));
        // VP8X declared 18 bytes: the published decoder's over-read reaches further
        let mut p = vec![0u8, 0, 0, 0];
        p.extend_from_slice(&u24(639));
        p.extend_from_slice(&u24(127));
        p.extend_from_slice(&[0; 8]);
        let mut body = chunk(b"VP8X", &p);
        let size = 4 + body.len() as u32;
        body.extend(chunk(b"VP8 ", &lying_vp8));
        v.push((
            "r2.1 still, VP8X of 18, VP8 after RIFF end".into(),
            riff_sized(size, &body),
        ));
        let mut body = vp8x(ANIMATION, 640, 128);
        body.extend(anim([0; 4], 0));
        body.extend(anmf(
            0,
            0,
            64,
            64,
            100,
            0,
            &vp8_chunk(&{
                let mut s = Vp8::new(64, 64);
                s.token_bytes = 16;
                s
            }),
        ));
        let size = 4 + body.len() as u32;
        body.extend(anmf(0, 0, 64, 64, 100, 0, &chunk(b"VP8 ", &lying_vp8)));
        v.push((
            "r2.1 anim, ANMF after RIFF end".into(),
            riff_sized(size, &body),
        ));
    }
    // recheck 2 finding 2: odd ANMF, read_frame stepping without the pad
    {
        let mut honest = Vp8::new(64, 64);
        honest.token_bytes = 17;
        let mut hb = honest.build();
        if hb.len() % 2 == 0 {
            hb.push(0);
        }
        // ANMF #1 odd size: header + VP8 sub-chunk of odd size, no pad on the sub-chunk
        let mut sub = chunk(b"VP8 ", &hb);
        sub.push(0x55); // one trailing byte: the ANMF is odd-sized, as in re-check 2
        let p1 = anmf_payload(0, 0, 64, 64, 100, 0, &sub);
        assert!(p1.len() % 2 == 1);
        let mut body = vp8x(ANIMATION, 640, 128);
        body.extend(anim([0; 4], 0));
        body.extend(chunk_nopad(b"ANMF", &p1));
        // at E: what read_frame (published) reads as frame 2
        let mut hidden = Vec::new();
        hidden.extend_from_slice(b"ANMF");
        hidden.extend_from_slice(&0x0800_0000u32.to_le_bytes());
        hidden.extend_from_slice(&anmf_payload(0, 0, 64, 64, 100, 0, &[])[..16]);
        let mut lie = Vp8::new(16383, 16383);
        lie.token_bytes = 16;
        hidden.extend(chunk(b"VP8 ", &lie.build()));
        // the rounded walk at E+1 sees tag "NMF\0" and size bytes 00 00 08 + x low byte (0):
        // 0x00080000; pad the hidden region to that
        let unknown_size = 0x0008_0000usize;
        let region_len = 1 + 8 + unknown_size; // from E: pad byte position + header + payload
        hidden.resize(region_len - 1 + 1, 0);
        body.extend(&hidden[..]);
        while body.len() % 2 == 1 {
            body.push(0);
        }
        body.extend(anmf(0, 0, 64, 64, 100, 0, &chunk(b"VP8 ", &hb)));
        v.push(("r2.2 odd ANMF step".into(), riff(&body)));
    }
    // recheck 2 finding 3: many meta groups
    v.push((
        "r2.3 VP8L 640x128 65536 groups (bits 2)".into(),
        riff(&chunk(
            b"VP8L",
            &many_groups(640, 128, 2, 5120, 12, true, false),
        )),
    ));
    v.push((
        "r2.3 VP8L 1024x1024 65536 groups".into(),
        riff(&chunk(
            b"VP8L",
            &many_groups(1024, 1024, 2, 65536, 1, true, false),
        )),
    ));
    v.push((
        "VP8L 64x64 meta 1px naming group 999".into(),
        riff(&chunk(b"VP8L", &{
            let mut b = Bits::new();
            vp8l_header(&mut b, 64, 64, true);
            b.put(0, 1);
            b.put(0, 1);
            b.put(1, 1);
            b.put(9 - 2, 3); // 1 entropy pixel
            sub_image(&mut b, &entropy_group(), &[[3, 231, 0, 0]]); // group 999
            let dg = deep_group();
            for _ in 0..1000 {
                write_group(&mut b, &dg, 0);
            }
            for i in 0..64 * 64u32 {
                literal(&mut b, &dg, 0, [(i % 11) as u8, 1, 2, 3]);
            }
            b.finish()
        })),
    ));
    v.push((
        "VP8L 640x128 groups 0..=999 all used, with pixels".into(),
        riff(&chunk(
            b"VP8L",
            &many_groups(640, 128, 2, 1000, 1, true, true),
        )),
    ));
    {
        let mut a = vec![0x01u8]; // lossless, no filter
        a.extend(many_groups(640, 128, 2, 5120, 12, false, false));
        let mut sub = chunk(b"ALPH", &a);
        sub.extend(vp8_chunk(&{
            let mut s = Vp8::new(640, 128);
            s.token_bytes = 16;
            s
        }));
        v.push((
            "r2.3 still ALPH lossless many groups".into(),
            extended_still(ALPHA, 640, 128, &sub),
        ));
    }
    // renumbering: > 1000 groups, > pixels, sparse indices, in VP8L stills, frames and ALPH
    for (w, h, bits, groups, stride, offset) in [
        (256u32, 256u32, 2u32, 4096u32, 16u32, 0u32),
        (256, 256, 2, 4096, 1, 61000),
        (64, 64, 2, 256, 251, 7),
        (8, 8, 2, 4, 9000, 3),
        (16, 16, 3, 4, 700, 0),
        (1024, 64, 2, 2000, 31, 5),
        (640, 128, 3, 1280, 37, 1),
    ] {
        let img = colour_groups(w, h, bits, groups, stride, offset, false);
        v.push((
            format!("renumber {w}x{h} bits {bits} groups {groups} stride {stride} off {offset}"),
            riff(&chunk(b"VP8L", &img)),
        ));
        v.push((
            format!("renumber anim {w}x{h} groups {groups} stride {stride}"),
            animation(
                ALPHA,
                w,
                h,
                0,
                &[
                    anmf(0, 0, w, h, 50, 0, &chunk(b"VP8L", &img)),
                    anmf(0, 0, w, h, 50, NO_BLEND, &chunk(b"VP8L", &img)),
                ],
            ),
        ));
        let mut a = vec![0x01u8];
        a.extend(colour_groups(w, h, bits, groups, stride, offset, true));
        let mut sub = chunk(b"ALPH", &a);
        sub.extend(vp8_chunk(&{
            let mut s = Vp8::new(w as u16, h as u16);
            s.token_bytes = 16;
            s
        }));
        v.push((
            format!("renumber ALPH {w}x{h} groups {groups} stride {stride}"),
            extended_still(ALPHA, w, h, &sub),
        ));
    }
    // recheck 2 finding 7 / (b): partitions
    for (name, f) in [
        ("vp8 8 partitions declared 16 MiB each", {
            let mut s = Vp8::new(64, 64);
            s.log2_parts = 3;
            s.declared_part_sizes = Some(vec![0xFF_FFFF; 7]);
            s.token_bytes = 64;
            s
        }),
        ("vp8 8 partitions honest", {
            let mut s = Vp8::new(64, 64);
            s.log2_parts = 3;
            s.token_bytes = 64;
            s
        }),
        ("vp8 first partition claims 512 KiB", {
            let mut s = Vp8::new(64, 64);
            s.declared_first_size = Some(0x7FFFF);
            s.token_bytes = 16;
            s
        }),
        ("vp8 segments + map + lf adjust + filter", {
            let mut s = Vp8::new(640, 128);
            s.segments = true;
            s.segment_map = true;
            s.lf_adjust = true;
            s.filter_level = 40;
            s.token_bytes = 16;
            s
        }),
        ("vp8 interframe (golden/altref)", {
            let mut s = Vp8::new(64, 64);
            s.keyframe = false;
            s.token_bytes = 16;
            s
        }),
        ("vp8 scale bits set", {
            let mut s = Vp8::new(64, 64);
            s.scale = 3;
            s.token_bytes = 16;
            s
        }),
        ("vp8 fewer macroblocks than the frame", {
            let mut s = Vp8::new(640, 128);
            s.macroblocks = Some(10);
            s.token_bytes = 16;
            s
        }),
    ] {
        let bs = f.build();
        v.push((format!("{name} (simple)"), riff(&chunk(b"VP8 ", &bs))));
        v.push((
            format!("{name} (in ANMF)"),
            animation(
                0,
                640,
                128,
                0,
                &[
                    anmf(
                        0,
                        0,
                        f.width as u32,
                        f.height as u32,
                        50,
                        0,
                        &chunk(b"VP8 ", &bs),
                    ),
                    anmf(
                        0,
                        0,
                        f.width as u32,
                        f.height as u32,
                        50,
                        0,
                        &chunk(b"VP8 ", &bs),
                    ),
                ],
            ),
        ));
    }
    // the last partition is read with read_to_end before it is charged
    v.push((
        "vp8 64x64 with a 30 MiB last partition".into(),
        riff(&chunk(b"VP8 ", &{
            let mut s = Vp8::new(64, 64);
            s.token_bytes = 30 << 20;
            s.build()
        })),
    ));
    // metadata chunks the size of the body
    v.push((
        "vp8x still with 30 MiB ICCP and EXIF".into(),
        extended_still(0x20 | 0x08, 64, 64, &{
            let mut c = chunk(b"ICCP", &vec![0u8; 15 << 20]);
            c.extend(chunk(b"EXIF", &vec![0u8; 15 << 20]));
            c.extend(vp8_chunk(&{
                let mut s = Vp8::new(64, 64);
                s.token_bytes = 16;
                s
            }));
            c
        }),
    ));
    // (c) VP8L transforms
    for (bits, pal, cache) in [
        (2, 256, 11),
        (9, 256, 11),
        (2, 2, 0),
        (2, 16, 1),
        (9, 3, 11),
    ] {
        v.push((
            format!("vp8l all transforms bits {bits} palette {pal} cache {cache} 640x128"),
            riff(&chunk(b"VP8L", &all_transforms(640, 128, bits, pal, cache))),
        ));
    }
    v.push((
        "vp8l all transforms bits 2 pal 256 cache 11, 4096x4096".into(),
        riff(&chunk(b"VP8L", &all_transforms(4096, 4096, 2, 256, 11))),
    ));
    // backward references at the end of the image
    for (len, dist, name) in [
        (4096u32, 1u32 + 120, "len 4096 past end"),
        (8, 1_000_000 + 120, "dist past start"),
        (1, 0x7FFFF + 120, "huge dist"),
        (4096, 1, "plane code 1"),
    ] {
        let mut b = Bits::new();
        vp8l_header(&mut b, 64, 64, true);
        b.put(0, 1);
        b.put(0, 1);
        b.put(0, 1);
        let mut gl = vec![0u16; 280];
        gl[0] = 1;
        for s in 256..264 {
            gl[s] = 5;
        }
        for s in 264..280 {
            gl[s] = 6;
        }
        let mut dl = vec![0u16; 40];
        for s in 0..8 {
            dl[s] = 4;
        }
        for s in 8..40 {
            dl[s] = 6;
        }
        let g = Group {
            codes: [
                Code::Lengths(gl),
                Code::Single(0),
                Code::Single(0),
                Code::Single(255),
                Code::Lengths(dl),
            ],
        };
        write_group(&mut b, &g, 0);
        for _ in 0..(64 * 64 - 10) {
            literal(&mut b, &g, 0, [0, 0, 0, 255]);
        }
        // the lengths code covers prefixes 0..16 (lengths up to 2^8+... ); clamp
        let (lp, _, _) = prefix_of(len);
        let (dp, _, _) = prefix_of(dist);
        if lp < 24 && dp < 40 {
            backref(&mut b, &g, 0, len, dist);
        }
        v.push((
            format!("vp8l backref {name}"),
            riff(&chunk(b"VP8L", &b.finish())),
        ));
    }
    // huffman codes: over-subscribed, incomplete, all-zero, single 15-bit
    for (name, clc, lengths, max) in [
        (
            "over-subscribed",
            {
                let mut c = [0u16; 19];
                for s in 0..16 {
                    c[s] = 4;
                }
                c
            },
            vec![1u16, 1, 1, 1],
            Some(4u16),
        ),
        (
            "incomplete",
            {
                let mut c = [0u16; 19];
                for s in 0..16 {
                    c[s] = 4;
                }
                c
            },
            vec![2u16, 2, 2],
            Some(3),
        ),
        (
            "all zero",
            {
                let mut c = [0u16; 19];
                for s in 0..16 {
                    c[s] = 4;
                }
                c
            },
            vec![0u16; 4],
            Some(4),
        ),
        (
            "clc over-subscribed",
            {
                let mut c = [0u16; 19];
                for s in 0..19 {
                    c[s] = 1;
                }
                c
            },
            vec![],
            None,
        ),
        (
            "widest 15-bit",
            {
                let mut c = [0u16; 19];
                for s in 0..16 {
                    c[s] = 4;
                }
                c
            },
            widest_lengths(280),
            Some(73),
        ),
    ] {
        let mut b = Bits::new();
        vp8l_header(&mut b, 64, 64, true);
        b.put(0, 1);
        b.put(0, 1);
        b.put(0, 1);
        write_code(
            &mut b,
            &Code::Raw {
                clc,
                lengths,
                max_symbol: max,
            },
            280,
        );
        for _ in 0..4 {
            write_code(&mut b, &Code::Single(0), 256);
        }
        v.push((
            format!("vp8l huffman {name}"),
            riff(&chunk(b"VP8L", &b.finish())),
        ));
    }
    // (d) ALPH: every filter, both compressions; alpha bigger than the frame
    for filter in 0..4u8 {
        for lossless in [false, true] {
            let header = filter << 2 | u8::from(lossless);
            let mut a = vec![header];
            if lossless {
                a.extend(alph_lossless_uniform(200));
            } else {
                a.extend(vec![7u8; 640 * 128]);
            }
            let mut sub = chunk(b"ALPH", &a);
            sub.extend(vp8_chunk(&{
                let mut s = Vp8::new(640, 128);
                s.token_bytes = 16;
                s
            }));
            v.push((
                format!("alph still filter {filter} lossless {lossless}"),
                extended_still(ALPHA, 640, 128, &sub),
            ));
            v.push((
                format!("alph frame filter {filter} lossless {lossless}"),
                animation(
                    ALPHA,
                    640,
                    128,
                    0,
                    &[
                        anmf(0, 0, 640, 128, 50, 0, &sub),
                        anmf(0, 0, 640, 128, 50, 0, &sub),
                    ],
                ),
            ));
        }
    }
    {
        let mut a = vec![0u8];
        a.extend(vec![7u8; 1 << 20]); // 1 MiB of alpha for a 64x64 frame
        let mut sub = chunk(b"ALPH", &a);
        sub.extend(vp8_chunk(&{
            let mut s = Vp8::new(64, 64);
            s.token_bytes = 16;
            s
        }));
        v.push((
            "alph larger than frame (still)".into(),
            extended_still(ALPHA, 64, 64, &sub),
        ));
        let mut a = vec![0x03u8]; // reserved compression 3
        a.extend(vec![7u8; 64]);
        let mut sub = chunk(b"ALPH", &a);
        sub.extend(vp8_chunk(&{
            let mut s = Vp8::new(64, 64);
            s.token_bytes = 16;
            s
        }));
        v.push((
            "alph compression 3".into(),
            extended_still(ALPHA, 64, 64, &sub),
        ));
    }
    // (e) animation shapes
    let px1 = chunk(b"VP8L", &vp8l_uniform(1, 1, [9, 9, 9, 255]));
    for n in [150usize, 151, 1000, 1001, 20000] {
        let frames: Vec<Vec<u8>> = (0..n)
            .map(|_| anmf(0, 0, 1, 1, 0, NO_BLEND | DISPOSE, &px1))
            .collect();
        v.push((
            format!("anim 1x1 canvas {n} frames dur 0"),
            animation(ALPHA, 1, 1, 65535, &frames),
        ));
    }
    {
        let big = chunk(b"VP8L", &vp8l_uniform(640, 128, [9, 9, 9, 128]));
        let frames: Vec<Vec<u8>> = (0..150)
            .map(|i| {
                anmf(
                    0,
                    0,
                    640,
                    128,
                    if i % 2 == 0 { 0 } else { 20 },
                    if i % 3 == 0 { DISPOSE } else { 0 },
                    &big,
                )
            })
            .collect();
        v.push((
            "anim 640x128 150 frames blend/dispose".into(),
            animation(ALPHA, 640, 128, 0, &frames),
        ));
    }
    // (f) largest canvases the ordinary limits accept
    v.push((
        "f: VP8L 8192x8192 uniform (alpha)".into(),
        riff(&chunk(b"VP8L", &vp8l_uniform(8192, 8192, [1, 2, 3, 4]))),
    ));
    v.push((
        "f: VP8L 16383x4096 uniform (alpha)".into(),
        riff(&chunk(b"VP8L", &vp8l_uniform(16383, 4096, [1, 2, 3, 4]))),
    ));
    v.push((
        "f: VP8L 16383x5461 uniform (no alpha)".into(),
        riff(&chunk(b"VP8L", &vp8l_uniform(16383, 5461, [1, 2, 3, 255]))),
    ));
    v.push((
        "f: VP8 16383x5461 all-skip".into(),
        riff(&chunk(b"VP8 ", &{
            let mut s = Vp8::new(16383, 5461);
            s.token_bytes = 16;
            s.build()
        })),
    ));
    v.push((
        "f: VP8L 8192x8192 65536 groups (budget fill)".into(),
        riff(&chunk(
            b"VP8L",
            &many_groups(8192, 8192, 5, 65536, 1, true, false),
        )),
    ));
    v.push((
        "f: VP8L 16383x5461 noalpha 65536 groups (budget fill)".into(),
        riff(&chunk(b"VP8L", &{
            let mut b = many_groups(16383, 5461, 5, 65536, 1, true, false);
            // clear the alpha-used bit (bit 36 of the stream: 8 + 14 + 14)
            b[4] &= !(1 << 4);
            b
        })),
    ));
    v
}
