//! The Windows side of the `desktop` backend (Screen share 5, *spikes §3*): WGC for screens
//! and windows (libwebrtc falls back to DXGI or GDI by itself), window owners' pids and
//! executable names, this process's windows left out, and the capture thread's message
//! queue.

use std::sync::Arc;

use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetWindowThreadProcessId, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
};
use windows::core::PWSTR;

use super::rtc::{RtcGrabber, find_source, new_capturer};
use super::{DesktopScreenCapturer, Grabber, parse_source_id, screen_id, window_id};
use crate::error::CaptureError;
use crate::screen::CaptureCapabilities;
use crate::source::{CaptureSource, SourceChoice, SourceKind, WindowHints};

impl DesktopScreenCapturer {
    /// The Windows capturer: an error (never a panic) where libwebrtc cannot capture here.
    pub fn new() -> Result<Self, CaptureError> {
        // Cheap: creates and drops one screen capturer.
        drop(new_capturer(SourceKind::Screen)?);
        Ok(Self::with_backend(
            CaptureCapabilities {
                in_app_picker: true,
                // Window sources carry their owner's pid, and WASAPI process loopback
                // (Screen share 15, build 20348 and later) captures that process tree.
                window_audio: crate::wasapi::unsupported_reason().is_none(),
            },
            Arc::new(list),
            Arc::new(open),
        ))
    }
}

/// Screens ("Screen 1", …) then other processes' windows with their titles and owners.
fn list() -> Result<Vec<CaptureSource>, CaptureError> {
    let screens = new_capturer(SourceKind::Screen)?;
    let mut sources: Vec<CaptureSource> = screens
        .get_source_list()
        .iter()
        .enumerate()
        .map(|(n, s)| CaptureSource {
            id: screen_id(s.id()),
            kind: SourceKind::Screen,
            title: format!("Screen {}", n + 1),
            app_name: None,
            pid: None,
            thumbnail: None,
            hints: Default::default(),
        })
        .collect();
    let own = std::process::id();
    if let Ok(windows) = new_capturer(SourceKind::Window) {
        for s in windows.get_source_list() {
            let title = s.title();
            let pid = window_pid(s.id());
            if title.trim().is_empty() || pid == Some(own) {
                continue;
            }
            sources.push(CaptureSource {
                id: window_id(s.id()),
                kind: SourceKind::Window,
                title,
                app_name: pid.and_then(process_name),
                pid,
                thumbnail: None,
                hints: window_hints(s.id()),
            });
        }
    }
    Ok(sources)
}

/// The process that owns the window `hwnd`, if it still exists.
fn window_pid(hwnd: u64) -> Option<u32> {
    let mut pid = 0u32;
    // SAFETY: `GetWindowThreadProcessId` accepts any value as a window handle and
    // returns 0 for one that is not a window; `pid` outlives the call.
    let thread = unsafe { GetWindowThreadProcessId(HWND(hwnd as usize as *mut _), Some(&mut pid)) };
    (thread != 0 && pid != 0).then_some(pid)
}

/// The window's size, whether it is minimized, the foreground window, or fullscreen: its
/// rectangle covers its monitor (borderless fullscreen games are such windows). Unknown
/// (`None` / `false`) for a window that is gone.
fn window_hints(hwnd: u64) -> WindowHints {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect, IsIconic};

    let hwnd = HWND(hwnd as usize as *mut _);
    let mut rect = RECT::default();
    // SAFETY: a window handle that may be gone (the calls then fail or answer false);
    // `rect` and `monitor` outlive the calls, `cbSize` says how large `monitor` is.
    unsafe {
        let size = GetWindowRect(hwnd, &raw mut rect).ok().and_then(|()| {
            let width = u32::try_from(rect.right - rect.left).ok()?;
            let height = u32::try_from(rect.bottom - rect.top).ok()?;
            (width > 0 && height > 0).then_some((width, height))
        });
        let minimized = IsIconic(hwnd).as_bool();
        let active = GetForegroundWindow() == hwnd;
        let mut monitor = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..MONITORINFO::default()
        };
        let fullscreen = size.is_some()
            && !minimized
            && GetMonitorInfoW(
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                &raw mut monitor,
            )
            .as_bool()
            && covers(&rect, &monitor.rcMonitor);
        WindowHints {
            size,
            fullscreen,
            minimized,
            active,
        }
    }
}

