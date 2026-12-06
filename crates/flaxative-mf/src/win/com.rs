//! COM and MediaFoundation, owned by the thread that uses them (#888): joined and started when
//! the thread starts its work, left and shut down when it ends, each `MFStartup` balanced by
//! one `MFShutdown` ("call MFShutdown once for every previous call to MFStartup",
//! <https://learn.microsoft.com/en-us/windows/win32/api/mfapi/nf-mfapi-mfstartup>). The
//! previous encoder started MediaFoundation once per process on whatever thread came first
//! (a tokio worker) and joined COM on every thread it touched without ever leaving.

use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFShutdown, MFStartup};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

use super::Context;
use crate::MfError;

/// This thread in COM's multithreaded apartment with MediaFoundation started; undone on drop,
/// in reverse order. Not `Send`: it belongs to the thread that made it.
pub(crate) struct Apartment {
    com: bool,
    media_foundation: bool,
    _thread_bound: std::marker::PhantomData<*const ()>,
}

impl Apartment {
    pub(crate) fn enter() -> Result<Self, MfError> {
        // SAFETY: plain COM initialisation of this thread; balanced in `drop` when it
        // succeeded (S_OK or S_FALSE).
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut apartment = Self {
            com: hr.is_ok(),
            media_foundation: false,
            _thread_bound: std::marker::PhantomData,
        };
        if hr.is_err() {
            // RPC_E_CHANGED_MODE: the thread is in another apartment already. MediaFoundation
            // works there too; nothing to undo.
            tracing::debug!(hr = hr.0, "voice: this thread keeps its COM apartment");
        }
        // SAFETY: as above; balanced in `drop`.
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.context("MFStartup")?;
        apartment.media_foundation = true;
        Ok(apartment)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: undoes what `enter` did on this same thread (the type is not `Send`).
        unsafe {
            if self.media_foundation {
                let _ = MFShutdown();
            }
            if self.com {
                CoUninitialize();
            }
        }
    }
}
