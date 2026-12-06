//! Logging and the panic hook.
//!
//! Log lines go to stderr and to `flaxative.<date>.log` in the platform log directory (a new
//! file every day, the last [`MAX_LOG_FILES`] kept). The filter comes from `FLUXER_LOG` in
//! `tracing_subscriber::EnvFilter` syntax and defaults to [`DEFAULT_FILTER`]. A panic
//! anywhere in the process leaves a `panic-<timestamp>.txt` in the same directory.
//!
//! The LiveKit SDK and its WebRTC bindings log through the `log` crate. Their records are
//! passed on as `tracing` events of the target [`SDK_TARGET`] (the SDK's own module path in
//! the field `module`), at most at `debug`, and with every secret they may carry struck out
//! first ([`redact`]): their signalling records hold the access token in the join URL and in
//! the requests (issue #126). `FLUXER_LOG=info,livekit_sdk=debug` shows them in detail.
//! Other crates' `log` records take the same way (`rfd`'s among them, `module` `rfd::…`);
//! each `error` record is also handed to `flaxative_platform::dialogs::note_log_error`, which is
//! how a save dialog that could not be shown is told from a cancelled one (#1211).

use std::backtrace::Backtrace;
use std::io::{self, Write};
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};

use time::OffsetDateTime;
use time::macros::format_description;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use crate::debug_info::{GIT_SHA, VERSION, os_description};

/// The `tracing` target of the LiveKit SDK's `log` records.
pub const SDK_TARGET: &str = "livekit_sdk";

/// The filter without `FLUXER_LOG`.
pub const DEFAULT_FILTER: &str = "info";
/// How many daily log files are kept.
pub const MAX_LOG_FILES: usize = 14;
const LOG_FILE_PREFIX: &str = "flaxative";
const LOG_FILE_SUFFIX: &str = "log";

/// Keeps the log file writer alive; dropping it flushes what is still buffered. Hold it
/// until the end of `main`.
#[derive(Debug)]
pub struct LogGuard {
    _file: Option<WorkerGuard>,
}

/// Starts logging to stderr and to the log directory of `log_dir`. Never fails: a filter
/// that does not parse falls back to [`DEFAULT_FILTER`], and a log directory that cannot be
/// written leaves stderr only (each with a line on stderr saying so).
pub fn init(filter: Option<&str>, log_dir: &Path) -> LogGuard {
    let (file_writer, guard) = match file_appender(log_dir) {
        Ok(appender) => {
            let (writer, guard) = tracing_appender::non_blocking(appender);
            (Some(writer), Some(guard))
        }
        Err(error) => {
            eprintln!(
                "flaxative: cannot write log files to {}: {error}; logging to stderr only",
                log_dir.display()
            );
            (None, None)
        }
    };
    let file_layer = file_writer.map(|writer| {
        tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_writer(writer)
    });
    let stderr_layer = tracing_subscriber::fmt::layer().with_writer(io::stderr);
    let installed = tracing_subscriber::registry()
        .with(env_filter(filter))
        .with(stderr_layer)
        .with(file_layer)
        .try_init();
    if installed.is_err() {
        // Only when something else in the process installed a subscriber first.
        eprintln!("flaxative: a log subscriber is already installed; keeping it");
    }
    bridge_sdk_logs();
    LogGuard { _file: guard }
}

/// Passes the `log` records of the LiveKit SDK on to `tracing`, redacted (see the module
/// documentation). Called by [`init`]; a second call, or another `log` logger installed
/// first, leaves things as they are.
pub fn bridge_sdk_logs() {
    if log::set_logger(&SdkLog).is_ok() {
        // Nothing finer than `debug` is ever wanted from the SDK; its `trace` records are
        // per packet.
        log::set_max_level(log::LevelFilter::Debug);
    }
}

/// The `log` logger of [`bridge_sdk_logs`].
struct SdkLog;

