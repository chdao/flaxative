//! Windows: a power request with a reason string (`powercfg /requests` lists it), for the
//! display and the system, cleared and closed when the inhibition is dropped.

use ::windows::Win32::Foundation::{CloseHandle, HANDLE};
use ::windows::Win32::System::Power::{
    POWER_REQUEST_TYPE, PowerClearRequest, PowerCreateRequest, PowerRequestDisplayRequired,
    PowerRequestSystemRequired, PowerSetRequest,
};
use ::windows::Win32::System::Threading::{
    POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0,
};
use ::windows::core::PWSTR;

use super::{Inhibition, KeepAwake, KeepAwakeError, Method, REASON};

/// `POWER_REQUEST_CONTEXT_VERSION`.
const CONTEXT_VERSION: u32 = 0;
/// What is requested, in order.
const REQUESTS: [POWER_REQUEST_TYPE; 2] = [PowerRequestDisplayRequired, PowerRequestSystemRequired];

pub(super) struct PowerRequests;

impl KeepAwake for PowerRequests {
    fn acquire(&self) -> Result<Box<dyn Inhibition>, KeepAwakeError> {
        let mut reason: Vec<u16> = flaxative_i18n::t(REASON)
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let context = REASON_CONTEXT {
            Version: CONTEXT_VERSION,
            Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 {
                SimpleReasonString: PWSTR(reason.as_mut_ptr()),
            },
        };
        // SAFETY: `context` is a valid simple-string REASON_CONTEXT whose string is
        // NUL-terminated and lives until the call returns (Windows copies it).
        let handle = unsafe { PowerCreateRequest(&raw const context) }
            .map_err(|error| KeepAwakeError::Refused(error.to_string()))?;
        let mut request = PowerRequest {
            handle,
            set: Vec::new(),
        };
        for kind in REQUESTS {
            // SAFETY: `handle` is the power request just created and still open.
            unsafe { PowerSetRequest(request.handle, kind) }
                .map_err(|error| KeepAwakeError::Refused(error.to_string()))?;
            request.set.push(kind);
        }
        tracing::info!("keeping the display awake (power request)");
        Ok(Box::new(request))
    }
}

/// An open power request and what is set on it; dropping it clears and closes it (also when
/// setting failed half-way).
struct PowerRequest {
    handle: HANDLE,
    set: Vec<POWER_REQUEST_TYPE>,
}

// SAFETY: a power request handle may be used and closed from any thread.
unsafe impl Send for PowerRequest {}

impl Inhibition for PowerRequest {
    fn method(&self) -> Method {
        Method::PowerRequest
    }
}

impl Drop for PowerRequest {
    fn drop(&mut self) {
        for kind in self.set.drain(..) {
            // SAFETY: `handle` is open and `kind` was set on it.
            if let Err(error) = unsafe { PowerClearRequest(self.handle, kind) } {
                tracing::warn!(%error, "clearing the power request failed");
            }
        }
        // SAFETY: `handle` is open and closed only here.
        if let Err(error) = unsafe { CloseHandle(self.handle) } {
            tracing::warn!(%error, "closing the power request failed");
        }
        tracing::info!("the display may sleep again");
    }
}
