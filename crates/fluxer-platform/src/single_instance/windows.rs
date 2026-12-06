//! The Windows channel: the mutex `Local\Flaxative-<hash>` and the pipe
//! `\\.\pipe\flaxative-<user SID>-<hash>`, first instance only, remote clients rejected, a
//! DACL for the current user only, and the server end's owner checked by the client
//! (module docs of [`super`]).

use std::ffi::OsString;
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::time::{Duration, Instant};

use ::windows::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HLOCAL, LocalFree,
    WAIT_OBJECT_0,
};
use ::windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use ::windows::Win32::Security::{
    GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    TokenUser,
};
use ::windows::Win32::System::Pipes::GetNamedPipeServerProcessId;
use ::windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use ::windows::core::{HRESULT, HSTRING, PWSTR};
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use tokio::runtime::Runtime;
use tokio::sync::oneshot;

use super::{Queue, RETRY, pipe_owner_allowed, serve_connection};

/// `ERROR_PIPE_BUSY`: every instance of the pipe is serving someone; retried.
const PIPE_BUSY: i32 = 231;

/// `ERROR_ACCESS_DENIED`: the pipe exists already, so it cannot be made as the first instance.
const ACCESS_DENIED: i32 = 5;

/// How long a new primary waits for the pipe of one that just released the mutex to go
/// (its handles close as its I/O is cancelled). A pipe still there after this is someone
/// else's: refused.
const FIRST_PIPE_WAIT: Duration = Duration::from_secs(1);

/// The current user's SID as text: the pipe's server end must run as this user (#896). The
/// name is predictable, so another local user who made it first would otherwise receive this
/// user's messages.
pub(super) type PeerCheck = String;

pub(super) enum Acquired {
    Primary { lock: Lock, server: Server },
    Secondary { endpoint: OsString, peer: PeerCheck },
}

/// The held mutex; dropping it closes the handle, which releases it.
pub(super) struct Lock {
    _mutex: OwnedHandle,
}

/// What the listener's thread needs to make the pipe.
pub(super) struct Server {
    name: String,
    sid: String,
}

impl Server {
    pub(super) fn endpoint(&self) -> OsString {
        OsString::from(&self.name)
    }
}

pub(super) fn acquire(_runtime: &Runtime, _runtime_dir: &Path, hash: &str) -> io::Result<Acquired> {
    let sid = current_user_sid()?;
    let name = format!(r"\\.\pipe\flaxative-{sid}-{hash}");
    let mutex_name = HSTRING::from(format!(r"Local\Flaxative-{hash}"));
    // SAFETY: a plain call with a valid, NUL-terminated name that outlives it; the handle it
    // returns is owned below and closed exactly once.
    let handle = unsafe { CreateMutexW(None, false, &mutex_name) }?;
    // SAFETY: a plain call, made right after the one whose last error it reads.
    let existed = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    // SAFETY: `handle` is a valid handle that nothing else owns.
    let mutex = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    if existed {
        drop(mutex);
        return Ok(Acquired::Secondary {
            endpoint: OsString::from(name),
            peer: sid,
        });
    }
    Ok(Acquired::Primary {
        lock: Lock { _mutex: mutex },
        server: Server { name, sid },
    })
}

/// The current user's SID as text (`S-1-5-21-…`), for the pipe's name and its DACL.
fn current_user_sid() -> io::Result<String> {
    // SAFETY: the process pseudo handle needs no closing.
    process_user_sid(unsafe { GetCurrentProcess() })
}

/// The SID, as text, of the user the process at the server end of `pipe` runs as.
fn pipe_server_sid(pipe: &NamedPipeClient) -> io::Result<String> {
    let mut pid = 0_u32;
    // SAFETY: `pipe` is a valid pipe handle for the duration of the call; `pid` receives
    // the server's process id.
    unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut pid) }?;
    // SAFETY: a plain call; the handle it returns is owned below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }?;
    // SAFETY: `process` is a valid handle that nothing else owns.
    let process = unsafe { OwnedHandle::from_raw_handle(process.0) };
    process_user_sid(HANDLE(process.as_raw_handle()))
}

/// The SID, as text, of the user `process` runs as (its token's user).
fn process_user_sid(process: HANDLE) -> io::Result<String> {
    let mut token = HANDLE::default();
    // SAFETY: `process` is valid for the call; `token` receives a new handle, owned below.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }?;
    // SAFETY: `token` is a valid handle that nothing else owns.
    let token = unsafe { OwnedHandle::from_raw_handle(token.0) };
    let token = HANDLE(token.as_raw_handle());
    let mut length = 0_u32;
    // SAFETY: a size query without a buffer; `length` receives the size needed. It fails
    // with ERROR_INSUFFICIENT_BUFFER, which is expected.
    let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut length) };
    if length == 0 {
        return Err(io::Error::last_os_error());
    }
    let words = usize::try_from(length)
        .map_err(|_| io::Error::other("token information too large"))?
        .div_ceil(8);
    let mut buffer = vec![0_u64; words];
    // SAFETY: `buffer` holds at least `length` bytes and is aligned for `TOKEN_USER`.
    unsafe {
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            length,
            &mut length,
        )
    }?;
    // SAFETY: on success the buffer starts with a `TOKEN_USER` whose SID points into the
    // buffer, which lives until the end of this function.
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let mut text = PWSTR::null();
    // SAFETY: a valid SID; `text` receives a string allocated with LocalAlloc, freed below.
    unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) }?;
    // SAFETY: `text` is the NUL-terminated string the call above returned.
    let sid = unsafe { text.to_string() };
    // SAFETY: allocated by ConvertSidToStringSidW with LocalAlloc; freed exactly once.
    let _ = unsafe { LocalFree(Some(HLOCAL(text.0.cast()))) };
    sid.map_err(|_| io::Error::other("the user's SID is not text"))
}

