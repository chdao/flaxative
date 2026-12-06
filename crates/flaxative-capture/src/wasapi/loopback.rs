// SPDX-License-Identifier: AGPL-3.0-or-later
//
// Ported from the Fluxer fork's `fluxer_desktop/native/win-process-loopback/src/lib.rs`
// (AGPL-3.0-or-later): `activate_process_loopback_client*` (1129-1245),
// `initialize_capture_client*` (1391-1487), `capture_thread` / `pump_capture_loop` /
// `drain_packets` (1247-1331, 1941-2083) and `detected_kernel32_build` (2218-2248), without
// napi, the sample pool or the session mixer.

//! The WASAPI side of [`super::WasapiAudioCapturer`]: one worker thread per session that
//! activates a process-loopback `IAudioClient`, negotiates 48 kHz stereo float (16-bit PCM
//! as a fallback) and pumps packets through a [`FrameAssembler`] into the sink. On other
//! OSes there is no worker and no build.

#[cfg(not(windows))]
mod imp {
    use super::super::LoopbackTarget;
    use crate::audio::AudioSink;
    use crate::error::CaptureError;

    /// No worker exists off Windows.
    pub(crate) enum Worker {}

    impl Worker {
        pub(crate) fn start(
            _target: LoopbackTarget,
            _sink: AudioSink,
        ) -> Result<Worker, CaptureError> {
            Err(CaptureError::Unsupported(
                "stream audio through WASAPI process loopback exists only on Windows".into(),
            ))
        }

        pub(crate) fn stop(self) -> Option<AudioSink> {
            match self {}
        }
    }

    pub(crate) fn windows_build() -> Option<u32> {
        None
    }