impl log::Log for SdkLog {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        metadata.level() <= log::Level::Debug
    }

    fn log(&self, record: &log::Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let module = record.target();
        if record.level() == log::Level::Error {
            // rfd's way of saying a save dialog could not be shown (#1211).
            flaxative_platform::dialogs::note_log_error(module);
        }
        let message = redact(&record.args().to_string());
        if module == "libwebrtc" && frame_check_line(&message) {
            // `FLUXER_FRAME_CHECK=1` (#589): what libwebrtc says about the screen capture's
            // PipeWire buffers and the video encoder, at `info` (the rest stays at `debug`).
            tracing::info!(target: SDK_TARGET, module, "frame check: {message}");
            return;
        }
        match record.level() {
            log::Level::Error => tracing::error!(target: SDK_TARGET, module, "{message}"),
            log::Level::Warn => tracing::warn!(target: SDK_TARGET, module, "{message}"),
            log::Level::Info => tracing::info!(target: SDK_TARGET, module, "{message}"),
            log::Level::Debug | log::Level::Trace => {
                tracing::debug!(target: SDK_TARGET, module, "{message}");
            }
        }
    }

    fn flush(&self) {}
}

/// What in libwebrtc's own log tells how the screen share's frames are made, matched in its
/// messages: the PipeWire stream's format (`Modifier:` means DMA-BUF buffers, none means
/// MemFd), dropped and failed buffers, DMA-BUF imports, and which encoder runs.
const FRAME_CHECK_LINES: [&str; 12] = [
    "PipeWire stream format changed",
    "Dropping",
    "DMA-BUF",
    "DMA buf",
    "Failed to process buffer",
    "Overwriting frame",
    "NVENC",
    "NvEncoder",
    "VAAPI",
    "Failed to initialize the encoder",
    "RequestEncoderSwitch",
    "ReconfigureEncoder: simulcast streams",
];

/// Whether `message`, from libwebrtc, is one of [`FRAME_CHECK_LINES`] and
/// `FLUXER_FRAME_CHECK` is on.
fn frame_check_line(message: &str) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(flaxative_video::check::FrameCheck::enabled)
        && FRAME_CHECK_LINES.iter().any(|line| message.contains(line))
}

/// `text` with what may be a secret struck out:
///
/// - the query of every URL (`?access_token=…`, `?join_request=…`): `?<redacted>`;
/// - every JSON Web Token (`eyJ…` with at least two dots): `<jwt>`;
/// - every `access_token=…` and `token=…`, and the word after `Bearer`.
///
/// Errs on the side of striking too much: a long base64 run that happens to start with
/// `eyJ` goes too.
#[must_use]
pub fn redact(text: &str) -> String {
    let text = redact_url_queries(text);
    let text = redact_jwts(&text);
    let text = redact_after(&text, "access_token=");
    let text = redact_after(&text, "token=");
    let text = redact_after(&text, "Bearer ");
    redact_after(&text, "bearer ")
}

const REDACTED: &str = "<redacted>";

/// Whether `c` ends a token in a log line.
fn ends_secret(c: char) -> bool {
    c.is_whitespace() || matches!(c, '&' | '"' | '\'' | ',' | ')' | ']' | '}' | '>' | ';')
}

