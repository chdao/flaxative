//! Video: the decoder (hardware when it works, software otherwise), the conversion to 8-bit
//! I420 in BT.601 limited range within the size limit, and the video thread that holds at most
//! two decoded frames and publishes each when the clock reaches it.

use std::collections::VecDeque;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use flaxative_video::VideoFrame;
use flaxative_video::convert::bgra_to_i420;
use rsmpeg::avcodec::{AVCodec, AVCodecContext, AVCodecParameters, AVPacket};
use rsmpeg::avutil::AVFrame;
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;

use crate::demux::{codec_name, to_duration};
use crate::error::{PlaybackError, av_error};
use crate::hw::{self, Device, HwKind, HwPreference, hardware_decoders};
use crate::player::{PlayerEvent, Shared, VideoOut};

/// A frame is published when its time is at most this far ahead of the clock…
pub(crate) const EARLY: Duration = Duration::from_millis(10);
/// …and dropped when it is more than this far behind it.
pub(crate) const LATE: Duration = Duration::from_millis(40);
/// Decoded frames the video thread holds at most.
pub(crate) const HELD_FRAMES: usize = 2;
/// Consecutive undecodable packets before playback fails.
const MAX_DECODE_ERRORS: u32 = 30;

/// Why decoding stopped.
pub(crate) enum DecodeError {
    /// The hardware decoder failed: reopen in software.
    Hardware,
    /// The stream cannot be decoded.
    Fatal(String),
}

/// A video decoder.
pub(crate) struct VideoDecoder {
    ctx: AVCodecContext,
    hw: Option<(HwKind, ffi::AVPixelFormat)>,
    _device: Option<Device>,
    params: AVCodecParameters,
    errors: u32,
    /// What decoded the last frame: `None` before the first one.
    decoded_by: Option<Option<HwKind>>,
}

fn decoder_for(id: ffi::AVCodecID, hardware: bool) -> Option<rsmpeg::avcodec::AVCodecRef<'static>> {
    if id == ffi::AV_CODEC_ID_AV1 {
        // FFmpeg's own AV1 decoder only drives hardware; dav1d decodes in software.
        let name = if hardware { c"av1" } else { c"libdav1d" };
        if let Some(codec) = AVCodec::find_decoder_by_name(name) {
            return Some(codec);
        }
    }
    AVCodec::find_decoder(id)
}

fn software_threads() -> i32 {
    std::thread::available_parallelism().map_or(1, |n| n.get().min(4)) as i32
}

impl VideoDecoder {
    /// Opens a decoder for `params`: the first hardware kind that works when `hardware` is
    /// `Auto`, else software.
    pub(crate) fn open(
        params: &AVCodecParameters,
        hardware: HwPreference,
    ) -> Result<Self, PlaybackError> {
        if hardware == HwPreference::Auto {
            for kind in hardware_decoders() {
                if let Some(decoder) = Self::open_hardware(params, kind) {
                    return Ok(decoder);
                }
            }
        }
        Self::open_software(params)
    }

    fn copy(params: &AVCodecParameters) -> AVCodecParameters {
        let mut copy = AVCodecParameters::new();
        // SAFETY: both are valid parameter sets; the copy owns its own buffers.
        unsafe { ffi::avcodec_parameters_copy(copy.as_mut_ptr(), params.as_ptr()) };
        copy
    }

    fn open_hardware(params: &AVCodecParameters, kind: HwKind) -> Option<Self> {
        let codec = decoder_for(params.codec_id, true)?;
        let format = hw::hw_format(codec.as_ptr(), kind)?;
        let device = Device::create(kind)?;
        let mut ctx = AVCodecContext::new(&codec);
        ctx.apply_codecpar(params).ok()?;
        // SAFETY: the context is not open yet; it takes ownership of the new device reference.
        unsafe {
            let c = ctx.as_mut_ptr();
            (*c).hw_device_ctx = device.new_ref();
            (*c).opaque = hw::opaque_for(format);
            (*c).get_format = Some(hw::get_format);
        }
        ctx.open(None).ok()?;
        Some(VideoDecoder {
            ctx,
            hw: Some((kind, format)),
            _device: Some(device),
            params: Self::copy(params),
            errors: 0,
            decoded_by: None,
        })
    }

