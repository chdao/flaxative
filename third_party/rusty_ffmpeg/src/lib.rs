mod avutil;
// fluxer-native patch (PATCHES.md): on Windows avutil's, avcodec's and avformat's functions
// call the bundled DLLs' exports, found at run time (#1577).
#[cfg(windows)]
pub mod fluxer_dll;

#[allow(
    non_snake_case,
    non_camel_case_types,
    non_upper_case_globals,
    improper_ctypes,
    improper_ctypes_definitions,
    unnecessary_transmutes,
    clippy::all
)]
pub mod ffi {
    #[cfg(feature = "ffmpeg6")]
    pub use crate::avutil::channel_layout::*;
    pub use crate::avutil::{_avutil::*, common::*, error::*, pixfmt::*, rational::*};
    #[cfg(not(windows))]
    include!(concat!(env!("OUT_DIR"), "/binding.rs"));
    // fluxer-native patch (PATCHES.md): `build.rs`'s `dll_calls` (#1577).
    #[cfg(windows)]
    include!(concat!(env!("OUT_DIR"), "/binding_dll.rs"));
}
