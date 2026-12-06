//! What the encoder threads are doing, so that a crash says where (#888).
//!
//! Every MediaFoundation call of an encoder thread is preceded by [`step`]: the step is kept
//! per thread and for the process (the latest of any thread), with the frame it concerns.
//! [`install_crash_reporter`] (Windows) prints them to stderr when the process dies of an
//! exception or exits while a step is in progress; with [`set_trace`] each step is also
//! printed to stdout as it happens (the Windows CI test does, so that its log shows the last
//! step reached even if the process dies). No frame data is ever printed.

use std::cell::Cell;
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};

/// An encoder thread's step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Step {
    /// No encoder call in progress.
    Idle = 0,
    Startup,
    Enumerate,
    Activate,
    D3d,
    Settings,
    OutputType,
    InputType,
    BeginStreaming,
    Input,
    Output,
    Event,
    Rates,
    Keyframe,
    Collect,
    Close,
    Shutdown,
}

impl Step {
    const ALL: [Step; 17] = [
        Step::Idle,
        Step::Startup,
        Step::Enumerate,
        Step::Activate,
        Step::D3d,
        Step::Settings,
        Step::OutputType,
        Step::InputType,
        Step::BeginStreaming,
        Step::Input,
        Step::Output,
        Step::Event,
        Step::Rates,
        Step::Keyframe,
        Step::Collect,
        Step::Close,
        Step::Shutdown,
    ];

    fn from_u8(value: u8) -> Step {
        Self::ALL
            .get(usize::from(value))
            .copied()
            .unwrap_or(Step::Idle)
    }

    /// The label printed.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Step::Idle => "idle",
            Step::Startup => "startup (COM, MFStartup)",
            Step::Enumerate => "enumerate",
            Step::Activate => "activate",
            Step::D3d => "D3D11 device",
            Step::Settings => "codec settings",
            Step::OutputType => "set output type",
            Step::InputType => "set input type",
            Step::BeginStreaming => "begin streaming",
            Step::Input => "input",
            Step::Output => "output",
            Step::Event => "event",
            Step::Rates => "set rates",
            Step::Keyframe => "keyframe",
            Step::Collect => "collect",
            Step::Close => "close",
            Step::Shutdown => "shutdown (MFShutdown, CoUninitialize)",
        }
    }
}

/// The latest step of any thread, and its frame.
struct Latest {
    step: AtomicU8,
    frame: AtomicU64,
}

impl Latest {
    const fn new() -> Self {
        Self {
            step: AtomicU8::new(Step::Idle as u8),
            frame: AtomicU64::new(0),
        }
    }

    fn set(&self, step: Step, frame: u64) {
        self.step.store(step as u8, Ordering::SeqCst);
        self.frame.store(frame, Ordering::SeqCst);
    }

    fn get(&self) -> (Step, u64) {
        (
            Step::from_u8(self.step.load(Ordering::SeqCst)),
            self.frame.load(Ordering::SeqCst),
        )
    }
}

/// The process's: every encoder thread of the process writes it.
static LATEST: Latest = Latest::new();
static TRACE: AtomicBool = AtomicBool::new(false);

thread_local! {
    static THREAD_STEP: Cell<(u8, u64)> = const { Cell::new((0, 0)) };
}

/// This thread is about to do `step` (on frame `frame`, 0 when none).
pub fn step(step: Step, frame: u64) {
    record(&LATEST, step, frame);
}

/// [`step`] with the latest of any thread kept in `latest` (the tests' own, as the
/// process's is written by every encoder thread of the test binary).
fn record(latest: &Latest, step: Step, frame: u64) {
    latest.set(step, frame);
    THREAD_STEP.with(|cell| cell.set((step as u8, frame)));
    if TRACE.load(Ordering::Relaxed) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "flaxative-mf step: {} (frame {frame})", step.label());
        let _ = out.flush();
    }
}

/// Prints every step to stdout as it happens (tests, diagnostics).
pub fn set_trace(on: bool) {
    TRACE.store(on, Ordering::SeqCst);
}

