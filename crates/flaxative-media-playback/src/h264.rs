//! Decoding a short H.264 stream in software, for the self-test of a hardware encoder
//! (`flaxative-voice`, #229): what the encoder produced is decoded with FFmpeg's own H.264
//! decoder, never a hardware one, and compared with what went in.

use rsmpeg::avcodec::{AVCodec, AVCodecContext, AVPacket};
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;

use flaxative_video::VideoFrame;

use crate::error::{PlaybackError, av_error};

/// Most pictures one call decodes: a self-test is a handful of frames.
const MAX_PICTURES: usize = 64;

fn decode_error(context: &str, error: &RsmpegError) -> PlaybackError {
    PlaybackError::Decode(format!(
        "{context}: {}",
        error
            .raw_error()
            .map_or_else(|| error.to_string(), av_error)
    ))
}

/// Copies plane `index` of `frame` (`width` × `rows` bytes) into a tight buffer.
fn plane(frame: &ffi::AVFrame, index: usize, width: usize, rows: usize) -> Vec<u8> {
    let stride = frame.linesize[index] as usize;
    let mut out = Vec::with_capacity(width * rows);
    for row in 0..rows {
        // SAFETY: the decoder's plane `index` holds `rows` rows of `linesize` bytes, each at
        // least `width` long (4:2:0, 8 bits, checked by the caller).
        let line =
            unsafe { std::slice::from_raw_parts(frame.data[index].add(row * stride), width) };
        out.extend_from_slice(line);
    }
    out
}

/// Decodes the Annex B access units `units` (in order, the first an IDR with its parameter
/// sets) with FFmpeg's software H.264 decoder, single-threaded so each picture comes out
/// as soon as it can. Returns the pictures as I420, in output order; a unit FFmpeg refuses
/// is an error.
pub fn decode_annex_b(units: &[&[u8]]) -> Result<Vec<VideoFrame>, PlaybackError> {
    crate::ffmpeg_ready().map_err(|missing| {
        PlaybackError::Unsupported(format!("FFmpeg: bad or missing {missing}"))
    })?;
    let codec = AVCodec::find_decoder(ffi::AV_CODEC_ID_H264)
        .ok_or_else(|| PlaybackError::Unsupported("no H.264 decoder".to_owned()))?;
    let mut ctx = AVCodecContext::new(&codec);
    // SAFETY: the context is not open yet.
    unsafe {
        let c = ctx.as_mut_ptr();
        (*c).thread_count = 1;
        // Report damage as an error instead of concealing it.
        (*c).err_recognition =
            (ffi::AV_EF_CRCCHECK | ffi::AV_EF_BITSTREAM | ffi::AV_EF_EXPLODE) as i32;
    }
    ctx.open(None)
        .map_err(|error| decode_error("open the H.264 decoder", &error))?;
    let mut pictures = Vec::new();
    let mut take = |ctx: &mut AVCodecContext| -> Result<(), PlaybackError> {
        loop {
            match ctx.receive_frame() {
                Ok(frame) => {
                    let f: &ffi::AVFrame = &frame;
                    if f.format != ffi::AV_PIX_FMT_YUV420P && f.format != ffi::AV_PIX_FMT_YUVJ420P {
                        return Err(PlaybackError::Decode(format!(
                            "pixel format {} instead of 4:2:0",
                            f.format
                        )));
                    }
                    if f.width <= 0 || f.height <= 0 || f.data[0].is_null() {
                        return Err(PlaybackError::Decode("an empty picture".to_owned()));
                    }
                    let (w, h) = (f.width as usize, f.height as usize);
                    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
                    let picture = VideoFrame::i420(
                        w as u32,
                        h as u32,
                        f.pts,
                        plane(f, 0, w, h),
                        plane(f, 1, cw, ch),
                        plane(f, 2, cw, ch),
                    );
                    if pictures.len() < MAX_PICTURES {
                        pictures.push(picture);
                    }
                }
                Err(RsmpegError::DecoderDrainError | RsmpegError::DecoderFlushedError) => {
                    return Ok(());
                }
                Err(error) => return Err(decode_error("decode", &error)),
            }
        }
    };
    for (index, unit) in units.iter().enumerate() {
        let mut packet = AVPacket::new();
        // SAFETY: a new packet gets a buffer of the unit's size, filled from it.
        unsafe {
            let size = i32::try_from(unit.len())
                .map_err(|_| PlaybackError::Decode("an access unit over 2 GiB".to_owned()))?;
            if ffi::av_new_packet(packet.as_mut_ptr(), size) < 0 {
                return Err(PlaybackError::Decode("out of memory".to_owned()));
            }
            std::ptr::copy_nonoverlapping(unit.as_ptr(), (*packet.as_mut_ptr()).data, unit.len());
        }
        packet.set_pts(index as i64);
        packet.set_dts(index as i64);
        ctx.send_packet(Some(&packet))
            .map_err(|error| decode_error(&format!("access unit {index}"), &error))?;
        take(&mut ctx)?;
    }
    ctx.send_packet(None)
        .map_err(|error| decode_error("drain", &error))?;
    take(&mut ctx)?;
    Ok(pictures)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn garbage_is_an_error_or_nothing() {
        // Not H.264 at all: FFmpeg finds no picture in it.
        let garbage = [0u8, 0, 0, 1, 0x65, 0xde, 0xad, 0xbe, 0xef];
        match decode_annex_b(&[&garbage]) {
            Ok(pictures) => assert!(pictures.is_empty()),
            Err(PlaybackError::Decode(_)) => {}
            Err(other) => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn nothing_decodes_to_nothing() {
        assert_eq!(decode_annex_b(&[]), Ok(Vec::new()));
    }
}
