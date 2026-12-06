//! One client per data directory (Desktop shell 17, spec §7.2, §12; #754): the first launch
//! becomes the primary and listens, a second launch hands it one [`InstanceMessage`] and quits.
//!
//! - Unix: an exclusive `flock` on `<runtime>/flaxative/<scope hash>.lock` and a socket beside
//!   it, `<scope hash>.sock`. `<runtime>` is `$XDG_RUNTIME_DIR`, or the data directory (the
//!   scope) without one. The `flaxative` directory is created `0700`; one that is wider, not
//!   a directory (a link) or someone else's is refused. The socket is `0600`, and the peer's
//!   uid is checked on each connection (`SO_PEERCRED`). A socket file left by a primary that
//!   died is replaced, only while holding the lock.
//! - Windows: a mutex `Local\Flaxative-<scope hash>` and a named pipe
//!   `\\.\pipe\flaxative-<user SID>-<scope hash>`, created as the first instance (no
//!   squatting), rejecting remote clients, with a DACL for the current user only. A secondary
//!   sends only to a server end whose process runs as the same user
//!   (`GetNamedPipeServerProcessId`, its token's user SID, [`pipe_owner_allowed`]), since
//!   another local user could make the predictably named pipe first.
//!
//! The scope is the data directory, so `--devserver`'s scratch directory never meets a real
//! session. The channel carries one message per connection: a frame of a 4-byte big-endian
//! length and the JSON of [`InstanceMessage::encode`], at most [`MAX_FRAME_BYTES`], read
//! within [`READ_LIMIT`]; the answer is a frame holding `ok`, `busy` or `error`. A message
//! is data from a closed set: nothing in it is executed, used as a path or logged.
//!
//! [`acquire`] needs no async runtime (it runs first thing in `main`); called from inside one,
//! it and [`InstanceSender::send`] do their blocking work on a thread of their own. The primary's listener
//! serves connections on a thread of its own and [`InstanceListener::next`] is async. The
//! lock goes with the process when it ends, also when it crashes; [`InstanceListener::close`]
//! (or dropping it) releases it at once, which the updater's relaunch does before starting
//! the new process ([`wait_for_pid_exit`] on the other side).

use std::ffi::{OsStr, OsString};
use std::fmt::{self, Write as _};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use flaxative_core::shell::InstanceMessage;
use flaxative_core::shell::instance::MAX_MESSAGE_BYTES;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};

#[cfg(unix)]
mod unix;
#[cfg(unix)]
use unix as sys;
#[cfg(unix)]
pub use unix::socket_path;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use self::windows as sys;

/// The longest message the channel carries, in bytes (spec §7.2).
pub const MAX_FRAME_BYTES: usize = MAX_MESSAGE_BYTES;

/// How long the primary waits for a whole message after a connection opens (spec §7.2).
pub const READ_LIMIT: Duration = Duration::from_secs(2);

/// How long the primary waits for the client's [`Reply`] before it hangs up unanswered.
/// The spec's second launch gives up after 2 s (§7.2), so the app answers every message at
/// once (before acting on it) or the sender is given a send limit of at least this long.
pub const ANSWER_LIMIT: Duration = Duration::from_secs(5);

/// Messages waiting for [`InstanceListener::next`]; more are answered `busy`.
const QUEUE: usize = 16;

/// How often a sender retries a channel that is not there yet, and a waiter the lock.
const RETRY: Duration = Duration::from_millis(50);

/// The answer frame's longest word.
const MAX_ANSWER_BYTES: usize = 16;

/// What [`acquire`] found.
#[derive(Debug)]
pub enum Instance {
    /// No other client runs for this scope: this one listens.
    Primary(InstanceListener),
    /// Another client runs: send it the launch's message, then quit.
    Secondary(InstanceSender),
}

/// What became of a message sent to the primary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SendOutcome {
    /// The primary took it.
    Ok,
    /// The primary is shutting down (it answered `busy`, or its listener has stopped): wait
    /// for the lock ([`wait_and_acquire`]).
    Busy,
    /// Nobody answered in time (no listener, a hung primary, the updater's old process).
    NoAnswer,
    /// The primary refused the message (malformed, too long; it is not taking messages,
    /// its queue full; or it dropped the [`Reply`]). Waiting would not help: the second
    /// launch exits without waiting for the lock.
    Refused,
}