/// Replaces what follows each `marker` up to the end of the token with `<redacted>`.
fn redact_after(text: &str, marker: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(marker) {
        let (before, after) = rest.split_at(at + marker.len());
        out.push_str(before);
        if let Some(done) = after.strip_prefix(REDACTED) {
            out.push_str(REDACTED);
            rest = done;
            continue;
        }
        let end = after.find(ends_secret).unwrap_or(after.len());
        if end > 0 {
            out.push_str(REDACTED);
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// Strips the query of every `ws://`, `wss://`, `http://` and `https://` URL.
fn redact_url_queries(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        out.push_str(before);
        let end = after.find(ends_secret).unwrap_or(after.len());
        let url = &after[..end];
        match url.find('?') {
            Some(query) => {
                out.push_str(&url[..query]);
                out.push('?');
                out.push_str(REDACTED);
            }
            None => out.push_str(url),
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// Replaces every JSON Web Token: `eyJ` followed by base64url and at least two dots.
fn redact_jwts(text: &str) -> String {
    let is_jwt_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '=');
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("eyJ") {
        let (before, candidate) = rest.split_at(at);
        out.push_str(before);
        let end = candidate
            .find(|c: char| !is_jwt_char(c))
            .unwrap_or(candidate.len());
        let run = &candidate[..end];
        if run.matches('.').count() >= 2 {
            out.push_str("<jwt>");
        } else {
            out.push_str(run);
        }
        rest = &candidate[end..];
    }
    out.push_str(rest);
    out
}

fn file_appender(log_dir: &Path) -> Result<RollingFileAppender, String> {
    std::fs::create_dir_all(log_dir).map_err(|error| error.to_string())?;
    RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(LOG_FILE_PREFIX)
        .filename_suffix(LOG_FILE_SUFFIX)
        .max_log_files(MAX_LOG_FILES)
        .build(log_dir)
        .map_err(|error| error.to_string())
}

/// The filter for `spec`, or the default one when there is none or it does not parse.
fn env_filter(spec: Option<&str>) -> EnvFilter {
    let Some(spec) = spec else {
        return EnvFilter::new(DEFAULT_FILTER);
    };
    match EnvFilter::try_new(spec) {
        Ok(filter) => filter,
        Err(error) => {
            eprintln!("flaxative: ignoring the log filter `{spec}`: {error}");
            EnvFilter::new(DEFAULT_FILTER)
        }
    }
}

/// Makes every panic write a report into `log_dir` and a log line, before the hook that was
/// installed until now (the default one prints to stderr) runs.
pub fn install_panic_hook(log_dir: &Path) {
    let log_dir = log_dir.to_path_buf();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let report = panic_report(info);
        match write_panic_report(&log_dir, &report, OffsetDateTime::now_utc()) {
            Ok(path) => {
                tracing::error!(report = %path.display(), "panic: {}", panic_message(info));
            }
            Err(error) => {
                tracing::error!(%error, "panic (no report written): {}", panic_message(info));
            }
        }
        previous(info);
    }));
}

/// What a panic said, when it said it with a string (as `panic!` does).
fn panic_message(info: &PanicHookInfo<'_>) -> String {
    let payload = info.payload();
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "a panic without a message".to_owned()
    }
}

fn panic_report(info: &PanicHookInfo<'_>) -> String {
    let location = info.location().map_or_else(
        || "unknown".to_owned(),
        |at| format!("{}:{}:{}", at.file(), at.line(), at.column()),
    );
    let thread = std::thread::current();
    format!(
        "flaxative {VERSION} (git {GIT_SHA})\nos: {os}\nthread: {thread}\nlocation: {location}\n\
         message: {message}\n\nbacktrace:\n{backtrace}\n",
        os = os_description(),
        thread = thread.name().unwrap_or("unnamed"),
        message = panic_message(info),
        backtrace = Backtrace::force_capture(),
    )
}

