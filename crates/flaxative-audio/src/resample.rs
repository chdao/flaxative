//! Sample-rate conversion between a device's rate and 48 kHz, as a stream.

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler as _};

use crate::frame::{to_f32, to_i16};

/// Why a [`Resampler`] could not be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ResampleError {
    /// A sample rate of 0 Hz.
    #[error("sample rates must be above 0 Hz (got {from_hz} Hz to {to_hz} Hz)")]
    InvalidRate {
        /// Requested input rate.
        from_hz: u32,
        /// Requested output rate.
        to_hz: u32,
    },
    /// No channels.
    #[error("a resampler needs at least one channel")]
    NoChannels,
    /// The resampling library refused the parameters.
    #[error("resampler construction failed: {0}")]
    Construction(String),
}

/// Converts interleaved `i16` audio from one sample rate to another, chunk by chunk.
///
/// Feed input of any length with [`process`](Self::process); converted audio is appended to
/// the output as soon as enough input has arrived (about 10 ms of latency). The filter's
/// startup delay is trimmed, so the output lines up with the input, and
/// [`flush`](Self::flush) ends a stream with exactly `input duration × to_hz` frames.
///
/// Equal rates are a pass-through. Not for device callbacks: `process` may grow `out`.
pub struct Resampler {
    from_hz: u32,
    to_hz: u32,
    channels: usize,
    /// `None` when the rates are equal.
    inner: Option<Fft<f32>>,
    /// Interleaved input that has not filled a chunk yet.
    pending: Vec<f32>,
    /// Scratch for one chunk of output.
    chunk: Vec<f32>,
    /// Output frames of filter delay still to drop.
    skip: usize,
    /// Input frames consumed by the filter since the start of the stream.
    frames_in: u64,
    /// Output frames delivered since the start of the stream.
    frames_out: u64,
}

impl Resampler {
    /// A resampler from `from_hz` to `to_hz` for `channels` interleaved channels.
    pub fn new(from_hz: u32, to_hz: u32, channels: u8) -> Result<Self, ResampleError> {
        if from_hz == 0 || to_hz == 0 {
            return Err(ResampleError::InvalidRate { from_hz, to_hz });
        }
        if channels == 0 {
            return Err(ResampleError::NoChannels);
        }
        let channels = usize::from(channels);
        let inner = if from_hz == to_hz {
            None
        } else {
            // Chunks of about 10 ms of input: the FFT resampler rounds this to a block size
            // that fits the rate pair (441 in / 480 out for 44.1 → 48 kHz).
            let chunk = (from_hz as usize / 100).max(1);
            let fft = Fft::<f32>::new(
                from_hz as usize,
                to_hz as usize,
                chunk,
                channels,
                FixedSync::Input,
            )
            .map_err(|error| ResampleError::Construction(error.to_string()))?;
            Some(fft)
        };
        let (pending, chunk, skip) = match &inner {
            Some(fft) => (
                Vec::with_capacity(2 * fft.input_frames_max() * channels),
                vec![0.0; fft.output_frames_max() * channels],
                fft.output_delay(),
            ),
            None => (Vec::new(), Vec::new(), 0),
        };
        Ok(Self {
            from_hz,
            to_hz,
            channels,
            inner,
            pending,
            chunk,
            skip,
            frames_in: 0,
            frames_out: 0,
        })
    }

    /// Input sample rate in Hz.
    pub fn from_hz(&self) -> u32 {
        self.from_hz
    }

    /// Output sample rate in Hz.
    pub fn to_hz(&self) -> u32 {
        self.to_hz
    }

    /// Number of interleaved channels.
    pub fn channels(&self) -> u8 {
        self.channels as u8
    }

    /// Feed interleaved `input` and append whatever output is ready to `out`.
    pub fn process(&mut self, input: &[i16], out: &mut Vec<i16>) {
        if self.inner.is_none() {
            out.extend_from_slice(input);
            return;
        }
        self.pending.extend(input.iter().copied().map(to_f32));
        self.run(out, None);
    }