/// The primary's side: the lock, and the messages of later launches.
pub struct InstanceListener {
    messages: mpsc::Receiver<(InstanceMessage, Reply)>,
    endpoint: OsString,
    _held: Held,
}

impl InstanceListener {
    /// The next message of a second launch, with the [`Reply`] to answer it by. `None` once
    /// the listener stopped (it cannot serve any more; the lock is still held until
    /// [`close`](Self::close) or drop). Cancel safe.
    pub async fn next(&mut self) -> Option<(InstanceMessage, Reply)> {
        self.messages.recv().await
    }

    /// Stops listening and releases the lock at once (Unix: the socket file is removed
    /// first). Dropping the listener does the same.
    pub fn close(self) {
        drop(self);
    }

    /// Where the channel is: the socket's path on Unix, the pipe's name on Windows.
    #[must_use]
    pub fn endpoint(&self) -> &OsStr {
        &self.endpoint
    }
}

impl fmt::Debug for InstanceListener {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstanceListener").finish_non_exhaustive()
    }
}

/// The answer to one message. Dropping it unanswered answers `error`.
pub struct Reply {
    answer: Option<oneshot::Sender<Answer>>,
}

impl Reply {
    /// The message was taken.
    pub fn ok(mut self) {
        self.answer(Answer::Ok);
    }

    /// The client is shutting down: the sender waits for the lock and takes over.
    pub fn busy(mut self) {
        self.answer(Answer::Busy);
    }

    fn answer(&mut self, answer: Answer) {
        if let Some(sender) = self.answer.take() {
            let _ = sender.send(answer);
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        self.answer(Answer::Error);
    }
}

impl fmt::Debug for Reply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reply").finish_non_exhaustive()
    }
}

/// A later launch's side: sends one message to the primary.
pub struct InstanceSender {
    endpoint: OsString,
    peer: sys::PeerCheck,
}

impl InstanceSender {
    /// Sends `message` and waits at most `limit` for the answer. Blocks: call it before the
    /// async runtime starts (as `main` does), or from a blocking thread; called on a runtime's
    /// thread it still works (on a thread of its own) but stalls that runtime meanwhile.
    #[must_use]
    pub fn send(&self, message: &InstanceMessage, limit: Duration) -> SendOutcome {
        match message.encode() {
            Ok(bytes) => self.send_frame(&bytes, limit),
            Err(error) => {
                tracing::warn!(%error, "the message for the running client cannot be sent");
                SendOutcome::Refused
            }
        }
    }

    /// Sends `payload` as one frame, whatever it holds (tests: what a misbehaving local
    /// process could send).
    #[doc(hidden)]
    #[must_use]
    pub fn send_frame(&self, payload: &[u8], limit: Duration) -> SendOutcome {
        off_runtime(|| self.send_frame_here(payload, limit))
    }

    fn send_frame_here(&self, payload: &[u8], limit: Duration) -> SendOutcome {
        let runtime = match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(error) => {
                tracing::warn!(%error, "no runtime to reach the running client");
                return SendOutcome::NoAnswer;
            }
        };
        runtime.block_on(async {
            match tokio::time::timeout(limit, self.exchange(payload)).await {
                Ok(Ok(outcome)) => outcome,
                Ok(Err(error)) => {
                    tracing::debug!(%error, "the running client did not answer");
                    SendOutcome::NoAnswer
                }
                Err(_) => SendOutcome::NoAnswer,
            }
        })
    }

    async fn exchange(&self, payload: &[u8]) -> io::Result<SendOutcome> {
        let mut stream = sys::connect(&self.endpoint, &self.peer).await?;
        write_frame(&mut stream, payload).await?;
        let answer = read_frame(&mut stream, MAX_ANSWER_BYTES)
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::UnexpectedEof, "no answer"))?;
        Ok(match answer.as_slice() {
            b"ok" => SendOutcome::Ok,
            b"busy" => SendOutcome::Busy,
            _ => SendOutcome::Refused,
        })
    }

    /// Where the channel is: the socket's path on Unix, the pipe's name on Windows.
    #[must_use]
    pub fn endpoint(&self) -> &OsStr {
        &self.endpoint
    }
}

