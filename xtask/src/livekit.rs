//! The LiveKit server of `ci`'s `livekit-interop` step (#1272).
//!
//! Each gate starts a `livekit-server` of its own: free ports chosen at the start (signalling,
//! media over TCP, media over UDP), a key pair made for the run and a config directory of its
//! own. The tests are told where it is and how to sign their tokens through the environment
//! they read ([`URL_ENV`], [`KEY_ENV`], [`SECRET_ENV`]); the server is stopped by its pid when
//! the step ends. Two gates on one machine (two agents, or an agent and CI) therefore never
//! share a server, and one's shutdown cannot break the other's tests, as the shared server on
//! port 7880 did.
//!
//! A server given from outside ([`URL_ENV`] set when `ci` starts, with [`KEY_ENV`] and
//! [`SECRET_ENV`] if it does not use the dev key pair) is used as it is, and nothing is
//! started.

use std::collections::hash_map::RandomState;
use std::fmt::Write as _;
use std::hash::{BuildHasher, Hasher};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};

/// The server the tests connect to (`ws://host:port`). Read by
/// `crates/flaxative-voice/tests/livekit_interop.rs` and `apps/flaxative/tests/voice_livekit.rs`.
pub const URL_ENV: &str = "FLUXER_LIVEKIT_URL";
/// The API key the tests sign their tokens with (default: the dev key, `devkey`).
pub const KEY_ENV: &str = "FLUXER_LIVEKIT_KEY";
/// The API secret the tests sign their tokens with (default: the dev secret, `secret`).
pub const SECRET_ENV: &str = "FLUXER_LIVEKIT_SECRET";

/// How long the server may take to listen (the first run downloads it).
const START_LIMIT: Duration = Duration::from_secs(120);

/// The ports of one server, all on 127.0.0.1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ports {
    /// Signalling (HTTP and WebSocket).
    pub signal: u16,
    /// Media over TCP (`rtc.tcp_port`).
    pub rtc_tcp: u16,
    /// Media over UDP, one muxed port (`rtc.udp_port`).
    pub rtc_udp: u16,
}

impl Ports {
    /// Three ports free now, distinct: the system's choice for a socket bound to port 0. The
    /// sockets are held until all three are chosen, so the three differ; they are closed
    /// before the server binds them.
    pub fn free() -> Result<Ports> {
        let loopback = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let signal = TcpListener::bind(loopback).context("choose a signalling port")?;
        let rtc_tcp = TcpListener::bind(loopback).context("choose a media TCP port")?;
        let rtc_udp = UdpSocket::bind(loopback).context("choose a media UDP port")?;
        Ok(Ports {
            signal: signal.local_addr()?.port(),
            rtc_tcp: rtc_tcp.local_addr()?.port(),
            rtc_udp: rtc_udp.local_addr()?.port(),
        })
    }
}

/// An API key pair made for one run: nothing else signs tokens for its server.
#[derive(Clone, PartialEq, Eq)]
pub struct Keys {
    pub key: String,
    pub secret: String,
}

impl std::fmt::Debug for Keys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keys")
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl Keys {
    /// A fresh pair: a key naming this process and a 64-digit random secret (the server
    /// wants at least 32 characters).
    pub fn new() -> Keys {
        let mut secret = String::with_capacity(64);
        for _ in 0..4 {
            // `RandomState`'s keys come from the system's randomness (once per thread, then
            // stepped for each new one): unpredictable outside this process.
            let mut hasher = RandomState::new().build_hasher();
            hasher.write_u32(std::process::id());
            let _ = write!(secret, "{:016x}", hasher.finish());
        }
        Keys {
            key: format!("fluxer-ci-{}", std::process::id()),
            secret,
        }
    }
}

/// The server's configuration file: the ports, the key pair, quiet logs, and loopback only:
/// signalling on 127.0.0.1, and media candidates on 127.0.0.1 only (`--dev` allows the
/// loopback candidate too; without it nothing is offered on loopback).
pub fn config(ports: Ports, keys: &Keys) -> String {
    let lines = [
        format!("port: {}", ports.signal),
        "bind_addresses:".to_owned(),
        "  - 127.0.0.1".to_owned(),
        "rtc:".to_owned(),
        format!("  tcp_port: {}", ports.rtc_tcp),
        format!("  udp_port: {}", ports.rtc_udp),
        "  use_external_ip: false".to_owned(),
        "  node_ip: 127.0.0.1".to_owned(),
        "  enable_loopback_candidate: true".to_owned(),
        "  ips:".to_owned(),
        "    includes:".to_owned(),
        "      - 127.0.0.1/8".to_owned(),
        "keys:".to_owned(),
        format!("  {}: {}", keys.key, keys.secret),
        "logging:".to_owned(),
        "  level: warn".to_owned(),
    ];
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

/// Where the tests of the step find their server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// Given from outside ([`URL_ENV`] was set): the environment is passed on as it is.
    External(String),
    /// Started by the step, with this key pair.
    Own(Keys),
}

