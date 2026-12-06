use bindgen::RustTarget;
use bindgen::{callbacks, Bindings};
use camino::Utf8Path as Path;
use camino::Utf8PathBuf as PathBuf;
use once_cell::sync::Lazy;
use std::{collections::HashSet, env, fs};

/// All the libs that FFmpeg has
static LIBS: Lazy<[&str; 7]> = Lazy::new(|| {
    [
        "avcodec",
        "avdevice",
        "avfilter",
        "avformat",
        "avutil",
        "swresample",
        "swscale",
    ]
});

/// Whitelist of the headers we want to generate bindings
static HEADERS: Lazy<Vec<PathBuf>> = Lazy::new(|| {
    [
        "libavcodec/ac3_parser.h",
        "libavcodec/adts_parser.h",
        "libavcodec/avcodec.h",
        "libavcodec/avdct.h",
        "libavcodec/avfft.h",
        "libavcodec/bsf.h",
        "libavcodec/codec.h",
        "libavcodec/codec_desc.h",
        "libavcodec/codec_id.h",
        "libavcodec/codec_par.h",
        // "libavcodec/d3d11va.h",
        "libavcodec/defs.h",
        "libavcodec/dirac.h",
        "libavcodec/dv_profile.h",
        // "libavcodec/dxva2.h",
        "libavcodec/jni.h",
        "libavcodec/mediacodec.h",
        "libavcodec/packet.h",
        // "libavcodec/qsv.h",
        // "libavcodec/vdpau.h",
        "libavcodec/version.h",
        "libavcodec/version_major.h",
        // "libavcodec/videotoolbox.h",
        "libavcodec/vorbis_parser.h",
        // "libavcodec/xvmc.h",
        "libavdevice/avdevice.h",
        "libavdevice/version.h",
        "libavdevice/version_major.h",
        "libavfilter/avfilter.h",
        "libavfilter/buffersink.h",
        "libavfilter/buffersrc.h",
        "libavfilter/version.h",
        "libavfilter/version_major.h",
        "libavformat/avformat.h",
        "libavformat/avio.h",
        "libavformat/version.h",
        "libavformat/version_major.h",
        "libavutil/adler32.h",
        "libavutil/aes.h",
        "libavutil/aes_ctr.h",
        "libavutil/ambient_viewing_environment.h",
        "libavutil/attributes.h",
        "libavutil/audio_fifo.h",
        "libavutil/avassert.h",
        "libavutil/avconfig.h",
        "libavutil/avstring.h",
        "libavutil/avutil.h",
        "libavutil/base64.h",
        "libavutil/blowfish.h",
        "libavutil/bprint.h",
        "libavutil/bswap.h",
        "libavutil/buffer.h",
        "libavutil/camellia.h",
        "libavutil/cast5.h",
        "libavutil/channel_layout.h",
        "libavutil/common.h",
        "libavutil/cpu.h",
        "libavutil/crc.h",
        "libavutil/csp.h",
        "libavutil/des.h",
        "libavutil/detection_bbox.h",
        "libavutil/dict.h",
        "libavutil/display.h",
        "libavutil/dovi_meta.h",
        "libavutil/downmix_info.h",
        "libavutil/encryption_info.h",
        "libavutil/error.h",
        "libavutil/eval.h",
        "libavutil/executor.h",
        "libavutil/ffversion.h",
        "libavutil/fifo.h",
        "libavutil/file.h",
        "libavutil/film_grain_params.h",
        "libavutil/frame.h",
        "libavutil/hash.h",
        "libavutil/hdr_dynamic_metadata.h",
        "libavutil/hdr_dynamic_vivid_metadata.h",
        "libavutil/hmac.h",
        "libavutil/hwcontext.h",
        // "libavutil/hwcontext_cuda.h",
        // "libavutil/hwcontext_d3d11va.h",
        // "libavutil/hwcontext_drm.h",
        // "libavutil/hwcontext_dxva2.h",
        // "libavutil/hwcontext_mediacodec.h",
        // "libavutil/hwcontext_opencl.h",
        // "libavutil/hwcontext_qsv.h",
        // "libavutil/hwcontext_vaapi.h",
        // "libavutil/hwcontext_vdpau.h",
        // "libavutil/hwcontext_videotoolbox.h",
        // "libavutil/hwcontext_vulkan.h",
        "libavutil/imgutils.h",
        "libavutil/intfloat.h",
        "libavutil/intreadwrite.h",
        "libavutil/lfg.h",
        "libavutil/log.h",
        "libavutil/lzo.h",
        "libavutil/macros.h",
        "libavutil/mastering_display_metadata.h",
        "libavutil/mathematics.h",
        "libavutil/md5.h",
        "libavutil/mem.h",
        "libavutil/motion_vector.h",
        "libavutil/murmur3.h",
        "libavutil/opt.h",
        "libavutil/parseutils.h",
        "libavutil/pixdesc.h",
        "libavutil/pixelutils.h",
        "libavutil/pixfmt.h",
        "libavutil/random_seed.h",
        "libavutil/rational.h",
        "libavutil/rc4.h",
        "libavutil/replaygain.h",
        "libavutil/ripemd.h",
        "libavutil/samplefmt.h",
        "libavutil/sha.h",
        "libavutil/sha512.h",
        "libavutil/spherical.h",
        "libavutil/stereo3d.h",
        "libavutil/tea.h",
        "libavutil/threadmessage.h",
        "libavutil/time.h",
        "libavutil/timecode.h",
        "libavutil/timestamp.h",
        "libavutil/tree.h",
        "libavutil/twofish.h",
        "libavutil/tx.h",
        "libavutil/uuid.h",
        "libavutil/version.h",
        "libavutil/video_enc_params.h",
        "libavutil/video_hint.h",
        "libavutil/xtea.h",
        "libswresample/swresample.h",
        "libswresample/version.h",
        "libswresample/version_major.h",
        "libswscale/swscale.h",
        "libswscale/version.h",
        "libswscale/version_major.h",
    ]
    .into_iter()
    .map(|x| Path::new(x).into_iter().collect())
    .collect()
});