    /// Opens a software decoder.
    pub(crate) fn open_software(params: &AVCodecParameters) -> Result<Self, PlaybackError> {
        let name = codec_name(params.codec_id);
        let codec = decoder_for(params.codec_id, false)
            .ok_or_else(|| PlaybackError::Unsupported(format!("no decoder for {name}")))?;
        let mut ctx = AVCodecContext::new(&codec);
        ctx.apply_codecpar(params)
            .map_err(|e| PlaybackError::Unsupported(format!("{name}: {e}")))?;
        // SAFETY: the context is not open yet.
        unsafe {
            let c = ctx.as_mut_ptr();
            (*c).thread_count = software_threads();
            (*c).thread_type = (ffi::FF_THREAD_FRAME | ffi::FF_THREAD_SLICE) as i32;
        }
        ctx.open(None)
            .map_err(|e| PlaybackError::Unsupported(format!("{name}: {e}")))?;
        Ok(VideoDecoder {
            ctx,
            hw: None,
            _device: None,
            params: Self::copy(params),
            errors: 0,
            decoded_by: None,
        })
    }

    /// The hardware kind the decoder was opened with.
    pub(crate) fn hardware(&self) -> Option<HwKind> {
        self.hw.map(|(kind, _)| kind)
    }

    /// The hardware kind that decoded the last frame, `None` for software; `None` (outer)
    /// before the first frame. It differs from [`hardware`](Self::hardware) when FFmpeg did
    /// not offer the hardware format for this stream and `get_format` chose software (#464).
    pub(crate) fn decoded_by(&self) -> Option<Option<HwKind>> {
        self.decoded_by
    }

    /// The same decoder, in software.
    fn software_again(&self) -> Result<Self, PlaybackError> {
        Self::open_software(&self.params)
    }

    pub(crate) fn flush(&mut self) {
        self.ctx.flush_buffers();
    }

    fn failed(&mut self, code: i32) -> Result<(), DecodeError> {
        if self.hw.is_some() {
            return Err(DecodeError::Hardware);
        }
        self.errors += 1;
        if self.errors > MAX_DECODE_ERRORS {
            return Err(DecodeError::Fatal(av_error(code)));
        }
        tracing::debug!(error = %av_error(code), "skipping an undecodable video packet");
        Ok(())
    }

    /// Feeds `packet` (`None` drains the decoder at the end) and appends every frame it gives,
    /// in system memory.
    pub(crate) fn decode(
        &mut self,
        packet: Option<&AVPacket>,
        out: &mut Vec<AVFrame>,
    ) -> Result<(), DecodeError> {
        match self.ctx.send_packet(packet) {
            Ok(()) | Err(RsmpegError::DecoderFlushedError) => {}
            Err(RsmpegError::DecoderFullError) => {
                // Output is waiting (frame threads): take it, then the packet goes in.
                self.receive(out)?;
                if let Err(e) = self.ctx.send_packet(packet) {
                    self.failed(e.raw_error().unwrap_or(ffi::AVERROR_INVALIDDATA))?;
                }
            }
            Err(e) => self.failed(e.raw_error().unwrap_or(ffi::AVERROR_INVALIDDATA))?,
        }
        self.receive(out)
    }

    fn receive(&mut self, out: &mut Vec<AVFrame>) -> Result<(), DecodeError> {
        loop {
            match self.ctx.receive_frame() {
                Ok(frame) => {
                    self.errors = 0;
                    self.decoded_by = Some(decoded_by(self.hw, frame.format));
                    out.push(self.to_system_memory(frame)?);
                }
                Err(RsmpegError::DecoderDrainError) | Err(RsmpegError::DecoderFlushedError) => {
                    return Ok(());
                }
                Err(e) => {
                    self.failed(e.raw_error().unwrap_or(ffi::AVERROR_INVALIDDATA))?;
                    return Ok(());
                }
            }
        }
    }

