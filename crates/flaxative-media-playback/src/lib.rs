//! In-client video playback for Flaxative (Text chat spec §19): demux, decode, A/V sync and
//! seeking with a bundled LGPL FFmpeg, through `rsmpeg`; and encodes voice messages
//! ([`encode`], voice messages spec §7.2). On Windows every avutil, avcodec and avformat
//! call goes to the bundled DLLs by name at run time, never to the FFmpeg inside LiveKit's
//! `webrtc.lib` ([`ffmpeg_check`]; #1577).
//!
//! The crate that links FFmpeg ([`h264`] also serves `flaxative-voice`'s encoder self-test). Bytes come in through a [`ByteSource`] (no FFmpeg
//! protocol is compiled in), pictures go out as `flaxative_video::VideoFrame`s (8-bit I420,
//! BT.601 limited range) through a [`VideoOut`], sound as 48 kHz stereo `i16` through an
//! [`AudioOut`]. Each [`Player`] runs a demux thread and a video thread; at most
//! [`MAX_PLAYERS`] are open at once. [`decode_clip`] decodes a sound file whole for
//! `flaxative-audio`'s clips (the soundboard's Ogg Opus sounds), while it downloads.
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.

mod audio;
mod avio;
mod clip;
pub mod clock;
mod demux;
pub mod encode;
mod error;
pub mod h264;
mod hw;
mod player;
mod source;
mod video;
mod voice_api;

use std::ffi::CStr;
use std::sync::OnceLock;

use rsmpeg::ffi;

pub use clip::decode_clip;
pub use error::PlaybackError;
pub use hw::{HwKind, HwPreference, hardware_decoders};
pub use player::{
    AudioOut, MAX_PLAYERS, MediaInfo, OpenOptions, PLAYER_STOP_WAIT, Player, PlayerEvent, VideoOut,
    wait_for_players,
};
pub use source::{ByteSource, MemorySource};

/// The FFmpeg this process runs with, for `--debug-info`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FfmpegInfo {
    /// `libavcodec`'s version, `major.minor.micro`.
    pub avcodec: String,
    pub avformat: String,
    pub avutil: String,
    /// `avutil_license()`: "LGPL version 2.1 or later" for the bundled build.
    pub license: String,
}

fn version(v: u32) -> String {
    format!("{}.{}.{}", v >> 16, (v >> 8) & 0xff, v & 0xff)
}

/// The versions and licence of the FFmpeg libraries that were loaded; `unavailable` for each
/// when they cannot be used ([`ffmpeg_check`] says why).
pub fn ffmpeg_info() -> FfmpegInfo {
    if ffmpeg_ready().is_err() {
        let unavailable = || "unavailable".to_owned();
        return FfmpegInfo {
            avcodec: unavailable(),
            avformat: unavailable(),
            avutil: unavailable(),
            license: unavailable(),
        };
    }
    // SAFETY: version queries; the licence is a static NUL-terminated string.
    unsafe {
        FfmpegInfo {
            avcodec: version(ffi::avcodec_version()),
            avformat: version(ffi::avformat_version()),
            avutil: version(ffi::avutil_version()),
            license: CStr::from_ptr(ffi::avutil_license())
                .to_string_lossy()
                .into_owned(),
        }
    }
}

/// The decoders playback needs, by FFmpeg's names: what a video attachment or embed may hold
/// (spec §19) and the voice message's sound. AV1 is decoded by dav1d in software.
const NEEDED_DECODERS: [&CStr; 8] = [
    c"h264",
    c"hevc",
    c"vp8",
    c"vp9",
    c"libdav1d",
    c"aac",
    c"opus",
    c"mp3",
];

/// Checks that this process reaches the bundled FFmpeg (#1577): on Windows its DLLs load;
/// avutil, avcodec and avformat are of the bound major version and not older; every decoder
/// of [`NEEDED_DECODERS`] is there. `Err` says what is wrong (no path).
///
/// On Windows the executable also carries Chromium's own FFmpeg inside LiveKit's
/// `webrtc.lib`, with only some decoders (no VP8, VP9, AV1 or HEVC); the vendored
/// `rusty_ffmpeg` calls the DLLs instead (`third_party/rusty_ffmpeg/PATCHES.md`), and this
/// check fails if a call reaches Chromium's copy again.
pub fn ffmpeg_check() -> Result<(), String> {
    ffmpeg_ready().map_err(|what| format!("bad or missing {what}"))?;
    let missing: Vec<String> = NEEDED_DECODERS
        .into_iter()
        // SAFETY: a NUL-terminated name; the codec is static, only compared with null.
        .filter(|name| unsafe { ffi::avcodec_find_decoder_by_name(name.as_ptr()) }.is_null())
        .map(|name| name.to_string_lossy().into_owned())
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("no decoder for {}", missing.join(", ")))
    }
}

/// On Windows loads the bundled DLLs (a missing one would abort the process at its first
/// call), then refuses libraries of another major version than the bindings', or of an older
/// minor one (FFmpeg keeps its ABI within a major version, adding to it in later minor ones);
/// the DLL or version that does not match.
pub(crate) fn check_libraries() -> Result<(), &'static str> {
    #[cfg(windows)]
    rusty_ffmpeg::fluxer_dll::load()?;
    let compatible = |version: u32, major: u32, minor: u32| {
        version >> 16 == major && (version >> 8) & 0xff >= minor
    };
    // SAFETY: version queries, no argument.
    let (avutil, avcodec, avformat) = unsafe {
        (
            ffi::avutil_version(),
            ffi::avcodec_version(),
            ffi::avformat_version(),
        )
    };
    if !compatible(
        avutil,
        ffi::LIBAVUTIL_VERSION_MAJOR,
        ffi::LIBAVUTIL_VERSION_MINOR,
    ) {
        return Err("avutil version");
    }
    if !compatible(
        avcodec,
        ffi::LIBAVCODEC_VERSION_MAJOR,
        ffi::LIBAVCODEC_VERSION_MINOR,
    ) {
        return Err("avcodec version");
    }
    if !compatible(
        avformat,
        ffi::LIBAVFORMAT_VERSION_MAJOR,
        ffi::LIBAVFORMAT_VERSION_MINOR,
    ) {
        return Err("avformat version");
    }
    Ok(())
}

/// Whether FFmpeg can be called: [`check_libraries`], once for the process. When it can, its
/// logs go quiet first: FFmpeg logs to stderr, the player reports through events instead, so
/// only fatal messages remain. On Windows this is the bundled FFmpeg's level (#1577);
/// Chromium's copy inside `webrtc.lib`, which only LiveKit's own H.264 decoder uses there,
/// keeps its own.
pub(crate) fn ffmpeg_ready() -> Result<(), &'static str> {
    static READY: OnceLock<Result<(), &'static str>> = OnceLock::new();
    *READY.get_or_init(|| {
        let ready = check_libraries();
        if ready.is_ok() {
            // SAFETY: setting a global level is thread-safe in FFmpeg.
            unsafe { ffi::av_log_set_level(ffi::AV_LOG_FATAL as i32) };
        }
        ready
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bundled FFmpeg, its DLLs on Windows, with every decoder playback needs (#1577).
    #[test]
    fn the_bundled_ffmpeg_passes_the_check() {
        assert_eq!(ffmpeg_check(), Ok(()));
        let info = ffmpeg_info();
        assert!(info.avcodec.starts_with("62."), "{info:?}");
        assert!(info.license.contains("LGPL"), "{info:?}");
    }
}
