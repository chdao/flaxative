//! Video frames for Flaxative: the frame type every crate exchanges, colour conversions,
//! area scaling, a moving test pattern, preview JPEGs, and the [`FrameBus`] that carries the
//! latest frame of each video to the views.
//!
//! Pure Rust with no I/O and no OS, LiveKit or iced dependency (Screen share spec §4): capture
//! (`flaxative-capture`) and the voice transport (`flaxative-voice`) produce [`VideoFrame`]s, the
//! runtime publishes them on the [`FrameBus`], and the video widget of `flaxative-ui` reads them
//! from there. Colour conversions are bit-exact with libyuv's BT.601 limited-range ones, the
//! convention of libwebrtc's `yuv_helper`. Camera frames (YUYV, MJPEG) become I420 here too
//! (`convert::yuyv_to_i420`, `convert::mjpeg_to_i420`), and the own camera has its own key,
//! [`VideoKey::LocalCamera`].
//!
//! See `README.md` in this crate for what it does, how to use it and what it depends on.

pub mod bus;
pub mod check;
pub mod convert;
pub mod frame;
pub mod jpeg;
pub mod pattern;
pub mod scale;

pub use bus::{FrameBus, VideoKey};
pub use frame::{FrameData, FrameError, PixelFormat, VideoFrame};