    fn to_system_memory(&self, frame: AVFrame) -> Result<AVFrame, DecodeError> {
        match self.hw {
            Some((_, format)) if frame.format == format => {
                let mut sw = AVFrame::new();
                // SAFETY: both frames are valid; the transfer allocates `sw`'s buffers.
                let ret =
                    unsafe { ffi::av_hwframe_transfer_data(sw.as_mut_ptr(), frame.as_ptr(), 0) };
                if ret < 0 {
                    return Err(DecodeError::Hardware);
                }
                // SAFETY: as above; copies timestamps and colour properties.
                unsafe { ffi::av_frame_copy_props(sw.as_mut_ptr(), frame.as_ptr()) };
                Ok(sw)
            }
            _ => Ok(frame),
        }
    }
}

/// What decoded a frame of pixel format `format`: the hardware kind when the frame is in the
/// hardware format the decoder was opened for, else software (`get_format` fell back).
fn decoded_by(hw: Option<(HwKind, ffi::AVPixelFormat)>, format: i32) -> Option<HwKind> {
    hw.filter(|(_, wanted)| *wanted == format)
        .map(|(kind, _)| kind)
}

/// The largest size within `max` with the aspect ratio of `width` × `height`.
pub(crate) fn fit(width: u32, height: u32, max: (u32, u32)) -> (u32, u32) {
    let (mw, mh) = (max.0.max(1), max.1.max(1));
    if width <= mw && height <= mh {
        return (width, height);
    }
    let scale = (f64::from(mw) / f64::from(width)).min(f64::from(mh) / f64::from(height));
    (
        ((f64::from(width) * scale).round() as u32).clamp(1, mw),
        ((f64::from(height) * scale).round() as u32).clamp(1, mh),
    )
}

/// swscale's matrix for a frame's colour space; untagged video is BT.709 from 720 lines up.
fn matrix(frame: &ffi::AVFrame) -> i32 {
    let m = match frame.colorspace {
        ffi::AVCOL_SPC_BT709 => ffi::SWS_CS_ITU709,
        ffi::AVCOL_SPC_FCC => ffi::SWS_CS_FCC,
        ffi::AVCOL_SPC_SMPTE240M => ffi::SWS_CS_SMPTE240M,
        ffi::AVCOL_SPC_BT2020_NCL | ffi::AVCOL_SPC_BT2020_CL => ffi::SWS_CS_BT2020,
        ffi::AVCOL_SPC_BT470BG | ffi::AVCOL_SPC_SMPTE170M => ffi::SWS_CS_ITU601,
        _ if frame.height >= 720 => ffi::SWS_CS_ITU709,
        _ => ffi::SWS_CS_ITU601,
    };
    m as i32
}

