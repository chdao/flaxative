//! The single-instance channel (Desktop shell 17, spec §7.2, §12) on a temporary runtime
//! directory: who is primary, the message and its answer, refusals, the read limit, the
//! stale socket, the directory and peer checks, release, the updater's handover (#754).
//!
//! Every test uses its own temporary runtime directory and scope, so they run in parallel and
//! never touch the user's `$XDG_RUNTIME_DIR` or a running client. On Windows the same tests
//! drive the named pipe (`Local\` mutex, `\\.\pipe\flaxative-<SID>-<hash>`); the Windows
//! runner runs them. No test needs a display.

use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use flaxative_core::shell::{ActivationToken, InstanceMessage, ShellTask};
use flaxative_platform::single_instance::{
    self, DirFacts, DirRefusal, Instance, InstanceListener, InstanceSender, READ_LIMIT, SendOutcome,
};

/// How long a test waits for an exchange that is expected to complete. It only bounds a hang,
/// so it is generous for a loaded or parallel CI runner.
const SEND_LIMIT: Duration = Duration::from_secs(30);

/// A runtime directory and a scope of their own.
struct Place {
    _root: tempfile::TempDir,
    runtime: PathBuf,
    scope: PathBuf,
}

impl Place {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("temp dir");
        let runtime = root.path().join("run");
        std::fs::create_dir(&runtime).expect("runtime dir");
        let scope = root.path().join("data");
        Self {
            runtime,
            scope,
            _root: root,
        }
    }

    fn acquire(&self) -> Instance {
        single_instance::acquire_in(&self.runtime, &self.scope).expect("acquire")
    }

    fn primary(&self) -> InstanceListener {
        match self.acquire() {
            Instance::Primary(listener) => listener,
            Instance::Secondary(_) => panic!("expected to be the primary"),
        }
    }

    /// The primary once a release has taken effect. Another test of this binary may be
    /// starting a process at that moment, and until it `exec`s the forked child shares this
    /// process's open files, the lock among them; that lasts milliseconds.
    fn primary_soon(&self) -> InstanceListener {
        match single_instance::wait_and_acquire_in(&self.runtime, &self.scope, SEND_LIMIT)
            .expect("acquire")
        {
            Instance::Primary(listener) => listener,
            Instance::Secondary(_) => panic!("expected to become the primary"),
        }
    }

    fn secondary(&self) -> InstanceSender {
        match self.acquire() {
            Instance::Secondary(sender) => sender,
            Instance::Primary(_) => panic!("expected to be a secondary"),
        }
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("runtime")
}

/// Sends `message` from another thread (as a second process would, blocking) while the
/// listener takes it and answers with `answer`.
fn exchange(
    listener: &mut InstanceListener,
    sender: InstanceSender,
    message: InstanceMessage,
    answer: fn(single_instance::Reply),
) -> (InstanceMessage, SendOutcome) {
    let sent = message.clone();
    let send = thread::spawn(move || sender.send(&sent, SEND_LIMIT));
    let received = runtime().block_on(async {
        let (received, reply) = tokio::time::timeout(SEND_LIMIT, listener.next())
            .await
            .expect("a message in time")
            .expect("the listener is open");
        answer(reply);
        received
    });
    (received, send.join().expect("sender thread"))
}

#[cfg(unix)]
type Raw = std::os::unix::net::UnixStream;
#[cfg(windows)]
type Raw = std::fs::File;

/// A connection that speaks raw bytes to the channel, as a misbehaving local process would.
fn raw_connect(endpoint: &OsStr) -> Raw {
    let deadline = Instant::now() + SEND_LIMIT;
    loop {
        #[cfg(unix)]
        let attempt = std::os::unix::net::UnixStream::connect(endpoint);
        #[cfg(windows)]
        let attempt = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(endpoint);
        match attempt {
            Ok(stream) => return stream,
            Err(error) if Instant::now() < deadline => {
                let _ = error;
                thread::sleep(Duration::from_millis(20));
            }
            Err(error) => panic!("cannot connect: {error}"),
        }
    }
}

