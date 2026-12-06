//! The Windows side: DXGI, MediaFoundation, COM.

pub(crate) mod com;
pub(crate) mod encoder;
pub(crate) mod enumerate;
pub(crate) mod system;

use windows::core::HRESULT;

use crate::MfError;

/// A Windows error as this crate reports it.
pub(crate) fn error(context: &'static str, source: &windows::core::Error) -> MfError {
    MfError::Windows {
        context,
        code: source.code().0 as u32,
        message: source.message(),
    }
}

pub(crate) trait Context<T> {
    fn context(self, context: &'static str) -> Result<T, MfError>;
}

impl<T> Context<T> for windows::core::Result<T> {
    fn context(self, context: &'static str) -> Result<T, MfError> {
        self.map_err(|source| error(context, &source))
    }
}

/// The `HRESULT` of a windows error, as the pure driver takes it.
pub(crate) fn fault(context: &'static str, source: &windows::core::Error) -> crate::driver::Fault {
    crate::driver::Fault {
        context,
        code: source.code().0,
    }
}

/// `HRESULT` as text, for events whose status failed.
pub(crate) fn hresult_text(code: HRESULT) -> String {
    windows::core::Error::from(code).message()
}
