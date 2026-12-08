//! Test clips made at test time with the bundled LGPL encoders (MPEG-4 Part 2 video, AAC
//! audio, MP4 container), in memory: no files, no network, no GPL code.
//!
//! Video frames are `flaxative_video::TestPattern` frames, so a decoded frame's number can be
//! read back with `flaxative_video::pattern::read_counter`.

use std::f64::consts::TAU;
use std::ptr;
use std::sync::{Arc, Mutex, PoisonError};

use flaxative_video::pattern::TestPattern;
use flaxative_video::{FrameData, VideoFrame};
use rsmpeg::avcodec::{AVCodec, AVCodecContext};
use rsmpeg::avformat::AVIOContextCustom;
use rsmpeg::avutil::{AVFrame, AVMem};
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;

/// What [`make_clip`] encodes.
#[derive(Clone, Copy, Debug)]
pub struct ClipSpec {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub frames: u32,
    /// Frames per keyframe interval.
    pub gop: u32,
    /// Sample rate of a 440 Hz stereo tone as long as the video, or no audio track.
    pub audio_hz: Option<u32>,
    /// The tone lasts only this many video frames (`None`: all of them): a file whose sound
    /// ends before its pictures (#469).
    pub audio_frames: Option<u32>,
}

impl ClipSpec {
    /// A small clip without audio.
    pub fn video(width: u32, height: u32, fps: u32, frames: u32) -> Self {
        ClipSpec {
            width,
            height,
            fps,
            frames,
            gop: fps,
            audio_hz: None,
            audio_frames: None,
        }
    }
}

/// The colour matrix tag a flat clip of [`make_flat_clip`] carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matrix {
    Bt601,
    Bt709,
}

/// Encodes test-pattern frames (and a tone) as MPEG-4 Part 2 + AAC in MP4, in memory. The
/// `moov` box is at the end (what the muxer writes without a second pass); see [`faststart`].
pub fn make_clip(spec: ClipSpec) -> Vec<u8> {
    let pattern = TestPattern::new(spec.width, spec.height);
    encode(spec, None, |n| pattern.frame(n), ffi::AVCOL_SPC_UNSPECIFIED)
}

/// Encodes `frames` frames of one flat colour, given as limited-range Y, Cb, Cr, tagged with
/// `matrix` (and BT.709 or BT.601 primaries and transfer to match).
pub fn make_flat_clip(
    width: u32,
    height: u32,
    frames: u32,
    yuv: [u8; 3],
    matrix: Matrix,
) -> Vec<u8> {
    let spec = ClipSpec::video(width, height, 30, frames);
    let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
    let frame = VideoFrame::i420(
        width,
        height,
        0,
        vec![yuv[0]; (width * height) as usize],
        vec![yuv[1]; (cw * ch) as usize],
        vec![yuv[2]; (cw * ch) as usize],
    );
    let space = match matrix {
        Matrix::Bt601 => ffi::AVCOL_SPC_SMPTE170M,
        Matrix::Bt709 => ffi::AVCOL_SPC_BT709,
    };
    encode(spec, Some(2), |_| frame.clone(), space)
}

/// Encodes flat colours one after the other at `fps`: each `(frames, [Y, Cb, Cr])` of
/// `segments` (limited range, BT.601), so a player's picture says where in the clip it is
/// (camera backgrounds plan Task 13: a video background that loops).
pub fn make_flat_segments(
    width: u32,
    height: u32,
    fps: u32,
    segments: &[(u32, [u8; 3])],
) -> Vec<u8> {
    let frames = segments.iter().map(|(n, _)| n).sum();
    let mut spec = ClipSpec::video(width, height, fps, frames);
    // A keyframe at every change of colour is not needed, but keeps seeking simple.
    spec.gop = segments.iter().map(|(n, _)| *n).min().unwrap_or(fps).max(1);
    let (cw, ch) = (width.div_ceil(2), height.div_ceil(2));
    let flat = |[y, u, v]: [u8; 3]| {
        VideoFrame::i420(
            width,
            height,
            0,
            vec![y; (width * height) as usize],
            vec![u; (cw * ch) as usize],
            vec![v; (cw * ch) as usize],
        )
    };
    let pictures: Vec<VideoFrame> = segments
        .iter()
        .flat_map(|&(n, yuv)| std::iter::repeat_n(flat(yuv), n as usize))
        .collect();
    encode(
        spec,
        Some(2),
        |n| pictures[n as usize].clone(),
        ffi::AVCOL_SPC_SMPTE170M,
    )
}

/// An in-memory, seekable output for the MP4 muxer.
#[derive(Default)]
struct Sink {
    bytes: Vec<u8>,
    pos: usize,
}

