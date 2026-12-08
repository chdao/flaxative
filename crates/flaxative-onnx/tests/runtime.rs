//! `flaxative-onnx`: the loader (camera backgrounds plan Task 2).
//!
//! ONNX Runtime comes from `FLUXER_ORT_DYLIB` (`cargo xtask ci` sets it to the pinned library);
//! without it the tests that need the library print a skip line. A file that exists but is no
//! library is not tried here: `ort` keeps the first path it is given for the process, so it would
//! poison `initialising_twice_is_fine` (that case is `flaxative-speech`'s
//! `a_missing_runtime_library_is_an_error_not_a_panic`, in its own process).

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use flaxative_onnx::{DYLIB_ENV, INTRA_THREADS, RuntimeError, init_runtime, library_path};

/// Set by `the_environment_variable_wins` on the child it starts.
const CHILD_ENV: &str = "FLAXATIVE_ONNX_TEST_CHILD";

#[test]
fn a_missing_library_is_an_error_not_a_panic() {
    let missing = Path::new("/nonexistent/libonnxruntime.so.1");
    let result = init_runtime(Some(missing));
    assert!(matches!(result, Err(RuntimeError(_))), "{result:?}");
    assert_eq!(
        result.unwrap_err().to_string(),
        "ONNX Runtime unavailable: the library file is missing"
    );
}

#[test]
fn initialising_twice_is_fine() {
    let Some(library) = std::env::var_os(DYLIB_ENV).map(PathBuf::from) else {
        println!("skipped: {DYLIB_ENV} is not set");
        return;
    };
    assert_eq!(init_runtime(Some(&library)), Ok(()));
    assert_eq!(init_runtime(Some(&library)), Ok(()));
    // The house settings build on the loaded runtime.
    assert!(flaxative_onnx::session_builder().is_ok());
    assert_eq!(INTRA_THREADS, 2);
}

#[test]
fn the_environment_variable_wins() {
    // Without the variable: the packaged library beside the executable.
    if std::env::var_os(CHILD_ENV).is_some() {
        // The child: report what it sees.
        println!("library_path={}", library_path().display());
        return;
    }
    let mut packaged = child();
    packaged.env_remove(DYLIB_ENV);
    let packaged = reported(&run_child(packaged));
    let expected_name = if cfg!(windows) {
        "onnxruntime.dll"
    } else {
        "libonnxruntime.so.1"
    };
    assert!(packaged.ends_with(expected_name), "{packaged}");

    // With it: exactly the variable's path, wherever that is.
    let chosen = std::env::temp_dir().join("chosen-onnxruntime-library");
    let mut overridden = child();
    overridden.env(DYLIB_ENV, &chosen);
    assert_eq!(
        reported(&run_child(overridden)),
        chosen.display().to_string()
    );
}

/// This test binary, to run `the_environment_variable_wins` as the child.
fn child() -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "the_environment_variable_wins", "--nocapture"])
        .env(CHILD_ENV, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}

/// The child's stdout. A child that has not ended after [`CHILD_LIMIT`] is killed and the test
/// fails: waiting for it would hang the whole test run (CI run 661 hung for hours somewhere).
fn run_child(mut command: Command) -> Vec<u8> {
    let mut child = command.spawn().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stdout.read_to_end(&mut bytes);
        bytes
    });
    let until = Instant::now() + CHILD_LIMIT;
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the child did not end within {CHILD_LIMIT:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    // Ended: its stdout closes with it (it starts no process of its own).
    reader.join().unwrap()
}

const CHILD_LIMIT: Duration = Duration::from_secs(60);

fn reported(stdout: &[u8]) -> String {
    let text = String::from_utf8_lossy(stdout);
    text.lines()
        .find_map(|line| line.strip_prefix("library_path="))
        .unwrap_or_else(|| panic!("the child printed no path: {text}"))
        .to_owned()
}