    pub(crate) fn process_snapshot() -> Vec<(u32, u32)> {
        Vec::new()
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::mem::{ManuallyDrop, size_of, zeroed};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread::JoinHandle;

    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, AUDIOCLIENT_ACTIVATION_PARAMS,
        AUDIOCLIENT_ACTIVATION_PARAMS_0, AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS, ActivateAudioInterfaceAsync,
        IActivateAudioInterfaceAsyncOperation, IActivateAudioInterfaceCompletionHandler,
        IActivateAudioInterfaceCompletionHandler_Impl, IAudioCaptureClient, IAudioClient,
        PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
        PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, WAVE_FORMAT_PCM, WAVEFORMATEX,
        WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0,
    };
    use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
    use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    use windows::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VS_FIXEDFILEINFO, VerQueryValueW,
    };
    use windows::Win32::System::Com::StructuredStorage::{
        PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
    };
    use windows::Win32::System::Com::{
        BLOB, COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize, IAgileObject, IAgileObject_Impl,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};
    use windows::Win32::System::Variant::VT_BLOB;
    use windows::core::{HRESULT, IUnknown, Interface, PCWSTR, implement, w};

    use super::super::{FrameAssembler, LoopbackTarget};
    use crate::audio::{AudioSink, CHANNELS, SAMPLE_RATE};
    use crate::error::CaptureError;

    /// The virtual device process loopback is activated on.
    const PROCESS_LOOPBACK_DEVICE: PCWSTR = w!("VAD\\Process_Loopback");
    /// How long activation may take before `start` gives up (the fork probes with 1.5 s; a
    /// machine without a running audio service may never answer).
    const ACTIVATION_TIMEOUT_MS: u32 = 5_000;
    /// Activation attempts for the transient errors the fork retries.
    const ACTIVATION_ATTEMPTS: u32 = 3;
    /// The packet wait wakes at least this often to notice a stop.
    const PUMP_WAIT_MS: u32 = 100;

    /// A Win32 event handle, closed on drop. Events are thread-safe kernel objects.
    struct Event(HANDLE);

    // SAFETY: an event handle may be waited on, set and closed from any thread.
    unsafe impl Send for Event {}
    // SAFETY: as above; `SetEvent` and waits are thread-safe.
    unsafe impl Sync for Event {}

    impl Event {
        fn new(manual_reset: bool) -> Result<Self, String> {
            // SAFETY: plain Win32 call; the handle is owned by the returned `Event`.
            unsafe { CreateEventW(None, manual_reset, false, PCWSTR::null()) }
                .map(Event)
                .map_err(|e| hr_text("CreateEventW", e.code()))
        }

        fn set(&self) {
            // SAFETY: `self.0` is a live event handle.
            unsafe {
                let _ = SetEvent(self.0);
            }
        }
    }

    impl Drop for Event {
        fn drop(&mut self) {
            // SAFETY: `self.0` is a live handle we own; closed once.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    fn hr_text(stage: &str, hr: HRESULT) -> String {
        format!("{stage} failed: hr=0x{:08x}", hr.0 as u32)
    }

    /// The running capture thread of one session.
    pub(crate) struct Worker {
        stop_event: Arc<Event>,
        stop_flag: Arc<AtomicBool>,
        thread: Option<JoinHandle<AudioSink>>,
    }

    impl Worker {
        /// Spawns the thread and waits until the loopback stream runs or failed to start.
        pub(crate) fn start(
            target: LoopbackTarget,
            sink: AudioSink,
        ) -> Result<Worker, CaptureError> {
            let stop_event = Arc::new(Event::new(true).map_err(CaptureError::Backend)?);
            let stop_flag = Arc::new(AtomicBool::new(false));
            let (ready_tx, ready_rx) = mpsc::sync_channel(1);
            let thread = {
                let stop_event = stop_event.clone();
                let stop_flag = stop_flag.clone();
                std::thread::Builder::new()
                    .name("fluxer-wasapi-loopback".into())
                    .spawn(move || capture_thread(target, sink, &stop_event, &stop_flag, ready_tx))
                    .map_err(|e| CaptureError::Backend(e.to_string()))?
            };
            let ready = ready_rx
                .recv()
                .unwrap_or_else(|_| Err("the stream audio thread ended during start".into()));
            match ready {
                Ok(()) => Ok(Worker {
                    stop_event,
                    stop_flag,
                    thread: Some(thread),
                }),
                Err(text) => {
                    let _ = thread.join();
                    Err(CaptureError::Backend(text))
                }
            }
        }

        /// Stops the stream and joins the thread; the sink comes back unless it panicked.
        pub(crate) fn stop(mut self) -> Option<AudioSink> {
            self.stop_flag.store(true, Ordering::SeqCst);
            self.stop_event.set();
            self.thread.take().and_then(|t| t.join().ok())
        }
    }

    impl Drop for Worker {
        fn drop(&mut self) {
            self.stop_flag.store(true, Ordering::SeqCst);
            self.stop_event.set();
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// COM on the capture thread (multithreaded apartment), uninitialised on drop.
    struct ComApartment;

    impl ComApartment {
        fn initialize() -> Result<Self, String> {
            // SAFETY: paired with `CoUninitialize` in `drop`, on the same thread.
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
                .ok()
                .map_err(|e| hr_text("CoInitializeEx", e.code()))?;
            Ok(ComApartment)
        }
    }

    impl Drop for ComApartment {
        fn drop(&mut self) {
            // SAFETY: this thread initialised COM in `initialize`.
            unsafe { CoUninitialize() };
        }
    }

    #[derive(Clone, Copy, Debug)]
    enum SampleFormat {
        Float32,
        Pcm16,
    }

    /// The thread body: returns the sink so a rule change can reopen with it.
    fn capture_thread(
        target: LoopbackTarget,
        mut sink: AudioSink,
        stop_event: &Event,
        stop_flag: &AtomicBool,
        ready: mpsc::SyncSender<Result<(), String>>,
    ) -> AudioSink {
        let opened = ComApartment::initialize().and_then(|com| {
            let stream = open_stream(target, stop_event)?;
            Ok((com, stream))
        });
        let (com, stream) = match opened {
            Ok(opened) => opened,
            Err(text) => {
                let _ = ready.send(Err(text));
                return sink;
            }
        };
        let _ = ready.send(Ok(()));
        // A failure mid-session (device gone, audio service restarted) ends the stream; the
        // sink simply receives no more frames.
        let _ = pump(&stream, &mut sink, stop_event, stop_flag);
        // SAFETY: the client was started in `open_stream`.
        unsafe {
            let _ = stream.client.Stop();
        }
        // COM objects go before COM itself.
        drop(stream);
        drop(com);
        sink
    }

    struct Stream {
        client: IAudioClient,
        capture: IAudioCaptureClient,
        packet_event: Event,
        format: SampleFormat,
    }

    fn open_stream(target: LoopbackTarget, stop_event: &Event) -> Result<Stream, String> {
        let client = activate_with_retry(target, stop_event)?;
        let format = initialize_client(&client)?;
        let packet_event = Event::new(false)?;
        // SAFETY: the client is initialised with `AUDCLNT_STREAMFLAGS_EVENTCALLBACK`; the
        // event outlives it (both live in `Stream`, the client is stopped first).
        unsafe { client.SetEventHandle(packet_event.0) }
            .map_err(|e| hr_text("IAudioClient::SetEventHandle", e.code()))?;
        // SAFETY: initialised client.
        let capture: IAudioCaptureClient = unsafe { client.GetService() }
            .map_err(|e| hr_text("IAudioClient::GetService(IAudioCaptureClient)", e.code()))?;
        // SAFETY: initialised client.
        unsafe { client.Start() }.map_err(|e| hr_text("IAudioClient::Start", e.code()))?;
        Ok(Stream {
            client,
            capture,
            packet_event,
            format,
        })
    }

    /// Waits for packets until a stop; every packet goes through the assembler.
    fn pump(
        stream: &Stream,
        sink: &mut AudioSink,
        stop_event: &Event,
        stop_flag: &AtomicBool,
    ) -> Result<(), String> {
        let mut assembler = FrameAssembler::default();
        let handles = [stream.packet_event.0, stop_event.0];
        while !stop_flag.load(Ordering::SeqCst) {
            // SAFETY: both handles are live events.
            let wait = unsafe { WaitForMultipleObjects(&handles, false, PUMP_WAIT_MS) };
            if wait == WAIT_TIMEOUT {
                continue;
            }
            if wait != WAIT_OBJECT_0 {
                // The stop event, or a failed wait.
                break;
            }
            drain(stream, &mut assembler, sink)?;
        }
        Ok(())
    }

    fn drain(
        stream: &Stream,
        assembler: &mut FrameAssembler,
        sink: &mut AudioSink,
    ) -> Result<(), String> {
        let mut emit = |frame| sink(frame);
        loop {
            // SAFETY: started capture client.
            let next = unsafe { stream.capture.GetNextPacketSize() }
                .map_err(|e| hr_text("GetNextPacketSize", e.code()))?;
            if next == 0 {
                return Ok(());
            }
            let mut data: *mut u8 = std::ptr::null_mut();
            let mut frames: u32 = 0;
            let mut flags: u32 = 0;
            // SAFETY: out pointers to locals; the buffer stays valid until `ReleaseBuffer`.
            unsafe {
                stream
                    .capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
            }
            .map_err(|e| hr_text("GetBuffer", e.code()))?;
            let len = frames as usize * usize::from(CHANNELS);
            if len > 0 {
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null();
                if silent {
                    assembler.push_silence(len, &mut emit);
                } else {
                    match stream.format {
                        SampleFormat::Float32 => {
                            // SAFETY: WASAPI hands `frames` frames of the negotiated format
                            // (2 × f32 each), aligned, valid until `ReleaseBuffer`.
                            let samples =
                                unsafe { std::slice::from_raw_parts(data.cast::<f32>(), len) };
                            assembler.push_f32(samples, &mut emit);
                        }
                        SampleFormat::Pcm16 => {
                            // SAFETY: as above, 2 × i16 per frame.
                            let samples =
                                unsafe { std::slice::from_raw_parts(data.cast::<i16>(), len) };
                            assembler.push_pcm16(samples, &mut emit);
                        }
                    }
                }
            }
            // SAFETY: releases the buffer `GetBuffer` returned, with its frame count.
            unsafe { stream.capture.ReleaseBuffer(frames) }
                .map_err(|e| hr_text("ReleaseBuffer", e.code()))?;
        }
    }

    /// Float first, 16-bit PCM if the engine refuses float (the fork's order).
    fn initialize_client(client: &IAudioClient) -> Result<SampleFormat, String> {
        match initialize_with(client, SampleFormat::Float32) {
            Ok(()) => Ok(SampleFormat::Float32),
            Err(float) => match initialize_with(client, SampleFormat::Pcm16) {
                Ok(()) => Ok(SampleFormat::Pcm16),
                Err(pcm) => Err(format!(
                    "IAudioClient::Initialize refused float ({float}) and 16-bit PCM ({pcm})"
                )),
            },
        }
    }

    fn initialize_with(client: &IAudioClient, format: SampleFormat) -> Result<(), String> {
        let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
            | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        let bits: u16 = match format {
            SampleFormat::Float32 => 32,
            SampleFormat::Pcm16 => 16,
        };
        let block_align = CHANNELS * bits / 8;
        let base = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: CHANNELS,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * u32::from(block_align),
            nBlockAlign: block_align,
            wBitsPerSample: bits,
            cbSize: 0,
        };
        let result = match format {
            SampleFormat::Float32 => {
                let extensible = WAVEFORMATEXTENSIBLE {
                    Format: WAVEFORMATEX {
                        wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
                        cbSize: (size_of::<WAVEFORMATEXTENSIBLE>() - size_of::<WAVEFORMATEX>())
                            as u16,
                        ..base
                    },
                    Samples: WAVEFORMATEXTENSIBLE_0 {
                        wValidBitsPerSample: bits,
                    },
                    // Front left | front right.
                    dwChannelMask: 0x3,
                    SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
                };
                // SAFETY: a WAVEFORMATEXTENSIBLE starts with its WAVEFORMATEX, and `cbSize`
                // says how much follows; it lives across the call.
                unsafe {
                    client.Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        flags,
                        0,
                        0,
                        (&raw const extensible).cast::<WAVEFORMATEX>(),
                        None,
                    )
                }
            }
            // SAFETY: a plain WAVEFORMATEX living across the call.
            SampleFormat::Pcm16 => unsafe {
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 0, 0, &base, None)
            },
        };
        result.map_err(|e| format!("hr=0x{:08x}", e.code().0 as u32))
    }

    fn activate_with_retry(
        target: LoopbackTarget,
        stop_event: &Event,
    ) -> Result<IAudioClient, String> {
        let mut attempt = 0;
        loop {
            match activate(target, stop_event) {
                Ok(client) => return Ok(client),
                Err(Activation::Retryable(_)) if attempt + 1 < ACTIVATION_ATTEMPTS => {
                    let backoff = 50 + attempt * 100;
                    // SAFETY: live event handle.
                    let wait = unsafe { WaitForMultipleObjects(&[stop_event.0], false, backoff) };
                    if wait == WAIT_OBJECT_0 {
                        return Err("stream audio was stopped during activation".into());
                    }
                    attempt += 1;
                }
                Err(Activation::Retryable(text) | Activation::Failed(text)) => return Err(text),
            }
        }
    }

    enum Activation {
        /// The transient `GetActivateResult` errors the fork retries.
        Retryable(String),
        Failed(String),
    }

    struct Completion {
        done: Event,
        result: Mutex<Option<Result<IAudioClient, HRESULT>>>,
    }

    // SAFETY: the completion runs on a COM worker thread of the multithreaded apartment and
    // hands the client to the capture thread, also in the MTA: an `IAudioClient` may be used
    // from any MTA thread, and the mutex orders the hand-over (the fork does the same).
    unsafe impl Send for Completion {}
    // SAFETY: as above.
    unsafe impl Sync for Completion {}

    #[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
    struct CompletionHandler {
        shared: Arc<Completion>,
    }

    impl IAgileObject_Impl for CompletionHandler_Impl {}

    impl IActivateAudioInterfaceCompletionHandler_Impl for CompletionHandler_Impl {
        fn ActivateCompleted(
            &self,
            operation: windows::core::Ref<IActivateAudioInterfaceAsyncOperation>,
        ) -> windows::core::Result<()> {
            let outcome = match operation.as_ref() {
                None => Err(HRESULT(0x8000_4005_u32 as i32)),
                Some(op) => {
                    let mut activate_hr = HRESULT(0);
                    let mut unknown: Option<IUnknown> = None;
                    // SAFETY: out pointers to locals.
                    match unsafe { op.GetActivateResult(&mut activate_hr, &mut unknown) } {
                        Err(e) => Err(e.code()),
                        Ok(()) if activate_hr.is_err() => Err(activate_hr),
                        Ok(()) => match unknown {
                            Some(unknown) => unknown.cast::<IAudioClient>().map_err(|e| e.code()),
                            None => Err(HRESULT(0x8000_4005_u32 as i32)),
                        },
                    }
                }
            };
            *self.shared.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome);
            self.shared.done.set();
            Ok(())
        }
    }

    fn activate(target: LoopbackTarget, stop_event: &Event) -> Result<IAudioClient, Activation> {
        let failed = |text: String| Activation::Failed(text);
        let shared = Arc::new(Completion {
            done: Event::new(true).map_err(failed)?,
            result: Mutex::new(None),
        });
        let handler: IActivateAudioInterfaceCompletionHandler = CompletionHandler {
            shared: shared.clone(),
        }
        .into();
        let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: target.pid,
                    ProcessLoopbackMode: if target.include_tree {
                        PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
                    } else {
                        PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
                    },
                },
            },
        };
        // A VT_BLOB pointing at `params`, which outlives the call. ManuallyDrop: the blob does
        // not own its data, so `PropVariantClear` must never run on it.
        let prop = ManuallyDrop::new(PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_BLOB,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: PROPVARIANT_0_0_0 {
                        blob: BLOB {
                            cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                            pBlobData: (&raw mut params).cast::<u8>(),
                        },
                    },
                }),
            },
        });
        // SAFETY: the device path is a static wide string; `prop` and `handler` live across
        // the call, and the operation is kept until the completion has been waited for.
        let operation = unsafe {
            ActivateAudioInterfaceAsync(
                PROCESS_LOOPBACK_DEVICE,
                &IAudioClient::IID,
                Some(&raw const *prop),
                &handler,
            )
        }
        .map_err(|e| Activation::Failed(hr_text("ActivateAudioInterfaceAsync", e.code())))?;
        let handles = [shared.done.0, stop_event.0];
        // SAFETY: both handles are live events.
        let wait = unsafe { WaitForMultipleObjects(&handles, false, ACTIVATION_TIMEOUT_MS) };
        drop(operation);
        if wait == WAIT_TIMEOUT {
            return Err(Activation::Failed(format!(
                "process loopback activation did not complete within {ACTIVATION_TIMEOUT_MS} ms \
                 (is the Windows Audio service running?)"
            )));
        }
        if wait != WAIT_OBJECT_0 {
            return Err(Activation::Failed(
                "stream audio was stopped during activation".into(),
            ));
        }
        let outcome = shared
            .result
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .ok_or_else(|| Activation::Failed("activation completed without a result".into()))?;
        outcome.map_err(|hr| {
            let text = hr_text("process loopback activation (GetActivateResult)", hr);
            // REGDB_E_CLASSNOTREG, ERROR_FILE_NOT_FOUND, ERROR_NOT_FOUND: transient while the
            // audio graph (re)starts, per the fork.
            match hr.0 as u32 {
                0x8004_0155 | 0x8007_0002 | 0x8007_0490 => Activation::Retryable(text),
                _ => Activation::Failed(text),
            }
        })
    }

    /// The build number of `kernel32.dll`'s file version (the fork's way; unlike
    /// `GetVersionEx` it is not subject to manifest compatibility shims).
    pub(crate) fn windows_build() -> Option<u32> {
        let path = w!("C:\\Windows\\System32\\kernel32.dll");
        // SAFETY: static wide path.
        let size = unsafe { GetFileVersionInfoSizeW(path, None) };
        if size == 0 {
            return None;
        }
        let mut buffer = vec![0u8; size as usize];
        // SAFETY: `buffer` holds `size` bytes.
        unsafe { GetFileVersionInfoW(path, None, size, buffer.as_mut_ptr().cast::<c_void>()) }
            .ok()?;
        let mut info: *mut c_void = std::ptr::null_mut();
        let mut len: u32 = 0;
        // SAFETY: `buffer` is a version resource; `info` points into it on success.
        let found = unsafe {
            VerQueryValueW(
                buffer.as_ptr().cast::<c_void>(),
                w!("\\"),
                &mut info,
                &mut len,
            )
        };
        if !found.as_bool() || info.is_null() || (len as usize) < size_of::<VS_FIXEDFILEINFO>() {
            return None;
        }
        // SAFETY: checked non-null and large enough; `buffer` is still alive.
        let fixed = unsafe { &*info.cast::<VS_FIXEDFILEINFO>() };
        Some((fixed.dwFileVersionLS >> 16) & 0xffff)
    }

    /// `(pid, parent pid)` of every process, or nothing if the snapshot fails.
    pub(crate) fn process_snapshot() -> Vec<(u32, u32)> {
        let mut processes = Vec::new();
        // SAFETY: plain Win32 call; the handle is closed below.
        let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
            return processes;
        };
        // SAFETY: zeroed is a valid PROCESSENTRY32W once `dwSize` is set.
        let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        // SAFETY: live snapshot handle, `entry` sized correctly.
        let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
        while more {
            processes.push((entry.th32ProcessID, entry.th32ParentProcessID));
            // SAFETY: as above.
            more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
        }
        // SAFETY: the snapshot handle is ours.
        unsafe {
            let _ = CloseHandle(snapshot);
        }
        processes
    }
}

pub(crate) use imp::{Worker, process_snapshot, windows_build};