#[test]
fn first_is_primary_second_is_secondary() {
    let place = Place::new();
    let _primary = place.primary();
    let _second = place.secondary();
    let _third = place.secondary();

    // Another scope (as `--devserver`'s scratch data directory) is its own instance.
    let other = Place {
        scope: place.scope.join("devserver"),
        ..Place::new()
    };
    let _other_primary = other.primary();
    // Same runtime directory, other scope: still its own.
    let same_runtime_other_scope =
        single_instance::acquire_in(&place.runtime, &place.scope.join("x")).expect("acquire");
    assert!(matches!(same_runtime_other_scope, Instance::Primary(_)));
}

#[test]
fn message_arrives_and_is_answered() {
    let place = Place::new();
    let mut listener = place.primary();
    for message in [
        InstanceMessage::Activate {
            token: Some(ActivationToken::new("launcher-token")),
        },
        InstanceMessage::Activate { token: None },
        InstanceMessage::OpenUrl("fluxer://invite/forked".to_owned()),
        InstanceMessage::Task(ShellTask::OpenSettings),
        InstanceMessage::UpdateRelaunch,
    ] {
        let (received, outcome) = exchange(
            &mut listener,
            place.secondary(),
            message.clone(),
            single_instance::Reply::ok,
        );
        assert_eq!(received, message);
        assert_eq!(outcome, SendOutcome::Ok);
    }
}

#[test]
fn busy_answer() {
    let place = Place::new();
    let mut listener = place.primary();
    let (_, outcome) = exchange(
        &mut listener,
        place.secondary(),
        InstanceMessage::Activate { token: None },
        single_instance::Reply::busy,
    );
    assert_eq!(outcome, SendOutcome::Busy);

    // A reply dropped without an answer is an error, never a silent success.
    let (_, outcome) = exchange(
        &mut listener,
        place.secondary(),
        InstanceMessage::Activate { token: None },
        drop,
    );
    assert_eq!(outcome, SendOutcome::Refused);
}

/// `acquire` and `send` called from inside an async runtime (a caller that forgot to use a
/// blocking thread) work instead of panicking: they run their own runtime off that thread.
#[test]
fn usable_inside_a_runtime() {
    let place = Place::new();
    let outcome = runtime().block_on(async {
        let mut listener = match single_instance::acquire_in(&place.runtime, &place.scope)
            .expect("acquire inside a runtime")
        {
            Instance::Primary(listener) => listener,
            Instance::Secondary(_) => panic!("expected to be the primary"),
        };
        let sender = match single_instance::acquire_in(&place.runtime, &place.scope)
            .expect("acquire inside a runtime")
        {
            Instance::Secondary(sender) => sender,
            Instance::Primary(_) => panic!("expected to be a secondary"),
        };
        let answering = thread::spawn(move || {
            runtime().block_on(async {
                let (_, reply) = tokio::time::timeout(SEND_LIMIT, listener.next())
                    .await
                    .expect("a message in time")
                    .expect("the listener is open");
                reply.ok();
            });
            listener
        });
        let outcome = sender.send(&InstanceMessage::Activate { token: None }, SEND_LIMIT);
        drop(answering.join().expect("answering thread"));
        outcome
    });
    assert_eq!(outcome, SendOutcome::Ok);
}

#[test]
fn oversize_and_malformed_refused() {
    let place = Place::new();
    let listener = place.primary();
    let sender = place.secondary();

    let oversize = vec![b' '; single_instance::MAX_FRAME_BYTES + 1];
    for payload in [
        &oversize[..],
        b"",
        b"not json",
        br#"{"kind":"run","command":"rm -rf ~"}"#,
        br#"{"kind":"open_url","url":"fluxer://invite/x","extra":1}"#,
        br#"{"kind":"task","task":"format-disk"}"#,
        &[0xff, 0xfe, 0x00][..],
    ] {
        assert_eq!(
            sender.send_frame(payload, SEND_LIMIT),
            SendOutcome::Refused,
            "payload of {} bytes",
            payload.len()
        );
    }

    // A length prefix that announces more than the limit is refused before any is read.
    let mut raw = raw_connect(sender.endpoint());
    raw.write_all(&u32::MAX.to_be_bytes()).expect("write");
    assert_eq!(read_answer(&mut raw).as_deref(), Some(&b"error"[..]));

    // Nothing reached the client.
    let mut listener = listener;
    let nothing = runtime().block_on(async {
        tokio::time::timeout(Duration::from_millis(300), listener.next())
            .await
            .is_err()
    });
    assert!(nothing, "no refused message reaches the client");
}

