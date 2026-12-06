//! fluxer-native patch (PATCHES.md; #1577): the bundled FFmpeg DLLs, which the Windows
//! binding's avutil, avcodec and avformat functions call (`build.rs`, `dll_calls`).
//!
//! Each DLL is loaded once, by its full path with `LOAD_WITH_ALTERED_SEARCH_PATH` (its own
//! dependencies are found beside it): from the executable's folder (the installed
//! application's), else from the first absolute `PATH` entry that has it (a test binary).
//! Never by bare name: the default search order includes the current directory. A DLL the
//! executable already imports (swscale, avfilter… load avutil) is the same module either way.
//! Nothing is unloaded.

use std::ffi::OsStr;
use std::os::raw::{c_char, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::OnceLock;

use crate::ffi;

/// `LoadLibraryExW`: the DLL's own folder is searched for its dependencies.
const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x0000_0008;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
}

/// The libraries whose functions are forwarded, then the others (only searched for a
/// function whose name matched none of the first three's).
fn names() -> [String; 7] {
    [
        format!("avcodec-{}.dll", ffi::LIBAVCODEC_VERSION_MAJOR),
        format!("avformat-{}.dll", ffi::LIBAVFORMAT_VERSION_MAJOR),
        format!("avutil-{}.dll", ffi::LIBAVUTIL_VERSION_MAJOR),
        format!("avfilter-{}.dll", ffi::LIBAVFILTER_VERSION_MAJOR),
        format!("avdevice-{}.dll", ffi::LIBAVDEVICE_VERSION_MAJOR),
        format!("swscale-{}.dll", ffi::LIBSWSCALE_VERSION_MAJOR),
        format!("swresample-{}.dll", ffi::LIBSWRESAMPLE_VERSION_MAJOR),
    ]
}

/// A loaded module's handle (an address: modules are never unloaded).
#[derive(Clone, Copy)]
struct Module(usize);

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}

/// `name` from the executable's folder, else from the first absolute `PATH` entry that has
/// it (test binaries, whose DLLs are on `PATH`); always by its full path, never by bare name,
/// so the current directory and the rest of the default search order are never used.
fn load_one(name: &str) -> Option<Module> {
    // `current_exe` is `GetModuleFileNameW` of the executable on Windows.
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let on_path = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).collect::<Vec<_>>())
        .unwrap_or_default();
    beside
        .into_iter()
        .chain(on_path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(name))
        .filter(|path| path.is_file())
        .find_map(|path| load_path(&path))
}

fn load_path(path: &Path) -> Option<Module> {
    // SAFETY: a NUL-terminated UTF-16 full path; no file handle; a known flag.
    let module = unsafe {
        LoadLibraryExW(
            wide(path.as_os_str()).as_ptr(),
            std::ptr::null_mut(),
            LOAD_WITH_ALTERED_SEARCH_PATH,
        )
    };
    (!module.is_null()).then_some(Module(module as usize))
}

fn modules() -> &'static [(String, Option<Module>); 7] {
    static MODULES: OnceLock<[(String, Option<Module>); 7]> = OnceLock::new();
    MODULES.get_or_init(|| {
        names().map(|name| {
            let module = load_one(&name);
            (name, module)
        })
    })
}

/// Loads the DLLs (once); the name of the first of avcodec, avformat and avutil that could
/// not be loaded. Every forwarded call needs them: an application checks this at start-up.
pub fn load() -> Result<(), &'static str> {
    const NAMES: [&str; 3] = ["avcodec DLL", "avformat DLL", "avutil DLL"];
    for (index, (_, module)) in modules().iter().take(3).enumerate() {
        if module.is_none() {
            return Err(NAMES[index]);
        }
    }
    Ok(())
}

/// The address of the export `name` (NUL-terminated) of the first DLL that has it, kept in
/// `slot`. A function no DLL exports cannot be called: that panics, with its name (in an
/// `extern "C"` function: the process aborts, as it would have at load time).
pub(crate) fn address(slot: &AtomicPtr<c_void>, name: &'static [u8]) -> *mut c_void {
    let known = slot.load(Ordering::Acquire);
    if !known.is_null() {
        return known;
    }
    debug_assert!(name.ends_with(&[0]));
    let found = modules()
        .iter()
        .filter_map(|(_, module)| *module)
        .map(|module| {
            // SAFETY: a loaded module and a NUL-terminated name.
            unsafe { GetProcAddress(module.0 as *mut c_void, name.as_ptr().cast()) }
        })
        .find(|address| !address.is_null());
    match found {
        Some(address) => {
            slot.store(address, Ordering::Release);
            address
        }
        None => {
            let name = String::from_utf8_lossy(&name[..name.len().saturating_sub(1)]);
            let missing: Vec<&str> = modules()
                .iter()
                .filter(|(_, module)| module.is_none())
                .map(|(dll, _)| dll.as_str())
                .collect();
            panic!("FFmpeg: no bundled DLL exports {name} (not loaded: {missing:?})");
        }
    }
}
