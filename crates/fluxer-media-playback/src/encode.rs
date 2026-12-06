//! Voice messages (sub-project 15): 48 kHz mono PCM to an AAC-LC `.m4a`.
//!
//! The file the original's mic recorder sends (voice messages spec §5.5): AAC-LC, 48 kHz,
//! mono, 96 kbit/s, in the MP4 family container with the `moov` box in front of the media
//! data (`movflags=+faststart`, so a browser can start playing before the download ends).
//! The muxer is [`VOICE_MUXER`].
//!
//! FFmpeg has no protocol compiled in (see the crate's doc), so the muxer writes into an
//! in-memory, seekable buffer; the `moov` box is then moved in front of `mdat` here, as the
//! muxer's own `+faststart` would (that pass reopens its output by name, which an in-memory
//! output cannot do), and the bytes are written to the output file (mode 0600, synced).
//! 20 minutes is about 14.4 MB.
//!
//! Every FFmpeg call of an encode goes through `voice_api`'s table: on Windows the bundled
//! DLLs' functions by name, since the application's executable resolves FFmpeg's names to
//! the decoder-only copy inside LiveKit's `webrtc.lib` (#1238).

use std::ffi::CStr;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::os::raw::{c_int, c_void};
use std::path::Path;
use std::ptr;

use rsmpeg::ffi;

use crate::voice_api::{self, Api};

/// The muxer of a voice message: `mp4` (major brand `isom`) until FFmpeg revision 3 ships
/// the `ipod` muxer (major brand `M4A `), spec §7.3.
pub const VOICE_MUXER: &CStr = c"mp4";

/// The bit rate of a voice message: 96 kbit/s.
pub const VOICE_BIT_RATE: i64 = 96_000;

/// The sample rate of a voice message, the engine's.
pub const VOICE_SAMPLE_RATE: i32 = 48_000;

/// The content type a voice message is uploaded with.
pub const VOICE_CONTENT_TYPE: &str = "audio/mp4";

/// Samples per block read from the caller and per AAC frame.
const BLOCK: usize = 1024;

/// The muxer's I/O buffer.
const IO_BUFFER: usize = 64 * 1024;

/// What [`encode_voice`] wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Encoded {
    /// The input's length, in ms.
    pub duration_ms: u64,
    /// The file's size.
    pub bytes: u64,
}

/// Why a voice message could not be encoded. Never names a path.
#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    /// The input had no sample.
    #[error("nothing to encode")]
    Empty,
    /// Reading the input or writing the file failed.
    #[error("i/o: {0:?}")]
    Io(io::ErrorKind),
    /// An FFmpeg call failed.
    #[error("ffmpeg {step}: {code}")]
    Ffmpeg {
        /// What was being done.
        step: &'static str,
        /// FFmpeg's error code.
        code: i32,
    },
}

impl From<io::Error> for EncodeError {
    fn from(error: io::Error) -> Self {
        EncodeError::Io(error.kind())
    }
}

fn check(code: i32, step: &'static str) -> Result<(), EncodeError> {
    if code < 0 {
        Err(EncodeError::Ffmpeg { step, code })
    } else {
        Ok(())
    }
}

/// Mono 48 kHz `i16` samples from `read` (which fills the slice it is given and returns how
/// many it wrote; 0 = the end), in 1024-sample blocks converted to `f32` planar, to an
/// AAC-LC `.m4a` at `out` (created or truncated, mode 0600 on Unix, synced). No path in
/// errors or logs.
pub fn encode_voice(
    read: &mut dyn FnMut(&mut [i16]) -> io::Result<usize>,
    out: &Path,
) -> Result<Encoded, EncodeError> {
    let mut block = vec![0i16; BLOCK];
    let first = fill(read, &mut block)?;
    if first == 0 {
        return Err(EncodeError::Empty);
    }
    let (bytes, samples) = mux(read, &mut block, first)?;
    let bytes = faststart(bytes).ok_or(EncodeError::Ffmpeg {
        step: "move the moov box",
        code: ffi::AVERROR_INVALIDDATA,
    })?;
    write_private(out, &bytes)?;
    Ok(Encoded {
        duration_ms: samples * 1000 / VOICE_SAMPLE_RATE as u64,
        bytes: bytes.len() as u64,
    })
}

