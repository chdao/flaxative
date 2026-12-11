//! The crop of an animated picture (#1096): every frame of a GIF, an animated PNG or an
//! animated WebP turned, cut and scaled as the crop step's still frame is, then written as
//! an animated GIF (`fork:fluxer_app/src/features/expressions/workers/{AnimatedImageCropWorker,AnimatedCropPlan}.ts`).
//!
//! The original writes a GIF from a GIF and an animated WebP from the rest; this client has no
//! animated WebP encoder, so an APNG or an animated WebP comes out as a GIF too (256 colours a
//! frame). The original's budgets hold: a canvas of at most 16 777 216 pixels, at most 20 000
//! frames and 1 073 741 824 pixels of frames to decode ([`assert_source_budget`]). The work
//! runs on a thread of its own ([`run`]): one pass counts the frames ("Preparing"), the second
//! crops and writes them ("Cropping 42%"), one frame at a time, so memory holds one frame.

use std::io::Cursor;
use std::sync::Arc;

use flaxative_i18n::{msg, t, tf};
use iced::futures::Stream;
use iced::futures::channel::mpsc;
use image::codecs::gif::{GifDecoder, GifEncoder, Repeat};
use image::codecs::png::PngDecoder;
use image::codecs::webp::WebPDecoder;
use image::imageops::{self, FilterType};
use image::{AnimationDecoder, Frame, Frames, ImageDecoder};

/// `MAX_SOURCE_CANVAS_PIXELS`, `MAX_FRAMES`, `MAX_SOURCE_TOTAL_PIXELS`
/// (`AnimatedCropPlan.ts`).
pub const MAX_SOURCE_CANVAS_PIXELS: u64 = 16_777_216;
pub const MAX_FRAMES: u64 = 20_000;
pub const MAX_SOURCE_TOTAL_PIXELS: u64 = 1_073_741_824;
/// The GIF encoder's speed (1 best to 30 fastest): the quantiser's sampling.
const GIF_SPEED: i32 = 10;

/// What to cut out of every frame: the crop step's [`super::group_settings::CropFrame`] after
/// its quarter turns.
#[derive(Clone)]
pub struct Job {
    /// The picked file's bytes.
    pub bytes: Arc<Vec<u8>>,
    /// Quarter turns clockwise, applied before the cut.
    pub rotation: u8,
    /// The rectangle cut out of the turned frame: left, top, width, height.
    pub source: (u32, u32, u32, u32),
    /// The size of the frames written.
    pub output: (u32, u32),
    /// The largest file the account may send (`sizeLimitBytes`).
    pub max_bytes: u64,
}

impl std::fmt::Debug for Job {
    /// The bytes as their length.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job")
            .field("bytes", &self.bytes.len())
            .field("rotation", &self.rotation)
            .field("source", &self.source)
            .field("output", &self.output)
            .field("max_bytes", &self.max_bytes)
            .finish()
    }
}

/// Why an animated crop failed (`CropErrorCode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CropError {
    /// The GIF is larger than the account may send (`too_large`).
    TooLarge(u64),
    /// Too many frames or pixels (`budget_exceeded`).
    Budget,
    /// The picture does not decode (`decode_failed`).
    Decode,
    /// The GIF could not be written (`encode_failed`).
    Encode,
}

/// `COULDN_T_CROP_IMAGE_DESCRIPTOR` and the bodies of `getCropErrorMessage`
/// (`ImageCropModal.tsx`).
pub const CROP_FAILED_TITLE: &str = msg!("Couldn't crop image");
pub const BUDGET_EXCEEDED: &str =
    msg!("This animation is too long or too large to crop. Try a shorter or smaller file.");
pub const DECODE_FAILED: &str = msg!("This image couldn't be read. It may be damaged.");

