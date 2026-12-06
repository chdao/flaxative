//! The I/O side: a tokio task that owns the socket and the timers and drives a
//! [`GatewayMachine`] with them.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fluxer_proto::gateway::GatewayError;
use fluxer_proto::{Envelope, GatewayEvent};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use url::Url;

use crate::Result;
use crate::machine::{Compression, GatewayMachine, GatewayState, Input, Output};
use crate::transport::{Received, Transport};

/// Close code for a socket the client drops but whose session it means to keep
/// (the fork's client does the same; 1000 and 1001 end the session).
const CLOSE_KEEP_SESSION: u16 = 4000;
/// Close code when the application is done with the connection.
const CLOSE_NORMAL: u16 = 1000;
/// How long [`Connection::close`] waits for the closing handshake.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

/// What a [`Connection`] yields.
#[derive(Clone, Debug, PartialEq)]
pub enum ConnectionEvent {
    /// A dispatch, with its sequence number.
    Dispatch(u64, GatewayEvent),
    /// The lifecycle state changed. `State(GatewayState::AuthFailed)` is the last event: the
    /// token was rejected and the connection has stopped.
    State(GatewayState),
    /// The server refused a request made over the gateway (op 12), e.g. a voice join to a
    /// full channel. The connection stays up.
    Error(GatewayError),
}

/// Which way a frame shown to a [`FrameTap`] travelled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameDirection {
    /// From the server, after decompression and decoding.
    Received,
    /// To the server. `IDENTIFY` and `RESUME` frames hold the token.
    Sent,
}

/// A hook that sees every frame of a connection ([`Connection::connect_with_tap`]). Called on
/// the connection's task: it must not block for long.
pub type FrameTap = Arc<dyn Fn(FrameDirection, &Envelope) + Send + Sync>;

/// A gateway connection that keeps itself alive: it heartbeats, reconnects, resumes and falls
/// back to an uncompressed transport on its own, and reports what happens as
/// [`ConnectionEvent`]s. Dropping it stops the background task.
pub struct Connection {
    events: mpsc::UnboundedReceiver<ConnectionEvent>,
    outgoing: Option<mpsc::UnboundedSender<Envelope>>,
    state: GatewayState,
    task: JoinHandle<()>,
}

impl Connection {
    /// Opens the first socket to `gateway_url` (the `gateway` endpoint from instance
    /// discovery; the query is added here) and starts driving `machine`.
    ///
    /// Fails only if that first socket cannot be opened. Every later failure is handled by
    /// reconnecting and shows up as a state change.
    pub async fn connect(gateway_url: Url, machine: GatewayMachine) -> Result<Connection> {
        Self::connect_with_tap(gateway_url, machine, None).await
    }

    /// [`Connection::connect`], showing every frame received and sent to `tap` (the
    /// application's `--record` mode).
    pub async fn connect_with_tap(
        gateway_url: Url,
        machine: GatewayMachine,
        tap: Option<FrameTap>,
    ) -> Result<Connection> {
        let transport = Transport::open(&gateway_url, machine.compression()).await?;
        let (events_tx, events) = mpsc::unbounded_channel();
        let (outgoing, outgoing_rx) = mpsc::unbounded_channel();
        let driver = Driver {
            url: gateway_url,
            machine,
            transport: Some(transport),
            events: events_tx,
            tap,
            tick_at: None,
            reconnect: None,
            done: false,
        };
        let task = tokio::spawn(driver.run(outgoing_rx));
        Ok(Connection {
            events,
            outgoing: Some(outgoing),
            state: GatewayState::Disconnected,
            task,
        })
    }

    /// The next event, in the order the server sent them. `None` once the connection has
    /// stopped for good (after `State(GatewayState::AuthFailed)`).
    pub async fn next(&mut self) -> Option<ConnectionEvent> {
        let event = self.events.recv().await?;
        if let ConnectionEvent::State(state) = &event {
            self.state = state.clone();
        }
        Some(event)
    }

    /// Queues a frame for the server (presence, lazy requests, …). Handshake and heartbeat
    /// frames are the connection's own business. A frame queued while the session is not
    /// ready is dropped: the server would reject it, and replaying stale requests after a
    /// reconnect is the caller's decision. The one exception is presence (op 3): the last one
    /// is remembered, carried by the next `IDENTIFY` and sent again after `RESUMED`, as the
    /// original does (see [`GatewayMachine`](crate::GatewayMachine)).
    pub fn send(&self, frame: Envelope) {
        if let Some(outgoing) = &self.outgoing {
            // An error means the task has stopped; `next` reports that.
            let _ = outgoing.send(frame);
        }
    }

