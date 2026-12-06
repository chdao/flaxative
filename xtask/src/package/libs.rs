//! The shared libraries a packaged binary needs from the system before `main` runs, read
//! from the file itself (ELF `DT_NEEDED` entries, PE import and delay-import tables), and the
//! rules a release package must meet so that it starts on a clean machine.
//!
//! - **Linux**: every `DT_NEEDED` library is part of glibc or GCC's runtime (present on every
//!   distribution), or is a runtime dependency the package declares ([`LINUX_DECLARED`]:
//!   ALSA's `libasound.so.2`, which `AppRun` checks for and the install guide lists; PipeWire's
//!   `libpipewire-0.3.so.0` and GLib's `libglib-2.0`, `libgobject-2.0` and `libgio-2.0`,
//!   for screen share; libva's `libva.so.2` and `libva-drm.so.2`, which FFmpeg links for
//!   VAAPI decoding), or is one of the FFmpeg libraries the AppImage bundles under
//!   `usr/lib/flaxative` ([`LINUX_BUNDLED`]). Each bundled library is held to the same rule
//!   ([`check_linux_bundled`]), and every `RUNPATH` must be relative to `$ORIGIN`
//!   ([`check_runpath`]). Anything else would have to be bundled, so packaging fails and says
//!   which library it is.
//! - **Windows**: the exe imports no Visual C++ runtime DLL (static C runtime); the only ones
//!   shipped are those ONNX Runtime imports, app-local ([`WINDOWS_BUNDLED`]); the DLLs a
//!   minimal Windows lacks
//!   ([`WINDOWS_DELAY_LOADED`]: `msdmo.dll` from libwebrtc's audio device module, which the
//!   client never uses, and `opengl32.dll` from wgpu's GL backend, which loads it itself
//!   first) are delay-loaded (`.cargo/config.toml`); every other import is an API set or
//!   exists in the build machine's `System32`, or is one of the FFmpeg DLLs shipped next to the
//!   exe ([`WINDOWS_BUNDLED`]), which themselves may import only system DLLs and each other
//!   ([`check_windows_bundled`]: no MinGW runtime DLL). The release runner is Windows Server Core,
//!   the smallest Windows there is, so an exe that passes there loads on any Windows 10+.
//!
//! The parsers never panic on a malformed file: every read is bounds-checked.

use anyhow::{Context, Result, bail, ensure};

/// Libraries of glibc and of GCC's runtime: on every Linux system the client runs on.
pub const LINUX_SYSTEM: &[&str] = &[
    "ld-linux-x86-64.so.2",
    "libc.so.6",
    "libdl.so.2",
    "libgcc_s.so.1",
    "libm.so.6",
    "libpthread.so.0",
    "librt.so.1",
    // GCC's C++ runtime: ONNX Runtime's library needs it (read aloud); every desktop has it.
    "libstdc++.so.6",
];

/// Runtime dependencies the Linux package declares instead of bundling, with the package
/// that provides them on Debian and Ubuntu.
pub const LINUX_DECLARED: &[(&str, &str)] = &[
    // cpal's ALSA backend (PipeWire and PulseAudio serve ALSA clients). The AppImage
    // excludelist keeps it out of AppImages: it must match the system's ALSA plugins.
    ("libasound.so.2", "libasound2"),
    // Screen share (Screen share spec §12): stream audio through PipeWire (`flaxative-capture`'s
    // `pipewire_audio`), and libwebrtc's desktop capturer, whose ScreenCast portal path runs
    // a GLib main loop. Every desktop with PipeWire has GLib. Linked rather than opened at
    // run time, as the spec (§12) declares them; `AppRun`, the release workflow's clean
    // container and the install guide list them too (tests below; #243).
    ("libpipewire-0.3.so.0", "libpipewire-0.3-0"),
    ("libglib-2.0.so.0", "libglib2.0-0"),
    ("libgobject-2.0.so.0", "libglib2.0-0"),
    ("libgio-2.0.so.0", "libglib2.0-0"),
    // FFmpeg's VAAPI decoding (Task 63): libavutil links libva and libva-drm directly, so
    // libva stopped being optional. Every desktop with a GPU driver stack has it.
    ("libva.so.2", "libva2"),
    ("libva-drm.so.2", "libva-drm2"),
];

/// The FFmpeg libraries (LGPL v2.1+, `tools/ffmpeg`) the AppImage ships in
/// `usr/lib/flaxative`, by soname. They follow the FFmpeg version pinned in
/// `tools/ffmpeg/ffmpeg.lock` (8.0); packaging refuses an archive whose libraries differ.
pub const LINUX_BUNDLED: &[&str] = &[
    "libavcodec.so.62",
    "libavdevice.so.62",
    "libavfilter.so.11",
    "libavformat.so.62",
    "libavutil.so.60",
    "libswresample.so.6",
    "libswscale.so.9",
    // eSpeak NG (GPL-3.0-or-later, `tools/espeak-ng`, read aloud): Kokoro's phonemes and the
    // Linux system voice; `flaxative-speech` links it.
    "libespeak-ng.so.1",
    // ONNX Runtime (MIT, `tools/onnxruntime`, read aloud): loaded at run time by the natural
    // voice (`ort`'s `load-dynamic`), never linked.
    "libonnxruntime.so.1",
];

/// The FFmpeg DLLs the Windows installer puts next to `flaxative.exe`.
pub const WINDOWS_BUNDLED: &[&str] = &[
    "avcodec-62.dll",
    "avdevice-62.dll",
    "avfilter-11.dll",
    "avformat-62.dll",
    "avutil-60.dll",
    "swresample-6.dll",
    "swscale-9.dll",
    // eSpeak NG (read aloud), cross-built with mingw-w64 and linked through its import library.
    "libespeak-ng.dll",
    // ONNX Runtime (read aloud), Microsoft's build, loaded at run time by the natural voice.
    "onnxruntime.dll",
    // The Visual C++ runtime DLLs onnxruntime.dll imports, app-local (Charles 2026-12-04;
    // `onnxruntime::VC_RUNTIME_DLLS`, pinned in tools/onnxruntime/onnxruntime.lock).
    "msvcp140.dll",
    "msvcp140_1.dll",
    "vcruntime140.dll",
    "vcruntime140_1.dll",
];