fn full_range(frame: &ffi::AVFrame) -> bool {
    frame.color_range == ffi::AVCOL_RANGE_JPEG
        || [
            ffi::AV_PIX_FMT_YUVJ420P,
            ffi::AV_PIX_FMT_YUVJ422P,
            ffi::AV_PIX_FMT_YUVJ444P,
        ]
        .contains(&frame.format)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct ConvertKey {
    width: i32,
    height: i32,
    format: i32,
    matrix: i32,
    full_range: bool,
    out: (u32, u32),
}

/// Turns decoded frames into the I420 frames the video widget draws.
///
/// BT.601 input is scaled straight to I420 (with its range mapped to limited). Other matrices
/// (BT.709 for HD, BT.2020, …) go through BGRA with the stream's matrix and range, then to
/// BT.601 limited I420 with `flaxative-video`'s libyuv-exact conversion, which is what the
/// widget's shader inverts.
pub(crate) struct Converter {
    sws: *mut ffi::SwsContext,
    key: Option<ConvertKey>,
    max: (u32, u32),
}

// SAFETY: the swscale context is used by one thread at a time (the video thread owns it).
unsafe impl Send for Converter {}

impl Drop for Converter {
    fn drop(&mut self) {
        // SAFETY: owned context (or null), freed once.
        unsafe { ffi::sws_freeContext(self.sws) };
    }
}

impl Converter {
    pub(crate) fn new(max: (u32, u32)) -> Self {
        Converter {
            sws: ptr::null_mut(),
            key: None,
            max,
        }
    }

    fn prepare(&mut self, key: ConvertKey) -> bool {
        if self.key == Some(key) && !self.sws.is_null() {
            return true;
        }
        // SAFETY: freeing null is allowed.
        unsafe { ffi::sws_freeContext(self.sws) };
        self.key = None;
        let direct = key.matrix == ffi::SWS_CS_ITU601 as i32;
        let dst_format = if direct {
            ffi::AV_PIX_FMT_YUV420P
        } else {
            ffi::AV_PIX_FMT_BGRA
        };
        // SAFETY: plain context creation; null on unsupported input.
        self.sws = unsafe {
            ffi::sws_getContext(
                key.width,
                key.height,
                key.format,
                key.out.0 as i32,
                key.out.1 as i32,
                dst_format,
                ffi::SWS_BILINEAR as _,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        if self.sws.is_null() {
            return false;
        }
        // SAFETY: valid context and FFmpeg's static coefficient tables.
        unsafe {
            ffi::sws_setColorspaceDetails(
                self.sws,
                ffi::sws_getCoefficients(key.matrix),
                i32::from(key.full_range),
                ffi::sws_getCoefficients(ffi::SWS_CS_ITU601 as i32),
                // Limited range for YUV output, full range for the BGRA step.
                i32::from(!direct),
                0,
                1 << 16,
                1 << 16,
            );
        }
        self.key = Some(key);
        true
    }

    /// The frame as I420 BT.601 limited within the size limit, `None` when swscale cannot
    /// take its format or size.
    pub(crate) fn convert(&mut self, frame: &AVFrame, timestamp_us: i64) -> Option<VideoFrame> {
        let f: &ffi::AVFrame = frame;
        if f.width <= 0 || f.height <= 0 || f.data[0].is_null() {
            return None;
        }
        let out = fit(f.width as u32, f.height as u32, self.max);
        let key = ConvertKey {
            width: f.width,
            height: f.height,
            format: f.format,
            matrix: matrix(f),
            full_range: full_range(f),
            out,
        };
        if !self.prepare(key) {
            return None;
        }
        let (w, h) = out;
        let direct = key.matrix == ffi::SWS_CS_ITU601 as i32;
        let src_data = f.data.as_ptr() as *const *const u8;
        if direct {
            let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
            let mut y = vec![0u8; (w * h) as usize];
            let mut u = vec![0u8; (cw * ch) as usize];
            let mut v = vec![0u8; (cw * ch) as usize];
            let dst = [
                y.as_mut_ptr(),
                u.as_mut_ptr(),
                v.as_mut_ptr(),
                ptr::null_mut(),
            ];
            let strides = [w as i32, cw as i32, cw as i32, 0];
            // SAFETY: the planes are as large as the strides and the output size need.
            let rows = unsafe {
                ffi::sws_scale(
                    self.sws,
                    src_data,
                    f.linesize.as_ptr(),
                    0,
                    f.height,
                    dst.as_ptr(),
                    strides.as_ptr(),
                )
            };
            (rows > 0).then(|| VideoFrame::i420(w, h, timestamp_us, y, u, v))
        } else {
            let mut bgra = vec![0u8; (w * h * 4) as usize];
            let dst = [
                bgra.as_mut_ptr(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            ];
            let strides = [(w * 4) as i32, 0, 0, 0];
            // SAFETY: as above, one packed plane.
            let rows = unsafe {
                ffi::sws_scale(
                    self.sws,
                    src_data,
                    f.linesize.as_ptr(),
                    0,
                    f.height,
                    dst.as_ptr(),
                    strides.as_ptr(),
                )
            };
            if rows <= 0 {
                return None;
            }
            bgra_to_i420(&VideoFrame::bgra(w, h, timestamp_us, bgra)).ok()
        }
    }
}

/// What the demux thread sends the video thread.
pub(crate) enum VideoMsg {
    /// The decoder and how to read its timestamps.
    Start {
        decoder: Box<VideoDecoder>,
        time_base: ffi::AVRational,
        start: Duration,
    },
    Packet {
        epoch: u64,
        packet: AVPacket,
    },
    /// A seek: drop everything, then show the first frame at or after `target`.
    Flush {
        epoch: u64,
        target: Duration,
    },
    /// No more packets in this epoch.
    Eof {
        epoch: u64,
    },
}

struct Held {
    at: Duration,
    frame: AVFrame,
}

struct VideoThread {
    shared: Arc<Shared>,
    out: VideoOut,
    decoder: Option<VideoDecoder>,
    converter: Converter,
    time_base: ffi::AVRational,
    start: Duration,
    held: VecDeque<Held>,
    epoch: u64,
    /// Frames before this are dropped (after a seek).
    target: Option<Duration>,
    /// The next frame is shown at once, paused or not: the first one after opening (the
    /// picture of a paused player) and after a seek.
    landing: bool,
    eof: bool,
    last: Duration,
    /// The decoder last reported to the owner ([`PlayerEvent::Opened`], then
    /// [`PlayerEvent::Hardware`]).
    reported: Option<HwKind>,
}

impl VideoThread {
    fn media_time(&self, frame: &AVFrame) -> Duration {
        let ts = if frame.best_effort_timestamp != ffi::AV_NOPTS_VALUE {
            frame.best_effort_timestamp
        } else {
            frame.pts
        };
        to_duration(ts, self.time_base).map_or(self.last, |at| at.saturating_sub(self.start))
    }

    fn take_frames(&mut self, frames: Vec<AVFrame>) {
        for frame in frames {
            let at = self.media_time(&frame);
            self.last = at;
            if let Some(target) = self.target
                && at.saturating_add(Duration::from_millis(1)) < target
            {
                continue;
            }
            self.held.push_back(Held { at, frame });
        }
    }

    fn decode(&mut self, packet: Option<&AVPacket>) -> bool {
        let Some(decoder) = self.decoder.as_mut() else {
            return true;
        };
        let mut frames = Vec::new();
        match decoder.decode(packet, &mut frames) {
            Ok(()) => {
                let decoded_by = decoder.decoded_by();
                self.take_frames(frames);
                self.report(decoded_by);
                true
            }
            Err(DecodeError::Hardware) => {
                tracing::warn!("hardware video decoding failed; going on in software");
                match decoder.software_again() {
                    Ok(software) => {
                        self.decoder = Some(software);
                        self.held.clear();
                        self.shared.request_reseek(self.last);
                        true
                    }
                    Err(e) => {
                        self.shared.fail(e);
                        false
                    }
                }
            }
            Err(DecodeError::Fatal(message)) => {
                self.shared.fail(PlaybackError::Decode(message));
                false
            }
        }
    }

    /// Tells the owner when the decoder in use is not the one last reported: hardware that
    /// handed the stream to software at once, or the software reopen after a hardware failure.
    fn report(&mut self, decoded_by: Option<Option<HwKind>>) {
        if let Some(now) = decoded_by
            && now != self.reported
        {
            self.reported = now;
            emit(&self.shared, PlayerEvent::Hardware(now));
        }
    }

    fn handle(&mut self, msg: VideoMsg) -> bool {
        match msg {
            VideoMsg::Start {
                decoder,
                time_base,
                start,
            } => {
                self.reported = decoder.hardware();
                self.decoder = Some(*decoder);
                self.time_base = time_base;
                self.start = start;
                true
            }
            VideoMsg::Packet { epoch, packet } => {
                self.shared.video_queued.fetch_sub(1, Ordering::SeqCst);
                if epoch != self.epoch || epoch != self.shared.epoch.load(Ordering::SeqCst) {
                    return true;
                }
                self.decode(Some(&packet))
            }
            VideoMsg::Flush { epoch, target } => {
                if epoch == self.shared.epoch.load(Ordering::SeqCst) {
                    self.epoch = epoch;
                    if let Some(decoder) = self.decoder.as_mut() {
                        decoder.flush();
                    }
                    self.held.clear();
                    self.target = Some(target);
                    self.landing = true;
                    self.eof = false;
                    self.last = target;
                }
                true
            }
            VideoMsg::Eof { epoch } => {
                if epoch == self.epoch && epoch == self.shared.epoch.load(Ordering::SeqCst) {
                    let ok = self.decode(None);
                    self.eof = true;
                    if let Some(decoder) = self.decoder.as_mut() {
                        // Ready for the next epoch's packets.
                        decoder.flush();
                    }
                    return ok;
                }
                true
            }
        }
    }

    fn publish(&mut self, held: Held) {
        let us = i64::try_from(held.at.as_micros()).unwrap_or(i64::MAX);
        match self.converter.convert(&held.frame, us) {
            Some(frame) => (self.out)(frame),
            None => tracing::debug!("a video frame could not be converted"),
        }
    }

    /// Shows, drops or keeps the oldest held frame. True when something happened.
    fn present(&mut self) -> bool {
        let Some(front) = self.held.front() else {
            return false;
        };
        if self.landing {
            let held = self.held.pop_front().expect("checked above");
            self.landing = false;
            self.target = None;
            self.publish(held);
            return true;
        }
        if self.shared.paused.load(Ordering::SeqCst) {
            return false;
        }
        let now = self.shared.clock.position();
        if front.at > now.saturating_add(EARLY) {
            return false;
        }
        let held = self.held.pop_front().expect("checked above");
        if held.at.saturating_add(LATE) < now {
            tracing::trace!(at = ?held.at, ?now, "dropping a late frame");
        } else {
            self.publish(held);
        }
        true
    }

    fn run(mut self, rx: Receiver<VideoMsg>) {
        while !self.shared.io.stop.load(Ordering::SeqCst) {
            self.shared.io.check_stall();
            let current = self.shared.epoch.load(Ordering::SeqCst);
            let want_input = self.held.len() < HELD_FRAMES || current != self.epoch;
            let mut busy = false;
            if want_input {
                let wait = if self.held.is_empty() {
                    Duration::from_millis(4)
                } else {
                    Duration::ZERO
                };
                let msg = if wait.is_zero() {
                    rx.try_recv().ok()
                } else {
                    match rx.recv_timeout(wait) {
                        Ok(msg) => Some(msg),
                        Err(RecvTimeoutError::Timeout) => None,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                };
                if let Some(msg) = msg {
                    busy = true;
                    if !self.handle(msg) {
                        return;
                    }
                }
            }
            if current == self.epoch {
                busy |= self.present();
                if self.eof && self.held.is_empty() {
                    self.shared.video_done.store(self.epoch, Ordering::SeqCst);
                }
            }
            if !busy && !self.held.is_empty() {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

/// The video thread's body: runs until the player stops.
pub(crate) fn run(shared: Arc<Shared>, out: VideoOut, max: (u32, u32), rx: Receiver<VideoMsg>) {
    VideoThread {
        shared,
        out,
        decoder: None,
        converter: Converter::new(max),
        time_base: ffi::AVRational { num: 1, den: 1 },
        start: Duration::ZERO,
        held: VecDeque::new(),
        epoch: 0,
        target: None,
        // A player opened paused shows its first frame, as a browser's `<video>` does.
        landing: true,
        eof: false,
        last: Duration::ZERO,
        reported: None,
    }
    .run(rx);
}

/// Emits an event, ignoring a receiver that went away.
pub(crate) fn emit(shared: &Shared, event: PlayerEvent) {
    let _ = shared.events.send(event);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_the_aspect_ratio() {
        assert_eq!(fit(64, 48, (32, 32)), (32, 24));
        assert_eq!(fit(3840, 2160, (1920, 1080)), (1920, 1080));
        assert_eq!(fit(1080, 1920, (1920, 1080)), (608, 1080));
        assert_eq!(fit(640, 360, (1920, 1080)), (640, 360));
        assert_eq!(fit(10_000, 1, (1920, 1080)), (1920, 1));
    }

    #[test]
    fn decoded_by_tells_hardware_from_the_software_fallback() {
        let vaapi = Some((HwKind::Vaapi, ffi::AV_PIX_FMT_VAAPI));
        assert_eq!(
            decoded_by(vaapi, ffi::AV_PIX_FMT_VAAPI),
            Some(HwKind::Vaapi)
        );
        // `get_format` chose software: the frame comes in a system-memory format (#464).
        assert_eq!(decoded_by(vaapi, ffi::AV_PIX_FMT_YUV420P), None);
        assert_eq!(decoded_by(None, ffi::AV_PIX_FMT_YUV420P), None);
    }
}