/// Filter out all symbols in the HashSet, and for others things it will act
/// exactly the same as `CargoCallback`.
#[derive(Debug)]
struct FilterCargoCallbacks {
    emitted_macro: HashSet<&'static str>,
}

impl FilterCargoCallbacks {
    fn new(set: HashSet<&'static str>) -> Self {
        Self { emitted_macro: set }
    }
}

impl callbacks::ParseCallbacks for FilterCargoCallbacks {
    fn will_parse_macro(&self, name: &str) -> callbacks::MacroParsingBehavior {
        if self.emitted_macro.contains(name) {
            callbacks::MacroParsingBehavior::Ignore
        } else {
            callbacks::MacroParsingBehavior::Default
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FFmpegLinkMode {
    Static,
    Dynamic,
}

#[cfg(not(target_os = "windows"))]
impl FFmpegLinkMode {
    fn is_static(&self) -> bool {
        self == &Self::Static
    }
}

impl From<String> for FFmpegLinkMode {
    fn from(value: String) -> Self {
        match &*value {
            "static" => FFmpegLinkMode::Static,
            "dynamic" => FFmpegLinkMode::Dynamic,
            _ => panic!("Invalid FFMPEG_LINK_MODE value, expected [static,dynamic]"),
        }
    }
}

impl std::fmt::Display for FFmpegLinkMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FFmpegLinkMode::Static => write!(f, "static"),
            FFmpegLinkMode::Dynamic => write!(f, "dylib"),
        }
    }
}

fn use_prebuilt_binding(from: &Path, to: &Path) {
    fs::copy(from, to).expect("Prebuilt binding file failed to be copied.");
}