/// The answer frame on a raw connection, `None` when the channel closed without one.
fn read_answer(raw: &mut Raw) -> Option<Vec<u8>> {
    let mut length = [0_u8; 4];
    raw.read_exact(&mut length).ok()?;
    let length = usize::try_from(u32::from_be_bytes(length)).ok()?;
    assert!(length <= 16, "an answer is one short word");
    let mut answer = vec![0; length];
    raw.read_exact(&mut answer).ok()?;
    Some(answer)
}

#[test]
fn slow_sender_times_out() {
    let place = Place::new();
    let mut listener = place.primary();
    let sender = place.secondary();

    // Half a length prefix, then nothing.
    let mut slow = raw_connect(sender.endpoint());
    slow.write_all(&[0, 0]).expect("write");
    let started = Instant::now();
    let (closed_tx, closed_rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buffer = [0_u8; 16];
        // End of file or an error: either way the channel hung up.
        let outcome = slow.read(&mut buffer).unwrap_or(0);
        let _ = closed_tx.send(outcome);
    });

    // Meanwhile another launch is served.
    let (_, outcome) = exchange(
        &mut listener,
        sender,
        InstanceMessage::Activate { token: None },
        single_instance::Reply::ok,
    );
    assert_eq!(outcome, SendOutcome::Ok);

    let read = closed_rx
        .recv_timeout(READ_LIMIT + Duration::from_secs(30))
        .expect("the slow connection is closed after the read limit");
    assert_eq!(read, 0, "no answer for an incomplete message");
    assert!(started.elapsed() >= READ_LIMIT - Duration::from_millis(200));
}

#[test]
fn no_primary_is_no_answer() {
    let place = Place::new();
    let listener = place.primary();
    let sender = place.secondary();
    listener.close();
    let started = Instant::now();
    assert_eq!(
        sender.send(
            &InstanceMessage::Activate { token: None },
            Duration::from_millis(300)
        ),
        SendOutcome::NoAnswer
    );
    // A hang bound, generous for a loaded or parallel CI runner.
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[cfg(unix)]
#[test]
fn stale_socket_replaced() {
    let place = Place::new();
    let endpoint = single_instance::socket_path(&place.runtime, &place.scope);
    let dir = endpoint.parent().expect("socket directory");
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(dir)
            .expect("directory");
    }
    // A crashed client's socket: the file is there, nobody listens.
    drop(std::os::unix::net::UnixListener::bind(&endpoint).expect("bind"));
    assert!(endpoint.exists());

    let mut listener = place.primary();
    let (_, outcome) = exchange(
        &mut listener,
        place.secondary(),
        InstanceMessage::Activate { token: None },
        single_instance::Reply::ok,
    );
    assert_eq!(outcome, SendOutcome::Ok);

    // The socket and its directory are the user's only.
    use std::os::unix::fs::PermissionsExt;
    let mode = |path: &std::path::Path| {
        std::fs::metadata(path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777
    };
    assert_eq!(mode(&endpoint), 0o600);
    assert_eq!(mode(dir), 0o700);

    // A secondary never removes the socket.
    drop(place.secondary());
    assert!(endpoint.exists());
    listener.close();
    assert!(
        !endpoint.exists(),
        "the primary removes its socket on close"
    );
}

#[cfg(unix)]
#[test]
fn wide_runtime_dir_refused() {
    use std::os::unix::fs::PermissionsExt;

    let place = Place::new();
    let endpoint = single_instance::socket_path(&place.runtime, &place.scope);
    let dir = endpoint.parent().expect("socket directory").to_path_buf();
    std::fs::create_dir(&dir).expect("directory");
    for mode in [0o755, 0o750, 0o707, 0o777] {
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(mode)).expect("chmod");
        let error = single_instance::acquire_in(&place.runtime, &place.scope).expect_err("refused");
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::PermissionDenied,
            "{mode:o}"
        );
    }

    // A link in its place is refused too, whatever it points at.
    std::fs::remove_dir(&dir).expect("remove");
    let elsewhere = place.runtime.join("elsewhere");
    std::fs::create_dir(&elsewhere).expect("directory");
    std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    std::os::unix::fs::symlink(&elsewhere, &dir).expect("link");
    let error = single_instance::acquire_in(&place.runtime, &place.scope).expect_err("refused");
    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);

    // A directory the client creates itself is 0700.
    let fresh = Place::new();
    let _primary = fresh.primary();
}