impl fmt::Debug for InstanceSender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstanceSender").finish_non_exhaustive()
    }
}

/// The runtime directory the lock and socket live under: `$XDG_RUNTIME_DIR` when it is set
/// to an absolute path, else the data directory `scope` (spec §7.2). Not used on Windows.
#[must_use]
pub fn runtime_dir_for(scope: &Path) -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| scope.to_path_buf())
}

/// Takes the instance of `scope` (the data directory) or finds the client holding it.
///
/// # Errors
///
/// The runtime directory is unsafe (Unix: wider than `0700`, a link or someone else's) or
/// the lock, socket, mutex or pipe cannot be made. The caller then runs without the channel.
pub fn acquire(scope: &Path) -> io::Result<Instance> {
    acquire_in(&runtime_dir_for(scope), scope)
}

/// [`acquire`] with the runtime directory given (tests; Windows ignores it).
///
/// # Errors
///
/// As [`acquire`].
pub fn acquire_in(runtime_dir: &Path, scope: &Path) -> io::Result<Instance> {
    off_runtime(|| acquire_here(runtime_dir, scope))
}

fn acquire_here(runtime_dir: &Path, scope: &Path) -> io::Result<Instance> {
    let hash = scope_hash(scope);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (lock, server) = match sys::acquire(&runtime, runtime_dir, &hash)? {
        sys::Acquired::Secondary { endpoint, peer } => {
            return Ok(Instance::Secondary(InstanceSender { endpoint, peer }));
        }
        sys::Acquired::Primary { lock, server } => (lock, server),
    };
    let endpoint = server.endpoint();
    let (queue, messages) = mpsc::channel(QUEUE);
    let (stop, stopped) = oneshot::channel();
    let (ready_tx, ready) = std::sync::mpsc::channel();
    let thread = thread::Builder::new()
        .name("single-instance".to_owned())
        .spawn(move || runtime.block_on(sys::serve(server, queue, stopped, ready_tx)))?;
    let held = Held {
        stop: Some(stop),
        thread: Some(thread),
        _lock: lock,
    };
    match ready.recv() {
        Ok(Ok(())) => Ok(Instance::Primary(InstanceListener {
            messages,
            endpoint,
            _held: held,
        })),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(io::Error::other("the instance listener did not start")),
    }
}

/// Runs `work`, which starts, blocks on and drops a runtime of its own: here, or on a thread
/// of its own when this thread is inside an async runtime already (where `block_on` and
/// dropping a runtime panic).
fn off_runtime<T, F>(work: F) -> T
where
    T: Send,
    F: FnOnce() -> T + Send,
{
    if tokio::runtime::Handle::try_current().is_err() {
        return work();
    }
    thread::scope(|scope| match scope.spawn(work).join() {
        Ok(value) => value,
        Err(panic) => std::panic::resume_unwind(panic),
    })
}

/// [`acquire`], retried until this process is the primary or `limit` has passed: a second
/// launch told `busy`, or answered by nobody, waits for the first to quit (spec §7.2).
/// Returns the last [`Instance::Secondary`] when the limit passes.
///
/// # Errors
///
/// As [`acquire`].
pub fn wait_and_acquire(scope: &Path, limit: Duration) -> io::Result<Instance> {
    wait_and_acquire_in(&runtime_dir_for(scope), scope, limit)
}

/// [`wait_and_acquire`] with the runtime directory given (tests; Windows ignores it).
///
/// # Errors
///
/// As [`acquire`].
pub fn wait_and_acquire_in(
    runtime_dir: &Path,
    scope: &Path,
    limit: Duration,
) -> io::Result<Instance> {
    let started = Instant::now();
    loop {
        let instance = acquire_in(runtime_dir, scope)?;
        if matches!(instance, Instance::Primary(_)) || started.elapsed() >= limit {
            return Ok(instance);
        }
        drop(instance);
        thread::sleep(RETRY.min(limit.saturating_sub(started.elapsed())));
    }
}