impl Target {
    /// The server given in `url` (the value of [`URL_ENV`] when `ci` started), else one of
    /// the step's own with a new key pair.
    pub fn choose(url: Option<String>) -> Target {
        match url.filter(|url| !url.trim().is_empty()) {
            Some(url) => Target::External(url),
            None => Target::Own(Keys::new()),
        }
    }
}

/// The variables the step sets on the test processes for a server of its own: its URL and
/// its key pair. (For a server from outside it sets none: theirs are inherited.)
pub fn test_env(ports: Ports, keys: &Keys) -> Vec<(&'static str, String)> {
    vec![
        (URL_ENV, format!("ws://127.0.0.1:{}", ports.signal)),
        (KEY_ENV, keys.key.clone()),
        (SECRET_ENV, keys.secret.clone()),
    ]
}

/// How many times the server is started on new ports when it ends before listening: a port
/// chosen free can be taken by another program before the server binds it.
const START_ATTEMPTS: usize = 3;

/// A running server of the step's own: stopped by its pid, and its directory removed, when
/// dropped.
pub struct Server {
    child: Child,
    dir: PathBuf,
    ports: Ports,
}

impl Server {
    /// Starts `livekit-server` (the binary `tools/livekit-test-server.sh --fetch` names) on
    /// free ports with `keys`, and waits until it listens. A server that ends before it
    /// listens (a port taken in the meantime) is started again on other ports, up to
    /// [`START_ATTEMPTS`] times.
    pub fn start(root: &Path, keys: &Keys) -> Result<Server> {
        let bin = fetch(root)?;
        let mut attempt = 1;
        loop {
            match Self::start_on(&bin, Ports::free()?, keys) {
                Ok(server) => return Ok(server),
                Err(Start::Ended(error)) if attempt < START_ATTEMPTS => {
                    eprintln!("    {error:#}; starting it again on other ports");
                    attempt += 1;
                }
                Err(Start::Ended(error) | Start::Failed(error)) => return Err(error),
            }
        }
    }

    /// Writes the configuration into a directory of its own and starts the server there.
    fn start_on(bin: &Path, ports: Ports, keys: &Keys) -> Result<Server, Start> {
        let dir = std::env::temp_dir().join(format!(
            "fluxer-livekit-{}-{}",
            std::process::id(),
            ports.signal
        ));
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("create {}", dir.display()))
            .map_err(Start::Failed)?;
        let config_path = dir.join("livekit.yaml");
        write_private(&config_path, &config(ports, keys)).map_err(Start::Failed)?;
        let child = Command::new(bin)
            .arg("--config")
            .arg(&config_path)
            .args(["--bind", "127.0.0.1", "--node-ip", "127.0.0.1"])
            .current_dir(&dir)
            // Signalling messages carry the access tokens; none of that belongs in a CI log.
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("start {}", bin.display()))
            .map_err(Start::Failed)?;
        // Dropped (stopped, its directory removed) if it does not come up.
        let mut server = Server { child, dir, ports };
        server.wait_listening()?;
        Ok(server)
    }

    /// The server's process id.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// The ports it listens on.
    pub fn ports(&self) -> Ports {
        self.ports
    }

    /// Until the signalling port accepts connections while the server still runs (a port
    /// another program holds would accept them too, and the server then ends at once).
    fn wait_listening(&mut self) -> Result<(), Start> {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, self.ports.signal));
        let deadline = Instant::now() + START_LIMIT;
        loop {
            let accepted = TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_ok();
            match self.child.try_wait() {
                Ok(Some(status)) => {
                    return Err(Start::Ended(anyhow::anyhow!(
                        "livekit-server exited with {status} before listening on {addr}"
                    )));
                }
                Ok(None) if accepted => return Ok(()),
                Ok(None) => {}
                Err(error) => {
                    return Err(Start::Failed(
                        anyhow::Error::new(error).context("poll livekit-server"),
                    ));
                }
            }
            if Instant::now() >= deadline {
                return Err(Start::Failed(anyhow::anyhow!(
                    "livekit-server did not listen on {addr} within {START_LIMIT:?}"
                )));
            }
            thread::sleep(Duration::from_millis(250));
        }
    }
}

/// Why a server did not start.
enum Start {
    /// It ended before listening: worth another attempt on other ports.
    Ended(anyhow::Error),
    /// Anything else.
    Failed(anyhow::Error),
}

