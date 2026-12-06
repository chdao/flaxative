//! The Unix channel: `flock` on `<runtime>/flaxative/<hash>.lock`, a socket beside it, the
//! peer's uid checked on every connection (module docs of [`super`]).

use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions, TryLockError};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use tokio::net::{UnixListener, UnixStream};
use tokio::runtime::Runtime;
use tokio::sync::oneshot;

use super::{DirFacts, Queue, RETRY, dir_acceptable, peer_allowed, serve_connection};
use crate::APP_NAME;

/// The uid a sender expects at the other end.
pub(super) type PeerCheck = u32;

pub(super) enum Acquired {
    Primary { lock: Lock, server: Server },
    Secondary { endpoint: OsString, peer: PeerCheck },
}

/// The held lock. Dropping it removes the socket file, then releases the lock (closing the
/// file; it was opened close-on-exec, as `std` opens every file, so no child keeps it).
pub(super) struct Lock {
    _file: File,
    socket: PathBuf,
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Still holding the lock: nobody else can have bound a socket here.
        let _ = fs::remove_file(&self.socket);
    }
}

/// The bound socket, served on the listener's thread.
pub(super) struct Server {
    listener: std::os::unix::net::UnixListener,
    endpoint: PathBuf,
    own_uid: u32,
}

impl Server {
    pub(super) fn endpoint(&self) -> OsString {
        self.endpoint.clone().into_os_string()
    }
}

/// The socket of `scope` under `runtime_dir`: `<runtime_dir>/flaxative/<scope hash>.sock`.
#[must_use]
pub fn socket_path(runtime_dir: &Path, scope: &Path) -> PathBuf {
    instance_dir(runtime_dir).join(format!("{}.sock", super::scope_hash(scope)))
}

fn instance_dir(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join(APP_NAME)
}

pub(super) fn acquire(runtime: &Runtime, runtime_dir: &Path, hash: &str) -> io::Result<Acquired> {
    let own_uid = own_uid(runtime)?;
    let dir = instance_dir(runtime_dir);
    prepare_dir(runtime_dir, &dir, own_uid)?;
    let socket = dir.join(format!("{hash}.sock"));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(dir.join(format!("{hash}.lock")))?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            return Ok(Acquired::Secondary {
                endpoint: socket.into_os_string(),
                peer: own_uid,
            });
        }
        Err(TryLockError::Error(error)) => return Err(error),
    }
    // Holding the lock: a socket file here is a primary's that died.
    match fs::remove_file(&socket) {
        Ok(()) => tracing::info!("replaced the socket of a client that ended"),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let listener = std::os::unix::net::UnixListener::bind(&socket)?;
    let lock = Lock {
        _file: file,
        socket: socket.clone(),
    };
    fs::set_permissions(&socket, Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    Ok(Acquired::Primary {
        lock,
        server: Server {
            listener,
            endpoint: socket,
            own_uid,
        },
    })
}

/// This process's uid, as the kernel reports it to a peer (`SO_PEERCRED` on a socket pair),
/// so it is compared with exactly what a connection reports.
fn own_uid(runtime: &Runtime) -> io::Result<u32> {
    runtime.block_on(async {
        let (one, _other) = UnixStream::pair()?;
        Ok(one.peer_cred()?.uid())
    })
}

/// Creates `dir` `0700` (and `runtime_dir` when it is the data directory of a first run),
/// then checks it without following links.
fn prepare_dir(runtime_dir: &Path, dir: &Path, own_uid: u32) -> io::Result<()> {
    fs::create_dir_all(runtime_dir)?;
    match DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let metadata = fs::symlink_metadata(dir)?;
    let facts = DirFacts {
        is_dir: metadata.file_type().is_dir(),
        owner: metadata.uid(),
        mode: metadata.mode(),
    };
    dir_acceptable(facts, own_uid).map_err(|refusal| {
        tracing::warn!(%refusal, "not using the single-instance directory");
        io::Error::new(io::ErrorKind::PermissionDenied, refusal)
    })
}

pub(super) async fn connect(endpoint: &OsString, peer: &PeerCheck) -> io::Result<UnixStream> {
    loop {
        match UnixStream::connect(endpoint).await {
            Ok(stream) => {
                // The directory is the user's own, so this holds; checked all the same.
                let uid = stream.peer_cred()?.uid();
                if !peer_allowed(uid, *peer) {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "the instance socket belongs to another user",
                    ));
                }
                return Ok(stream);
            }
            // Not listening yet (a primary starting) or not any more: retried until the
            // caller's limit.
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
                ) =>
            {
                tokio::time::sleep(RETRY).await;
            }
            Err(error) => return Err(error),
        }
    }
}