fn generate_bindings(ffmpeg_include_dir: &Path, headers: &[PathBuf]) -> Bindings {
    if !Path::new(ffmpeg_include_dir).exists() {
        panic!(
            "FFmpeg include dir: `{:?}` doesn't exits",
            ffmpeg_include_dir
        );
    }
    // Because of the strange `FP_*` in `math.h` https://github.com/rust-lang/rust-bindgen/issues/687
    let filter_callback = FilterCargoCallbacks::new(
        [
            "FP_NAN",
            "FP_INFINITE",
            "FP_ZERO",
            "FP_SUBNORMAL",
            "FP_NORMAL",
        ]
        .into_iter()
        .collect(),
    );

    // Bindgen on all avaiable headers
    headers
        .iter()
        .map(|header| ffmpeg_include_dir.join(header))
        .filter(|path| {
            let exists = Path::new(&path).exists();
            if !exists {
                eprintln!("Header path `{:?}` not found.", path);
            }
            exists
        })
        .fold(
            {
                bindgen::builder()
                    // Force impl Debug if possible(for `AVCodecParameters`)
                    .impl_debug(true)
                    .rust_target(RustTarget::stable(68, 0).ok().unwrap())
                    .parse_callbacks(Box::new(filter_callback))
                    // Add clang path, for `#include` header finding in bindgen process.
                    .clang_arg(format!("-I{}", ffmpeg_include_dir))
                    // Workaround: https://github.com/rust-lang/rust-bindgen/issues/2159
                    .blocklist_type("__mingw_ldbl_type_t")
                    // Stop bindgen from prefixing enums
                    .prepend_enum_name(false)
            },
            |builder, header| builder.header(header),
        )
        .generate()
        .expect("Binding generation failed.")
}

fn linking_with_libs_dir(library_names: &[&str], ffmpeg_libs_dir: &Path, mode: FFmpegLinkMode) {
    println!("cargo:rustc-link-search=native={ffmpeg_libs_dir}");
    for library_name in library_names {
        println!("cargo:rustc-link-lib={mode}={library_name}");
    }
}

fn linking_with_single_lib(library_name: &str, ffmpeg_lib_dir: &Path, mode: FFmpegLinkMode) {
    println!("cargo:rustc-link-search=native={ffmpeg_lib_dir}");
    println!("cargo:rustc-link-lib={mode}={library_name}");
}

#[allow(dead_code)]
pub struct EnvVars {
    docs_rs: Option<String>,
    out_dir: Option<PathBuf>,
    ffmpeg_include_dir: Option<PathBuf>,
    ffmpeg_link_mode: Option<FFmpegLinkMode>,
    ffmpeg_dll_path: Option<PathBuf>,
    ffmpeg_pkg_config_path: Option<PathBuf>,
    ffmpeg_libs_dir: Option<PathBuf>,
    ffmpeg_binding_path: Option<PathBuf>,
}

impl EnvVars {
    fn init() -> Self {
        println!("cargo:rerun-if-env-changed=DOCS_RS");
        println!("cargo:rerun-if-env-changed=OUT_DIR");
        println!("cargo:rerun-if-env-changed=FFMPEG_INCLUDE_DIR");
        println!("cargo:rerun-if-env-changed=FFMPEG_DLL_PATH");
        println!("cargo:rerun-if-env-changed=FFMPEG_PKG_CONFIG_PATH");
        println!("cargo:rerun-if-env-changed=FFMPEG_LIBS_DIR");
        println!("cargo:rerun-if-env-changed=FFMPEG_BINDING_PATH");
        println!("cargo:rerun-if-env-changed=FFMPEG_LINK_MODE");
        // fluxer-native patch (PATCHES.md): a regenerated binding at the same path is picked up.
        if let Ok(path) = env::var("FFMPEG_BINDING_PATH") {
            println!("cargo:rerun-if-changed={path}");
        }
        Self {
            docs_rs: env::var("DOCS_RS").ok(),
            out_dir: env::var("OUT_DIR").ok().map(remove_verbatim),
            ffmpeg_include_dir: env::var("FFMPEG_INCLUDE_DIR").ok().map(remove_verbatim),
            ffmpeg_dll_path: env::var("FFMPEG_DLL_PATH").ok().map(remove_verbatim),
            ffmpeg_pkg_config_path: env::var("FFMPEG_PKG_CONFIG_PATH").ok().map(remove_verbatim),
            ffmpeg_libs_dir: env::var("FFMPEG_LIBS_DIR").ok().map(remove_verbatim),
            ffmpeg_binding_path: env::var("FFMPEG_BINDING_PATH").ok().map(remove_verbatim),
            ffmpeg_link_mode: env::var("FFMPEG_LINK_MODE").ok().map(Into::into),
        }
    }
}

/// clang doesn't support -I{verbatim path} on windows, so we need to remove it if possible.
fn remove_verbatim(path: String) -> PathBuf {
    let path = if let Some(path) = path.strip_prefix(r#"\\?\"#) {
        path.to_string()
    } else {
        path
    };
    PathBuf::from(path)
}

