//! libwebrtc's `DesktopCapturer` as a [`Grabber`], the same on every OS: `capture_frame()`
//! runs the frame callback synchronously on the calling thread (PipeWire and X11 on Linux,
//! WGC, DXGI and GDI on Windows; *spikes §2.3, §3.1*), so the callback copies the frame into
//! a slot that [`Grabber::grab`] converts after the call.
//!
//! **The frame can change while it is read (#589).** On Wayland the frame libwebrtc hands
//! over is a share of one of the two frames of its PipeWire stream's queue
//! (`SharedScreenCastStreamPrivate::CaptureFrame`), and the PipeWire thread writes the next
//! picture but one into that same frame whether or not it is still shared (`ProcessBuffer`
//! only logs "Overwriting frame that is still shared"). A frame read across two PipeWire
//! buffers is then partly one picture and partly the one two buffers later: the strip at the
//! top of a viewer's stream that shows another frame. So the callback copies the BGRA pixels
//! into a buffer kept from frame to frame and compares the copy with the frame
//! ([`stable_copy`]), and on Wayland [`pull_stable`] then checks that libwebrtc's latest
//! frame is still the buffer that was copied: a writer that stalls inside our buffer leaves
//! the pixels still during the copy and the comparison, but it has always moved the latest
//! frame to its other buffer first. A copy that fails either check is pulled again (the
//! newest picture is complete by then), at most [`TORN_RETRIES`] times, and the copy, which
//! nothing else writes, is what gets converted. On X11 and Windows libwebrtc fills the frame
//! inside `capture_frame()` on this thread, so the comparison never fires there and the
//! second look is skipped; the copy is all it costs.

use std::sync::{Arc, Mutex};

use libwebrtc::desktop_capturer::{
    CaptureError as RtcError, CaptureSource as RtcSource, DesktopCaptureSourceType,
    DesktopCapturer, DesktopCapturerOptions,
};

use flaxative_video::check::FrameCheck;

use super::{Grab, Grabber, bgra_to_i420_fit, stable_copy};
use crate::error::CaptureError;
use crate::source::SourceKind;

/// A libwebrtc capturer of `kind` (`SystemPicker` is libwebrtc's `Generic`, the Linux portal), with
/// the cursor included; `Unsupported` where libwebrtc has none (no display session, Server
/// Core).
pub(super) fn new_capturer(kind: SourceKind) -> Result<DesktopCapturer, CaptureError> {
    let source_type = match kind {
        SourceKind::Screen => DesktopCaptureSourceType::Screen,
        SourceKind::Window => DesktopCaptureSourceType::Window,
        // The SDK has `Generic` (the portal) on Linux only.
        #[cfg(target_os = "linux")]
        SourceKind::SystemPicker => DesktopCaptureSourceType::Generic,
        #[cfg(not(target_os = "linux"))]
        SourceKind::SystemPicker => {
            return Err(CaptureError::Unsupported(
                "no system picker on this OS; choose a listed source".into(),
            ));
        }
    };
    let mut options = DesktopCapturerOptions::new(source_type);
    // The original's default (spec §7.1).
    options.set_include_cursor(true);
    DesktopCapturer::new(options).ok_or_else(|| {
        CaptureError::Unsupported(format!("libwebrtc has no {kind:?} capturer here"))
    })
}

/// The source of `capturer` whose libwebrtc id is `raw`; `SourceNotFound(id)` when it is not
/// (or no longer) listed.
pub(super) fn find_source(
    capturer: &DesktopCapturer,
    raw: u64,
    id: &str,
) -> Result<RtcSource, CaptureError> {
    capturer
        .get_source_list()
        .into_iter()
        .find(|s| s.id() == raw)
        .ok_or_else(|| CaptureError::SourceNotFound(id.to_owned()))
}

/// A started libwebrtc capture of one source.
pub(super) struct RtcGrabber {
    capturer: DesktopCapturer,
    slot: Arc<Mutex<Slot>>,
    /// Whether a copy counts only while the capturer's latest frame is still the buffer it
    /// was copied from ([`pull_stable`]): the Wayland portal's frames, which libwebrtc's
    /// PipeWire thread rewrites behind our back. X11 and Windows fill the frame inside
    /// `capture_frame()` on this thread, and a second call would capture a second frame.
    verify_latest: bool,
}

