//! The FFmpeg functions the voice message encoder calls, through a table (voice messages
//! spec §7.2; #1238).
//!
//! Every object of an encode is made and freed through this table, never with `rsmpeg`'s
//! wrappers. The table first held the bundled DLLs' exports on Windows, where a plain call
//! reached the Chromium FFmpeg inside LiveKit's `webrtc.lib` (decoders and demuxers only:
//! no encoder, no muxer). Since #1577 the vendored `rusty_ffmpeg` sends every avutil,
//! avcodec and avformat call to the bundled DLLs on Windows (`third_party/rusty_ffmpeg`,
//! `fluxer_dll`), so the table holds the bound functions everywhere; it still checks the
//! libraries' versions once and keeps the outcome for the process.

use std::os::raw::{c_char, c_int, c_uchar, c_void};
use std::sync::OnceLock;

use rsmpeg::ffi::{
    self, AVChannelLayout, AVCodec, AVCodecContext, AVCodecID, AVCodecParameters, AVDictionary,
    AVFormatContext, AVFrame, AVIOContext, AVOutputFormat, AVPacket, AVRational, AVStream,
};

type ReadPacket = Option<unsafe extern "C" fn(*mut c_void, *mut u8, c_int) -> c_int>;
type WritePacket = Option<unsafe extern "C" fn(*mut c_void, *const u8, c_int) -> c_int>;
type Seek = Option<unsafe extern "C" fn(*mut c_void, i64, c_int) -> i64>;

macro_rules! api {
    ($( $name:ident ( $( $arg:ty ),* ) $( -> $ret:ty )? ; )*) => {
        /// The functions, by FFmpeg's names.
        #[allow(non_snake_case, reason = "FFmpeg's names")]
        pub(crate) struct Api {
            $( pub(crate) $name: unsafe extern "C" fn( $( $arg ),* ) $( -> $ret )?, )*
        }

        impl Api {
            /// The bound functions (on Windows, the bundled DLLs' through `rusty_ffmpeg`).
            fn linked() -> Self {
                Self { $( $name: ffi::$name, )* }
            }
        }
    };
}

api! {
    av_malloc(usize) -> *mut c_void;
    av_freep(*mut c_void);
    av_channel_layout_default(*mut AVChannelLayout, c_int);
    av_channel_layout_copy(*mut AVChannelLayout, *const AVChannelLayout) -> c_int;
    av_frame_alloc() -> *mut AVFrame;
    av_frame_free(*mut *mut AVFrame);
    av_frame_get_buffer(*mut AVFrame, c_int) -> c_int;
    avcodec_find_encoder(AVCodecID) -> *const AVCodec;
    avcodec_alloc_context3(*const AVCodec) -> *mut AVCodecContext;
    avcodec_free_context(*mut *mut AVCodecContext);
    avcodec_open2(*mut AVCodecContext, *const AVCodec, *mut *mut AVDictionary) -> c_int;
    avcodec_parameters_from_context(*mut AVCodecParameters, *const AVCodecContext) -> c_int;
    avcodec_send_frame(*mut AVCodecContext, *const AVFrame) -> c_int;
    avcodec_receive_packet(*mut AVCodecContext, *mut AVPacket) -> c_int;
    av_packet_alloc() -> *mut AVPacket;
    av_packet_free(*mut *mut AVPacket);
    av_packet_rescale_ts(*mut AVPacket, AVRational, AVRational);
    avformat_alloc_output_context2(*mut *mut AVFormatContext, *const AVOutputFormat, *const c_char, *const c_char) -> c_int;
    avformat_free_context(*mut AVFormatContext);
    avformat_new_stream(*mut AVFormatContext, *const AVCodec) -> *mut AVStream;
    avformat_write_header(*mut AVFormatContext, *mut *mut AVDictionary) -> c_int;
    av_interleaved_write_frame(*mut AVFormatContext, *mut AVPacket) -> c_int;
    av_write_trailer(*mut AVFormatContext) -> c_int;
    avio_alloc_context(*mut c_uchar, c_int, c_int, *mut c_void, ReadPacket, WritePacket, Seek) -> *mut AVIOContext;
    avio_context_free(*mut *mut AVIOContext);
    avio_flush(*mut AVIOContext);
}

/// The table, made once; else what does not match (a DLL or a version: a static name, never a
/// path). The outcome, a failure too, is kept for the process: a later encode does not
/// retry, and the failure is logged once, here.
pub(crate) fn api() -> Result<&'static Api, &'static str> {
    static API: OnceLock<Result<Api, &'static str>> = OnceLock::new();
    API.get_or_init(|| {
        let api = crate::ffmpeg_ready().map(|()| Api::linked());
        if let Err(missing) = &api {
            tracing::warn!(missing, "voice messages: FFmpeg cannot be used to encode");
        }
        api
    })
    .as_ref()
    .map_err(|missing| *missing)
}