/// Writes `report` to `panic-<UTC timestamp>.txt` in `log_dir` (created if needed) and
/// returns the file's path. Two panics in the same millisecond get distinct files.
fn write_panic_report(log_dir: &Path, report: &str, now: OffsetDateTime) -> io::Result<PathBuf> {
    std::fs::create_dir_all(log_dir)?;
    let format =
        format_description!("[year][month][day]-[hour][minute][second]-[subsecond digits:3]");
    let stamp = now
        .format(&format)
        .unwrap_or_else(|_| now.unix_timestamp().to_string());
    for attempt in 0..100_u32 {
        let name = match attempt {
            0 => format!("panic-{stamp}.txt"),
            n => format!("panic-{stamp}-{n}.txt"),
        };
        let path = log_dir.join(name);
        match std::fs::File::create_new(&path) {
            Ok(mut file) => {
                file.write_all(report.as_bytes())?;
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "too many panic reports for one instant",
    ))
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;

    fn panic_files(dir: &Path) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .expect("read the log dir")
            .map(|entry| entry.expect("entry").path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("panic-") && name.ends_with(".txt"))
            })
            .collect();
        files.sort();
        files
    }

    #[test]
    fn panic_reports_are_named_by_time_and_never_overwritten() {
        let dir = tempfile::tempdir().expect("temp dir");
        let log_dir = dir.path().join("logs");
        let now = datetime!(2026-11-11 09:08:07.123 UTC);
        let first = write_panic_report(&log_dir, "one", now).expect("first report");
        let second = write_panic_report(&log_dir, "two", now).expect("second report");
        assert_eq!(
            first.file_name().and_then(|name| name.to_str()),
            Some("panic-20261111-090807-123.txt")
        );
        assert_eq!(
            second.file_name().and_then(|name| name.to_str()),
            Some("panic-20261111-090807-123-1.txt")
        );
        assert_eq!(std::fs::read_to_string(first).expect("read"), "one");
        assert_eq!(std::fs::read_to_string(second).expect("read"), "two");
    }

    #[test]
    fn panic_hook_writes_a_report_with_message_and_location() {
        let dir = tempfile::tempdir().expect("temp dir");
        install_panic_hook(dir.path());
        let result = std::thread::Builder::new()
            .name("doomed".to_owned())
            .spawn(|| panic!("the answer was {}", 41))
            .expect("spawn")
            .join();
        assert!(result.is_err());

        // Other tests of this binary may panic on purpose too; find ours.
        let reports: Vec<String> = panic_files(dir.path())
            .iter()
            .map(|path| std::fs::read_to_string(path).expect("read"))
            .collect();
        let report = reports
            .iter()
            .find(|report| report.contains("message: the answer was 41"))
            .expect("a report for this panic");
        assert!(report.starts_with(&format!("flaxative {VERSION}")));
        assert!(report.contains("thread: doomed"));
        assert!(report.contains("logging.rs"));
        assert!(report.contains("backtrace:"));
    }

    /// A token, a signalling URL with its query, and an authorisation header, the way the
    /// SDK's records print them.
    #[test]
    fn sdk_records_lose_their_secrets() {
        let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ1c2VyXzEifQ.c2lnbmF0dXJl-_x";
        let line = format!(
            "connecting to wss://media.example/livekit/rtc/v1?join_request=CgZ4eXo&access_token={jwt}&auto_subscribe=0 \
             with headers {{\"Authorization\": \"Bearer {jwt}\"}}, JoinRequest {{ token: \"{jwt}\" }} token={jwt}"
        );
        let redacted = redact(&line);
        assert!(!redacted.contains(jwt), "{redacted}");
        assert!(!redacted.contains("eyJ"), "{redacted}");
        assert!(!redacted.contains("CgZ4eXo"), "{redacted}");
        assert!(
            redacted.contains("wss://media.example/livekit/rtc/v1?<redacted>"),
            "{redacted}"
        );
        // What is not secret stays readable.
        assert!(redacted.starts_with("connecting to wss://media.example"));
        assert_eq!(
            redact("connection setup took 42 ms"),
            "connection setup took 42 ms"
        );
        assert_eq!(redact("token=abc&x=1"), "token=<redacted>&x=1");
        assert_eq!(redact("no secrets: eyJ alone."), "no secrets: eyJ alone.");
    }

    #[test]
    fn bad_filters_fall_back_to_the_default() {
        // `EnvFilter` has no accessor; its `Display` shows the directives.
        assert_eq!(env_filter(None).to_string(), "info");
        assert_eq!(
            env_filter(Some("fluxer_gateway=trace,warn")).to_string(),
            EnvFilter::new("fluxer_gateway=trace,warn").to_string()
        );
        assert_eq!(env_filter(Some("flaxative=notalevel")).to_string(), "info");
    }

    #[test]
    fn log_files_are_named_flaxative() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut appender = file_appender(dir.path()).expect("appender");
        io::Write::write_all(&mut appender, b"a line\n").expect("write");
        io::Write::flush(&mut appender).expect("flush");
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names.len(), 1, "{names:?}");
        assert!(
            names[0].starts_with("flaxative.") && names[0].ends_with(".log"),
            "{names:?}"
        );
    }
}
