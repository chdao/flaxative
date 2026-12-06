//! An appearance source that reads nothing: its values are set by the caller (`--devserver`,
//! tests). Clones share the values.

use std::sync::Arc;

use iced::theme::Mode;
use tokio::sync::watch;

/// The fake desktop's colour scheme and reduced-motion setting; both unknown (`None`) until
/// set.
#[derive(Clone, Debug)]
pub struct FakeAppearance {
    scheme: Arc<watch::Sender<Option<Mode>>>,
    reduced_motion: Arc<watch::Sender<Option<bool>>>,
}

impl Default for FakeAppearance {
    fn default() -> Self {
        Self::new(None, None)
    }
}

impl FakeAppearance {
    /// A fake answering `scheme` and `reduced_motion` (`None`: unknown).
    #[must_use]
    pub fn new(scheme: Option<Mode>, reduced_motion: Option<bool>) -> Self {
        Self {
            scheme: Arc::new(watch::channel(scheme).0),
            reduced_motion: Arc::new(watch::channel(reduced_motion).0),
        }
    }

    /// The desktop's colour scheme changes to `scheme`.
    pub fn set_scheme(&self, scheme: Option<Mode>) {
        super::publish(&self.scheme, scheme);
    }

    /// The desktop's reduced-motion setting changes to `reduced`.
    pub fn set_reduced_motion(&self, reduced: Option<bool>) {
        super::publish(&self.reduced_motion, reduced);
    }

    pub(super) fn receivers(
        &self,
    ) -> (watch::Receiver<Option<Mode>>, watch::Receiver<Option<bool>>) {
        (self.scheme.subscribe(), self.reduced_motion.subscribe())
    }
}