/// Fills `block` from `read` as far as it goes; returns the samples read (fewer than the
/// block at the end only).
fn fill(
    read: &mut dyn FnMut(&mut [i16]) -> io::Result<usize>,
    block: &mut [i16],
) -> Result<usize, EncodeError> {
    let mut filled = 0;
    while filled < block.len() {
        let n = read(&mut block[filled..])?;
        if n == 0 {
            break;
        }
        filled += n.min(block.len() - filled);
    }
    Ok(filled)
}

/// The in-memory output of the muxer: written and sought, never read.
#[derive(Default)]
struct Sink {
    bytes: Vec<u8>,
    pos: usize,
}

/// The muxer's writes into the [`Sink`] behind `opaque`.
unsafe extern "C" fn sink_write(opaque: *mut c_void, buf: *const u8, size: c_int) -> c_int {
    let Ok(len) = usize::try_from(size) else {
        return ffi::AVERROR(ffi::EINVAL);
    };
    // SAFETY: `opaque` is the `Sink` of the encode under way (`mux`), used by this thread
    // only; FFmpeg hands `size` readable bytes.
    let (sink, buf) = unsafe {
        (
            &mut *opaque.cast::<Sink>(),
            std::slice::from_raw_parts(buf, len),
        )
    };
    let end = sink.pos + len;
    if sink.bytes.len() < end {
        sink.bytes.resize(end, 0);
    }
    sink.bytes[sink.pos..end].copy_from_slice(buf);
    sink.pos = end;
    size
}

/// The muxer's seeks in the [`Sink`] behind `opaque`.
unsafe extern "C" fn sink_seek(opaque: *mut c_void, offset: i64, whence: c_int) -> i64 {
    // SAFETY: as in `sink_write`.
    let sink = unsafe { &mut *opaque.cast::<Sink>() };
    let whence = whence & !(ffi::AVSEEK_FORCE as c_int);
    let target = match whence as u32 {
        ffi::AVSEEK_SIZE => return sink.bytes.len() as i64,
        0 => offset,
        1 => sink.pos as i64 + offset,
        2 => sink.bytes.len() as i64 + offset,
        _ => return -1,
    };
    if target < 0 {
        return -1;
    }
    sink.pos = target as usize;
    target
}

/// What an encode allocated, freed in reverse through the same [`Api`] (never `rsmpeg`'s
/// wrappers: on Windows they would reach another copy of FFmpeg, see `voice_api`).
struct Objects {
    api: &'static Api,
    io: *mut ffi::AVIOContext,
    oc: *mut ffi::AVFormatContext,
    enc: *mut ffi::AVCodecContext,
    frame: *mut ffi::AVFrame,
    packet: *mut ffi::AVPacket,
}

impl Drop for Objects {
    fn drop(&mut self) {
        let api = self.api;
        // SAFETY: each pointer is null or was allocated by its `api` allocator and is freed
        // once here; the output context's `pb` is detached first (the I/O context is freed
        // on its own, its buffer, which FFmpeg may have replaced, with it).
        unsafe {
            (api.av_packet_free)(&mut self.packet);
            (api.av_frame_free)(&mut self.frame);
            (api.avcodec_free_context)(&mut self.enc);
            if !self.oc.is_null() {
                (*self.oc).pb = ptr::null_mut();
                (api.avformat_free_context)(self.oc);
                self.oc = ptr::null_mut();
            }
            if !self.io.is_null() {
                (api.av_freep)((&raw mut (*self.io).buffer).cast());
                (api.avio_context_free)(&mut self.io);
            }
        }
    }
}