#[cfg(not(target_os = "windows"))]
mod pkg_config_linking {
    use super::*;

    /// Returns error when some library are missing. Otherwise, returns the paths of the libraries.
    ///
    /// Note: no side effect if this function errors.
    pub fn linking_with_pkg_config(
        library_names: &[&str],
        statik: bool,
    ) -> Result<Vec<PathBuf>, pkg_config::Error> {
        // dry run for library linking
        for libname in library_names {
            pkg_config::Config::new()
                .statik(statik)
                .cargo_metadata(false)
                .env_metadata(false)
                .print_system_libs(false)
                .print_system_cflags(false)
                .probe(&format!("lib{}", libname))?;
        }

        // real linking
        let mut paths = HashSet::new();
        for libname in library_names {
            let new_paths = pkg_config::Config::new()
                .statik(statik)
                .probe(&format!("lib{}", libname))
                .unwrap_or_else(|_| panic!("{} not found!", libname))
                .include_paths;
            for new_path in new_paths {
                let new_path = new_path.to_str().unwrap().to_string();
                paths.insert(new_path);
            }
        }
        Ok(paths.into_iter().map(PathBuf::from).collect())
    }
}

#[cfg(feature = "link_vcpkg_ffmpeg")]
mod vcpkg_linking {
    use super::*;

    fn linking_with_vcpkg(
        _env_vars: &EnvVars,
        _library_names: &[&str],
    ) -> Result<Vec<PathBuf>, vcpkg::Error> {
        Ok(vcpkg::Config::new()
            .find_package("ffmpeg")?
            .include_paths
            .into_iter()
            .map(|x| PathBuf::from_path_buf(x).unwrap())
            .collect())
    }

    pub fn linking_with_vcpkg_and_bindgen(
        env_vars: &EnvVars,
        output_binding_path: &Path,
    ) -> Result<(), vcpkg::Error> {
        let include_paths = linking_with_vcpkg(env_vars, &*LIBS)?;
        if let Some(ffmpeg_binding_path) = env_vars.ffmpeg_binding_path.as_ref() {
            use_prebuilt_binding(ffmpeg_binding_path, output_binding_path);
        } else {
            generate_bindings(&include_paths[0], &HEADERS)
                .write_to_file(output_binding_path)
                .expect("Cannot write binding to file.");
        }
        Ok(())
    }
}

fn dynamic_linking(env_vars: EnvVars) {
    let ffmpeg_dll_path = env_vars.ffmpeg_dll_path.as_ref().unwrap();
    if ffmpeg_dll_path.is_dir() {
        linking_with_libs_dir(&*LIBS, ffmpeg_dll_path, FFmpegLinkMode::Dynamic);
    } else {
        let (lib_name, ffmpeg_dll_dir) = (
            ffmpeg_dll_path
                .file_stem()
                .map(|stem| {
                    if cfg!(target_os = "windows") {
                        stem
                    } else {
                        stem.trim_start_matches("lib")
                    }
                })
                .unwrap()
                .to_string(),
            ffmpeg_dll_path.parent().unwrap().to_path_buf(),
        );
        linking_with_single_lib(&lib_name, &ffmpeg_dll_dir, FFmpegLinkMode::Dynamic);
    }

    let output_binding_path = &env_vars.out_dir.as_ref().unwrap().join("binding.rs");
    if let Some(ffmpeg_binding_path) = env_vars.ffmpeg_binding_path.as_ref() {
        use_prebuilt_binding(ffmpeg_binding_path, output_binding_path);
    } else if let Some(ffmpeg_include_dir) = env_vars.ffmpeg_include_dir.as_ref() {
        generate_bindings(ffmpeg_include_dir, &HEADERS)
            // Is it correct to generate binding to one file? :-/
            .write_to_file(output_binding_path)
            .expect("Cannot write binding to file.");
    } else {
        panic!("No binding generation method is set!");
    }
}