/// The latest step of any encoder thread, and its frame.
#[must_use]
pub fn last() -> (Step, u64) {
    LATEST.get()
}

/// This thread's latest step, and its frame.
#[must_use]
pub fn this_thread() -> (Step, u64) {
    let (step, frame) = THREAD_STEP.with(Cell::get);
    (Step::from_u8(step), frame)
}

/// A fixed buffer to format into without allocating (the heap may be what broke).
#[cfg_attr(not(windows), allow(dead_code))]
struct Line {
    bytes: [u8; 512],
    len: usize,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Line {
    fn new() -> Self {
        Self {
            bytes: [0; 512],
            len: 0,
        }
    }

    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl std::fmt::Write for Line {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        let room = self.bytes.len() - self.len;
        let take = text.len().min(room);
        self.bytes[self.len..self.len + take].copy_from_slice(&text.as_bytes()[..take]);
        self.len += take;
        Ok(())
    }
}

/// The report line of a crash: `code` at `address` and the steps in progress.
#[cfg_attr(not(windows), allow(dead_code))]
fn crash_line(what: &str, code: u32, address: usize) -> Line {
    crash_line_of(&LATEST, what, code, address)
}

/// [`crash_line`] with the latest of any thread read from `latest`.
#[cfg_attr(not(windows), allow(dead_code))]
fn crash_line_of(latest: &Latest, what: &str, code: u32, address: usize) -> Line {
    use std::fmt::Write as _;
    let mut line = Line::new();
    let (thread_step, thread_frame) = this_thread();
    let (last_step, last_frame) = latest.get();
    let _ = write!(line, "flaxative-mf: {what}");
    if code != 0 || address != 0 {
        let _ = write!(line, " 0x{code:08x} at 0x{address:x}");
    }
    let _ = writeln!(
        line,
        "; this thread: {} (frame {thread_frame}); last encoder step: {} (frame {last_frame})",
        thread_step.label(),
        last_step.label()
    );
    line
}

#[cfg(windows)]
mod windows_reporter {
    use std::ffi::c_void;
    use std::sync::Once;

    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::WriteFile;
    use windows::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE};
    use windows::Win32::System::Diagnostics::Debug::{
        AddVectoredExceptionHandler, EXCEPTION_POINTERS, SetUnhandledExceptionFilter,
    };

    use super::{Step, crash_line, last};

    /// Exceptions that end a process when nobody handles them, worth a line even before
    /// knowing whether someone will (a fail-fast reaches no handler at all).
    const FATAL: [u32; 7] = [
        0xC000_0005, // access violation
        0xC000_001D, // illegal instruction
        0xC000_0094, // integer divide by zero
        0xC000_00FD, // stack overflow
        0xC000_0374, // heap corruption
        0xC000_0409, // stack buffer overrun / fail fast
        0xC000_0602, // fail fast
    ];

    fn write_stderr(bytes: &[u8]) {
        // SAFETY: a handle of this process and a buffer that lives across the call.
        unsafe {
            if let Ok(handle) = GetStdHandle(STD_ERROR_HANDLE)
                && handle != HANDLE::default()
            {
                let _ = WriteFile(handle, Some(bytes), None, None);
            }
        }
    }

    fn report(what: &str, pointers: *const EXCEPTION_POINTERS) {
        // SAFETY: the system hands the handler valid pointers for the exception.
        let (code, address) = unsafe {
            let Some(pointers) = pointers.as_ref() else {
                return;
            };
            let Some(record) = pointers.ExceptionRecord.as_ref() else {
                return;
            };
            (
                record.ExceptionCode.0 as u32,
                record.ExceptionAddress as usize,
            )
        };
        if what == "first-chance exception" && !FATAL.contains(&code) {
            return;
        }
        write_stderr(crash_line(what, code, address).as_bytes());
    }

    unsafe extern "system" fn vectored(pointers: *mut EXCEPTION_POINTERS) -> i32 {
        report("first-chance exception", pointers);
        0 // EXCEPTION_CONTINUE_SEARCH
    }