impl CropError {
    /// The error modal's body, in the interface language (`fallback` is shown as it is).
    #[must_use]
    pub fn message(self, fallback: &str) -> String {
        match self {
            Self::TooLarge(max) => tf!(
                "Cropped image is too large. Choose a smaller area or a smaller file (max {maxSizeLabel}).",
                maxSizeLabel = crate::widgets::message_content::file_card::format_size(max)
            ),
            Self::Budget => t(BUDGET_EXCEEDED).to_owned(),
            Self::Decode => t(DECODE_FAILED).to_owned(),
            Self::Encode => fallback.to_owned(),
        }
    }
}

/// Where the crop is (`CropProgress`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// Counting the frames (`init`).
    Preparing,
    /// This many percent of the frames are written (`crop`).
    Cropping(u8),
    /// The GIF, or why there is none.
    Done(Result<Arc<Vec<u8>>, CropError>),
}

/// `CROP_PROGRESS_PREPARING_DESCRIPTOR`, `CROP_PROGRESS_CROPPING_DESCRIPTOR`: the save
/// button's label while the crop runs, in the interface language.
#[must_use]
pub fn progress_label(progress: &Progress) -> String {
    match progress {
        Progress::Preparing | Progress::Done(_) => t(msg!("Preparing")).to_owned(),
        Progress::Cropping(percent) => tf!("Cropping {percent}%", percent = *percent),
    }
}

/// The source formats this crop reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Gif,
    Png,
    Webp,
}

fn format_of(bytes: &[u8]) -> Option<Format> {
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(Format::Gif)
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(Format::Png)
    } else if bytes.len() > 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some(Format::Webp)
    } else {
        None
    }
}

/// The frames of `bytes` and the canvas's size.
fn open(bytes: &[u8]) -> Result<(Frames<'_>, (u32, u32)), CropError> {
    let reader = Cursor::new(bytes);
    let decode = |_| CropError::Decode;
    match format_of(bytes).ok_or(CropError::Decode)? {
        Format::Gif => {
            let decoder = GifDecoder::new(reader).map_err(decode)?;
            let size = decoder.dimensions();
            Ok((decoder.into_frames(), size))
        }
        Format::Png => {
            let decoder = PngDecoder::new(reader).map_err(decode)?;
            let size = decoder.dimensions();
            Ok((decoder.apng().map_err(decode)?.into_frames(), size))
        }
        Format::Webp => {
            let decoder = WebPDecoder::new(reader).map_err(decode)?;
            let size = decoder.dimensions();
            Ok((decoder.into_frames(), size))
        }
    }
}

/// `assertSourceBudget`: a canvas of `size` with `frames` frames may be cropped.
///
/// # Errors
/// [`CropError::Decode`] for an empty canvas or no frame, [`CropError::Budget`] over a budget.
pub fn assert_source_budget(size: (u32, u32), frames: u64) -> Result<(), CropError> {
    let pixels = u64::from(size.0) * u64::from(size.1);
    if pixels == 0 || frames == 0 {
        return Err(CropError::Decode);
    }
    if pixels > MAX_SOURCE_CANVAS_PIXELS
        || frames > MAX_FRAMES
        || frames.saturating_mul(pixels) > MAX_SOURCE_TOTAL_PIXELS
    {
        return Err(CropError::Budget);
    }
    Ok(())
}

/// Counts the frames of `bytes`, within the budgets.
fn count(bytes: &[u8]) -> Result<(u64, (u32, u32)), CropError> {
    let (frames, size) = open(bytes)?;
    // The canvas alone may be over budget: no frame is decoded then.
    assert_source_budget(size, 1)?;
    let mut total = 0_u64;
    for frame in frames {
        frame.map_err(|_| CropError::Decode)?;
        total += 1;
        assert_source_budget(size, total)?;
    }
    assert_source_budget(size, total)?;
    Ok((total, size))
}