fn sink_io(sink: Arc<Mutex<Sink>>) -> AVIOContextCustom {
    let write_sink = sink.clone();
    AVIOContextCustom::alloc_context(
        AVMem::new(64 * 1024),
        true,
        Vec::new(),
        None,
        Some(Box::new(move |_, buf: &[u8]| {
            let mut s = write_sink.lock().unwrap_or_else(PoisonError::into_inner);
            let end = s.pos + buf.len();
            if s.bytes.len() < end {
                s.bytes.resize(end, 0);
            }
            let pos = s.pos;
            s.bytes[pos..end].copy_from_slice(buf);
            s.pos = end;
            buf.len() as i32
        })),
        Some(Box::new(move |_, offset: i64, whence: i32| {
            let mut s = sink.lock().unwrap_or_else(PoisonError::into_inner);
            let whence = whence & !(ffi::AVSEEK_FORCE as i32);
            let target = match whence as u32 {
                ffi::AVSEEK_SIZE => return s.bytes.len() as i64,
                0 => offset,
                1 => s.pos as i64 + offset,
                2 => s.bytes.len() as i64 + offset,
                _ => return -1,
            };
            if target < 0 {
                return -1;
            }
            s.pos = target as usize;
            target
        })),
    )
}

fn check(code: i32, what: &str) {
    assert!(code >= 0, "{what} failed: {code}");
}

/// Writes every packet the encoder has for now (or, after a flush, at all).
///
/// # Safety
/// `oc` and `stream` belong to one open output context.
unsafe fn drain(
    enc: &mut AVCodecContext,
    oc: *mut ffi::AVFormatContext,
    stream: *mut ffi::AVStream,
) {
    loop {
        match enc.receive_packet() {
            Ok(mut packet) => {
                unsafe {
                    let p = packet.as_mut_ptr();
                    if (*p).duration == 0 && (*enc.as_ptr()).codec_type == ffi::AVMEDIA_TYPE_VIDEO {
                        // One frame: without it the muxer's edit list ends at the last frame's
                        // start and the demuxer discards that frame.
                        (*p).duration = 1;
                    }
                    ffi::av_packet_rescale_ts(p, enc.time_base, (*stream).time_base);
                    (*packet.as_mut_ptr()).stream_index = (*stream).index;
                    check(
                        ffi::av_interleaved_write_frame(oc, packet.as_mut_ptr()),
                        "write a packet",
                    );
                }
            }
            Err(RsmpegError::EncoderDrainError) | Err(RsmpegError::EncoderFlushedError) => return,
            Err(e) => panic!("encode: {e}"),
        }
    }
}

fn copy_plane(dst: *mut u8, dst_stride: i32, src: &[u8], src_stride: u32, width: u32, rows: u32) {
    for row in 0..rows as usize {
        let from = &src[row * src_stride as usize..][..width as usize];
        unsafe {
            ptr::copy_nonoverlapping(
                from.as_ptr(),
                dst.add(row * dst_stride as usize),
                width as usize,
            );
        }
    }
}