/// Whether a window's rectangle covers the whole monitor rectangle.
fn covers(
    window: &windows::Win32::Foundation::RECT,
    monitor: &windows::Win32::Foundation::RECT,
) -> bool {
    window.left <= monitor.left
        && window.top <= monitor.top
        && window.right >= monitor.right
        && window.bottom >= monitor.bottom
}

/// The executable's file name without `.exe` ("firefox"), where this process may ask.
fn process_name(pid: u32) -> Option<String> {
    // SAFETY: the handle is checked, used only for the query below and closed.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        result.ok()?;
        let path = String::from_utf16_lossy(&buffer[..len as usize]);
        let file = path.rsplit(['\\', '/']).next()?;
        let name = file
            .strip_suffix(".exe")
            .or_else(|| file.strip_suffix(".EXE"))
            .unwrap_or(file);
        (!name.is_empty()).then(|| name.to_string())
    }
}

/// Dispatches the messages waiting for this thread (some libwebrtc capturers own hidden
/// windows on their thread). Called between grabs by [`RtcGrabber`].
pub(super) fn pump_messages() {
    let mut msg = MSG::default();
    // SAFETY: plain Win32 message loop on the current thread with a local `MSG`.
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// The GDI device name (`\\.\DISPLAY1`) of the monitor a source shows, for the GPU that
/// drives it (#229): a window's nearest monitor; a screen's id read as libwebrtc's
/// `HMONITOR` (WGC) or, failing that, as its display device index (DXGI, GDI). `None` for
/// the system picker or a source that is gone.
pub(crate) fn display_of(choice: &SourceChoice) -> Option<String> {
    use windows::Win32::Graphics::Gdi::{
        DISPLAY_DEVICEW, EnumDisplayDevicesW, GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST,
        MONITORINFO, MONITORINFOEXW, MonitorFromWindow,
    };

    fn text(wide: &[u16]) -> String {
        let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
        String::from_utf16_lossy(&wide[..end])
    }
    fn monitor_name(monitor: HMONITOR) -> Option<String> {
        if monitor.is_invalid() {
            return None;
        }
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `info` is as large as `cbSize` says and starts with the `MONITORINFO` the
        // call fills; an invalid handle makes the call fail.
        let ok = unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) };
        ok.as_bool().then(|| text(&info.szDevice))
    }

    let SourceChoice::Source(id) = choice else {
        return None;
    };
    let (kind, raw) = parse_source_id(id)?;
    match kind {
        SourceKind::Window => {
            // SAFETY: a window handle that may be gone; the call then returns the nearest
            // (primary) monitor, which is as good a guess as any.
            let monitor = unsafe {
                MonitorFromWindow(HWND(raw as usize as *mut _), MONITOR_DEFAULTTONEAREST)
            };
            monitor_name(monitor)
        }
        SourceKind::Screen => monitor_name(HMONITOR(raw as usize as *mut _)).or_else(|| {
            let mut device = DISPLAY_DEVICEW {
                cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
                ..DISPLAY_DEVICEW::default()
            };
            let index = u32::try_from(raw).ok()?;
            // SAFETY: `device` is as large as `cb` says.
            let ok = unsafe { EnumDisplayDevicesW(None, index, &mut device, 0) };
            ok.as_bool().then(|| text(&device.DeviceName))
        }),
        SourceKind::SystemPicker => None,
    }
}

/// Opens a capture of a listed screen or window on the calling thread (a WGC capture belongs
/// to the thread that made it).
fn open(choice: &SourceChoice) -> Result<Box<dyn Grabber>, CaptureError> {
    let SourceChoice::Source(id) = choice else {
        return Err(CaptureError::Unsupported(
            "Windows has no system picker; choose a listed source".into(),
        ));
    };
    let not_found = || CaptureError::SourceNotFound(id.clone());
    let (kind, raw) = parse_source_id(id).ok_or_else(not_found)?;
    let capturer = new_capturer(kind)?;
    let source = find_source(&capturer, raw, id)?;
    if kind == SourceKind::Window && window_pid(raw) == Some(std::process::id()) {
        return Err(not_found());
    }
    Ok(Box::new(RtcGrabber::start(capturer, Some(source), false)))
}