/// A security descriptor granting the user all access and nobody else any.
struct SecurityDescriptor(PSECURITY_DESCRIPTOR);

impl SecurityDescriptor {
    fn for_user(sid: &str) -> io::Result<Self> {
        let sddl = HSTRING::from(format!("D:P(A;;GA;;;{sid})"));
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: `sddl` is a valid, NUL-terminated string that outlives the call;
        // `descriptor` receives a LocalAlloc'd descriptor, freed in `drop`.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                &sddl,
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
        }?;
        Ok(Self(descriptor))
    }
}

impl Drop for SecurityDescriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW with
        // LocalAlloc; freed exactly once, after the last pipe instance was created with it.
        let _ = unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

/// One pipe instance with the user-only DACL; `first` refuses to join a pipe someone else
/// created (`FILE_FLAG_FIRST_PIPE_INSTANCE`).
fn create(name: &str, first: bool, descriptor: &SecurityDescriptor) -> io::Result<NamedPipeServer> {
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: u32::try_from(std::mem::size_of::<SECURITY_ATTRIBUTES>()).unwrap_or(u32::MAX),
        lpSecurityDescriptor: descriptor.0.0,
        bInheritHandle: false.into(),
    };
    // SAFETY: `attributes` is a valid SECURITY_ATTRIBUTES for the duration of the call, and
    // its descriptor lives as long as `descriptor`, which outlives it; tokio only passes it
    // to CreateNamedPipeW.
    unsafe {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create_with_security_attributes_raw(name, (&raw mut attributes).cast())
    }
}

/// The first instance, retried while a released primary's pipe is going away.
async fn create_first(name: &str, descriptor: &SecurityDescriptor) -> io::Result<NamedPipeServer> {
    let deadline = Instant::now() + FIRST_PIPE_WAIT;
    loop {
        match create(name, true, descriptor) {
            Err(error)
                if error.raw_os_error() == Some(ACCESS_DENIED) && Instant::now() < deadline =>
            {
                tokio::time::sleep(RETRY).await;
            }
            made => return made,
        }
    }
}

pub(super) async fn connect(endpoint: &OsString, peer: &PeerCheck) -> io::Result<NamedPipeClient> {
    loop {
        match ClientOptions::new().open(endpoint) {
            Ok(client) => {
                // Nothing is sent to a server end another user made (#896).
                let owner = pipe_server_sid(&client)?;
                if !pipe_owner_allowed(&owner, peer) {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "the instance pipe belongs to another user",
                    ));
                }
                return Ok(client);
            }
            // Not there yet (a primary starting), or every instance busy: retried until the
            // caller's limit.
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    || error.raw_os_error() == Some(PIPE_BUSY) =>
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
    let first = match SecurityDescriptor::for_user(&server.sid) {
        Ok(descriptor) => create_first(&server.name, &descriptor)
            .await
            .map(|pipe| (pipe, descriptor)),
        Err(error) => Err(error),
    };
    let (mut pipe, descriptor) = match first {
        Ok(made) => {
            let _ = ready.send(Ok(()));
            made
        }
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    loop {
        let connected = tokio::select! {
            _ = &mut stop => break,
            connected = pipe.connect() => connected,
        };
        // The next instance is made before this one is handed off, so a launch always finds
        // one waiting.
        let next = match create(&server.name, false, &descriptor) {
            Ok(next) => next,
            Err(error) => {
                tracing::warn!(%error, "the instance pipe cannot take more connections");
                break;
            }
        };
        let client = std::mem::replace(&mut pipe, next);
        match connected {
            Ok(()) => {
                tokio::spawn(serve_connection(client, queue.clone()));
            }
            Err(error) => tracing::warn!(%error, "the instance pipe failed to connect"),
        }
    }
}

pub(super) fn wait_for_pid_exit(pid: u32, limit: Duration) -> bool {
    let started = Instant::now();
    let denied = HRESULT::from_win32(ERROR_ACCESS_DENIED.0);
    let process = loop {
        // SAFETY: a plain call; the handle it returns is owned below.
        match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) } {
            // SAFETY: `handle` is a valid handle that nothing else owns.
            Ok(handle) => break unsafe { OwnedHandle::from_raw_handle(handle.0) },
            // It runs, but this user may not wait on it (elevated, or another user's): asked
            // again until it is gone or the limit passes.
            Err(error) if error.code() == denied => {
                let waited = started.elapsed();
                if waited >= limit {
                    return false;
                }
                std::thread::sleep(RETRY.min(limit - waited));
            }
            // No such process (any more).
            Err(_) => return true,
        }
    };
    // `INFINITE` is `u32::MAX`; stay below it.
    let millis = u32::try_from(limit.saturating_sub(started.elapsed()).as_millis())
        .unwrap_or(u32::MAX)
        .min(u32::MAX - 1);
    // SAFETY: a valid process handle opened with SYNCHRONIZE, alive for the call.
    let event = unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), millis) };
    event == WAIT_OBJECT_0
}