/// `FLUXER_CAPTURE_VERIFY_LATEST=0` turns the second look of [`pull_stable`] off: an A/B
/// switch for diagnosing #589 in a real session, not a setting.
fn verify_latest_disabled() -> bool {
    std::env::var_os("FLUXER_CAPTURE_VERIFY_LATEST").is_some_and(|v| v == "0")
}

/// What the next `capture_frame()` callback does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Look {
    /// Copy the frame into [`Slot::copy`] and report a [`Pulled`].
    #[default]
    Copy,
    /// Only note the address of the frame's pixels in [`Slot::latest`].
    Peek,
}

#[derive(Default)]
struct Slot {
    look: Look,
    result: Option<Pulled<Dims>>,
    /// The address of the latest frame's pixels, after a [`Look::Peek`].
    latest: Option<usize>,
    /// The BGRA pixels of the last frame, copied out of libwebrtc's frame; reused.
    copy: Vec<u8>,
    /// Where [`Slot::copy`] came from and how long it took, for the trace and the probe, which
    /// run once the copy is judged ([`LatestFrame::judged`]).
    copied: Option<(usize, Dims, std::time::Duration)>,
    /// `FLUXER_FRAME_CHECK=1`: what each pull was.
    trace: Option<PullTrace>,
}

/// Width, height and stride of the frame in [`Slot::copy`].
type Dims = (u32, u32, u32);

/// `FLUXER_FRAME_CHECK=1` on the capture thread (#589): what every pull of libwebrtc's frame
/// gave, one `debug` line each (`FLUXER_LOG=info,flaxative_capture=debug`) and totals at `info`
/// every [`PullTrace::TOTALS_EVERY`] pulls. *slot* numbers the frame buffers libwebrtc handed
/// over in the order they were first seen (on Wayland its PipeWire stream keeps two and
/// alternates); *repeat* is a pull of the same picture as the pull before (no new frame since);
/// *torn* is a copy that changed while it was made, *moved on* one whose buffer was no longer
/// libwebrtc's latest frame once it was made (both thrown away and pulled again).
#[derive(Debug, Default)]
pub(super) struct PullTrace {
    pulls: u64,
    repeats: u64,
    torn: u64,
    moved_on: u64,
    slots: Vec<usize>,
    last: Option<(usize, u64)>,
}

impl PullTrace {
    const TOTALS_EVERY: u64 = 600;

    /// Records one copy of the frame at `address`, `copy`, and what became of it.
    fn observe(
        &mut self,
        address: usize,
        copy: &[u8],
        verdict: Verdict,
        (width, height, stride): Dims,
        copy_time: std::time::Duration,
    ) {
        self.pulls += 1;
        let slot = match self.slots.iter().position(|&a| a == address) {
            Some(i) => i,
            None => {
                self.slots.push(address);
                self.slots.len() - 1
            }
        };
        let mut repeat = false;
        match verdict {
            Verdict::Trusted => {
                let sample = sample_hash(copy);
                repeat = self.last == Some((slot, sample));
                self.last = Some((slot, sample));
            }
            Verdict::Torn => self.torn += 1,
            Verdict::MovedOn => self.moved_on += 1,
        }
        if repeat {
            self.repeats += 1;
        }
        tracing::debug!(
            pull = self.pulls,
            slot,
            ?verdict,
            repeat,
            width,
            height,
            stride,
            copy_us = copy_time.as_micros() as u64,
            "frame check: pull"
        );
        if self.pulls.is_multiple_of(Self::TOTALS_EVERY) {
            tracing::info!(
                side = "pulled",
                pulls = self.pulls,
                repeats = self.repeats,
                torn = self.torn,
                moved_on = self.moved_on,
                slots = self.slots.len(),
                "frame check totals"
            );
        }
    }
}

/// A hash of every 61st 8-byte word of `bytes`: tells two pictures apart at a fraction of the
/// cost of reading them.
fn sample_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for word in bytes.as_chunks::<8>().0.iter().step_by(61) {
        h ^= u64::from_le_bytes(*word);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// What one copying pull of a capturer gave.
#[derive(Debug)]
pub(super) enum Pulled<T> {
    /// A copy that matched the frame once it was made ([`stable_copy`]); `address` names the
    /// buffer of the frame it was copied from.
    Copied { address: usize, copy: T },
    /// The frame changed while it was copied: libwebrtc wrote another picture into it.
    Torn,
    /// No frame: libwebrtc's temporary or permanent error, or a malformed frame.
    Failed(Grab),
}

/// libwebrtc's latest frame, as [`pull_stable`] looks at it.
pub(super) trait LatestFrame {
    type Copy;
    /// Pulls the latest frame and copies it.
    fn copy(&mut self) -> Pulled<Self::Copy>;
    /// The buffer address of the latest frame now; `None` when there is none.
    fn latest(&mut self) -> Option<usize>;
    /// What became of the last copy. Called once it is decided, so that nothing it does
    /// (the `FLUXER_FRAME_CHECK` trace, a probe) delays the second look after the comparison:
    /// that delay is the one window left for a writer to finish our buffer unseen.
    fn judged(&mut self, _verdict: Verdict) {}
}

/// What [`pull_stable`] made of one copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Whole: handed on.
    Trusted,
    /// Changed while it was copied.
    Torn,
    /// Its buffer was no longer libwebrtc's latest frame once it was compared.
    MovedOn,
}

