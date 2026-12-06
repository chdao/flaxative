//! The line input: a second capture stream for a stream's sound (capture card spec §5.2–§5.4).
//!
//! A capture card's sound arrives as an audio input device. The engine opens it beside the
//! microphone ([`AudioEngine::open_line_input`](crate::AudioEngine::open_line_input)), cuts
//! it into 48 kHz stereo 10 ms frames with the same [`Capture`](crate::Capture) as the
//! microphone (a mono device is doubled), and hands the frames out raw: the
//! [`CaptureChain`](crate::CaptureChain) is never on this path, so there is no noise
//! suppression, gate, gain, echo cancellation, input volume or level meter. Optionally the
//! frames are also heard locally, as the mixer source
//! [`SourceId::LineMonitor`](crate::SourceId::LineMonitor).
//!
//! ```text
//! input device ─callback─▶ ring ─▶ worker: channels → 48 kHz stereo → 10 ms frames → DelayLine ─▶ Receiver<Frame>
//!                                                                                      └─▶ Mixer (LineMonitor, when monitored)
//! ```

use std::collections::VecDeque;

use crate::frame::{FRAME_MS, Frame};

/// The fixed delay put on the line input's frames before they are handed out, in
/// milliseconds (spec §5.3): none. Picture and sound are expected within a few tens of
/// milliseconds of each other; if the owner's check finds otherwise, an "Audio delay"
/// setting replaces this constant.
pub const LINE_DELAY_MS: u32 = 0;

/// What happened to the line input, reported as
/// [`EngineEvent::LineInput`](crate::EngineEvent::LineInput).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineInputEvent {
    /// The input was opened and delivers audio.
    Started {
        /// What the system calls the device (for the log and the summary).
        name: String,
    },
    /// The device disappeared or its stream died while open. The line input is closed and
    /// its receiver ends; nothing is reopened by the engine.
    Lost,
    /// The input could not be opened. Nothing is open.
    Failed(String),
}

/// Holds frames back by a fixed number of whole 10 ms frames. With 0 every frame passes
/// through at once.
#[derive(Debug)]
pub(crate) struct DelayLine {
    frames: usize,
    held: VecDeque<Frame>,
}

impl DelayLine {
    /// A delay of `ms` milliseconds, rounded up to whole frames.
    pub(crate) fn new(ms: u32) -> Self {
        let frames = ms.div_ceil(FRAME_MS) as usize;
        Self {
            frames,
            held: VecDeque::with_capacity(frames + 1),
        }
    }

    /// Put a frame in; get out the frame whose time has come, if any.
    pub(crate) fn push(&mut self, frame: Frame) -> Option<Frame> {
        self.held.push_back(frame);
        if self.held.len() > self.frames {
            self.held.pop_front()
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_delay_passes_every_frame_through() {
        let mut line = DelayLine::new(LINE_DELAY_MS);
        for value in 0..5 {
            let out = line.push(Frame::stereo(vec![value; 4]));
            assert_eq!(out, Some(Frame::stereo(vec![value; 4])));
        }
    }

    #[test]
    fn a_delay_holds_whole_frames_back_in_order() {
        let mut line = DelayLine::new(25);
        let out: Vec<Option<i16>> = (0..6)
            .map(|value| line.push(Frame::mono(vec![value])).map(|f| f.samples[0]))
            .collect();
        assert_eq!(out, [None, None, None, Some(0), Some(1), Some(2)]);
    }
}