/// Encodes and muxes; returns the file's bytes (with `moov` at the end) and the sample
/// count. `block` holds the first `first` samples already.
fn mux(
    read: &mut dyn FnMut(&mut [i16]) -> io::Result<usize>,
    block: &mut [i16],
    first: usize,
) -> Result<(Vec<u8>, u64), EncodeError> {
    // What is missing was logged once by `api()`, whose outcome (a failure too) is kept for
    // the process; the error names a step only.
    let api = voice_api::api().map_err(|_| EncodeError::Ffmpeg {
        step: "load FFmpeg",
        code: ffi::AVERROR_ENCODER_NOT_FOUND,
    })?;
    let mut sink = Box::new(Sink::default());
    let mut objects = Objects {
        api,
        io: ptr::null_mut(),
        oc: ptr::null_mut(),
        enc: ptr::null_mut(),
        frame: ptr::null_mut(),
        packet: ptr::null_mut(),
    };
    let mut samples = 0u64;
    // SAFETY: every pointer below belongs to `objects` (alive until the end of this function)
    // or to the output context's stream; frames are filled within their allocated
    // `nb_samples`; the sink outlives the I/O context that writes into it.
    unsafe {
        let buffer = (api.av_malloc)(IO_BUFFER);
        if buffer.is_null() {
            return Err(EncodeError::Ffmpeg {
                step: "allocate the output",
                code: ffi::AVERROR(ffi::ENOMEM),
            });
        }
        objects.io = (api.avio_alloc_context)(
            buffer.cast(),
            IO_BUFFER as c_int,
            1,
            (&raw mut *sink).cast(),
            None,
            Some(sink_write),
            Some(sink_seek),
        );
        if objects.io.is_null() {
            let mut buffer = buffer;
            (api.av_freep)((&raw mut buffer).cast());
            return Err(EncodeError::Ffmpeg {
                step: "allocate the output",
                code: ffi::AVERROR(ffi::ENOMEM),
            });
        }
        check(
            (api.avformat_alloc_output_context2)(
                &mut objects.oc,
                ptr::null(),
                VOICE_MUXER.as_ptr(),
                ptr::null(),
            ),
            "allocate the muxer",
        )?;
        let oc = objects.oc;
        (*oc).pb = objects.io;
        let global_header = (*(*oc).oformat).flags & ffi::AVFMT_GLOBALHEADER as i32 != 0;

        let codec = (api.avcodec_find_encoder)(ffi::AV_CODEC_ID_AAC);
        if codec.is_null() {
            return Err(EncodeError::Ffmpeg {
                step: "find the aac encoder",
                code: ffi::AVERROR_ENCODER_NOT_FOUND,
            });
        }
        objects.enc = (api.avcodec_alloc_context3)(codec);
        let enc = objects.enc;
        if enc.is_null() {
            return Err(EncodeError::Ffmpeg {
                step: "allocate the aac encoder",
                code: ffi::AVERROR(ffi::ENOMEM),
            });
        }
        (*enc).sample_fmt = ffi::AV_SAMPLE_FMT_FLTP;
        (*enc).sample_rate = VOICE_SAMPLE_RATE;
        (api.av_channel_layout_default)(&mut (*enc).ch_layout, 1);
        (*enc).bit_rate = VOICE_BIT_RATE;
        (*enc).profile = ffi::AV_PROFILE_AAC_LOW as i32;
        (*enc).time_base = ffi::AVRational {
            num: 1,
            den: VOICE_SAMPLE_RATE,
        };
        if global_header {
            (*enc).flags |= ffi::AV_CODEC_FLAG_GLOBAL_HEADER as i32;
        }
        check(
            (api.avcodec_open2)(enc, codec, ptr::null_mut()),
            "open the aac encoder",
        )?;
        let frame_size = usize::try_from((*enc).frame_size)
            .ok()
            .filter(|&n| n > 0)
            .unwrap_or(BLOCK);
        let stream = (api.avformat_new_stream)(oc, ptr::null());
        if stream.is_null() {
            return Err(EncodeError::Ffmpeg {
                step: "add the stream",
                code: ffi::AVERROR_UNKNOWN,
            });
        }
        check(
            (api.avcodec_parameters_from_context)((*stream).codecpar, enc),
            "audio parameters",
        )?;
        (*stream).time_base = (*enc).time_base;
        check(
            (api.avformat_write_header)(oc, ptr::null_mut()),
            "write the header",
        )?;
        objects.packet = (api.av_packet_alloc)();
        if objects.packet.is_null() {
            return Err(EncodeError::Ffmpeg {
                step: "allocate a packet",
                code: ffi::AVERROR(ffi::ENOMEM),
            });
        }

        let mut pending: Vec<i16> = block[..first].to_vec();
        let mut ended = first < block.len();
        loop {
            while !ended && pending.len() < frame_size {
                let n = fill(read, block)?;
                pending.extend_from_slice(&block[..n]);
                ended = n < block.len();
            }
            if pending.is_empty() {
                break;
            }
            let take = pending.len().min(frame_size);
            (api.av_frame_free)(&mut objects.frame);
            objects.frame = (api.av_frame_alloc)();
            let f = objects.frame;
            if f.is_null() {
                return Err(EncodeError::Ffmpeg {
                    step: "audio buffer",
                    code: ffi::AVERROR(ffi::ENOMEM),
                });
            }
            (*f).format = ffi::AV_SAMPLE_FMT_FLTP;
            (*f).sample_rate = VOICE_SAMPLE_RATE;
            (*f).nb_samples = take as i32;
            check(
                (api.av_channel_layout_copy)(&mut (*f).ch_layout, &(*enc).ch_layout),
                "channel layout",
            )?;
            check((api.av_frame_get_buffer)(f, 0), "audio buffer")?;
            let data = (*f).data[0].cast::<f32>();
            for (i, &s) in pending[..take].iter().enumerate() {
                *data.add(i) = f32::from(s) / 32_768.0;
            }
            (*f).pts = samples as i64;
            samples += take as u64;
            pending.drain(..take);
            check((api.avcodec_send_frame)(enc, f), "encode")?;
            drain(api, enc, oc, stream, objects.packet)?;
        }
        check(
            (api.avcodec_send_frame)(enc, ptr::null()),
            "flush the encoder",
        )?;
        drain(api, enc, oc, stream, objects.packet)?;
        check((api.av_write_trailer)(oc), "write the trailer")?;
        (api.avio_flush)(objects.io);
    }
    drop(objects);
    Ok((std::mem::take(&mut sink.bytes), samples))
}

