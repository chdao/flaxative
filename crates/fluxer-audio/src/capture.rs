//! From a microphone's raw stream to 10 ms frames: channel layout, sample rate, cutting.
//!
//! This is the part of capture in front of the [`CaptureChain`](crate::CaptureChain); the
//! engine's worker thread runs both. It is not for device callbacks: it allocates.

use crate::frame::{FRAME_LEN, Frame, SAMPLE_RATE};
use crate::host::StreamFormat;
use crate::resample::{ResampleError, Resampler};

/// Converts a device's interleaved capture stream (any rate, any channel count) into
/// 48 kHz [`Frame`]s of exactly 10 ms, mono or stereo.
///
/// Mono capture averages the device's channels; stereo capture takes the first two (and
/// doubles a mono microphone).
#[derive(Debug)]
pub struct Capture {
    device_channels: usize,
    channels: u8,
    resampler: Resampler,
    /// Device samples not yet converted (at most an incomplete sample frame stays).
    device: Vec<i16>,
    /// Scratch: the device samples in the frame's channel layout.
    laid_out: Vec<i16>,
    /// 48 kHz samples waiting to fill a frame; `taken` of them are already handed out.
    ready: Vec<i16>,
    taken: usize,
}

impl Capture {
    /// A converter for a stream of this format, producing stereo frames if `stereo`.
    pub fn new(format: StreamFormat, stereo: bool) -> Result<Self, ResampleError> {
        let channels = if stereo { 2 } else { 1 };
        Ok(Self {
            device_channels: usize::from(format.channels.max(1)),
            channels,
            resampler: Resampler::new(format.sample_rate, SAMPLE_RATE, channels)?,
            device: Vec::new(),
            laid_out: Vec::new(),
            ready: Vec::new(),
            taken: 0,
        })
    }

    /// Channels of the frames this produces: 1 or 2.
    pub fn channels(&self) -> u8 {
        self.channels
    }

    /// Add interleaved samples from the device, in any amount.
    pub fn feed(&mut self, samples: &[i16]) {
        self.device.extend_from_slice(samples);
        let whole = self.device.len() / self.device_channels * self.device_channels;

        self.laid_out.clear();
        let sample_frames = self.device[..whole].chunks_exact(self.device_channels);
        match (self.channels, self.device_channels) {
            (1, 1) => self.laid_out.extend_from_slice(&self.device[..whole]),
            (1, count) => self.laid_out.extend(sample_frames.map(|sample_frame| {
                let sum: i32 = sample_frame.iter().copied().map(i32::from).sum();
                (sum / count as i32) as i16
            })),
            (_, 1) => self
                .laid_out
                .extend(sample_frames.flat_map(|sample_frame| [sample_frame[0]; 2])),
            (_, _) => self
                .laid_out
                .extend(sample_frames.flat_map(|sample_frame| [sample_frame[0], sample_frame[1]])),
        }
        self.device.drain(..whole);
        self.resampler.process(&self.laid_out, &mut self.ready);
    }

    /// The next complete 10 ms frame, if enough audio has been fed.
    pub fn next_frame(&mut self) -> Option<Frame> {
        let len = FRAME_LEN * usize::from(self.channels);
        if self.ready.len() - self.taken < len {
            self.ready.drain(..self.taken);
            self.taken = 0;
            return None;
        }
        let samples = self.ready[self.taken..self.taken + len].to_vec();
        self.taken += len;
        Some(Frame {
            samples,
            channels: self.channels,
        })
    }
}