impl Drop for Server {
    fn drop(&mut self) {
        // `Child::kill` signals this pid only: the server, started directly.
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The path of the pinned `livekit-server` (downloaded and checked on first use).
fn fetch(root: &Path) -> Result<PathBuf> {
    let script = root.join("tools").join("livekit-test-server.sh");
    let output = Command::new("bash")
        .arg(&script)
        .arg("--fetch")
        .current_dir(root)
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("run {} --fetch", script.display()))?;
    ensure!(
        output.status.success(),
        "{} --fetch exited with {}",
        script.display(),
        output.status
    );
    let path = String::from_utf8(output.stdout).context("the server's path")?;
    let path = PathBuf::from(path.trim());
    ensure!(path.is_file(), "no livekit-server at {}", path.display());
    Ok(path)
}

/// Writes `text` to `path`, readable by the user only (it holds the run's secret).
fn write_private(path: &Path, text: &str) -> Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .with_context(|| format!("write {}", path.display()))?;
    std::io::Write::write_all(&mut file, text.as_bytes())
        .with_context(|| format!("write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The three ports differ and are free once chosen: the server can bind each.
    #[test]
    fn the_ports_are_three_distinct_free_ports() {
        let ports = Ports::free().unwrap();
        assert_ne!(ports.signal, ports.rtc_tcp);
        assert!(ports.signal != 0 && ports.rtc_tcp != 0 && ports.rtc_udp != 0);
        let loopback = |port| SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        TcpListener::bind(loopback(ports.signal)).expect("the signalling port is free");
        TcpListener::bind(loopback(ports.rtc_tcp)).expect("the media TCP port is free");
        UdpSocket::bind(loopback(ports.rtc_udp)).expect("the media UDP port is free");
    }

    /// Two gates choosing at the same time get different ports (here: chosen while the
    /// other's are taken, as a running server holds them).
    #[test]
    fn a_second_gate_does_not_get_the_ports_of_a_running_one() {
        let first = Ports::free().unwrap();
        let loopback = |port| SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let _signal = TcpListener::bind(loopback(first.signal)).unwrap();
        let _tcp = TcpListener::bind(loopback(first.rtc_tcp)).unwrap();
        let _udp = UdpSocket::bind(loopback(first.rtc_udp)).unwrap();
        let second = Ports::free().unwrap();
        assert_ne!(second.signal, first.signal);
        assert_ne!(second.rtc_tcp, first.rtc_tcp);
        assert_ne!(second.signal, first.rtc_tcp);
        assert_ne!(second.rtc_tcp, first.signal);
        assert_ne!(second.rtc_udp, first.rtc_udp);
    }

    /// Every run has a key pair of its own, with a secret the server accepts.
    #[test]
    fn each_run_has_its_own_secret() {
        let (a, b) = (Keys::new(), Keys::new());
        assert_ne!(a.secret, b.secret);
        assert!(a.secret.len() >= 32, "{}", a.secret.len());
        assert!(!a.key.is_empty());
        assert!(
            !format!("{a:?}").contains(&a.secret),
            "Debug hides the secret"
        );
    }

    /// The server is configured with exactly the chosen ports and key pair, on loopback.
    #[test]
    fn the_config_names_the_ports_and_the_key_pair() {
        let ports = Ports {
            signal: 41_000,
            rtc_tcp: 41_001,
            rtc_udp: 41_002,
        };
        let keys = Keys {
            key: "k".to_owned(),
            secret: "s".repeat(40),
        };
        let text = config(ports, &keys);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.contains(&"port: 41000"), "{text}");
        assert!(lines.contains(&"  tcp_port: 41001"), "{text}");
        assert!(lines.contains(&"  udp_port: 41002"), "{text}");
        assert!(lines.contains(&"  - 127.0.0.1"), "{text}");
        assert!(lines.contains(&"  node_ip: 127.0.0.1"), "{text}");
        assert!(
            lines.contains(&"  enable_loopback_candidate: true"),
            "{text}"
        );
        assert!(lines.contains(&"      - 127.0.0.1/8"), "{text}");
        assert!(
            lines.contains(&format!("  k: {}", "s".repeat(40)).as_str()),
            "{text}"
        );
        assert!(!text.contains("7880") && !text.contains("devkey"), "{text}");
    }

    /// The tests are pointed at the step's own server: its URL and its key pair, in the
    /// variables they read.
    #[test]
    fn the_tests_get_the_servers_url_and_key_pair() {
        let target = Target::choose(None);
        let Target::Own(keys) = &target else {
            panic!("a server of its own: {target:?}");
        };
        let ports = Ports::free().unwrap();
        assert_eq!(
            test_env(ports, keys),
            vec![
                (URL_ENV, format!("ws://127.0.0.1:{}", ports.signal)),
                (KEY_ENV, keys.key.clone()),
                (SECRET_ENV, keys.secret.clone()),
            ]
        );
        assert_eq!(URL_ENV, "FLUXER_LIVEKIT_URL");
        assert_eq!(KEY_ENV, "FLUXER_LIVEKIT_KEY");
        assert_eq!(SECRET_ENV, "FLUXER_LIVEKIT_SECRET");
    }

    /// A server given from outside is used: nothing is started (and the step sets no
    /// variable on the tests, `run_livekit_interop`).
    #[test]
    fn a_server_given_from_outside_is_used_as_it_is() {
        let target = Target::choose(Some("ws://127.0.0.1:7880".to_owned()));
        assert_eq!(target, Target::External("ws://127.0.0.1:7880".to_owned()));
        // An empty value names no server.
        assert!(matches!(
            Target::choose(Some(" ".to_owned())),
            Target::Own(_)
        ));
    }
}