/// Writes every packet the encoder has for now (or, after a flush, at all).
///
/// # Safety
/// `enc`, `oc`, `stream` and `packet` belong to one open encode of `api`.
unsafe fn drain(
    api: &Api,
    enc: *mut ffi::AVCodecContext,
    oc: *mut ffi::AVFormatContext,
    stream: *mut ffi::AVStream,
    packet: *mut ffi::AVPacket,
) -> Result<(), EncodeError> {
    loop {
        // SAFETY: the caller's contract; the packet is ours between the calls.
        unsafe {
            let code = (api.avcodec_receive_packet)(enc, packet);
            if code == ffi::AVERROR(ffi::EAGAIN) || code == ffi::AVERROR_EOF {
                return Ok(());
            }
            check(code, "encode")?;
            (api.av_packet_rescale_ts)(packet, (*enc).time_base, (*stream).time_base);
            (*packet).stream_index = (*stream).index;
            // Takes the packet's reference (and leaves it blank) on success and failure.
            check(
                (api.av_interleaved_write_frame)(oc, packet),
                "write a packet",
            )?;
        }
    }
}

/// One box of an MP4: its type and the byte range it covers.
struct BoxRange {
    kind: [u8; 4],
    start: usize,
    end: usize,
}

fn boxes(data: &[u8], from: usize, to: usize) -> Option<Vec<BoxRange>> {
    let mut out = Vec::new();
    let mut pos = from;
    while pos + 8 <= to {
        let size = u32::from_be_bytes(data[pos..pos + 4].try_into().ok()?) as usize;
        let size = match size {
            0 => to - pos,
            1 => {
                // A 64-bit size follows the type.
                if pos + 16 > to {
                    return None;
                }
                usize::try_from(u64::from_be_bytes(data[pos + 8..pos + 16].try_into().ok()?))
                    .ok()?
            }
            n => n,
        };
        if size < 8 || pos.checked_add(size)? > to {
            return None;
        }
        out.push(BoxRange {
            kind: data[pos + 4..pos + 8].try_into().ok()?,
            start: pos,
            end: pos + size,
        });
        pos += size;
    }
    Some(out)
}