/// How many times [`pull_stable`] pulls again after a copy it cannot trust.
pub(super) const TORN_RETRIES: usize = 3;

/// Pulls until a copy can be trusted, at most `1 + TORN_RETRIES` times; a frame that cannot
/// be copied whole any of those times is skipped (`Err(Grab::Temporary)`: the next tick tries
/// again).
///
/// **The ownership rule (#589).** A copy is trusted when it matched the frame after it was
/// made, and, with `verify_latest`, when the capturer's latest frame is *still the buffer
/// it was copied from* once the comparison is done. libwebrtc's PipeWire thread writes a new
/// picture only into the other buffer of its two, and publishes a buffer as the latest only
/// once it is written: so while it writes into ours, the latest is the other one. A writer
/// that stalls in the middle of our buffer (descheduled, or waiting on the GPU in
/// `glReadPixels` for a DMA-BUF) leaves the pixels still while we copy and compare them, so
/// the comparison alone takes a frame whose top is a later picture for a whole one; the
/// latest frame has moved on, and that rejects it. Measured (`run.sh --chain --dmabuf`,
/// 1920×1080@60 from DMA-BUFs, the pipeline pinned to 3 CPUs): 6 such frames in 120 s reached
/// the encoder and the viewer without this check, none with it.
pub(super) fn pull_stable<T>(
    frames: &mut impl LatestFrame<Copy = T>,
    verify_latest: bool,
) -> Result<T, Grab> {
    for _ in 0..=TORN_RETRIES {
        match frames.copy() {
            Pulled::Copied { address, copy } => {
                if !verify_latest || frames.latest() == Some(address) {
                    frames.judged(Verdict::Trusted);
                    return Ok(copy);
                }
                frames.judged(Verdict::MovedOn);
                tracing::debug!(
                    "screen capture: libwebrtc moved on from the frame while it was copied; \
                     pulling again"
                );
            }
            Pulled::Torn => {
                frames.judged(Verdict::Torn);
                tracing::debug!(
                    "screen capture: the frame changed while it was copied; pulling again"
                );
            }
            Pulled::Failed(grab) => return Err(grab),
        }
    }
    Err(Grab::Temporary)
}

/// [`LatestFrame`] over a started capturer and its callback's slot.
struct Pulls<'a> {
    capturer: &'a mut DesktopCapturer,
    slot: &'a Mutex<Slot>,
}

impl Pulls<'_> {
    fn lock(&self) -> std::sync::MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl LatestFrame for Pulls<'_> {
    type Copy = Dims;

    fn copy(&mut self) -> Pulled<Dims> {
        {
            let mut slot = self.lock();
            slot.look = Look::Copy;
            slot.result = None;
        }
        self.capturer.capture_frame();
        self.lock()
            .result
            .take()
            .unwrap_or(Pulled::Failed(Grab::Temporary))
    }

    fn latest(&mut self) -> Option<usize> {
        {
            let mut slot = self.lock();
            slot.look = Look::Peek;
            slot.latest = None;
        }
        self.capturer.capture_frame();
        let mut slot = self.lock();
        slot.look = Look::Copy;
        slot.latest.take()
    }

    fn judged(&mut self, verdict: Verdict) {
        let mut guard = self.lock();
        let slot = &mut *guard;
        let Some((address, dims, copy_time)) = slot.copied.take() else {
            return;
        };
        if let Some(trace) = slot.trace.as_mut() {
            trace.observe(address, &slot.copy, verdict, dims, copy_time);
        }
        let (width, height, stride) = dims;
        super::probe::observe(&super::probe::RawPull {
            width,
            height,
            stride,
            bgra: &slot.copy,
            verdict,
        });
    }
}

