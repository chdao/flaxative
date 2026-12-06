//! Streaming privacy's detector thread (Settings plan Task 21, spec §11, §13.1): a look that
//! finds a capture program, through the real `ProcessList` over the games reader's fake,
//! leaves no process name, process id or executable in the log at any level. No process of
//! this machine is looked at.

use std::io::{self, Write};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use flaxative::streamer_rt::{StreamerRuntime, StreamerSink, StreamerSource};
use flaxative_core::CoreEvent;
use flaxative_core::settings::streamer::{StreamerCommand, StreamerEvent};
use flaxative_platform::games::fake::FakeGamesControl;
use flaxative_platform::games::{GameDetector, GameKey, SeenGame, Source};
use flaxative_platform::streamer::{CaptureAppDetector, ProcessList};

/// Everything logged, from every thread.
fn captured_logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || Capture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn no_process_name_in_any_log() {
    let logs = captured_logs();
    let control = FakeGamesControl::new();
    control.set_games(vec![SeenGame {
        key: GameKey::Exe("obs64.exe".to_owned()),
        name: "EXAMPLE-SEEN-NAME".to_owned(),
        source: Source::Added,
        pids: vec![424_242],
        started: None,
    }]);
    let factory = {
        let control = control.clone();
        move || {
            let games = Box::new(control.detector()) as Box<dyn GameDetector>;
            Ok(Box::new(ProcessList::new(games)) as Box<dyn CaptureAppDetector>)
        }
    };
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let sink: StreamerSink = Arc::new(move |event| {
        if let CoreEvent::Streamer(event) = event {
            let _ = tx
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .send(event);
        }
    });
    let mut runtime = StreamerRuntime::new(StreamerSource::Custom(Box::new(factory)), sink);
    runtime.execute(StreamerCommand::Watch(true));
    let event = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the first look answers");
    assert_eq!(event, StreamerEvent::Detected(true));
    runtime.execute(StreamerCommand::Watch(false));
    assert_eq!(control.scans(), 1);

    let text =
        String::from_utf8_lossy(&logs.lock().unwrap_or_else(PoisonError::into_inner)).into_owned();
    assert!(text.contains("streamer:"), "the runtime logged: {text}");
    for secret in ["obs", "424242", "EXAMPLE-SEEN-NAME"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}