fn encode(
    spec: ClipSpec,
    qscale: Option<i32>,
    mut picture: impl FnMut(u32) -> VideoFrame,
    color_space: ffi::AVColorSpace,
) -> Vec<u8> {
    // The encoders' statistics are noise in test output.
    unsafe { ffi::av_log_set_level(ffi::AV_LOG_FATAL as i32) };
    let sink = Arc::new(Mutex::new(Sink::default()));
    let mut io = sink_io(sink.clone());
    unsafe {
        let mut oc = ptr::null_mut();
        check(
            ffi::avformat_alloc_output_context2(&mut oc, ptr::null(), c"mp4".as_ptr(), ptr::null()),
            "allocate the muxer",
        );
        (*oc).pb = io.as_mut_ptr();
        let global_header = (*(*oc).oformat).flags & ffi::AVFMT_GLOBALHEADER as i32 != 0;

        // Video: MPEG-4 Part 2, no B-frames, a keyframe every `gop` frames.
        let vcodec = AVCodec::find_encoder(ffi::AV_CODEC_ID_MPEG4).expect("the mpeg4 encoder");
        let mut venc = AVCodecContext::new(&vcodec);
        {
            let v = venc.as_mut_ptr();
            (*v).width = spec.width as i32;
            (*v).height = spec.height as i32;
            (*v).pix_fmt = ffi::AV_PIX_FMT_YUV420P;
            (*v).time_base = ffi::AVRational {
                num: 1,
                den: spec.fps as i32,
            };
            (*v).framerate = ffi::AVRational {
                num: spec.fps as i32,
                den: 1,
            };
            (*v).gop_size = spec.gop as i32;
            (*v).max_b_frames = 0;
            (*v).bit_rate = 4_000_000;
            (*v).qmin = 1;
            (*v).qmax = qscale.unwrap_or(4);
            (*v).thread_count = 1;
            (*v).colorspace = color_space;
            (*v).color_range = ffi::AVCOL_RANGE_MPEG;
            match color_space {
                ffi::AVCOL_SPC_BT709 => {
                    (*v).color_primaries = ffi::AVCOL_PRI_BT709;
                    (*v).color_trc = ffi::AVCOL_TRC_BT709;
                }
                ffi::AVCOL_SPC_SMPTE170M => {
                    (*v).color_primaries = ffi::AVCOL_PRI_SMPTE170M;
                    (*v).color_trc = ffi::AVCOL_TRC_SMPTE170M;
                }
                _ => {}
            }
            if let Some(q) = qscale {
                (*v).flags |= ffi::AV_CODEC_FLAG_QSCALE as i32;
                (*v).global_quality = ffi::FF_QP2LAMBDA as i32 * q;
            }
            if global_header {
                (*v).flags |= ffi::AV_CODEC_FLAG_GLOBAL_HEADER as i32;
            }
        }
        venc.open(None).expect("open the mpeg4 encoder");
        let vstream = ffi::avformat_new_stream(oc, ptr::null());
        assert!(!vstream.is_null());
        check(
            ffi::avcodec_parameters_from_context((*vstream).codecpar, venc.as_ptr()),
            "video parameters",
        );
        (*vstream).time_base = venc.time_base;

        // Audio: AAC, stereo, a 440 Hz tone.
        let mut audio = spec.audio_hz.map(|rate| {
            let acodec = AVCodec::find_encoder(ffi::AV_CODEC_ID_AAC).expect("the aac encoder");
            let mut aenc = AVCodecContext::new(&acodec);
            let a = aenc.as_mut_ptr();
            (*a).sample_fmt = ffi::AV_SAMPLE_FMT_FLTP;
            (*a).sample_rate = rate as i32;
            ffi::av_channel_layout_default(&mut (*a).ch_layout, 2);
            (*a).bit_rate = 96_000;
            (*a).time_base = ffi::AVRational {
                num: 1,
                den: rate as i32,
            };
            if global_header {
                (*a).flags |= ffi::AV_CODEC_FLAG_GLOBAL_HEADER as i32;
            }
            aenc.open(None).expect("open the aac encoder");
            let astream = ffi::avformat_new_stream(oc, ptr::null());
            assert!(!astream.is_null());
            check(
                ffi::avcodec_parameters_from_context((*astream).codecpar, aenc.as_ptr()),
                "audio parameters",
            );
            (*astream).time_base = aenc.time_base;
            (aenc, astream, rate, 0i64)
        });

        check(
            ffi::avformat_write_header(oc, ptr::null_mut()),
            "write the header",
        );

        let audio_frames = spec.audio_frames.unwrap_or(spec.frames).min(spec.frames);
        let total_samples =
            |rate: u32| i64::from(audio_frames) * i64::from(rate) / i64::from(spec.fps);
        for n in 0..spec.frames {
            // Audio first, up to the end of this video frame.
            if let Some((aenc, astream, rate, next)) = audio.as_mut() {
                let until = (i64::from(n) + 1) * i64::from(*rate) / i64::from(spec.fps);
                let frame_size = i64::from((*aenc.as_ptr()).frame_size.max(1024));
                while *next + frame_size <= until.min(total_samples(*rate)) {
                    let mut frame = AVFrame::new();
                    let f = frame.as_mut_ptr();
                    (*f).format = ffi::AV_SAMPLE_FMT_FLTP;
                    (*f).sample_rate = *rate as i32;
                    (*f).nb_samples = frame_size as i32;
                    check(
                        ffi::av_channel_layout_copy(
                            &mut (*f).ch_layout,
                            &(*aenc.as_ptr()).ch_layout,
                        ),
                        "channel layout",
                    );
                    frame.get_buffer(0).expect("audio buffer");
                    for ch in 0..2 {
                        let data = (*frame.as_mut_ptr()).data[ch] as *mut f32;
                        for i in 0..frame_size {
                            let t = (*next + i) as f64 / f64::from(*rate);
                            *data.add(i as usize) = (0.25 * (TAU * 440.0 * t).sin()) as f32;
                        }
                    }
                    (*frame.as_mut_ptr()).pts = *next;
                    *next += frame_size;
                    aenc.send_frame(Some(&frame)).expect("send audio");
                    drain(aenc, oc, *astream);
                }
            }
            // A tone that ends before the video is flushed where it ends, so that its last
            // packets are not written after all the video.
            if n + 1 == audio_frames
                && audio_frames < spec.frames
                && let Some((mut aenc, astream, _, _)) = audio.take()
            {
                aenc.send_frame(None).expect("flush audio");
                drain(&mut aenc, oc, astream);
            }

            let source = picture(n);
            let FrameData::I420 { y, u, v, strides } = &source.data else {
                unreachable!("test frames are I420")
            };
            let mut frame = AVFrame::new();
            {
                let f = frame.as_mut_ptr();
                (*f).format = ffi::AV_PIX_FMT_YUV420P;
                (*f).width = spec.width as i32;
                (*f).height = spec.height as i32;
            }
            frame.get_buffer(0).expect("video buffer");
            let f = frame.as_mut_ptr();
            let (cw, ch) = (spec.width.div_ceil(2), spec.height.div_ceil(2));
            copy_plane(
                (*f).data[0],
                (*f).linesize[0],
                y,
                strides[0],
                spec.width,
                spec.height,
            );
            copy_plane((*f).data[1], (*f).linesize[1], u, strides[1], cw, ch);
            copy_plane((*f).data[2], (*f).linesize[2], v, strides[2], cw, ch);
            (*f).pts = i64::from(n);
            if let Some(q) = qscale {
                (*f).quality = ffi::FF_QP2LAMBDA as i32 * q;
            }
            venc.send_frame(Some(&frame)).expect("send video");
            drain(&mut venc, oc, vstream);
        }

        venc.send_frame(None).expect("flush video");
        drain(&mut venc, oc, vstream);
        if let Some((mut aenc, astream, _, _)) = audio.take() {
            aenc.send_frame(None).expect("flush audio");
            drain(&mut aenc, oc, astream);
        }
        check(ffi::av_write_trailer(oc), "write the trailer");
        ffi::avio_flush((*oc).pb);
        (*oc).pb = ptr::null_mut();
        ffi::avformat_free_context(oc);
    }
    drop(io);
    std::mem::take(&mut sink.lock().unwrap_or_else(PoisonError::into_inner).bytes)
}