#[test]
fn pipe_owner_check() {
    // Windows (#896): a secondary sends only to a pipe whose server runs as its own user.
    let own = "S-1-5-21-1004336348-1177238915-682003330-1001";
    assert!(single_instance::pipe_owner_allowed(own, own));
    assert!(single_instance::pipe_owner_allowed(
        "s-1-5-21-1004336348-1177238915-682003330-1001",
        own
    ));
    assert!(!single_instance::pipe_owner_allowed(
        "S-1-5-21-1004336348-1177238915-682003330-1002",
        own
    ));
    assert!(!single_instance::pipe_owner_allowed("S-1-5-18", own));
    assert!(!single_instance::pipe_owner_allowed("", ""));
}

#[test]
fn uid_check() {
    assert!(single_instance::peer_allowed(1000, 1000));
    assert!(!single_instance::peer_allowed(0, 1000));
    assert!(!single_instance::peer_allowed(1001, 1000));
    assert!(!single_instance::peer_allowed(1000, 0));
    assert!(single_instance::peer_allowed(0, 0));

    let own = DirFacts {
        is_dir: true,
        owner: 1000,
        mode: 0o700,
    };
    assert_eq!(single_instance::dir_acceptable(own, 1000), Ok(()));
    assert_eq!(
        single_instance::dir_acceptable(DirFacts { owner: 0, ..own }, 1000),
        Err(DirRefusal::OtherOwner)
    );
    for mode in [0o710, 0o701, 0o770, 0o755, 0o777] {
        assert_eq!(
            single_instance::dir_acceptable(DirFacts { mode, ..own }, 1000),
            Err(DirRefusal::TooWide),
            "{mode:o}"
        );
    }
    assert_eq!(
        single_instance::dir_acceptable(
            DirFacts {
                mode: 0o40700,
                ..own
            },
            1000
        ),
        Ok(()),
        "the file type bits are not permissions"
    );
    assert_eq!(
        single_instance::dir_acceptable(
            DirFacts {
                is_dir: false,
                ..own
            },
            1000
        ),
        Err(DirRefusal::NotADirectory)
    );
}

#[test]
fn released_on_close_and_on_drop() {
    let place = Place::new();
    let listener = place.primary();
    listener.close();
    let listener = place.primary_soon();
    drop(listener);
    let _again = place.primary_soon();
}

#[test]
fn wait_and_acquire_gives_up_at_the_limit() {
    let place = Place::new();
    let _primary = place.primary();
    let started = Instant::now();
    let instance = single_instance::wait_and_acquire_in(
        &place.runtime,
        &place.scope,
        Duration::from_millis(400),
    )
    .expect("acquire");
    assert!(matches!(instance, Instance::Secondary(_)));
    assert!(started.elapsed() >= Duration::from_millis(400));
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn wait_and_acquire_takes_over_once_released() {
    let place = Place::new();
    let listener = place.primary();
    let release = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        listener.close();
    });
    let instance =
        single_instance::wait_and_acquire_in(&place.runtime, &place.scope, Duration::from_secs(30))
            .expect("acquire");
    assert!(matches!(instance, Instance::Primary(_)));
    release.join().expect("release thread");
}