fn linking(env_vars: EnvVars) {
    let output_binding_path = &env_vars.out_dir.as_ref().unwrap().join("binding.rs");

    #[cfg(not(target_os = "windows"))]
    {
        fn linking_with_pkg_config_and_bindgen(
            env_vars: &EnvVars,
            output_binding_path: &Path,
        ) -> Result<(), pkg_config::Error> {
            // Probe libraries(enable emitting cargo metadata)
            let include_paths = pkg_config_linking::linking_with_pkg_config(
                &*LIBS,
                env_vars
                    .ffmpeg_link_mode
                    .map(|x| x.is_static())
                    .unwrap_or_default(),
            )?;
            if let Some(ffmpeg_binding_path) = env_vars.ffmpeg_binding_path.as_ref() {
                use_prebuilt_binding(ffmpeg_binding_path, output_binding_path);
            } else if let Some(ffmpeg_include_dir) = env_vars.ffmpeg_include_dir.as_ref() {
                // If use ffmpeg_pkg_config_path with ffmpeg_include_dir, prefer using the user given dir rather than pkg_config_path.
                generate_bindings(ffmpeg_include_dir, &HEADERS)
                    .write_to_file(output_binding_path)
                    .expect("Cannot write binding to file.");
            } else {
                generate_bindings(&include_paths[0], &HEADERS)
                    .write_to_file(output_binding_path)
                    .expect("Cannot write binding to file.");
            }
            Ok(())
        }
        // Hint: set PKG_CONFIG_PATH to some placeholder value will let pkg_config probing system library.
        if let Some(ffmpeg_pkg_config_path) = env_vars.ffmpeg_pkg_config_path.as_ref() {
            if !Path::new(ffmpeg_pkg_config_path).exists() {
                panic!(
                    "error: FFMPEG_PKG_CONFIG_PATH is set to `{}`, which does not exist.",
                    ffmpeg_pkg_config_path
                );
            }
            env::set_var("PKG_CONFIG_PATH", ffmpeg_pkg_config_path);
            linking_with_pkg_config_and_bindgen(&env_vars, output_binding_path)
                .expect("Static linking with pkg-config failed.");
        } else if let Some(ffmpeg_libs_dir) = env_vars.ffmpeg_libs_dir.as_ref() {
            linking_with_libs_dir(
                &*LIBS,
                ffmpeg_libs_dir,
                env_vars.ffmpeg_link_mode.unwrap_or(FFmpegLinkMode::Static),
            );
            if let Some(ffmpeg_binding_path) = env_vars.ffmpeg_binding_path.as_ref() {
                use_prebuilt_binding(ffmpeg_binding_path, output_binding_path);
            } else if let Some(ffmpeg_include_dir) = env_vars.ffmpeg_include_dir.as_ref() {
                generate_bindings(ffmpeg_include_dir, &HEADERS)
                    .write_to_file(output_binding_path)
                    .expect("Cannot write binding to file.");
            } else {
                panic!("No binding generation method is set!");
            }
        } else {
            #[cfg(not(any(feature = "link_system_ffmpeg", feature = "link_vcpkg_ffmpeg")))]
            panic!(
                "
!!!!!!! rusty_ffmpeg: No linking method set!
Use `FFMPEG_PKG_CONFIG_PATH` or `FFMPEG_LIBS_DIR` if you have prebuilt FFmpeg libraries.
Enable `link_system_ffmpeg` feature if you want to link ffmpeg libraries installed in system path(which can be probed by pkg-config).
Enable `link_vcpkg_ffmpeg` feature if you want to link ffmpeg libraries installed by vcpkg.
"
            );
            #[cfg(any(feature = "link_system_ffmpeg", feature = "link_vcpkg_ffmpeg"))]
            {
                let mut success = false;
                let mut error = String::new();
                #[cfg(feature = "link_system_ffmpeg")]
                if !success {
                    if let Err(e) =
                        linking_with_pkg_config_and_bindgen(&env_vars, output_binding_path)
                    {
                        error.push('\n');
                        error.push_str(&format!("Link system FFmpeg failed: {:?}", e));
                    } else {
                        println!("Link system FFmpeg succeeded.");
                        success = true;
                    }
                }
                #[cfg(feature = "link_vcpkg_ffmpeg")]
                if !success {
                    if let Err(e) = vcpkg_linking::linking_with_vcpkg_and_bindgen(
                        &env_vars,
                        output_binding_path,
                    ) {
                        error.push('\n');
                        error.push_str(&format!("Link vcpkg FFmpeg failed: {:?}", e));
                    } else {
                        println!("Link vcpkg FFmpeg succeeded.");
                        success = true;
                    }
                }
                if !success {
                    panic!("FFmpeg linking trial failed: {}", error);
                }
            }
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(ffmpeg_libs_dir) = env_vars.ffmpeg_libs_dir.as_ref() {
            linking_with_libs_dir(
                &*LIBS,
                ffmpeg_libs_dir,
                env_vars.ffmpeg_link_mode.unwrap_or(FFmpegLinkMode::Static),
            );
            if let Some(ffmpeg_binding_path) = env_vars.ffmpeg_binding_path.as_ref() {
                use_prebuilt_binding(ffmpeg_binding_path, output_binding_path);
            } else if let Some(ffmpeg_include_dir) = env_vars.ffmpeg_include_dir.as_ref() {
                generate_bindings(ffmpeg_include_dir, &HEADERS)
                    .write_to_file(output_binding_path)
                    .expect("Cannot write binding to file.");
            } else {
                panic!("No binding generation method is set!");
            }
        } else {
            #[cfg(feature = "link_vcpkg_ffmpeg")]
            vcpkg_linking::linking_with_vcpkg_and_bindgen(&env_vars, output_binding_path)
                .expect("Linking FFmpeg with vcpkg failed.");
            #[cfg(not(feature = "link_vcpkg_ffmpeg"))]
            panic!(
                "
!!!!!!! rusty_ffmpeg: No linking method set!
Use FFMPEG_LIBS_DIR if you have prebuilt FFmpeg libraries.
Enable `link_vcpkg_ffmpeg` feature if you want to link ffmpeg provided by vcpkg.
"
            );
        }
    }
}

fn docs_rs_linking(env_vars: EnvVars) {
    // If it's a documentation generation from docs.rs, just copy the bindings
    // generated locally to `OUT_DIR`. We do this because the building
    // environment of docs.rs doesn't have an network connection, so we cannot
    // git clone the FFmpeg. And they also have a limitation on crate's size:
    // 10MB, which is not enough to fit in FFmpeg source files. So the only
    // thing we can do is copying the locally generated binding files to the
    // `OUT_DIR`.
    let binding_file_path = &env_vars.out_dir.as_ref().unwrap().join("binding.rs");
    use_prebuilt_binding(Path::new("src/binding.rs"), binding_file_path);
}

fn main() {
    let env_vars = EnvVars::init();
    let out_dir = env_vars.out_dir.clone();
    if env_vars.docs_rs.is_some() {
        docs_rs_linking(env_vars);
    } else if env_vars.ffmpeg_dll_path.is_some() {
        dynamic_linking(env_vars);
    } else {
        // fallback to normal linking
        linking(env_vars);
    }
    // fluxer-native patch (PATCHES.md): on Windows the functions of avutil, avcodec and
    // avformat are called through the bundled DLLs' exports, found at run time (#1577).
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let out_dir = out_dir.expect("OUT_DIR");
        dll_calls::rewrite(&out_dir.join("binding.rs"), &out_dir.join("binding_dll.rs"));
    }
}

