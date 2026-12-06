//! Lets this crate's tests find the fetched FFmpeg without `LD_LIBRARY_PATH`.
//!
//! `cargo xtask ci` sets `FLUXER_FFMPEG_DIR` (`cargo xtask ffmpeg env` prints it); on Linux the
//! test binaries get a `RUNPATH` to its `lib/`. Release binaries are linked by `apps/flaxative`,
//! whose own build script decides their `RUNPATH`. Windows finds the DLLs through `PATH`.

fn main() {
    println!("cargo::rerun-if-env-changed=FLUXER_FFMPEG_DIR");
    let linux = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "linux");
    if let (true, Some(dir)) = (linux, std::env::var_os("FLUXER_FFMPEG_DIR")) {
        let lib = std::path::Path::new(&dir).join("lib");
        println!("cargo::rustc-link-arg-tests=-Wl,-rpath,{}", lib.display());
        // Link against the pinned FFmpeg, not one installed on the build machine: the encode
        // tests' `flaxative-audio` brings `alsa-sys` (through cpal), which adds `-L /usr/lib`, and
        // a system FFmpeg there (another major version) would win the `-lavcodec` lookup
        // (as in `apps/flaxative/build.rs`).
        println!("cargo::rustc-link-search=native={}", lib.display());
    }
}