/// Whether `dll` (lower case) is part of the Visual C++ redistributable.
fn is_vc_runtime(dll: &str) -> bool {
    ["vcruntime", "msvcp", "concrt", "vccorlib"]
        .iter()
        .any(|prefix| dll.starts_with(prefix))
}

/// MinGW runtime DLLs: a bundled DLL that imports one would not load on a clean Windows.
pub const WINDOWS_MINGW_RUNTIME: &[&str] = &[
    "libgcc_s_seh-1.dll",
    "libwinpthread-1.dll",
    "libstdc++-6.dll",
];

/// DLLs that are not on every Windows installation (Server Core has neither) and must
/// therefore be delay-loaded, never imported at load time.
pub const WINDOWS_DELAY_LOADED: &[&str] = &["msdmo.dll", "opengl32.dll"];

/// What a PE file imports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeImports {
    /// DLLs the loader resolves before the program starts.
    pub load_time: Vec<String>,
    /// DLLs loaded on the first call into them (`/DELAYLOAD`).
    pub delayed: Vec<String>,
}

/// The `DT_NEEDED` entries of a 64-bit little-endian ELF file, in file order.
pub fn elf_needed(bytes: &[u8]) -> Result<Vec<String>> {
    Ok(elf_dynamic(bytes)?.needed)
}

/// The `RUNPATH` (or legacy `RPATH`) entries of a 64-bit little-endian ELF file, split at
/// `:`; empty when it has none.
pub fn elf_runpath(bytes: &[u8]) -> Result<Vec<String>> {
    Ok(elf_dynamic(bytes)?.runpath)
}

/// What the dynamic section names.
struct ElfDynamic {
    needed: Vec<String>,
    runpath: Vec<String>,
}

fn elf_dynamic(bytes: &[u8]) -> Result<ElfDynamic> {
    const PT_LOAD: u32 = 1;
    const PT_DYNAMIC: u32 = 2;
    const DT_NULL: u64 = 0;
    const DT_NEEDED: u64 = 1;
    const DT_STRTAB: u64 = 5;
    const DT_STRSZ: u64 = 10;
    const DT_RPATH: u64 = 15;
    const DT_RUNPATH: u64 = 29;

    ensure!(bytes.get(..4) == Some(b"\x7fELF"), "not an ELF file");
    ensure!(
        bytes.get(4..6) == Some(&[2, 1]),
        "not a 64-bit little-endian ELF file"
    );
    let phoff = to_usize(read_u64(bytes, 0x20)?)?;
    let phentsize = usize::from(read_u16(bytes, 0x36)?);
    let phnum = usize::from(read_u16(bytes, 0x38)?);
    ensure!(phentsize >= 56, "ELF program headers of {phentsize} bytes");

    // (offset, vaddr, filesz) of each PT_LOAD, and the PT_DYNAMIC range.
    let mut loads = Vec::new();
    let mut dynamic = None;
    for index in 0..phnum {
        let at = index
            .checked_mul(phentsize)
            .and_then(|delta| phoff.checked_add(delta))
            .context("ELF program header table out of range")?;
        let kind = read_u32(bytes, at)?;
        let offset = read_u64(bytes, at + 8)?;
        let vaddr = read_u64(bytes, at + 16)?;
        let filesz = read_u64(bytes, at + 32)?;
        match kind {
            PT_LOAD => loads.push((offset, vaddr, filesz)),
            PT_DYNAMIC => dynamic = Some((offset, filesz)),
            _ => {}
        }
    }
    let (dyn_offset, dyn_size) = dynamic.context("no PT_DYNAMIC: a static binary")?;
    let to_offset = |vaddr: u64| -> Result<u64> {
        loads
            .iter()
            .find(|(_, start, size)| vaddr >= *start && vaddr - start < *size)
            .and_then(|(offset, start, _)| offset.checked_add(vaddr - start))
            .context("ELF address outside every PT_LOAD segment")
    };

    let mut needed = Vec::new();
    let mut runpaths = Vec::new();
    let mut strtab = None;
    let mut strsz = None;
    let entries = to_usize(dyn_size)? / 16;
    let dyn_offset = to_usize(dyn_offset)?;
    for index in 0..entries {
        let at = dyn_offset
            .checked_add(index * 16)
            .context("ELF dynamic section out of range")?;
        let tag = read_u64(bytes, at)?;
        let value = read_u64(bytes, at + 8)?;
        match tag {
            DT_NULL => break,
            DT_NEEDED => needed.push(value),
            DT_RPATH | DT_RUNPATH => runpaths.push(value),
            DT_STRTAB => strtab = Some(value),
            DT_STRSZ => strsz = Some(value),
            _ => {}
        }
    }
    let strtab = to_usize(to_offset(strtab.context("no DT_STRTAB")?)?)?;
    let strsz = to_usize(strsz.context("no DT_STRSZ")?)?;
    let table = strtab
        .checked_add(strsz)
        .and_then(|end| bytes.get(strtab..end))
        .context("ELF string table out of range")?;
    let needed = needed
        .into_iter()
        .map(|offset| c_string(table, to_usize(offset)?))
        .collect::<Result<Vec<_>>>()?;
    let mut runpath = Vec::new();
    for offset in runpaths {
        let text = c_string(table, to_usize(offset)?)?;
        runpath.extend(
            text.split(':')
                .filter(|entry| !entry.is_empty())
                .map(str::to_owned),
        );
    }
    Ok(ElfDynamic { needed, runpath })
}