    /// End the stream: push out what is still inside the filter so that the total output is
    /// the input's duration at the output rate (rounded up to a whole frame), then reset for
    /// a new stream.
    pub fn flush(&mut self, out: &mut Vec<i16>) {
        if self.inner.is_none() {
            return;
        }
        // An incomplete trailing frame (fewer samples than channels) cannot be played.
        self.pending
            .truncate(self.pending.len() / self.channels * self.channels);
        let total_in = self.frames_in + (self.pending.len() / self.channels) as u64;
        let target = (total_in * u64::from(self.to_hz)).div_ceil(u64::from(self.from_hz));
        // Each round pads the input with silence up to a whole chunk; the bound only guards
        // against a resampler that stops producing output.
        for _ in 0..self.flush_rounds(target) {
            if self.frames_out >= target {
                break;
            }
            let need = self.inner.as_ref().map_or(0, |fft| fft.input_frames_next());
            if self.pending.len() < need * self.channels {
                self.pending.resize(need * self.channels, 0.0);
            }
            self.run(out, Some(target));
        }
        self.reset();
    }

    /// The most rounds [`flush`](Self::flush) can need to bring the output to `target`
    /// frames.
    ///
    /// The filter takes its input a chunk (about 10 ms) at a time but works in blocks of
    /// `from_hz / gcd` input frames, and gives nothing until a block is full. For rates
    /// that share a large factor a block is a chunk; for rates that share none (44 101 Hz
    /// to 48 kHz) it is a whole second, a hundred chunks, and the delay to push out is half
    /// a block more.
    fn flush_rounds(&self, target: u64) -> u64 {
        let Some(fft) = &self.inner else { return 0 };
        let (from_hz, to_hz) = (u64::from(self.from_hz), u64::from(self.to_hz));
        let chunk_in = (fft.input_frames_next() as u64).max(1);
        // `output_frames_max` is one block of output.
        let block_in = (fft.output_frames_max() as u64 * from_hz).div_ceil(to_hz);
        let owed_out = target.saturating_sub(self.frames_out) + self.skip as u64;
        let owed_in = (owed_out * from_hz).div_ceil(to_hz) + block_in;
        owed_in.div_ceil(chunk_in) + 2
    }

    /// Drop all buffered audio and start a new stream.
    pub fn reset(&mut self) {
        if let Some(fft) = &mut self.inner {
            fft.reset();
            self.skip = fft.output_delay();
        }
        self.pending.clear();
        self.frames_in = 0;
        self.frames_out = 0;
    }

    /// Convert every whole chunk in `pending`. `limit` caps the stream's total output frames.
    fn run(&mut self, out: &mut Vec<i16>, limit: Option<u64>) {
        let Some(fft) = &mut self.inner else { return };
        let channels = self.channels;
        let mut consumed_samples = 0;
        loop {
            let need = fft.input_frames_next();
            let available = &self.pending[consumed_samples..];
            if need == 0 || available.len() < need * channels {
                break;
            }
            let capacity = self.chunk.len() / channels;
            let (Ok(input), Ok(mut output)) = (
                InterleavedSlice::new(available, channels, need),
                InterleavedSlice::new_mut(&mut self.chunk, channels, capacity),
            ) else {
                break;
            };
            // The buffers are sized from the resampler's own numbers, so this cannot fail;
            // if it ever does, drop the chunk rather than loop on it.
            let produced = match fft.process_into_buffer(&input, &mut output, None) {
                Ok((_, produced)) => produced,
                Err(_) => 0,
            };
            consumed_samples += need * channels;
            self.frames_in += need as u64;

            let dropped = produced.min(self.skip);
            self.skip -= dropped;
            let mut frames = produced - dropped;
            if let Some(limit) = limit {
                let room = limit.saturating_sub(self.frames_out);
                frames = frames.min(usize::try_from(room).unwrap_or(usize::MAX));
            }
            let ready = &self.chunk[dropped * channels..(dropped + frames) * channels];
            out.extend(ready.iter().copied().map(to_i16));
            self.frames_out += frames as u64;
        }
        self.pending.drain(..consumed_samples);
    }
}

impl std::fmt::Debug for Resampler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resampler")
            .field("from_hz", &self.from_hz)
            .field("to_hz", &self.to_hz)
            .field("channels", &self.channels)
            .finish_non_exhaustive()
    }
}