/// Waits until process `pid` has ended, at most `limit`: the updater's new process waits
/// for the old one (`--relaunched-from <pid>`, #754). `true` when it has ended (or never
/// existed), `false` when it still runs at the limit.
#[must_use]
pub fn wait_for_pid_exit(pid: u32, limit: Duration) -> bool {
    sys::wait_for_pid_exit(pid, limit)
}

/// The scope's name in the lock, socket, mutex and pipe names: 16 hex digits of the SHA-256
/// of its path (compared without case on Windows, as its paths are).
#[must_use]
pub fn scope_hash(scope: &Path) -> String {
    #[cfg(windows)]
    let bytes = scope.to_string_lossy().to_lowercase().into_bytes();
    #[cfg(not(windows))]
    let bytes = scope.as_os_str().as_encoded_bytes().to_vec();
    let digest = Sha256::digest(&bytes);
    let mut hash = String::with_capacity(16);
    for byte in &digest[..8] {
        let _ = write!(hash, "{byte:02x}");
    }
    hash
}

/// Whether a connection from `peer_uid` is served by a primary running as `own_uid`: only
/// the same user's (spec §12).
#[must_use]
pub const fn peer_allowed(peer_uid: u32, own_uid: u32) -> bool {
    peer_uid == own_uid
}

/// Whether a secondary sends to the pipe whose server end runs as `server_sid` when it runs
/// as `own_sid` (Windows, #896): only to the same user's. SIDs are compared as text, without
/// regard to case (`S-1-5-…`).
#[must_use]
pub fn pipe_owner_allowed(server_sid: &str, own_sid: &str) -> bool {
    !own_sid.is_empty() && server_sid.eq_ignore_ascii_case(own_sid)
}

/// What [`dir_acceptable`] looks at of the runtime directory (not following links).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirFacts {
    /// A directory, not a link or a file.
    pub is_dir: bool,
    /// Its owner's uid.
    pub owner: u32,
    /// Its mode (`st_mode`; the file type bits are ignored).
    pub mode: u32,
}

/// Why the runtime directory is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DirRefusal {
    #[error("the instance directory is not a directory")]
    NotADirectory,
    #[error("the instance directory belongs to another user")]
    OtherOwner,
    #[error("the instance directory is open to other users")]
    TooWide,
}

/// Whether the runtime directory may hold the lock and socket: a real directory, the
/// current user's, `0700` or narrower (spec §12).
///
/// # Errors
///
/// The [`DirRefusal`].
pub const fn dir_acceptable(facts: DirFacts, own_uid: u32) -> Result<(), DirRefusal> {
    if !facts.is_dir {
        Err(DirRefusal::NotADirectory)
    } else if facts.owner != own_uid {
        Err(DirRefusal::OtherOwner)
    } else if facts.mode & 0o077 != 0 {
        Err(DirRefusal::TooWide)
    } else {
        Ok(())
    }
}

/// The primary's thread and lock. Dropping it stops the thread, then releases the lock.
struct Held {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
    _lock: sys::Lock,
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        // `_lock` is dropped after this: the socket file goes, then the lock.
    }
}

/// A message's answer on the channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Ok,
    Busy,
    Error,
}

impl Answer {
    const fn word(self) -> &'static [u8] {
        match self {
            Self::Ok => b"ok",
            Self::Busy => b"busy",
            Self::Error => b"error",
        }
    }
}

type Queue = mpsc::Sender<(InstanceMessage, Reply)>;

/// Serves one connection: one message, one answer.
async fn serve_connection<S>(mut stream: S, queue: Queue)
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let answer =
        match tokio::time::timeout(READ_LIMIT, read_frame(&mut stream, MAX_FRAME_BYTES)).await {
            Err(_) => {
                tracing::debug!("a second launch sent no whole message in time");
                return;
            }
            Ok(Err(FrameError::Io)) => return,
            Ok(Err(FrameError::TooLong)) => {
                tracing::warn!("refused a message from a second launch: too long");
                Answer::Error
            }
            Ok(Ok(bytes)) => match InstanceMessage::decode(&bytes) {
                Err(error) => {
                    tracing::warn!(%error, "refused a message from a second launch");
                    Answer::Error
                }
                Ok(message) => match deliver(message, &queue).await {
                    Some(answer) => answer,
                    None => return,
                },
            },
        };
    let _ = tokio::time::timeout(READ_LIMIT, async {
        write_frame(&mut stream, answer.word()).await?;
        // Wait for the sender to hang up, so the answer is read before the channel closes
        // (a pipe's unread data goes with its handle); whatever else it sends is dropped.
        let mut sink = [0_u8; 512];
        while stream.read(&mut sink).await? > 0 {}
        io::Result::Ok(())
    })
    .await;
}