/// The import and delay-import tables of a PE32+ file.
pub fn pe_imports(bytes: &[u8]) -> Result<PeImports> {
    const IMPORT: usize = 1;
    const DELAY_IMPORT: usize = 13;

    ensure!(bytes.get(..2) == Some(b"MZ"), "not a PE file");
    let pe = to_usize(u64::from(read_u32(bytes, 0x3c)?))?;
    ensure!(
        bytes.get(pe..pe.saturating_add(4)) == Some(b"PE\0\0"),
        "no PE signature"
    );
    let sections = usize::from(read_u16(bytes, pe + 6)?);
    let optional_size = usize::from(read_u16(bytes, pe + 20)?);
    let optional = pe + 24;
    ensure!(
        read_u16(bytes, optional)? == 0x20b,
        "not a PE32+ (64-bit) file"
    );
    let image_base = read_u64(bytes, optional + 24)?;
    let directories = to_usize(u64::from(read_u32(bytes, optional + 108)?))?;
    let directory = |index: usize| -> Result<u32> {
        if index >= directories {
            return Ok(0);
        }
        read_u32(bytes, optional + 112 + index * 8)
    };

    // (virtual address, mapped size, raw offset, raw size) of each section.
    let table = optional
        .checked_add(optional_size)
        .context("PE section table out of range")?;
    let mut mapped = Vec::with_capacity(sections.min(96));
    for index in 0..sections {
        let at = table + index * 40;
        let virtual_size = read_u32(bytes, at + 8)?;
        let address = read_u32(bytes, at + 12)?;
        let raw_size = read_u32(bytes, at + 16)?;
        let raw_offset = read_u32(bytes, at + 20)?;
        mapped.push((address, virtual_size.max(raw_size), raw_offset, raw_size));
    }
    let to_offset = |rva: u32| -> Result<usize> {
        let (address, _, raw_offset, _) = mapped
            .iter()
            .find(|(address, size, _, raw_size)| {
                rva >= *address && rva - address < *size && rva - address < *raw_size
            })
            .context("PE address outside every section")?;
        to_usize(u64::from(*raw_offset) + u64::from(rva - address))
    };
    let name_at = |rva: u32| -> Result<String> { c_string(bytes, to_offset(rva)?) };

    let mut imports = PeImports::default();
    let import_rva = directory(IMPORT)?;
    if import_rva != 0 {
        let start = to_offset(import_rva)?;
        for index in 0.. {
            let at = start + index * 20;
            let name = read_u32(bytes, at + 12)?;
            if name == 0 {
                break;
            }
            imports.load_time.push(name_at(name)?);
        }
    }
    let delay_rva = directory(DELAY_IMPORT)?;
    if delay_rva != 0 {
        let start = to_offset(delay_rva)?;
        for index in 0.. {
            let at = start + index * 32;
            let attributes = read_u32(bytes, at)?;
            let name = read_u32(bytes, at + 4)?;
            if name == 0 {
                break;
            }
            // Bit 0 set: the fields are RVAs; clear (very old linkers): virtual addresses.
            let name = if attributes & 1 == 1 {
                name
            } else {
                u64::from(name)
                    .checked_sub(image_base)
                    .and_then(|rva| u32::try_from(rva).ok())
                    .context("PE delay-import name before the image base")?
            };
            imports.delayed.push(name_at(name)?);
        }
    }
    Ok(imports)
}

/// Whether a Linux package may need `lib` at load time: part of glibc or GCC's runtime,
/// declared, or bundled.
fn linux_allowed(lib: &str) -> bool {
    LINUX_SYSTEM.contains(&lib)
        || LINUX_DECLARED.iter().any(|(name, _)| *name == lib)
        || LINUX_BUNDLED.contains(&lib)
}

/// Checks `needed` (of the Linux binary) against [`LINUX_SYSTEM`], [`LINUX_DECLARED`] and
/// [`LINUX_BUNDLED`].
pub fn check_linux(needed: &[String]) -> Result<()> {
    let unexpected: Vec<&str> = needed
        .iter()
        .map(String::as_str)
        .filter(|lib| !linux_allowed(lib))
        .collect();
    ensure!(
        unexpected.is_empty(),
        "the binary needs {} at load time, which a clean system may lack: bundle it into the \
         AppImage, load it at run time, or declare it (LINUX_DECLARED in xtask/src/package/libs.rs, \
         AppRun, docs/guides/install.md) — see xtask/README.md",
        unexpected.join(", ")
    );
    Ok(())
}

/// Checks the bundled Linux libraries, given as (soname, its `DT_NEEDED` entries): exactly
/// [`LINUX_BUNDLED`], each needing only system, declared or other bundled libraries.
/// (AppImages are packed on Linux only; elsewhere only the tests call it.)
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn check_linux_bundled(libraries: &[(String, Vec<String>)]) -> Result<()> {
    let mut problems = Vec::new();
    let mut names: Vec<&str> = libraries.iter().map(|(name, _)| name.as_str()).collect();
    names.sort_unstable();
    let mut expected = LINUX_BUNDLED.to_vec();
    expected.sort_unstable();
    if names != expected {
        problems.push(format!(
            "the bundled libraries are {}, expected {} (LINUX_BUNDLED follows tools/ffmpeg/ffmpeg.lock)",
            names.join(", "),
            expected.join(", ")
        ));
    }
    for (name, needed) in libraries {
        let unexpected: Vec<&str> = needed
            .iter()
            .map(String::as_str)
            .filter(|lib| !linux_allowed(lib))
            .collect();
        if !unexpected.is_empty() {
            problems.push(format!(
                "the bundled {name} needs {}, which a clean system may lack",
                unexpected.join(", ")
            ));
        }
    }
    ensure!(problems.is_empty(), "{}", problems.join("\n"));
    Ok(())
}

/// Checks the `RUNPATH` entries of a packaged file: each must be relative to `$ORIGIN`
/// (an absolute path would point into the build machine, or wherever a user happens to have
/// libraries of the same name).
pub fn check_runpath(what: &str, runpath: &[String]) -> Result<()> {
    let absolute: Vec<&str> = runpath
        .iter()
        .map(String::as_str)
        .filter(|entry| !(entry.starts_with("$ORIGIN") || entry.starts_with("${ORIGIN}")))
        .collect();
    ensure!(
        absolute.is_empty(),
        "{what} has RUNPATH entries not relative to $ORIGIN: {} (build with FLAXATIVE_PACKAGE=1)",
        absolute.join(":")
    );
    Ok(())
}

