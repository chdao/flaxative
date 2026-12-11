//! The pseudo-locale (spec §10): every translated string wrapped in `⟦ ⟧`, so a text shown
//! without [`crate::t`] stands out. Compiled only with the `pseudo` feature, which only test
//! builds enable.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

/// The pseudo-locale's code, accepted by [`crate::set_language`] and [`crate::with_language`].
pub const PSEUDO: &str = "x-pseudo";

/// Wrapped texts, made once each and kept, so a source always gives the same pointer.
static WRAPPED: LazyLock<Mutex<HashMap<Box<str>, &'static str>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// `⟦source⟧`.
pub(crate) fn wrap(source: &str) -> &'static str {
    let mut wrapped = WRAPPED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(text) = wrapped.get(source) {
        return text;
    }
    let text: &'static str = Box::leak(format!("⟦{source}⟧").into_boxed_str());
    wrapped.insert(source.into(), text);
    text
}
