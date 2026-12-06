//! Links eSpeak NG (read aloud plan Task 5): the pinned prebuilt archive that `cargo xtask ci`
//! and `cargo xtask espeak-ng env` fetch and name in `FLUXER_ESPEAK_NG_DIR`
//! (`tools/espeak-ng`). Linux links `lib/libespeak-ng.so.1` by its file name and, for the
//! tests and development builds, adds that directory to the `RUNPATH` (the AppImage finds the
//! library through the binary's own `$ORIGIN/../lib/flaxative`); Windows links the MSVC
//! import library `lib/espeak-ng.lib`, and the DLL is found next to the exe or on `PATH`.
//! Without the variable nothing is added: checking works, linking does not.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=FLUXER_ESPEAK_NG_DIR");
    println!("cargo:rerun-if-env-changed=FLAXATIVE_PACKAGE");
    let Some(dir) = std::env::var_os("FLUXER_ESPEAK_NG_DIR") else {
        println!(
            "cargo:warning=FLUXER_ESPEAK_NG_DIR is not set: run `eval \"$(cargo xtask espeak-ng env)\"` before linking"
        );
        return;
    };
    let lib = std::path::Path::new(&dir).join("lib");
    println!("cargo:rustc-link-search=native={}", lib.display());
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => println!("cargo:rustc-link-lib=dylib=espeak-ng"),
        _ => {
            println!("cargo:rustc-link-lib=dylib:+verbatim=libespeak-ng.so.1");
            if std::env::var_os("FLAXATIVE_PACKAGE").is_none() {
                println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());
            }
        }
    }
}
