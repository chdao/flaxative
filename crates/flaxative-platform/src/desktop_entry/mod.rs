//! The client's identity on the desktop (Desktop shell 18, spec §10.1, §10.3, §10.4): the
//! Linux desktop entry and the `flaxative://` / `fluxer://` URL schemes.
//!
//! - [`Launch`]: what the desktop should start to run this client (the AppImage file, the
//!   Velopack stub, or the executable itself) and whether it is installed at all.
//! - Linux ([`install`]): `$XDG_DATA_HOME/applications/flaxative.desktop` and the hicolor
//!   icon, as the original's `D/LinuxDesktopEntry.ts` (`:101-178`, `:305-382`), so the portal
//!   registry, notification grouping, the launcher badge and links find the client. Skipped
//!   for a development build, when a system entry exists, when the user edited the file (a
//!   digest marker), and with `FLAXATIVE_DISABLE_DESKTOP_FILE=1`. [`scheme_owner`] /
//!   [`claim`] ask and set the default handler of a scheme through `xdg-mime`.
//! - Windows ([`url_scheme`]): `HKCU\Software\Classes\<scheme>` through the [`registry`]
//!   trait, which also has an in-memory implementation so the rules run on every OS.
//!
//! `flaxative://` is always claimed; `fluxer://` only while no other program holds it
//! ([`may_claim`], spec §18 Q4): the Electron client may be installed.
//!
//! Everything written outside the client's own folders holds only paths the client computed,
//! quoted; a path containing a quote, a newline, a control character or `%` (a desktop entry
//! field code) is refused ([`safe_path`]).

pub(crate) mod linux;
pub mod registry;
#[path = "windows.rs"]
pub mod url_scheme;

use std::path::{Path, PathBuf};

use crate::update::{
    EnvSource, InstallTarget, TargetOs, VelopackProbe, detect_install_as,
    velopack::VelopackInstallProbe,
};

pub use linux::{
    InstallOptions, MimeTool, XdgMime, claim, claim_with, install, install_with, refresh_database,
    scheme_owner, scheme_owner_with,
};

/// The scheme the client always registers.
#[cfg(not(feature = "preview"))]
pub const OUR_SCHEME: &str = "flaxative";
/// The scheme the Preview build always registers (multi-instance spec §13).
#[cfg(feature = "preview")]
pub const OUR_SCHEME: &str = "flaxative-preview";

/// The original client's scheme, registered only while nothing else holds it.
pub const LEGACY_SCHEME: &str = "fluxer";

/// The basename of the desktop entry: [`crate::APP_ID`] + `.desktop`.
#[cfg(not(feature = "preview"))]
pub const DESKTOP_FILE: &str = "flaxative.desktop";
/// The basename of the Preview build's desktop entry: [`crate::APP_ID`] + `.desktop`.
#[cfg(feature = "preview")]
pub const DESKTOP_FILE: &str = "flaxative-preview.desktop";

/// The schemes the client makes itself the handler of at start ([`may_claim`] decides whether
/// it may): its own and, while nothing else holds it, the original client's. The Preview build
/// claims only its own, so it never takes `fluxer://` links away from the daily build.
#[cfg(not(feature = "preview"))]
pub const CLAIMED_SCHEMES: [&str; 2] = [OUR_SCHEME, LEGACY_SCHEME];
/// The schemes the Preview build claims: its own only.
#[cfg(feature = "preview")]
pub const CLAIMED_SCHEMES: [&str; 1] = [OUR_SCHEME];

/// Set to `1`, the client leaves the desktop entry alone (as the original's
/// `FLUXER_DISABLE_DESKTOP_FILE`).
pub const DISABLE_ENV: &str = "FLAXATIVE_DISABLE_DESKTOP_FILE";

/// What the desktop starts to run this client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    /// The file a desktop entry, a URL handler or an autostart entry runs: the AppImage file
    /// (not the binary inside its temporary mount), the Velopack stub (which survives
    /// updates), else the running executable.
    pub executable: PathBuf,
    /// The AppImage file, when the client runs from one.
    pub appimage: Option<PathBuf>,
    /// `false` for a development build (`cargo run`, an extracted image, a portable exe):
    /// nothing is registered for it.
    pub installed: bool,
}

impl Launch {
    /// [`Launch::detect_as`] for this OS and process, with the real Velopack probe.
    #[must_use]
    pub fn detect(env: &impl EnvSource, current_exe: &Path) -> Self {
        Self::detect_as(TargetOs::current(), env, current_exe, &VelopackInstallProbe)
    }

    /// How the client at `current_exe` is launched, by the rules of `os`
    /// ([`crate::update::detect_install_as`]): an AppImage launches as its image file, a
    /// Velopack install as the stub `<root>\<exe name>` beside `<root>\current` when there is
    /// one, anything else as `current_exe` and not installed.
    #[must_use]
    pub fn detect_as(
        os: TargetOs,
        env: &impl EnvSource,
        current_exe: &Path,
        probe: &dyn VelopackProbe,
    ) -> Self {
        match detect_install_as(os, env, current_exe, probe).0 {
            InstallTarget::AppImage { path } => Self {
                executable: path.clone(),
                appimage: Some(path),
                installed: true,
            },
            InstallTarget::Velopack => Self {
                executable: velopack_stub(current_exe).unwrap_or_else(|| current_exe.to_path_buf()),
                appimage: None,
                installed: true,
            },
            InstallTarget::Unsupported => Self {
                executable: current_exe.to_path_buf(),
                appimage: None,
                installed: false,
            },
        }
    }
}