    /// The state as of the last event returned by [`next`](Self::next).
    pub fn state(&self) -> &GatewayState {
        &self.state
    }

    /// Ends the session cleanly (close code 1000) and stops the task.
    pub async fn close(mut self) {
        self.outgoing = None;
        let _ = tokio::time::timeout(SHUTDOWN_TIMEOUT, &mut self.task).await;
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Driver {
    url: Url,
    machine: GatewayMachine,
    transport: Option<Transport>,
    events: mpsc::UnboundedSender<ConnectionEvent>,
    /// Shown every frame, if set.
    tap: Option<FrameTap>,
    /// The machine's single timer.
    tick_at: Option<tokio::time::Instant>,
    /// When to open the next socket, and how.
    reconnect: Option<(tokio::time::Instant, Compression)>,
    done: bool,
}

impl Driver {
    async fn run(mut self, mut outgoing: mpsc::UnboundedReceiver<Envelope>) {
        self.feed(Input::SocketOpen).await;
        while !self.done {
            let reconnect_at = self.reconnect.map(|(at, _)| at);
            let input = tokio::select! {
                received = recv(&mut self.transport) => match received {
                    Received::Frame(frame) => {
                        if let Some(tap) = &self.tap {
                            tap(FrameDirection::Received, &frame);
                        }
                        Input::Frame(frame)
                    }
                    Received::Closed(code) => {
                        self.transport = None;
                        Input::SocketClosed(code)
                    }
                    Received::DecodeFailed => Input::DecodeFailed,
                },
                () = sleep_until(self.tick_at) => {
                    self.tick_at = None;
                    Input::Tick(Instant::now())
                }
                () = sleep_until(reconnect_at) => {
                    let compression = self
                        .reconnect
                        .take()
                        .map_or(self.machine.compression(), |(_, compression)| compression);
                    match Transport::open(&self.url, compression).await {
                        Ok(transport) => {
                            self.transport = Some(transport);
                            Input::SocketOpen
                        }
                        Err(error) => {
                            tracing::warn!(%error, "gateway connection attempt failed");
                            Input::SocketClosed(None)
                        }
                    }
                }
                frame = outgoing.recv() => match frame {
                    // The machine decides whether it goes out now (and remembers presence).
                    Some(frame) => Input::Send(frame),
                    // The `Connection` asked for a clean shutdown.
                    None => break,
                },
            };
            self.feed(input).await;
        }
        if let Some(transport) = self.transport.take() {
            transport.close(CLOSE_NORMAL).await;
        }
    }

    /// Runs the machine on `input` and carries out everything it asks for.
    async fn feed(&mut self, input: Input) {
        let mut inputs = VecDeque::from([input]);
        while let Some(input) = inputs.pop_front() {
            for output in self.machine.handle(input) {
                match output {
                    Output::Send(frame) => {
                        let Some(transport) = &mut self.transport else {
                            continue;
                        };
                        if let Some(tap) = &self.tap {
                            tap(FrameDirection::Sent, &frame);
                        }
                        if let Err(error) = transport.send(&frame).await {
                            tracing::debug!(%error, "gateway send failed");
                            self.transport = None;
                            inputs.push_back(Input::SocketClosed(None));
                        }
                    }
                    Output::Dispatch { seq, event } => {
                        self.emit(ConnectionEvent::Dispatch(seq, event));
                    }
                    Output::ScheduleTick(after) => {
                        self.tick_at = Some(tokio::time::Instant::now() + after);
                    }
                    Output::Reconnect {
                        after, compression, ..
                    } => {
                        if let Some(transport) = self.transport.take() {
                            transport.close(CLOSE_KEEP_SESSION).await;
                        }
                        self.tick_at = None;
                        self.reconnect = Some((tokio::time::Instant::now() + after, compression));
                    }
                    Output::AuthFailed => {
                        self.transport = None;
                        self.tick_at = None;
                        self.done = true;
                    }
                    Output::StateChanged(state) => {
                        self.emit(ConnectionEvent::State(state));
                    }
                    Output::Error(error) => self.emit(ConnectionEvent::Error(error)),
                }
            }
        }
    }

    fn emit(&mut self, event: ConnectionEvent) {
        if self.events.send(event).is_err() {
            // Nobody is listening any more.
            self.done = true;
        }
    }
}

/// The next thing from the socket; never resolves while there is none.
async fn recv(transport: &mut Option<Transport>) -> Received {
    match transport {
        Some(transport) => transport.recv().await,
        None => std::future::pending().await,
    }
}

/// Sleeps until `at`; never resolves if there is no deadline.
async fn sleep_until(at: Option<tokio::time::Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}
