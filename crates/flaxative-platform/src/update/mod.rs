//! The updater's I/O (Text chat 72, update §5): the feed client, the resumable verified
//! download, what the app is installed as, and how an update is put in place.
//!
//! - [`UpdateHttp`]: one HTTP client, no auth, no cookies, redirects only within the origin;
//!   [`UpdateHttp::fetch_manifest`] reads `<feed base>/<channel>.json` ([`FEED_BASE`]).
//! - [`Downloader`]: `<dir>/<name>.part` with resume (`Range` + `If-Range`), never past the
//!   manifest's size, SHA-256 checked before the rename to `<dir>/<name>`.
//! - [`detect_install`] / [`capability_for`] / [`staging_dir`]: an AppImage on Linux, a
//!   Velopack install on Windows, the manual path (Downloads) otherwise.
//! - [`appimage`]: the atomic swap and the relaunch; [`sweep_leftovers`] /
//!   [`sweep_except`]: old staging folders; [`UpdateLock`]: one process updates at a time.
//! - [`velopack`]: Windows updates through the `velopack` crate.
//!
//! Nothing here logs a URL, a path's contents or a file's contents; error texts are plain
//! words.

pub mod appimage;
pub mod download;
pub mod http;
pub mod lock;
pub mod sweep;
pub mod target;
pub mod velopack;

pub use download::{
    CancelToken, DownloadError, Downloader, PROGRESS_INTERVAL, StagedFile, VerifyPolicy,
};
pub use http::{
    FEED_BASE, FeedError, HostPolicy, MANIFEST_TIMEOUT, MAX_MANIFEST_BYTES, NATURAL_VOICE_HOSTS,
    UpdateHttp,
};
pub use lock::UpdateLock;
pub use sweep::{sweep_except, sweep_leftovers};
pub use target::{
    EnvSource, InstallTarget, NoVelopack, ProcessEnv, TargetOs, VelopackProbe, capability_for,
    detect_install, detect_install_as, install_location, running_appimage, staging_dir,
    staging_dir_name,
};