/// Velopack runs the app from `<root>\current\<exe>` and puts a stub `<root>\<exe>` beside
/// it that starts whatever `current` holds; shortcuts and registrations point at the stub.
fn velopack_stub(current_exe: &Path) -> Option<PathBuf> {
    let name = current_exe.file_name()?;
    let current = current_exe.parent()?;
    if !current
        .file_name()?
        .to_str()?
        .eq_ignore_ascii_case("current")
    {
        return None;
    }
    let stub = current.parent()?.join(name);
    stub.is_file().then_some(stub)
}

/// The XDG base directories the desktop entry and the autostart entry live under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XdgDirs {
    /// `$XDG_DATA_HOME`, else `~/.local/share`.
    pub data_home: PathBuf,
    /// `$XDG_DATA_DIRS`, else `/usr/local/share` and `/usr/share`: where a system entry is.
    pub data_dirs: Vec<PathBuf>,
    /// `$XDG_CONFIG_HOME`, else `~/.config`.
    pub config_home: PathBuf,
}

impl XdgDirs {
    /// The directories from the environment, as the base directory specification reads
    /// them (a relative or empty value is ignored). `None` without a home directory to fall
    /// back on.
    #[must_use]
    pub fn from_env(env: &impl EnvSource) -> Option<Self> {
        let absolute = |key: &str| {
            env.var_os(key)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let home = absolute("HOME");
        let data_home =
            absolute("XDG_DATA_HOME").or_else(|| Some(home.as_ref()?.join(".local/share")))?;
        let config_home =
            absolute("XDG_CONFIG_HOME").or_else(|| Some(home.as_ref()?.join(".config")))?;
        // Always `:`-separated (not the OS's path separator).
        let data_dirs: Vec<PathBuf> = env
            .var_os("XDG_DATA_DIRS")
            .and_then(|value| {
                value.to_str().map(|value| {
                    value
                        .split(':')
                        .map(PathBuf::from)
                        .filter(|path| path.is_absolute())
                        .collect()
                })
            })
            .filter(|dirs: &Vec<PathBuf>| !dirs.is_empty())
            .unwrap_or_else(|| {
                vec![
                    PathBuf::from("/usr/local/share"),
                    PathBuf::from("/usr/share"),
                ]
            });
        Some(Self {
            data_home,
            data_dirs,
            config_home,
        })
    }

    /// `$XDG_DATA_HOME/applications`.
    #[must_use]
    pub fn applications(&self) -> PathBuf {
        self.data_home.join("applications")
    }
}

/// What [`install`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The entry was written (new, or repaired).
    Written,
    /// The entry on disk is already the one this client would write.
    UpToDate,
    /// Nothing was written.
    Skipped(SkipReason),
}

/// Why [`install`] wrote nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// Not an installed client ([`Launch::installed`] is false).
    DevelopmentBuild,
    /// `FLAXATIVE_DISABLE_DESKTOP_FILE=1`.
    Disabled,
    /// A system-wide `flaxative.desktop` exists (a package installed it); a generated user
    /// entry that would shadow it is removed.
    SystemEntry,
    /// The user's entry was not written by this client, or was edited since.
    HandEdited,
    /// The executable's path cannot be written safely ([`safe_path`]).
    UnsafePath,
    /// The file could not be read or written.
    Failed(std::io::ErrorKind),
}

/// Who handles a URL scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemeOwner {
    /// This client.
    Ours,
    /// Another program.
    Other,
    /// Nobody (or it could not be found out).
    None,
}

/// Whether the client may make itself the handler of `scheme`, now held by `owner`:
/// `flaxative://` always, any other scheme only when no other program holds it.
#[must_use]
pub fn may_claim(scheme: &str, owner: SchemeOwner) -> bool {
    scheme == OUR_SCHEME || owner != SchemeOwner::Other
}

/// `path` as text when it can be written into a desktop entry, a registry command or an
/// autostart entry: valid UTF-8 without a quote, a `%` or a control character (newline,
/// tab, …). It is not checked for being absolute: a Windows path is not absolute on Linux.
#[must_use]
pub fn safe_path(path: &Path) -> Option<&str> {
    let text = path.to_str()?;
    let refused = |c: char| c == '"' || c == '%' || c.is_control();
    (!text.is_empty() && !text.contains(refused)).then_some(text)
}

/// Whether `scheme` is a plain URL scheme (`[a-z][a-z0-9+.-]*`), so it can go into a
/// command line or a registry key.
fn valid_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '+' | '.' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_file_is_the_app_id() {
        assert_eq!(DESKTOP_FILE, format!("{}.desktop", crate::APP_ID));
    }

    #[test]
    fn schemes_are_valid() {
        assert!(valid_scheme(OUR_SCHEME));
        assert!(valid_scheme(LEGACY_SCHEME));
        assert!(!valid_scheme("Fluxer"));
        assert!(!valid_scheme("1x"));
        assert!(!valid_scheme("a b"));
    }

    #[test]
    fn safe_path_rules() {
        assert_eq!(safe_path(Path::new("/a b/$c")), Some("/a b/$c"));
        for bad in ["", "/a\"b", "/a%b", "/a\nb", "/a\rb", "/a\u{7f}b"] {
            assert_eq!(safe_path(Path::new(bad)), None, "{bad:?}");
        }
    }
}