const CHILD_ENV: &str = "FLUXER_SINGLE_INSTANCE_TEST_CHILD";

/// Not a test of its own: the "old process" of `relaunch_waits_for_pid_then_acquires`, run
/// as a child of the test binary. Without the variable it does nothing.
#[test]
fn child_holds_instance_helper() {
    let Some(places) = std::env::var_os(CHILD_ENV) else {
        return;
    };
    let places = PathBuf::from(places);
    let runtime = places.join("run");
    let scope = places.join("data");
    let Instance::Primary(_listener) =
        single_instance::acquire_in(&runtime, &scope).expect("acquire")
    else {
        panic!("the child must be the primary");
    };
    println!("child-ready");
    std::io::stdout().flush().expect("flush");
    // Long enough that a busy runner still finds it running when the test checks.
    thread::sleep(Duration::from_secs(5));
}

#[test]
fn relaunch_waits_for_pid_then_acquires() {
    let place = Place::new();
    let root = place.runtime.parent().expect("root").to_path_buf();
    let mut child = Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "child_holds_instance_helper",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CHILD_ENV, &root)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the old process");
    let stdout = child.stdout.take().expect("stdout");
    let (ready_tx, ready_rx) = mpsc::channel();
    // Read to the end, so the child's last lines never meet a closed pipe.
    let reader = thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if line.contains("child-ready") {
                let _ = ready_tx.send(());
            }
        }
    });
    ready_rx
        .recv_timeout(Duration::from_secs(30))
        .expect("the old process took the instance");

    // While the old process runs, this one is a secondary.
    drop(place.secondary());
    assert!(
        !single_instance::wait_for_pid_exit(child.id(), Duration::from_millis(100)),
        "it is still running"
    );
    assert!(single_instance::wait_for_pid_exit(
        child.id(),
        Duration::from_secs(60)
    ));
    // The lock went with the process.
    let _primary = place.primary_soon();
    let status = child.wait().expect("wait");
    assert!(status.success());
    reader.join().expect("reader thread");
}

#[test]
fn wait_for_pid_exit_of_a_missing_process() {
    // A process that has exited and been waited for.
    #[cfg(unix)]
    let mut child = Command::new("true").spawn().expect("spawn");
    #[cfg(windows)]
    let mut child = Command::new("cmd")
        .args(["/C", "exit", "0"])
        .spawn()
        .expect("spawn");
    let pid = child.id();
    child.wait().expect("wait");
    let started = Instant::now();
    assert!(single_instance::wait_for_pid_exit(
        pid,
        Duration::from_secs(60)
    ));
    // Well under the limit: it did not wait for it (generous for a loaded CI runner).
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[cfg(unix)]
#[test]
fn update_lock_not_inherited() {
    use flaxative_platform::update::UpdateLock;

    let place = Place::new();
    let staging = place.runtime.join("staging");
    let update_lock = UpdateLock::try_acquire(&staging)
        .expect("io")
        .expect("free");
    let listener = place.primary();

    // The relaunched process (here: any child) is started while both are held.
    let mut child = Command::new("sleep")
        .arg("60")
        .stdin(Stdio::null())
        .spawn()
        .expect("spawn");

    update_lock.release();
    listener.close();

    // Had the child inherited a descriptor, it would hold the locks for its 60 seconds.
    let started = Instant::now();
    let update_lock = loop {
        if let Some(lock) = UpdateLock::try_acquire(&staging).expect("io") {
            break lock;
        }
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "the update lock is free while the child runs"
        );
        thread::sleep(Duration::from_millis(20));
    };
    let _primary = place.primary_soon();
    assert!(
        child.try_wait().expect("child").is_none(),
        "taken while the child still runs"
    );
    drop(update_lock);

    let _ = child.kill();
    let _ = child.wait();
}
