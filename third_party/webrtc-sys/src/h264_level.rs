// fluxer-native patch (PATCHES.md, #764): tests of `include/livekit/h264_level.h`, the H.264
// level a hardware encoder is configured with.

#[cxx::bridge(namespace = "livekit_ffi")]
pub mod ffi_tests {
    unsafe extern "C++" {
        include!("livekit/h264_level.h");

        fn h264_minimum_level_idc(
            width: u32,
            height: u32,
            fps: f64,
            max_bitrate_bps: u64,
            high_profile: bool,
        ) -> u8;

        // fluxer-native patch (PATCHES.md, #857).
        fn vaapi_h264_level_idc(
            width: u32,
            height: u32,
            fps: f64,
            max_bitrate_bps: u64,
            high_profile: bool,
        ) -> u8;
    }
}

#[cfg(test)]
mod tests {
    use super::ffi_tests::h264_minimum_level_idc as level;

    /// The lowest level of Table A-1 of ITU-T H.264 whose limits admit the stream:
    /// macroblocks per frame (MaxFS), per second (MaxMBPS), each side at most
    /// Sqrt(MaxFS * 8) macroblocks, and the bitrate (MaxBR * 1000 bit/s, 1250 for High).
    #[test]
    fn minimum_level_follows_table_a1() {
        // (width, height, fps, bit/s, level_idc)
        let table: &[(u32, u32, f64, u64, u8)] = &[
            // 1280x720: 3600 macroblocks. 30 fps = 108 000 MB/s = 3.1's MaxMBPS exactly.
            (1280, 720, 30.0, 6_000_000, 31),
            // 60 fps = 216 000 MB/s: 3.2.
            (1280, 720, 60.0, 6_000_000, 32),
            // 1920x1080: 120x68 = 8160 macroblocks (1080 rows round up to 68). 30 fps =
            // 244 800 MB/s: 4.0 (245 760); 60 fps = 489 600: 4.2 (522 240).
            (1920, 1080, 30.0, 6_000_000, 40),
            (1920, 1080, 60.0, 6_000_000, 42),
            // 1920x1046: 120x66 = 7920 macroblocks, 475 200 MB/s at 60 fps: 4.2 too.
            (1920, 1046, 60.0, 6_000_000, 42),
            // 2560x1440: 160x90 = 14 400 macroblocks, over 4.2's MaxFS (8704): 5.0 at 30 fps
            // (432 000 MB/s), 5.1 at 60 (864 000).
            (2560, 1440, 30.0, 6_000_000, 50),
            (2560, 1440, 60.0, 6_000_000, 51),
            // 3840x2160: 240x135 = 32 400 macroblocks, 1 944 000 MB/s at 60 fps: 5.2.
            (3840, 2160, 30.0, 6_000_000, 51),
            (3840, 2160, 60.0, 6_000_000, 52),
            // 7680x4320 at 30 fps: 129 600 macroblocks, 3 888 000 MB/s: 6.0.
            (7680, 4320, 30.0, 6_000_000, 60),
            // Small and slow: 176x144 (99 macroblocks) at 15 fps is level 1.
            (176, 144, 15.0, 64_000, 10),
            (352, 288, 30.0, 384_000, 13),
            // The bitrate alone raises the level: 4.0 allows 20 Mbit/s, 4.1 50 Mbit/s.
            (1920, 1080, 30.0, 20_000_000, 40),
            (1920, 1080, 30.0, 20_000_001, 41),
            (1920, 1080, 30.0, 50_000_001, 50),
            // 0 means no bitrate limit to fit.
            (1920, 1080, 60.0, 0, 42),
            // A frame rate of 0 (unknown) counts as 1 fps.
            (1920, 1080, 0.0, 0, 40),
        ];
        for &(width, height, fps, bps, expected) in table {
            assert_eq!(
                level(width, height, fps, bps, false),
                expected,
                "{width}x{height}@{fps} {bps} bit/s"
            );
        }
    }

    /// A side longer than Sqrt(MaxFS * 8) macroblocks needs a higher level even when the
    /// frame is small: 4096x64 (256x4 = 1024 macroblocks) fits 2.2's MaxFS (1620) but its
    /// width (256 macroblocks) needs Sqrt(MaxFS * 8) >= 256, MaxFS >= 8192: level 4.0.
    #[test]
    fn minimum_level_limits_each_side() {
        assert_eq!(level(4096, 64, 1.0, 0, false), 40);
        assert_eq!(level(64, 4096, 1.0, 0, false), 40);
    }

    /// The High profile's bitrate factor is 1250: 25 Mbit/s fits 4.0 for High, not for
    /// Constrained Baseline.
    #[test]
    fn minimum_level_uses_the_profile_bitrate_factor() {
        assert_eq!(level(1920, 1080, 30.0, 25_000_000, false), 41);
        assert_eq!(level(1920, 1080, 30.0, 25_000_000, true), 40);
    }

    /// Beyond every level of the table: 0, the encoder chooses.
    #[test]
    fn minimum_level_is_zero_beyond_the_table() {
        assert_eq!(level(16384, 16384, 60.0, 0, false), 0);
        assert_eq!(level(1920, 1080, 30.0, 900_000_000, false), 0);
        assert_eq!(level(8192, 4320, 240.0, 0, false), 0);
    }

    /// fluxer-native patch (PATCHES.md, #857): the VAAPI encoder's level is the minimum
    /// level for the sizes of #857 (upstream: always 4.1), and 6.2 beyond the table (VAAPI
    /// has no automatic choice).
    #[test]
    fn vaapi_level_is_the_minimum_level_or_the_highest() {
        use super::ffi_tests::vaapi_h264_level_idc as vaapi;
        for (width, height, expected) in
            [(1280, 720, 32), (1920, 1080, 42), (1920, 1046, 42), (2560, 1440, 51)]
        {
            assert_eq!(vaapi(width, height, 60.0, 6_000_000, false), expected, "{width}x{height}");
        }
        assert_eq!(vaapi(1280, 720, 30.0, 6_000_000, false), 31);
        assert_eq!(vaapi(16384, 16384, 60.0, 0, false), 62);
    }
}
