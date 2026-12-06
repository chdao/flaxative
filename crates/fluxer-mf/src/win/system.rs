//! The Windows build, from the registry (no personal data: build numbers only).

use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::core::{HSTRING, PCWSTR, w};

const KEY: PCWSTR = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");

fn string(name: &str) -> Option<String> {
    let name = HSTRING::from(name);
    let mut buffer = [0u16; 64];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: the buffer is as large as `size` says; the strings live across the call.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            KEY,
            &name,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    Some(super::enumerate::text(&buffer))
}

fn dword(name: &str) -> Option<u32> {
    let name = HSTRING::from(name);
    let mut value = 0u32;
    let mut size = 4u32;
    // SAFETY: as above, for a DWORD.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            KEY,
            &name,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    Some(value)
}

pub(crate) fn build() -> Option<String> {
    let build = string("CurrentBuildNumber")?;
    let revision = dword("UBR")
        .map(|ubr| format!(".{ubr}"))
        .unwrap_or_default();
    let release = string("DisplayVersion")
        .map(|release| format!(" ({release})"))
        .unwrap_or_default();
    Some(format!("10.0.{build}{revision}{release}"))
}