/// Checks the imports of the Windows exe; `in_system32` says whether a DLL (lower case) is
/// in the build machine's `System32`.
pub fn check_windows(imports: &PeImports, in_system32: impl Fn(&str) -> bool) -> Result<()> {
    let mut problems = Vec::new();
    for dll in &imports.load_time {
        let lower = dll.to_ascii_lowercase();
        if WINDOWS_DELAY_LOADED.contains(&lower.as_str()) {
            problems.push(format!(
                "{dll} is imported at load time; it must be delay-loaded (`/DELAYLOAD`, \
                 .cargo/config.toml) because not every Windows has it"
            ));
        } else if is_vc_runtime(&lower) {
            problems.push(format!(
                "{dll} is part of the Visual C++ redistributable; link the C runtime statically \
                 (`+crt-static`, .cargo/config.toml)"
            ));
        } else if !(WINDOWS_BUNDLED.contains(&lower.as_str())
            || is_system_dll(&lower, &in_system32))
        {
            problems.push(format!("{dll} is not a system DLL (not in System32)"));
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    bail!(
        "the exe would not load on a clean Windows:\n  {}",
        problems.join("\n  ")
    )
}

fn is_system_dll(lower: &str, in_system32: impl Fn(&str) -> bool) -> bool {
    lower.starts_with("api-ms-win-") || lower.starts_with("ext-ms-") || in_system32(lower)
}

/// Checks the bundled DLLs, given as (file name, its imports): exactly [`WINDOWS_BUNDLED`],
/// each importing only system DLLs and other bundled ones at load time, never a MinGW
/// runtime DLL ([`WINDOWS_MINGW_RUNTIME`]).
pub fn check_windows_bundled(
    dlls: &[(String, PeImports)],
    in_system32: impl Fn(&str) -> bool,
) -> Result<()> {
    let mut problems = Vec::new();
    let mut names: Vec<String> = dlls
        .iter()
        .map(|(name, _)| name.to_ascii_lowercase())
        .collect();
    names.sort_unstable();
    let mut expected: Vec<String> = WINDOWS_BUNDLED
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    expected.sort_unstable();
    if names != expected {
        problems.push(format!(
            "the bundled DLLs are {}, expected {} (WINDOWS_BUNDLED follows tools/ffmpeg/ffmpeg.lock)",
            names.join(", "),
            expected.join(", ")
        ));
    }
    for (name, imports) in dlls {
        for dll in &imports.load_time {
            let lower = dll.to_ascii_lowercase();
            if WINDOWS_MINGW_RUNTIME.contains(&lower.as_str()) {
                problems.push(format!(
                    "{name} imports {dll}, MinGW's runtime; link it statically (tools/ffmpeg/build.sh)"
                ));
            } else if is_vc_runtime(&lower) && !WINDOWS_BUNDLED.contains(&lower.as_str()) {
                // Never the machine's own copy: a clean Windows has none.
                problems.push(format!(
                    "{name} imports {dll}, a Visual C++ runtime DLL that is not shipped \
                     (tools/onnxruntime/onnxruntime.lock [vc_runtime.dlls])"
                ));
            } else if !(WINDOWS_BUNDLED.contains(&lower.as_str())
                || is_system_dll(&lower, &in_system32))
            {
                problems.push(format!("{name} imports {dll}, which is not a system DLL"));
            }
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    bail!(
        "the bundled DLLs would not load on a clean Windows:\n  {}",
        problems.join("\n  ")
    )
}

/// `IMAGE_SUBSYSTEM_WINDOWS_GUI`: a program Windows starts without a console.
pub const PE_SUBSYSTEM_GUI: u16 = 2;
/// `IMAGE_SUBSYSTEM_WINDOWS_CUI`: a console program.
pub const PE_SUBSYSTEM_CONSOLE: u16 = 3;

/// The `Subsystem` field of a PE32+ file's optional header.
pub fn pe_subsystem(bytes: &[u8]) -> Result<u16> {
    ensure!(bytes.get(..2) == Some(b"MZ"), "not a PE file");
    let pe = to_usize(u64::from(read_u32(bytes, 0x3c)?))?;
    ensure!(
        bytes.get(pe..pe.saturating_add(4)) == Some(b"PE\0\0"),
        "no PE signature"
    );
    let optional = pe + 24;
    ensure!(
        read_u16(bytes, optional)? == 0x20b,
        "not a PE32+ (64-bit) file"
    );
    read_u16(bytes, optional + 68)
}

/// Checks that the Windows exe is a GUI program: a console program gets a console window
/// when started from Explorer or a shortcut (#657). Its command-line output attaches to the
/// parent's console instead (`apps/flaxative/src/main.rs`).
pub fn check_windows_subsystem(subsystem: u16) -> Result<()> {
    ensure!(
        subsystem == PE_SUBSYSTEM_GUI,
        "the exe's subsystem is {subsystem}{}, not the GUI subsystem ({PE_SUBSYSTEM_GUI}): it \
         would open a console window with the app; `apps/flaxative/src/main.rs` sets \
         `windows_subsystem = \"windows\"` for release builds",
        if subsystem == PE_SUBSYSTEM_CONSOLE {
            " (console)"
        } else {
            ""
        }
    );
    Ok(())
}

fn read_u16(bytes: &[u8], at: usize) -> Result<u16> {
    let raw = at
        .checked_add(2)
        .and_then(|end| bytes.get(at..end))
        .context("file truncated")?;
    Ok(u16::from_le_bytes([raw[0], raw[1]]))
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32> {
    let raw = at
        .checked_add(4)
        .and_then(|end| bytes.get(at..end))
        .context("file truncated")?;
    Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

fn read_u64(bytes: &[u8], at: usize) -> Result<u64> {
    let raw = at
        .checked_add(8)
        .and_then(|end| bytes.get(at..end))
        .context("file truncated")?;
    let mut value = [0; 8];
    value.copy_from_slice(raw);
    Ok(u64::from_le_bytes(value))
}

fn to_usize(value: u64) -> Result<usize> {
    usize::try_from(value).context("offset out of range")
}

/// The NUL-terminated ASCII string at `at`.
fn c_string(bytes: &[u8], at: usize) -> Result<String> {
    let rest = bytes.get(at..).context("string out of range")?;
    let len = rest
        .iter()
        .position(|byte| *byte == 0)
        .context("unterminated string")?;
    let text = std::str::from_utf8(&rest[..len]).context("library name is not UTF-8")?;
    ensure!(!text.is_empty(), "empty library name");
    Ok(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    /// A minimal ELF64 file: one `PT_LOAD` covering the file at `0x40_0000`, one
    /// `PT_DYNAMIC` whose `DT_STRTAB` is given as a virtual address.
    fn elf(needed: &[&str]) -> Vec<u8> {
        elf_with_runpath(needed, None)
    }

    /// [`elf`] with a `DT_RUNPATH` entry.
    fn elf_with_runpath(needed: &[&str], runpath: Option<&str>) -> Vec<u8> {
        const BASE: u64 = 0x40_0000;
        let phoff = 64u64;
        let dyn_off = phoff + 2 * 56;
        let mut strtab = vec![0u8];
        let mut offsets = Vec::new();
        for name in needed {
            offsets.push(strtab.len() as u64);
            strtab.extend_from_slice(name.as_bytes());
            strtab.push(0);
        }
        let runpath_offset = runpath.map(|text| {
            let offset = strtab.len() as u64;
            strtab.extend_from_slice(text.as_bytes());
            strtab.push(0);
            offset
        });
        // NEEDED…, RUNPATH?, STRTAB, STRSZ, NULL
        let entries = needed.len() as u64 + u64::from(runpath.is_some()) + 3;
        let str_off = dyn_off + entries * 16;
        let len = str_off + strtab.len() as u64;

        let mut out = Vec::new();
        out.extend_from_slice(b"\x7fELF");
        out.extend_from_slice(&[2, 1, 1, 0]);
        out.resize(16, 0);
        out.extend_from_slice(&3u16.to_le_bytes()); // e_type: shared object (PIE)
        out.extend_from_slice(&62u16.to_le_bytes()); // e_machine: x86_64
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes()); // e_entry
        out.extend_from_slice(&phoff.to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes()); // e_shoff
        out.extend_from_slice(&0u32.to_le_bytes()); // e_flags
        out.extend_from_slice(&64u16.to_le_bytes()); // e_ehsize
        out.extend_from_slice(&56u16.to_le_bytes()); // e_phentsize
        out.extend_from_slice(&2u16.to_le_bytes()); // e_phnum
        out.extend_from_slice(&[0; 6]); // e_shentsize, e_shnum, e_shstrndx
        assert_eq!(out.len(), 64);
        let phdr = |out: &mut Vec<u8>, kind: u32, offset: u64, vaddr: u64, size: u64| {
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&4u32.to_le_bytes()); // p_flags
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(&vaddr.to_le_bytes());
            out.extend_from_slice(&vaddr.to_le_bytes()); // p_paddr
            out.extend_from_slice(&size.to_le_bytes()); // p_filesz
            out.extend_from_slice(&size.to_le_bytes()); // p_memsz
            out.extend_from_slice(&8u64.to_le_bytes()); // p_align
        };
        phdr(&mut out, 1, 0, BASE, len);
        phdr(&mut out, 2, dyn_off, BASE + dyn_off, entries * 16);
        let dynamic = |out: &mut Vec<u8>, tag: i64, value: u64| {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&value.to_le_bytes());
        };
        for offset in offsets {
            dynamic(&mut out, 1, offset);
        }
        if let Some(offset) = runpath_offset {
            dynamic(&mut out, 29, offset);
        }
        dynamic(&mut out, 5, BASE + str_off);
        dynamic(&mut out, 10, strtab.len() as u64);
        dynamic(&mut out, 0, 0);
        out.extend_from_slice(&strtab);
        assert_eq!(out.len() as u64, len);
        out
    }

    /// A minimal PE32+ file with one section (raw data at 0x400, mapped at 0x1000) holding
    /// the import descriptors, the delay-import descriptors and the DLL names.
    fn pe(load_time: &[&str], delayed: &[&str]) -> Vec<u8> {
        const RAW: u32 = 0x400;
        const VA: u32 = 0x1000;
        let imports_at = 0u32;
        let delayed_at = (load_time.len() as u32 + 1) * 20;
        let mut names_at = delayed_at + (delayed.len() as u32 + 1) * 32;
        let mut section = vec![0u8; names_at as usize];
        let mut name_rvas = Vec::new();
        for name in load_time.iter().chain(delayed) {
            name_rvas.push(VA + names_at);
            section.extend_from_slice(name.as_bytes());
            section.push(0);
            names_at = section.len() as u32;
        }
        for (index, rva) in name_rvas[..load_time.len()].iter().enumerate() {
            let at = (imports_at + index as u32 * 20 + 12) as usize;
            section[at..at + 4].copy_from_slice(&rva.to_le_bytes());
            // FirstThunk, non-zero like a real descriptor.
            section[at + 4..at + 8].copy_from_slice(&VA.to_le_bytes());
        }
        for (index, rva) in name_rvas[load_time.len()..].iter().enumerate() {
            let at = (delayed_at + index as u32 * 32) as usize;
            section[at..at + 4].copy_from_slice(&1u32.to_le_bytes()); // RVA-based
            section[at + 4..at + 8].copy_from_slice(&rva.to_le_bytes());
        }

        let mut out = vec![0u8; 0x40];
        out[0..2].copy_from_slice(b"MZ");
        out[0x3c..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        out.extend_from_slice(b"PE\0\0");
        out.extend_from_slice(&0x8664u16.to_le_bytes()); // Machine: x64
        out.extend_from_slice(&1u16.to_le_bytes()); // NumberOfSections
        out.extend_from_slice(&[0; 12]); // TimeDateStamp, symbol table, symbol count
        out.extend_from_slice(&240u16.to_le_bytes()); // SizeOfOptionalHeader
        out.extend_from_slice(&0x22u16.to_le_bytes()); // Characteristics
        let optional = out.len();
        out.resize(optional + 240, 0);
        out[optional..optional + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        out[optional + 24..optional + 32].copy_from_slice(&0x1_4000_0000u64.to_le_bytes());
        out[optional + 108..optional + 112].copy_from_slice(&16u32.to_le_bytes());
        let directory = |out: &mut Vec<u8>, index: usize, rva: u32, size: u32| {
            let at = optional + 112 + index * 8;
            out[at..at + 4].copy_from_slice(&rva.to_le_bytes());
            out[at + 4..at + 8].copy_from_slice(&size.to_le_bytes());
        };
        directory(&mut out, 1, VA + imports_at, delayed_at - imports_at);
        if !delayed.is_empty() {
            directory(
                &mut out,
                13,
                VA + delayed_at,
                delayed.len() as u32 * 32 + 32,
            );
        }
        let size = section.len() as u32;
        out.extend_from_slice(b".idata\0\0");
        out.extend_from_slice(&size.to_le_bytes()); // VirtualSize
        out.extend_from_slice(&VA.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes()); // SizeOfRawData
        out.extend_from_slice(&RAW.to_le_bytes());
        out.extend_from_slice(&[0; 16]);
        out.resize(RAW as usize, 0);
        out.extend_from_slice(&section);
        out
    }

    #[test]
    fn elf_needed_lists_the_libraries_in_order() {
        let file = elf(&["libasound.so.2", "libm.so.6", "libc.so.6"]);
        assert_eq!(
            elf_needed(&file).unwrap(),
            strings(&["libasound.so.2", "libm.so.6", "libc.so.6"])
        );
        assert_eq!(elf_needed(&elf(&[])).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn pe_imports_separates_load_time_and_delayed_dlls() {
        let file = pe(
            &["KERNEL32.dll", "user32.dll"],
            &["msdmo.dll", "opengl32.dll"],
        );
        assert_eq!(
            pe_imports(&file).unwrap(),
            PeImports {
                load_time: strings(&["KERNEL32.dll", "user32.dll"]),
                delayed: strings(&["msdmo.dll", "opengl32.dll"]),
            }
        );
        assert_eq!(
            pe_imports(&pe(&["KERNEL32.dll"], &[])).unwrap(),
            PeImports {
                load_time: strings(&["KERNEL32.dll"]),
                delayed: Vec::new(),
            }
        );
    }

    /// [`pe`] with the optional header's `Subsystem` set.
    fn pe_with_subsystem(subsystem: u16) -> Vec<u8> {
        let mut file = pe(&["KERNEL32.dll"], &[]);
        // e_lfanew 0x40, then the 4-byte signature and the 20-byte file header.
        let at = 0x40 + 24 + 68;
        file[at..at + 2].copy_from_slice(&subsystem.to_le_bytes());
        file
    }

    #[test]
    fn pe_subsystem_reads_the_optional_header() {
        assert_eq!(pe_subsystem(&pe_with_subsystem(2)).unwrap(), 2);
        assert_eq!(pe_subsystem(&pe_with_subsystem(3)).unwrap(), 3);
        let file = pe_with_subsystem(2);
        for len in 0..0x40 + 24 + 70 {
            assert!(pe_subsystem(&file[..len]).is_err(), "PE cut at {len}");
        }
        assert!(pe_subsystem(&elf(&["libc.so.6"])).is_err());
    }

    /// #657: a console exe gets a console window when started from Explorer or a shortcut.
    #[test]
    fn the_windows_exe_must_be_a_gui_program() {
        check_windows_subsystem(2).unwrap();
        let error = check_windows_subsystem(3).unwrap_err().to_string();
        assert!(error.contains("console"), "{error}");
        assert!(check_windows_subsystem(0).is_err());
    }

    #[test]
    fn malformed_files_are_errors_not_panics() {
        let elf_file = elf(&["libc.so.6"]);
        let pe_file = pe(&["KERNEL32.dll"], &["msdmo.dll"]);
        for len in 0..elf_file.len() {
            assert!(elf_needed(&elf_file[..len]).is_err(), "ELF cut at {len}");
        }
        for len in 0..pe_file.len() {
            // A cut inside the trailing name may still parse; it must never panic.
            let _ = pe_imports(&pe_file[..len]);
        }
        assert!(pe_imports(&pe_file[..0x200]).is_err());
        assert!(elf_needed(&pe_file).is_err());
        assert!(pe_imports(&elf_file).is_err());
        assert!(elf_needed(b"\x7fELF\x01\x01\x01").is_err(), "32-bit");
        let mut huge = elf_file.clone();
        huge[0x20..0x28].copy_from_slice(&u64::MAX.to_le_bytes()); // e_phoff
        assert!(elf_needed(&huge).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn this_test_binary_needs_libc() {
        let bytes = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let needed = elf_needed(&bytes).unwrap();
        assert!(needed.iter().any(|lib| lib == "libc.so.6"), "{needed:?}");
    }

    #[cfg(windows)]
    #[test]
    fn this_test_binary_imports_kernel32() {
        let bytes = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let imports = pe_imports(&bytes).unwrap();
        assert!(
            imports
                .load_time
                .iter()
                .any(|dll| dll.eq_ignore_ascii_case("kernel32.dll")),
            "{imports:?}"
        );
    }

    #[test]
    fn linux_accepts_glibc_and_the_declared_audio_library() {
        check_linux(&strings(&[
            "libasound.so.2",
            "libpipewire-0.3.so.0",
            "libglib-2.0.so.0",
            "libgobject-2.0.so.0",
            "libgio-2.0.so.0",
            "libm.so.6",
            "libc.so.6",
            "libgcc_s.so.1",
            "ld-linux-x86-64.so.2",
        ]))
        .unwrap();
    }

    #[test]
    fn linux_refuses_an_undeclared_library_and_names_it() {
        let error = check_linux(&strings(&["libc.so.6", "libgtk-3.so.0", "libX11.so.6"]))
            .unwrap_err()
            .to_string();
        assert!(error.contains("libgtk-3.so.0"), "{error}");
        assert!(error.contains("libX11.so.6"), "{error}");
        assert!(!error.contains("libc.so.6"), "{error}");
    }

    #[test]
    fn windows_accepts_system_dlls_api_sets_and_delay_loaded_ones() {
        let imports = PeImports {
            load_time: strings(&[
                "KERNEL32.dll",
                "api-ms-win-core-synch-l1-2-0.dll",
                "winmm.dll",
            ]),
            delayed: strings(&["msdmo.dll", "opengl32.dll"]),
        };
        let system32 = |dll: &str| ["kernel32.dll", "winmm.dll"].contains(&dll);
        check_windows(&imports, system32).unwrap();
    }

    #[test]
    fn windows_refuses_load_time_imports_of_optional_dlls() {
        let imports = PeImports {
            load_time: strings(&["KERNEL32.dll", "MSDMO.dll", "opengl32.dll"]),
            delayed: Vec::new(),
        };
        let error = check_windows(&imports, |_| true).unwrap_err().to_string();
        assert!(error.contains("MSDMO.dll"), "{error}");
        assert!(error.contains("opengl32.dll"), "{error}");
        assert!(error.contains("delay"), "{error}");
    }

    #[test]
    fn windows_refuses_the_vc_redistributable_and_dlls_missing_from_system32() {
        let imports = PeImports {
            load_time: strings(&["KERNEL32.dll", "VCRUNTIME140.dll", "foo.dll"]),
            delayed: Vec::new(),
        };
        let error = check_windows(&imports, |dll| dll != "foo.dll")
            .unwrap_err()
            .to_string();
        assert!(error.contains("VCRUNTIME140.dll"), "{error}");
        assert!(error.contains("foo.dll"), "{error}");
        assert!(!error.contains("KERNEL32.dll"), "{error}");
    }

    #[test]
    fn elf_runpath_is_read_and_split() {
        let file = elf_with_runpath(&["libc.so.6"], Some("$ORIGIN:$ORIGIN/../lib/flaxative"));
        assert_eq!(
            elf_runpath(&file).unwrap(),
            strings(&["$ORIGIN", "$ORIGIN/../lib/flaxative"])
        );
        assert_eq!(elf_needed(&file).unwrap(), strings(&["libc.so.6"]));
        assert!(elf_runpath(&elf(&["libc.so.6"])).unwrap().is_empty());
    }

    #[test]
    fn runpath_must_be_origin_relative() {
        check_runpath("x", &strings(&["$ORIGIN", "$ORIGIN/../lib/flaxative"])).unwrap();
        check_runpath("x", &[]).unwrap();
        let error = check_runpath("flaxative", &strings(&["$ORIGIN", "/home/me/ffmpeg/lib"]))
            .unwrap_err()
            .to_string();
        assert!(error.contains("/home/me/ffmpeg/lib"), "{error}");
        assert!(error.contains("flaxative"), "{error}");
    }

    #[test]
    fn bundled_lists_name_onnxruntime() {
        assert!(LINUX_BUNDLED.contains(&crate::onnxruntime::LINUX_LIBRARY));
        assert!(WINDOWS_BUNDLED.contains(&crate::onnxruntime::WINDOWS_LIBRARY));
        assert!(LINUX_SYSTEM.contains(&"libstdc++.so.6"));
        // The bundled DLLs may import the shipped Visual C++ runtime, never another one.
        for dll in crate::onnxruntime::VC_RUNTIME_DLLS {
            assert!(WINDOWS_BUNDLED.contains(dll), "{dll}");
        }
        let vc = PeImports {
            load_time: vec!["MSVCP140.dll".to_owned(), "KERNEL32.dll".to_owned()],
            delayed: Vec::new(),
        };
        let others: Vec<(String, PeImports)> = WINDOWS_BUNDLED
            .iter()
            .map(|name| {
                let imports = if *name == "onnxruntime.dll" {
                    vc.clone()
                } else {
                    PeImports {
                        load_time: vec!["KERNEL32.dll".to_owned()],
                        delayed: Vec::new(),
                    }
                };
                ((*name).to_owned(), imports)
            })
            .collect();
        check_windows_bundled(&others, |dll| dll == "kernel32.dll").unwrap();
        let mut other_vc = others;
        other_vc[0].1 = PeImports {
            load_time: vec!["CONCRT140.dll".to_owned()],
            delayed: Vec::new(),
        };
        // Even with the build machine's System32 holding it.
        let error = check_windows_bundled(&other_vc, |_| true)
            .unwrap_err()
            .to_string();
        assert!(error.contains("CONCRT140.dll"), "{error}");
    }

    #[test]
    fn bundled_lists_name_espeak() {
        assert!(LINUX_BUNDLED.contains(&crate::espeak_ng::LINUX_LIBRARY));
        assert!(WINDOWS_BUNDLED.contains(&crate::espeak_ng::WINDOWS_LIBRARY));
    }

    fn bundled(extra: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
        let mut libraries: Vec<(String, Vec<String>)> = LINUX_BUNDLED
            .iter()
            .map(|name| {
                (
                    (*name).to_owned(),
                    strings(&["libavutil.so.60", "libm.so.6", "libc.so.6"]),
                )
            })
            .collect();
        for (name, needed) in extra {
            match libraries.iter_mut().find(|(n, _)| n == name) {
                Some(entry) => entry.1 = strings(needed),
                None => libraries.push(((*name).to_owned(), strings(needed))),
            }
        }
        libraries
    }

    #[test]
    fn bundled_libraries_need_only_system_declared_or_bundled() {
        // libavutil links libva for VAAPI; libavcodec needs its siblings.
        check_linux_bundled(&bundled(&[
            (
                "libavutil.so.60",
                &["libva.so.2", "libva-drm.so.2", "libm.so.6", "libc.so.6"],
            ),
            (
                "libavcodec.so.62",
                &["libswresample.so.6", "libavutil.so.60", "libc.so.6"],
            ),
        ]))
        .unwrap();
        // The binary may need the bundled libraries.
        check_linux(&strings(&["libavcodec.so.62", "libc.so.6"])).unwrap();

        let error = check_linux_bundled(&bundled(&[(
            "libavcodec.so.62",
            &["libdrm.so.2", "libavutil.so.60"],
        )]))
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("libavcodec.so.62 needs libdrm.so.2"),
            "{error}"
        );

        // A missing or extra library (another FFmpeg version) is refused.
        let mut missing = bundled(&[]);
        missing.retain(|(name, _)| name != "libswscale.so.9");
        assert!(check_linux_bundled(&missing).is_err());
        let extra = bundled(&[("libpostproc.so.59", &["libc.so.6"])]);
        assert!(check_linux_bundled(&extra).is_err());
    }

    #[test]
    fn libva_is_declared_with_its_packages() {
        let package = |library: &str| {
            LINUX_DECLARED
                .iter()
                .find(|(name, _)| *name == library)
                .map(|(_, package)| *package)
        };
        assert_eq!(package("libva.so.2"), Some("libva2"));
        assert_eq!(package("libva-drm.so.2"), Some("libva-drm2"));
        check_linux(&strings(&["libva.so.2", "libva-drm.so.2"])).unwrap();
    }

    #[test]
    fn bundled_dlls_need_only_system_dlls_and_each_other() {
        let system32 =
            |dll: &str| ["kernel32.dll", "msvcrt.dll", "bcrypt.dll", "user32.dll"].contains(&dll);
        let imports = |dlls: &[&str]| PeImports {
            load_time: strings(dlls),
            delayed: Vec::new(),
        };
        let mut dlls: Vec<(String, PeImports)> = WINDOWS_BUNDLED
            .iter()
            .map(|name| {
                (
                    (*name).to_owned(),
                    imports(&["KERNEL32.dll", "msvcrt.dll", "avutil-60.dll"]),
                )
            })
            .collect();
        check_windows_bundled(&dlls, system32).unwrap();
        // The exe may import them at load time.
        check_windows(&imports(&["KERNEL32.dll", "avcodec-62.dll"]), system32).unwrap();

        dlls[0].1 = imports(&["KERNEL32.dll", "libwinpthread-1.dll", "libgcc_s_seh-1.dll"]);
        let error = check_windows_bundled(&dlls, system32)
            .unwrap_err()
            .to_string();
        assert!(error.contains("libwinpthread-1.dll"), "{error}");
        assert!(error.contains("libgcc_s_seh-1.dll"), "{error}");
        assert!(error.contains("MinGW"), "{error}");

        dlls.pop();
        assert!(
            check_windows_bundled(&dlls, system32).is_err(),
            "one DLL missing"
        );
    }

    /// Every runtime dependency in [`LINUX_DECLARED`] is declared where a user and the
    /// release check look for it, not only here (#243): `AppRun` names the library and its
    /// package when it is missing, the release's clean-machine job installs exactly the
    /// declared packages, and the install guide (`docs/guides/install.md`) lists them.
    mod declared_everywhere {
        use super::super::LINUX_DECLARED;

        const APPRUN: &str = include_str!("../../../packaging/linux/AppRun");
        const RELEASE: &str = include_str!("../../../.forgejo/workflows/release.yaml");
        const INSTALL_GUIDE: &str = include_str!("../../../docs/guides/install.md");

        fn packages() -> Vec<&'static str> {
            let mut packages: Vec<&str> = LINUX_DECLARED.iter().map(|(_, deb)| *deb).collect();
            packages.dedup();
            packages
        }

        fn has_word(text: &str, word: &str) -> bool {
            text.split(|c: char| {
                c.is_whitespace() || matches!(c, '`' | ',' | ';' | ':' | '|' | '(' | ')')
            })
            .any(|token| token == word)
        }

        #[test]
        fn apprun_checks_every_declared_library_and_names_its_package() {
            for (library, package) in LINUX_DECLARED {
                assert!(APPRUN.contains(library), "AppRun does not check {library}");
                assert!(has_word(APPRUN, package), "AppRun does not name {package}");
            }
        }

        #[test]
        fn the_clean_release_job_installs_the_declared_packages() {
            let job = RELEASE
                .split("\n  linux-clean:\n")
                .nth(1)
                .and_then(|rest| rest.split("\n  windows:\n").next())
                .expect("release.yaml has a linux-clean job before the windows job");
            let install = job
                .lines()
                .find(|line| line.contains("apt-get install"))
                .expect("linux-clean installs packages");
            // The clean job runs the oldest supported system, Ubuntu 24.04, whose packages of
            // these libraries carry the `t64` suffix (64-bit time_t transition).
            for package in packages() {
                assert!(
                    has_word(install, package) || has_word(install, &format!("{package}t64")),
                    "linux-clean does not install {package} (or {package}t64): {install}"
                );
            }
        }

        #[test]
        fn the_install_guide_lists_every_declared_package() {
            let install = INSTALL_GUIDE
                .split("\n## Packages\n")
                .nth(1)
                .and_then(|rest| rest.split("\n## ").next())
                .expect("docs/guides/install.md has a Packages section");
            for (library, package) in LINUX_DECLARED {
                assert!(
                    install.contains(library),
                    "the install guide lacks {library}"
                );
                assert!(
                    has_word(install, package),
                    "the install guide lacks {package}"
                );
            }
        }
    }
}
