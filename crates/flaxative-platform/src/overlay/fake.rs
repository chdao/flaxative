//! A surface that shows nothing (spec §5.2, §13): it records every call, counts what would be
//! on screen, and plays the events [`FakeOverlayControl`] scripts. `--devserver`, the
//! runtime's tests and the acceptance test use it in place of a window.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use flaxative_core::overlay::{CaptureExclusion, OverlayBackend};

use super::{
    OverlayBitmap, OverlayError, OverlaySurface, Placement, SurfaceCapabilities, SurfaceEvent,
    SurfaceWake, WakeSlot,
};

/// A call a [`FakeOverlay`] received.
#[derive(Clone, Debug, PartialEq)]
pub enum FakeCall {
    /// A frame was shown (only the ones that succeeded).
    Present {
        bitmap: OverlayBitmap,
        placement: Placement,
    },
    /// The window was unmapped.
    Hide,
    /// "Show in screen captures" was set.
    SetCapturable(bool),
}

/// What the fakes of one control and the control share.
#[derive(Debug)]
struct FakeState {
    calls: Vec<FakeCall>,
    events: Vec<SurfaceEvent>,
    /// Ids of the surfaces whose window is mapped.
    mapped: Vec<u64>,
    /// Ids of the surfaces that were lost.
    lost: Vec<u64>,
    /// Surfaces made so far; the next id.
    surfaces: u64,
    capabilities: SurfaceCapabilities,
    capturable: Option<bool>,
    fail_next_present: Option<OverlayError>,
}

/// What the fakes of one control and the control share, besides the state: the last wake a
/// surface was given, which every scripted event calls (#1062).
#[derive(Debug, Default)]
struct Shared {
    wake: WakeSlot,
}

fn lock(state: &Mutex<FakeState>) -> MutexGuard<'_, FakeState> {
    // A test that panicked while holding it leaves nothing half-written worth refusing.
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A surface that records. Dropping it takes its window away, as a real one's would.
#[derive(Debug)]
pub struct FakeOverlay {
    id: u64,
    state: Arc<Mutex<FakeState>>,
    shared: Arc<Shared>,
}

/// The test's side of the [`FakeOverlay`]s it made. Cheap to clone.
#[derive(Clone, Debug)]
pub struct FakeOverlayControl {
    state: Arc<Mutex<FakeState>>,
    shared: Arc<Shared>,
}

impl FakeOverlay {
    /// A surface and its control. Transparent, not experimental, capture exclusion
    /// [`CaptureExclusion::Unknown`] until [`FakeOverlayControl::set_exclusion`].
    #[must_use]
    pub fn new() -> (Self, FakeOverlayControl) {
        let control = FakeOverlayControl {
            state: Arc::new(Mutex::new(FakeState {
                calls: Vec::new(),
                events: Vec::new(),
                mapped: Vec::new(),
                lost: Vec::new(),
                surfaces: 0,
                capabilities: SurfaceCapabilities {
                    backend: OverlayBackend::Fake,
                    experimental: false,
                    transparency: true,
                    exclusion: CaptureExclusion::Unknown,
                },
                capturable: None,
                fail_next_present: None,
            })),
            shared: Arc::new(Shared::default()),
        };
        (control.surface(), control)
    }
}

impl Drop for FakeOverlay {
    fn drop(&mut self) {
        lock(&self.state).mapped.retain(|id| *id != self.id);
    }
}

impl OverlaySurface for FakeOverlay {
    fn present(
        &mut self,
        bitmap: &OverlayBitmap,
        placement: &Placement,
    ) -> Result<(), OverlayError> {
        bitmap.check()?;
        let mut state = lock(&self.state);
        if state.lost.contains(&self.id) {
            return Err(OverlayError::Lost);
        }
        if let Some(error) = state.fail_next_present.take() {
            return Err(error);
        }
        if !state.mapped.contains(&self.id) {
            state.mapped.push(self.id);
        }
        state.calls.push(FakeCall::Present {
            bitmap: bitmap.clone(),
            placement: placement.clone(),
        });
        Ok(())
    }

    fn hide(&mut self) -> Result<(), OverlayError> {
        let mut state = lock(&self.state);
        state.mapped.retain(|id| *id != self.id);
        state.calls.push(FakeCall::Hide);
        Ok(())
    }

    fn set_capturable(&mut self, capturable: bool) -> CaptureExclusion {
        let mut state = lock(&self.state);
        state.capturable = Some(capturable);
        state.calls.push(FakeCall::SetCapturable(capturable));
        state.capabilities.exclusion
    }