/// One MP4 box: its four-character type and the byte range it covers.
struct BoxRange {
    kind: [u8; 4],
    start: usize,
    end: usize,
}

fn boxes(data: &[u8], from: usize, to: usize) -> Vec<BoxRange> {
    let mut out = Vec::new();
    let mut pos = from;
    while pos + 8 <= to {
        let size = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
        let size = if size == 0 { to - pos } else { size };
        assert!(
            size >= 8 && pos + size <= to,
            "a malformed box in a test clip"
        );
        out.push(BoxRange {
            kind: data[pos + 4..pos + 8].try_into().unwrap(),
            start: pos,
            end: pos + size,
        });
        pos += size;
    }
    out
}

/// Adds `shift` to every chunk offset (`stco`) under the box at `range`.
fn shift_chunk_offsets(data: &mut [u8], range: (usize, usize), shift: u32) {
    for b in boxes(data, range.0 + 8, range.1) {
        match &b.kind {
            b"trak" | b"mdia" | b"minf" | b"stbl" => {
                shift_chunk_offsets(data, (b.start, b.end), shift)
            }
            b"stco" => {
                let count =
                    u32::from_be_bytes(data[b.start + 12..b.start + 16].try_into().unwrap());
                for i in 0..count as usize {
                    let at = b.start + 16 + i * 4;
                    let offset = u32::from_be_bytes(data[at..at + 4].try_into().unwrap());
                    data[at..at + 4].copy_from_slice(&(offset + shift).to_be_bytes());
                }
            }
            b"co64" => panic!("test clips are small enough for 32-bit chunk offsets"),
            _ => {}
        }
    }
}

/// Moves the `moov` box of an MP4 in front of the media data, as `-movflags +faststart` does
/// (the muxer's own faststart needs to reopen its output by name, which an in-memory output
/// cannot do).
pub fn faststart(mp4: &[u8]) -> Vec<u8> {
    let top = boxes(mp4, 0, mp4.len());
    let moov = top.iter().find(|b| &b.kind == b"moov").expect("a moov box");
    let mut moov_bytes = mp4[moov.start..moov.end].to_vec();
    let len = moov_bytes.len();
    shift_chunk_offsets(&mut moov_bytes, (0, len), len as u32);
    let mut out = Vec::with_capacity(mp4.len());
    for b in top.iter().filter(|b| &b.kind == b"ftyp") {
        out.extend_from_slice(&mp4[b.start..b.end]);
    }
    out.extend_from_slice(&moov_bytes);
    for b in top
        .iter()
        .filter(|b| &b.kind != b"ftyp" && &b.kind != b"moov")
    {
        assert_eq!(b.start, out.len() - len, "ftyp comes first");
        out.extend_from_slice(&mp4[b.start..b.end]);
    }
    out
}