impl RtcGrabber {
    /// Starts `capturer` on `source` (`None`: the portal's picker chooses).
    /// `verify_latest`: see [`RtcGrabber::verify_latest`].
    pub(super) fn start(
        mut capturer: DesktopCapturer,
        source: Option<RtcSource>,
        verify_latest: bool,
    ) -> Self {
        let slot = Arc::new(Mutex::new(Slot {
            trace: FrameCheck::enabled().then(PullTrace::default),
            ..Slot::default()
        }));
        let shared = Arc::clone(&slot);
        // Called from C++: it must not panic (an unwind across the FFI aborts).
        capturer.start_capture(source, move |result| {
            let mut slot = shared.lock().unwrap_or_else(|e| e.into_inner());
            if slot.look == Look::Peek {
                slot.latest = result.ok().map(|frame| frame.data().as_ptr() as usize);
                return;
            }
            slot.result = Some(match result {
                Ok(frame) => match (u32::try_from(frame.width()), u32::try_from(frame.height())) {
                    (Ok(width), Ok(height)) => {
                        let (data, stride) = (frame.data(), frame.stride());
                        let len = (stride as usize)
                            .saturating_mul(height as usize)
                            .min(data.len());
                        let mut copy = std::mem::take(&mut slot.copy);
                        let began = std::time::Instant::now();
                        let stable = stable_copy(&data[..len], &mut copy);
                        let copy_time = began.elapsed();
                        slot.copy = copy;
                        slot.copied =
                            Some((data.as_ptr() as usize, (width, height, stride), copy_time));
                        if stable {
                            Pulled::Copied {
                                address: data.as_ptr() as usize,
                                copy: (width, height, stride),
                            }
                        } else {
                            Pulled::Torn
                        }
                    }
                    _ => Pulled::Failed(Grab::Temporary),
                },
                Err(RtcError::Temporary) => Pulled::Failed(Grab::Temporary),
                Err(RtcError::Permanent) => Pulled::Failed(Grab::Permanent),
            });
        });
        RtcGrabber {
            capturer,
            slot,
            verify_latest: verify_latest && !verify_latest_disabled(),
        }
    }
}

impl Grabber for RtcGrabber {
    fn grab(&mut self, max_width: u32, max_height: u32) -> Grab {
        let mut pulls = Pulls {
            capturer: &mut self.capturer,
            slot: &self.slot,
        };
        match pull_stable(&mut pulls, self.verify_latest) {
            Ok((width, height, stride)) => {
                let slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
                bgra_to_i420_fit(width, height, stride, &slot.copy, max_width, max_height)
                    .map_or(Grab::Temporary, Grab::Frame)
            }
            Err(grab) => grab,
        }
    }

    fn idle(&mut self) {
        // Some Windows capturers own hidden windows on this thread.
        #[cfg(windows)]
        super::win::pump_messages();
    }
}

/// Makes PipeWire usable in this process; `false` when `libpipewire-0.3.so.0` cannot be
/// loaded. Call it before any `pw_*` function, in any binary that links libwebrtc (every
/// binary that links this crate does): stream audio calls it, and so must anything else
/// that talks to PipeWire, such as a PipeWire audio host (`flaxative-audio`'s
/// `CpalHost::with_pipewire_init`). Idempotent and thread-safe.
///
/// libwebrtc carries generated stubs for the `pw_*` functions its portal capturer uses
/// (`pipewire_stubs.o`: `pw_init`, `pw_context_new`, ...). Static definitions win over
/// `libpipewire-0.3.so`, so the `pipewire` crate's calls land in those stubs, whose function
/// pointers stay null until libwebrtc loads the library itself: `pw_init` would jump to
/// address 0. `webrtc::InitializePipeWire()` fills the stubs (dlopen of
/// `libpipewire-0.3.so.0`, once per process, thread-safe), after which they forward to the
/// same library the rest of the calls reach; then `pw_init` runs. This is the only
/// declaration of that symbol in the workspace (#225.7); no libwebrtc type crosses it.
#[cfg(target_os = "linux")]
pub fn initialize_pipewire() -> bool {
    unsafe extern "C" {
        // `bool webrtc::InitializePipeWire()`, modules/portal/pipewire_utils.cc.
        #[link_name = "_ZN6webrtc18InitializePipeWireEv"]
        fn webrtc_initialize_pipewire() -> bool;
    }
    // SAFETY: no arguments; the function guards its work with a function-local static.
    if !unsafe { webrtc_initialize_pipewire() } {
        return false;
    }
    pipewire::init();
    true
}