/// Hands `message` to the client. `None`: no answer in [`ANSWER_LIMIT`].
async fn deliver(message: InstanceMessage, queue: &Queue) -> Option<Answer> {
    let (answer, answered) = oneshot::channel();
    let reply = Reply {
        answer: Some(answer),
    };
    match queue.try_send((message, reply)) {
        Ok(()) => {}
        // The listener stopped: the client is shutting down; the sender waits for the lock.
        Err(mpsc::error::TrySendError::Closed(_)) => return Some(Answer::Busy),
        // The client is running but not taking messages: waiting for the lock would not help.
        Err(mpsc::error::TrySendError::Full(_)) => {
            tracing::warn!("refused a message from a second launch: the queue is full");
            return Some(Answer::Error);
        }
    }
    match tokio::time::timeout(ANSWER_LIMIT, answered).await {
        Ok(Ok(answer)) => Some(answer),
        Ok(Err(_)) => Some(Answer::Error),
        Err(_) => None,
    }
}

#[derive(Debug)]
enum FrameError {
    Io,
    TooLong,
}

async fn read_frame<S>(stream: &mut S, limit: usize) -> Result<Vec<u8>, FrameError>
where
    S: AsyncRead + Unpin,
{
    let mut length = [0_u8; 4];
    stream
        .read_exact(&mut length)
        .await
        .map_err(|_| FrameError::Io)?;
    let length = usize::try_from(u32::from_be_bytes(length)).map_err(|_| FrameError::TooLong)?;
    if length > limit {
        return Err(FrameError::TooLong);
    }
    let mut bytes = vec![0; length];
    stream
        .read_exact(&mut bytes)
        .await
        .map_err(|_| FrameError::Io)?;
    Ok(bytes)
}

async fn write_frame<S>(stream: &mut S, payload: &[u8]) -> io::Result<()>
where
    S: AsyncWrite + Unpin,
{
    let length = u32::try_from(payload.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame too long"))?;
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&length.to_be_bytes());
    frame.extend_from_slice(payload);
    stream.write_all(&frame).await?;
    stream.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scope_hash_is_stable_and_distinct() {
        let a = scope_hash(Path::new("/home/someone/.local/share/flaxative"));
        assert_eq!(a.len(), 16);
        assert!(a.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(
            a,
            scope_hash(Path::new("/home/someone/.local/share/flaxative"))
        );
        assert_ne!(a, scope_hash(Path::new("/tmp/devserver")));
    }

    #[test]
    fn dropped_reply_answers_error() {
        let (answer, mut answered) = oneshot::channel();
        drop(Reply {
            answer: Some(answer),
        });
        assert_eq!(answered.try_recv(), Ok(Answer::Error));
        let (answer, mut answered) = oneshot::channel();
        Reply {
            answer: Some(answer),
        }
        .busy();
        assert_eq!(answered.try_recv(), Ok(Answer::Busy));
    }

    fn message() -> InstanceMessage {
        InstanceMessage::Activate { token: None }
    }

    /// A client that is not taking messages (its queue full) refuses at once; one whose
    /// listener stopped (shutting down) answers `busy`, so the sender waits for the lock.
    #[test]
    fn full_queue_refuses_closed_queue_is_busy() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let (queue, messages) = mpsc::channel(1);
            let (answer, _answered) = oneshot::channel();
            queue
                .try_send((
                    message(),
                    Reply {
                        answer: Some(answer),
                    },
                ))
                .expect("room for one");
            assert_eq!(deliver(message(), &queue).await, Some(Answer::Error));
            drop(messages);
            assert_eq!(deliver(message(), &queue).await, Some(Answer::Busy));
        });
    }
}