/// One frame turned, cut and scaled.
fn cut(job: &Job, frame: &image::RgbaImage) -> image::RgbaImage {
    let turned = match job.rotation % 4 {
        1 => imageops::rotate90(frame),
        2 => imageops::rotate180(frame),
        3 => imageops::rotate270(frame),
        _ => frame.clone(),
    };
    let (left, top, width, height) = job.source;
    let left = left.min(turned.width().saturating_sub(1));
    let top = top.min(turned.height().saturating_sub(1));
    let width = width.clamp(1, turned.width() - left);
    let height = height.clamp(1, turned.height() - top);
    let piece = imageops::crop_imm(&turned, left, top, width, height).to_image();
    let output = (job.output.0.max(1), job.output.1.max(1));
    if output == (piece.width(), piece.height()) {
        piece
    } else {
        imageops::resize(&piece, output.0, output.1, FilterType::Lanczos3)
    }
}

/// A writer that refuses to grow past `max` bytes: the GIF stops as soon as it is too large.
struct Capped {
    bytes: Vec<u8>,
    max: u64,
    over: bool,
}

impl std::io::Write for Capped {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let len = u64::try_from(self.bytes.len().saturating_add(buf.len())).unwrap_or(u64::MAX);
        if len > self.max {
            self.over = true;
            return Err(std::io::Error::other("over the size limit"));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Crops every frame of `job` and writes them as an animated GIF, telling `progress` the
/// share of frames written (0 to 1).
///
/// # Errors
/// See [`CropError`].
pub fn crop(job: &Job, mut progress: impl FnMut(f32)) -> Result<Vec<u8>, CropError> {
    let (total, _) = count(&job.bytes)?;
    let (frames, _) = open(&job.bytes)?;
    let mut out = Capped {
        bytes: Vec::new(),
        max: job.max_bytes,
        over: false,
    };
    let written = (|| {
        let mut encoder = GifEncoder::new_with_speed(&mut out, GIF_SPEED);
        encoder
            .set_repeat(Repeat::Infinite)
            .map_err(|_| CropError::Encode)?;
        for (index, frame) in frames.enumerate() {
            let frame = frame.map_err(|_| CropError::Decode)?;
            let delay = frame.delay();
            let piece = cut(job, frame.buffer());
            encoder
                .encode_frame(Frame::from_parts(piece, 0, 0, delay))
                .map_err(|_| CropError::Encode)?;
            #[expect(
                clippy::cast_precision_loss,
                reason = "frame counts are at most MAX_FRAMES"
            )]
            progress((index + 1) as f32 / total as f32);
        }
        Ok(())
    })();
    if out.over {
        return Err(CropError::TooLarge(job.max_bytes));
    }
    written?;
    if out.bytes.is_empty() {
        return Err(CropError::Encode);
    }
    Ok(out.bytes)
}

/// Runs `job` on a thread of its own: [`Progress::Preparing`], then
/// [`Progress::Cropping`] as frames are written, then [`Progress::Done`].
pub fn run(job: Job) -> impl Stream<Item = Progress> {
    iced::stream::channel(8, async move |mut sender: mpsc::Sender<Progress>| {
        let _ = sender.try_send(Progress::Preparing);
        // The thread holds a sender: the stream ends when it is done.
        let mut thread_sender = sender.clone();
        let spawned = std::thread::Builder::new()
            .name("animated-crop".to_owned())
            .spawn(move || {
                let mut last = None;
                let result = crop(&job, |share| {
                    #[expect(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        reason = "a share in [0, 1] times 100"
                    )]
                    let percent = (share.clamp(0.0, 1.0) * 100.0).round() as u8;
                    if last != Some(percent) {
                        last = Some(percent);
                        // A full channel drops a step: the next one says more.
                        let _ = thread_sender.try_send(Progress::Cropping(percent));
                    }
                });
                // The last word must arrive: wait for room while the screen listens.
                let mut done = Progress::Done(result.map(Arc::new));
                while let Err(error) = thread_sender.try_send(done) {
                    if error.is_disconnected() {
                        break;
                    }
                    done = error.into_inner();
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
            });
        if spawned.is_err() {
            let _ = sender.try_send(Progress::Done(Err(CropError::Encode)));
        }
    })
}