    unsafe extern "system" fn unhandled(pointers: *const EXCEPTION_POINTERS) -> i32 {
        report("unhandled exception", pointers);
        0 // EXCEPTION_CONTINUE_SEARCH: the system ends the process as it would have
    }

    /// Called by the loader for every thread and process event; at process exit
    /// (`DLL_PROCESS_DETACH`) with an encoder step in progress, says so: an `ExitProcess`
    /// from inside a driver or encoder shows here.
    unsafe extern "system" fn on_tls_event(
        _module: *mut c_void,
        reason: u32,
        _reserved: *mut c_void,
    ) {
        const DLL_PROCESS_DETACH: u32 = 0;
        if reason != DLL_PROCESS_DETACH {
            return;
        }
        let (step, _) = last();
        if step != Step::Idle {
            write_stderr(crash_line("the process exits during an encoder step", 0, 0).as_bytes());
        }
    }

    /// Registered as a TLS callback of the executable (the CRT's `.CRT$XL*` array, as the
    /// standard library registers its own).
    #[used]
    #[unsafe(link_section = ".CRT$XLY")]
    static ON_TLS_EVENT: unsafe extern "system" fn(*mut c_void, u32, *mut c_void) = on_tls_event;

    pub(super) fn install() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            // Keep the TLS callback in the link.
            // SAFETY: a read of a static of this module.
            let _ = unsafe { std::ptr::read_volatile(&raw const ON_TLS_EVENT) };
            // SAFETY: handlers that only read the exception and write to stderr.
            unsafe {
                let _ = AddVectoredExceptionHandler(0, Some(vectored));
                let _ = SetUnhandledExceptionFilter(Some(unhandled));
            }
        });
    }
}

/// Windows: prints the exception code, its address and the encoder steps in progress to
/// stderr when the process meets a fatal exception or exits during an encoder step. Does
/// nothing elsewhere. Once per process; cheap.
pub fn install_crash_reporter() {
    #[cfg(windows)]
    windows_reporter::install();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each thread keeps its own step; the latest of any thread is kept apart. The process's
    /// latest ([`LATEST`]) is written by every encoder thread of the test binary (the encoder
    /// tests run in parallel with this one on Windows), so the test records into a [`Latest`]
    /// of its own through [`record`], the body of [`step`]: #1169, "the latest of any thread"
    /// read `(Idle, 0)`, another test's closing step.
    #[test]
    fn steps_are_kept_per_thread_and_for_the_process() {
        let latest = Latest::new();
        assert_eq!(latest.get(), (Step::Idle, 0));
        record(&latest, Step::Input, 7);
        assert_eq!(this_thread(), (Step::Input, 7));
        assert_eq!(latest.get(), (Step::Input, 7));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                record(&latest, Step::Output, 9);
                assert_eq!(this_thread(), (Step::Output, 9));
            });
        });
        assert_eq!(this_thread(), (Step::Input, 7), "this thread's own");
        assert_eq!(latest.get(), (Step::Output, 9), "the latest of any thread");
        for (index, step) in Step::ALL.iter().enumerate() {
            assert_eq!(*step as usize, index);
            assert_eq!(Step::from_u8(index as u8), *step);
        }
        record(&latest, Step::Idle, 0);
    }

    #[test]
    fn the_crash_line_names_code_address_and_steps_without_allocating() {
        let latest = Latest::new();
        record(&latest, Step::Keyframe, 12);
        std::thread::scope(|scope| {
            scope.spawn(|| record(&latest, Step::Rates, 30));
        });
        let line = crash_line_of(&latest, "unhandled exception", 0xC000_0005, 0x7ff6_1234);
        let text = String::from_utf8(line.as_bytes().to_vec()).unwrap();
        assert_eq!(
            text,
            "flaxative-mf: unhandled exception 0xc0000005 at 0x7ff61234; this thread: keyframe \
             (frame 12); last encoder step: set rates (frame 30)\n"
        );
        // A long line is cut, not overflowed.
        let mut long = Line::new();
        let _ = std::fmt::Write::write_str(&mut long, &"x".repeat(2000));
        assert_eq!(long.as_bytes().len(), 512);
        record(&latest, Step::Idle, 0);
    }
}