/// Adds `shift` to every chunk offset (`stco`, `co64`) under the box at `range`.
fn shift_chunk_offsets(data: &mut [u8], range: (usize, usize), shift: u64) -> Option<()> {
    for b in boxes(data, range.0 + 8, range.1)? {
        match &b.kind {
            b"trak" | b"mdia" | b"minf" | b"stbl" => {
                shift_chunk_offsets(data, (b.start, b.end), shift)?;
            }
            b"stco" => {
                let count =
                    u32::from_be_bytes(data.get(b.start + 12..b.start + 16)?.try_into().ok()?);
                for i in 0..count as usize {
                    let at = b.start + 16 + i * 4;
                    let offset = u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?);
                    let moved = u32::try_from(u64::from(offset) + shift).ok()?;
                    data[at..at + 4].copy_from_slice(&moved.to_be_bytes());
                }
            }
            b"co64" => {
                let count =
                    u32::from_be_bytes(data.get(b.start + 12..b.start + 16)?.try_into().ok()?);
                for i in 0..count as usize {
                    let at = b.start + 16 + i * 8;
                    let offset = u64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?);
                    data[at..at + 8].copy_from_slice(&(offset + shift).to_be_bytes());
                }
            }
            _ => {}
        }
    }
    Some(())
}

/// Moves the `moov` box in front of the media data, as `movflags=+faststart` does: `ftyp`
/// first, then `moov` with its chunk offsets shifted by its own size, then the rest in
/// order. `None` for a file of another shape than the muxer writes.
fn faststart(mp4: Vec<u8>) -> Option<Vec<u8>> {
    let top = boxes(&mp4, 0, mp4.len())?;
    if top.first().is_none_or(|b| &b.kind != b"ftyp") {
        return None;
    }
    let moov = top.iter().find(|b| &b.kind == b"moov")?;
    let first_media = top
        .iter()
        .filter(|b| &b.kind != b"ftyp" && &b.kind != b"moov")
        .map(|b| b.start)
        .min();
    if first_media.is_none_or(|start| moov.start < start) {
        return Some(mp4);
    }
    let mut moov_bytes = mp4[moov.start..moov.end].to_vec();
    let len = moov_bytes.len();
    shift_chunk_offsets(&mut moov_bytes, (0, len), len as u64)?;
    let mut out = Vec::with_capacity(mp4.len());
    out.extend_from_slice(&mp4[top[0].start..top[0].end]);
    out.extend_from_slice(&moov_bytes);
    for b in top.iter().skip(1).filter(|b| &b.kind != b"moov") {
        // The offsets were shifted by `moov`'s size: every other box must move by exactly
        // that much, so it was between `ftyp` and `moov`, in order.
        if b.start != out.len() - len {
            return None;
        }
        out.extend_from_slice(&mp4[b.start..b.end]);
    }
    Some(out)
}

/// Writes `bytes` to `path`: created or truncated, mode 0600 on Unix, synced.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), EncodeError> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}
