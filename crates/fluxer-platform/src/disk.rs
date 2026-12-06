//! Free disk space (read aloud spec §7.4): the natural voice's download is refused with a
//! status line when its volume has less than 200 MB free.

use std::io;
use std::path::Path;

/// The bytes free to this user on the volume of `dir`, or of its nearest existing ancestor
/// when `dir` does not exist yet (`statvfs` on Unix, `GetDiskFreeSpaceExW` on Windows).
///
/// # Errors
///
/// When no ancestor exists or the system call fails.
pub fn free_bytes(dir: &Path) -> io::Result<u64> {
    let existing = dir
        .ancestors()
        .find(|path| path.exists())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no existing ancestor"))?;
    free_on(existing)
}

#[cfg(target_os = "linux")]
fn free_on(path: &Path) -> io::Result<u64> {
    let stat = nix::sys::statvfs::statvfs(path).map_err(io::Error::from)?;
    Ok(stat.blocks_available().saturating_mul(stat.fragment_size()))
}

#[cfg(windows)]
fn free_on(path: &Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::core::PCWSTR;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut available = 0u64;
    // SAFETY: `wide` is a NUL-terminated UTF-16 path alive for the call; the out pointer is a
    // valid `u64`; the other two outputs are optional and left null.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut available), None, None) }
        .map_err(|error| io::Error::other(error.message()))?;
    Ok(available)
}

#[cfg(not(any(target_os = "linux", windows)))]
fn free_on(_path: &Path) -> io::Result<u64> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "free space is not measured here",
    ))
}