    fn events(&mut self) -> Vec<SurfaceEvent> {
        std::mem::take(&mut lock(&self.state).events)
    }

    fn set_wake(&mut self, wake: SurfaceWake) {
        self.shared.wake.set(wake);
    }

    fn capabilities(&self) -> SurfaceCapabilities {
        lock(&self.state).capabilities
    }
}

impl FakeOverlayControl {
    /// Another surface sharing this control: what the runtime makes after a loss.
    #[must_use]
    pub fn surface(&self) -> FakeOverlay {
        let mut state = lock(&self.state);
        let id = state.surfaces;
        state.surfaces += 1;
        FakeOverlay {
            id,
            state: Arc::clone(&self.state),
            shared: Arc::clone(&self.shared),
        }
    }

    /// Frames shown so far, by every surface of this control.
    #[must_use]
    pub fn presented(&self) -> usize {
        self.count(|call| matches!(call, FakeCall::Present { .. }))
    }

    /// `hide` calls so far.
    #[must_use]
    pub fn hidden(&self) -> usize {
        self.count(|call| matches!(call, FakeCall::Hide))
    }

    /// Windows on screen now: surfaces that presented and were not hidden, lost or dropped
    /// since.
    #[must_use]
    pub fn mapped(&self) -> usize {
        lock(&self.state).mapped.len()
    }

    /// Surfaces made so far.
    #[must_use]
    pub fn surfaces(&self) -> usize {
        usize::try_from(lock(&self.state).surfaces).unwrap_or(usize::MAX)
    }

    /// Every call, in order.
    #[must_use]
    pub fn calls(&self) -> Vec<FakeCall> {
        lock(&self.state).calls.clone()
    }

    /// The last frame shown.
    #[must_use]
    pub fn last_bitmap(&self) -> Option<OverlayBitmap> {
        self.last_present().map(|(bitmap, _)| bitmap)
    }

    /// Where the last frame was shown.
    #[must_use]
    pub fn last_placement(&self) -> Option<Placement> {
        self.last_present().map(|(_, placement)| placement)
    }

    /// The last "Show in screen captures" value set, if any.
    #[must_use]
    pub fn capturable(&self) -> Option<bool> {
        lock(&self.state).capturable
    }

    /// Queues an event for the next `events` call and wakes the runtime, as a back end's
    /// thread does.
    pub fn send(&self, event: SurfaceEvent) {
        lock(&self.state).events.push(event);
        self.shared.wake.wake();
    }

    /// The output's scale changed.
    pub fn set_scale(&self, scale: f32) {
        self.send(SurfaceEvent::Scale(scale));
    }

    /// The compositing manager went away: no partial alpha until it returns.
    pub fn compositor_leaves(&self) {
        self.set_transparency(false);
    }

    /// The compositing manager is back.
    pub fn compositor_returns(&self) {
        self.set_transparency(true);
    }

    fn set_transparency(&self, transparency: bool) {
        {
            let mut state = lock(&self.state);
            state.capabilities.transparency = transparency;
            state.events.push(SurfaceEvent::Transparency(transparency));
        }
        self.shared.wake.wake();
    }

    /// Every surface made so far is lost: unmapped, reports [`SurfaceEvent::Lost`] and
    /// refuses to present. Surfaces made later work.
    pub fn lose(&self) {
        {
            let mut state = lock(&self.state);
            let made = state.surfaces;
            state.lost = (0..made).collect();
            state.mapped.clear();
            state.events.push(SurfaceEvent::Lost);
        }
        self.shared.wake.wake();
    }

    /// The next `present` fails with `error` (and maps nothing).
    pub fn fail_next_present(&self, error: OverlayError) {
        lock(&self.state).fail_next_present = Some(error);
    }

    /// What `set_capturable` answers and the capabilities say from now on.
    pub fn set_exclusion(&self, exclusion: CaptureExclusion) {
        lock(&self.state).capabilities.exclusion = exclusion;
    }

    /// The "experimental" flag the capabilities report from now on.
    pub fn set_experimental(&self, experimental: bool) {
        lock(&self.state).capabilities.experimental = experimental;
    }

    fn count(&self, matches: impl Fn(&FakeCall) -> bool) -> usize {
        lock(&self.state)
            .calls
            .iter()
            .filter(|call| matches(call))
            .count()
    }

    fn last_present(&self) -> Option<(OverlayBitmap, Placement)> {
        lock(&self.state)
            .calls
            .iter()
            .rev()
            .find_map(|call| match call {
                FakeCall::Present { bitmap, placement } => {
                    Some((bitmap.clone(), placement.clone()))
                }
                _ => None,
            })
    }
}