/// fluxer-native patch (PATCHES.md; #1577). LiveKit's prebuilt Windows `webrtc.lib` carries
/// Chromium's own FFmpeg (avutil, avcodec, avformat: decoders and demuxers only) as static
/// objects. Linked into the same executable, it defines `avcodec_send_packet` & co. before the
/// bundled FFmpeg's import libraries do (rustc puts the static library inside `webrtc-sys`'s
/// rlib, ahead of every upstream `dylib` library on the linker's command line), so a plain
/// call reached Chromium's copy: no VP8, VP9, AV1 or HEVC, no encoder, no muxer, no hardware
/// decoding.
///
/// On Windows every non-variadic function of those three libraries in the binding is
/// therefore turned from an `extern` declaration into a Rust `extern "C"` function of the same
/// name and signature that calls the bundled DLL's export, looked up once by name
/// (`crate::fluxer_dll`). Such a function has a mangled symbol of its own, so the linker
/// resolves nothing of these libraries for this crate's users; whatever `webrtc.lib` uses
/// internally stays inside it. The other libraries (swscale, swresample, avfilter,
/// avdevice), which Chromium does not carry, and the C runtime's functions stay linked as
/// before. The three libraries' variadic functions (`av_log` & co.) cannot be forwarded and are
/// left out of the binding: calling one does not compile.
mod dll_calls {
    use super::*;
    use quote::{format_ident, quote};