pub(super) async fn serve(
    server: Server,
    queue: Queue,
    mut stop: oneshot::Receiver<()>,
    ready: std::sync::mpsc::Sender<io::Result<()>>,
) {
    let listener = match UnixListener::from_std(server.listener) {
        Ok(listener) => {
            let _ = ready.send(Ok(()));
            listener
        }
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    loop {
        let accepted = tokio::select! {
            _ = &mut stop => break,
            accepted = listener.accept() => accepted,
        };
        match accepted {
            Ok((stream, _)) => {
                let allowed = stream
                    .peer_cred()
                    .is_ok_and(|peer| peer_allowed(peer.uid(), server.own_uid));
                if allowed {
                    tokio::spawn(serve_connection(stream, queue.clone()));
                } else {
                    tracing::warn!("refused a connection from another user");
                }
            }
            Err(error) => {
                tracing::warn!(%error, "the instance socket failed to accept");
                tokio::time::sleep(RETRY).await;
            }
        }
    }
}

pub(super) fn wait_for_pid_exit(pid: u32, limit: Duration) -> bool {
    let started = Instant::now();
    loop {
        if !alive(pid) {
            return true;
        }
        let waited = started.elapsed();
        if waited >= limit {
            return false;
        }
        std::thread::sleep(RETRY.min(limit - waited));
    }
}

/// Whether `pid` runs: `/proc/<pid>/stat` names a state other than zombie or dead; without
/// `/proc`, what `ps` says (it lists every user's processes, where `kill -0` cannot tell a
/// process this user may not signal from one that is gone).
fn alive(pid: u32) -> bool {
    let proc = Path::new("/proc");
    if proc.join("self").exists() {
        return fs::read_to_string(proc.join(pid.to_string()).join("stat")).is_ok_and(|stat| {
            stat.rsplit_once(')')
                .and_then(|(_, rest)| rest.split_whitespace().next())
                .is_some_and(|state| state != "Z" && state != "X")
        });
    }
    alive_by_ps(pid)
}

/// `ps -p <pid> -o stat=`: a line whose state is not zombie. No such process, or no `ps`:
/// not running.
fn alive_by_ps(pid: u32) -> bool {
    Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "stat="])
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|output| output.status.success() && ps_state_running(&output.stdout))
}

/// Whether `ps -o stat=`'s output names a running (not zombie) process.
fn ps_state_running(output: &[u8]) -> bool {
    String::from_utf8_lossy(output)
        .trim()
        .chars()
        .next()
        .is_some_and(|state| state != 'Z' && state != 'X')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ps_states() {
        assert!(ps_state_running(b"Ss\n"));
        assert!(ps_state_running(b"  R+\n"));
        assert!(!ps_state_running(b"Z\n"));
        assert!(!ps_state_running(b""));
    }

    /// Another user's process (pid 1, root's) runs, also by the fallback without `/proc`,
    /// where `kill -0` would say it is gone (`EPERM`).
    #[test]
    fn other_users_process_is_alive() {
        assert!(alive(1));
        if Command::new("ps").arg("-V").output().is_ok() {
            assert!(alive_by_ps(1));
        }
        assert!(!alive_by_ps(u32::MAX >> 1));
    }
}