    /// avfilter's and avdevice's functions whose names start like avutil's.
    const LINKED_PREFIXES: &[&str] = &[
        "avfilter_",
        "avdevice_",
        "av_buffersink_",
        "av_buffersrc_",
        "av_filter_",
        "av_input_",
        "av_output_",
        "av_device_",
    ];

    /// Whether `function` is avutil's, avcodec's or avformat's (by its name).
    fn of_the_three(function: &syn::ForeignItemFn) -> bool {
        let name = function.sig.ident.to_string();
        name.starts_with("av") && !LINKED_PREFIXES.iter().any(|prefix| name.starts_with(prefix))
    }

    /// Whether `function` (of the three) can be forwarded: not variadic, no `link_name`. One
    /// that cannot is left out of the binding, so that calling it does not compile instead of
    /// linking Chromium's copy (`av_log`, `avio_printf`, `av_asprintf`…).
    fn forwardable(function: &syn::ForeignItemFn) -> bool {
        function.sig.variadic.is_none()
            && !function
                .attrs
                .iter()
                .any(|attr| attr.path().is_ident("link_name"))
    }

    fn forward(function: syn::ForeignItemFn) -> proc_macro2::TokenStream {
        let syn::ForeignItemFn {
            attrs, vis, sig, ..
        } = function;
        let name = &sig.ident;
        let symbol = syn::LitByteStr::new(
            format!("{name}\0").as_bytes(),
            proc_macro2::Span::call_site(),
        );
        let output = &sig.output;
        let mut params = Vec::new();
        let mut args = Vec::new();
        let mut types = Vec::new();
        for (index, input) in sig.inputs.iter().enumerate() {
            let syn::FnArg::Typed(typed) = input else {
                panic!("{name}: a receiver in an extern block");
            };
            // bindgen names every parameter; a fresh name avoids any pattern.
            let arg = format_ident!("arg_{index}");
            let ty = &typed.ty;
            params.push(quote! { #arg: #ty });
            args.push(arg);
            types.push(ty.clone());
        }
        quote! {
            #(#attrs)*
            #[inline]
            #vis unsafe extern "C" fn #name(#(#params),*) #output {
                static ADDRESS: ::std::sync::atomic::AtomicPtr<::std::ffi::c_void> =
                    ::std::sync::atomic::AtomicPtr::new(::std::ptr::null_mut());
                let function: unsafe extern "C" fn(#(#types),*) #output =
                    ::std::mem::transmute(crate::fluxer_dll::address(&ADDRESS, #symbol));
                function(#(#args),*)
            }
        }
    }

    /// Writes `to`: the binding `from` with avutil's, avcodec's and avformat's functions
    /// forwarded to the DLLs.
    pub fn rewrite(from: &Path, to: &Path) {
        let text = fs::read_to_string(from).expect("read the binding");
        let file = syn::parse_file(&text).expect("parse the binding");
        let mut out = proc_macro2::TokenStream::new();
        let mut count = 0usize;
        let mut left_out = Vec::new();
        for item in file.items {
            match item {
                syn::Item::ForeignMod(mut block) => {
                    let mut kept = Vec::new();
                    for item in std::mem::take(&mut block.items) {
                        match item {
                            syn::ForeignItem::Fn(function) if of_the_three(&function) => {
                                if forwardable(&function) {
                                    out.extend(forward(function));
                                    count += 1;
                                } else {
                                    left_out.push(function.sig.ident.to_string());
                                }
                            }
                            other => kept.push(other),
                        }
                    }
                    if !kept.is_empty() {
                        block.items = kept;
                        out.extend(quote! { #block });
                    }
                }
                other => out.extend(quote! { #other }),
            }
        }
        // A binding without them would silently link Chromium's copy again.
        assert!(count > 500, "only {count} FFmpeg functions forwarded");
        // `av_log` is variadic: it must be among those left out, or nothing was.
        assert!(
            left_out.iter().any(|name| name == "av_log"),
            "av_log not left out: {left_out:?}"
        );
        fs::write(to, out.to_string()).expect("write the forwarded binding");
    }
}
