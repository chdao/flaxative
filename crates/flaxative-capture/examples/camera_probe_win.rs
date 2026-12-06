//! The Windows camera probe of Camera 2 (*spikes §2*): what Media Foundation says about
//! the cameras of this machine, for Charles to run and paste into the issue. Agents never
//! run it (the camera plan's Global Constraints).
//!
//! ```text
//! cargo run -p flaxative-capture --example camera_probe_win -- list
//! cargo run -p flaxative-capture --example camera_probe_win -- modes <n>
//! cargo run -p flaxative-capture --example camera_probe_win -- capture <n> [seconds]
//! ```
//!
//! - `list` enumerates the video capture sources (`MFEnumDeviceSources`) and prints each
//!   one's friendly name and a short hash of its symbolic link. It activates nothing: no
//!   camera light comes on.
//! - `modes <n>` activates camera `n`, prints every native media type of its first video
//!   stream (subtype, size, frame rate) and shuts the source down.
//! - `capture <n> [seconds]` (5 s by default) activates camera `n`, asks the source reader
//!   for NV12 with advanced video processing on, reads samples for that long and prints the
//!   size, the time to the first frame, the measured rate and the mean brightness of the
//!   luma plane. Nothing is written anywhere: no frame, no file.
//!
//! Every failure prints the step that failed, the `HRESULT`, its SDK name when
//! `camera::mf_errors` knows it, and the `CameraError` the back end would report. Those
//! lines are what the spike needs from a real machine (which code "in use" and the privacy
//! switch really give, and at which step).
//!
//! With `FLUXER_CAMERA_FORBID=1` in the environment the probe refuses to run (spec §5.2).

use std::process::ExitCode;

fn main() -> ExitCode {
    if std::env::var_os("FLUXER_CAMERA_FORBID").is_some_and(|v| v == "1") {
        eprintln!("camera_probe_win: refused, FLUXER_CAMERA_FORBID=1 forbids real cameras");
        return ExitCode::from(2);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    run(&args)
}

#[cfg(not(windows))]
fn run(_args: &[String]) -> ExitCode {
    eprintln!("camera_probe_win: Windows only (the Linux probe is camera_probe)");
    ExitCode::from(2)
}

#[cfg(windows)]
fn run(args: &[String]) -> ExitCode {
    win::run(args)
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::process::ExitCode;
    use std::time::{Duration, Instant};

    use flaxative_capture::camera::mf_errors;
    use windows::Win32::Foundation::E_POINTER;
    use windows::Win32::Media::MediaFoundation::{
        IMFActivate, IMFAttributes, IMFMediaSource, IMFMediaType, IMFSample, IMFSourceReader,
        MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
        MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MF_E_NO_MORE_TYPES,
        MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
        MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
        MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR, MF_VERSION, MFCreateAttributes,
        MFCreateMediaType, MFCreateSourceReaderFromMediaSource, MFEnumDeviceSources,
        MFMediaType_Video, MFSTARTUP_NOSOCKET, MFShutdown, MFStartup, MFVideoFormat_I420,
        MFVideoFormat_MJPG, MFVideoFormat_NV12, MFVideoFormat_RGB24, MFVideoFormat_RGB32,
        MFVideoFormat_YUY2,
    };
    use windows::Win32::System::Com::{
        COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows::core::{GUID, PWSTR};

    /// The first video stream of a source reader, as the `u32` its methods take.
    const VIDEO_STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

    pub fn run(args: &[String]) -> ExitCode {
        let command = args.first().map(String::as_str);
        let index = args.get(1).and_then(|n| n.parse::<usize>().ok());
        let seconds = args.get(2).and_then(|s| s.parse::<u64>().ok()).unwrap_or(5);
        let _com = match Com::init() {
            Ok(com) => com,
            Err(e) => return failed("CoInitializeEx / MFStartup", &e),
        };
        let result = match (command, index) {
            (Some("list"), _) => list(),
            (Some("modes"), Some(n)) => modes(n),
            (Some("capture"), Some(n)) => capture(n, seconds),
            _ => {
                eprintln!("usage: camera_probe_win list | modes <n> | capture <n> [seconds]");
                return ExitCode::from(2);
            }
        };
        match result {
            Ok(()) => ExitCode::SUCCESS,
            Err((step, e)) => failed(step, &e),
        }
    }

    type Step<T> = Result<T, (&'static str, windows::core::Error)>;

    fn at<T>(step: &'static str, r: windows::core::Result<T>) -> Step<T> {
        r.map_err(|e| (step, e))
    }

    fn failed(step: &str, e: &windows::core::Error) -> ExitCode {
        let hr = e.code().0;
        println!(
            "FAILED at {step}: 0x{:08X} {} -> {:?} ({})",
            hr as u32,
            mf_errors::name(hr).unwrap_or("(not in the table)"),
            mf_errors::to_camera_error(hr),
            e.message(),
        );
        ExitCode::FAILURE
    }

    /// COM (multithreaded) and Media Foundation for this thread, undone in `drop`.
    struct Com {
        mf: bool,
    }

    impl Com {
        fn init() -> windows::core::Result<Self> {
            // SAFETY: paired with `CoUninitialize` in `drop`, on this thread.
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
            let mut com = Self { mf: false };
            // SAFETY: paired with `MFShutdown` in `drop`; COM is initialised above. On an
            // error `com` is dropped, which uninitialises COM.
            unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) }?;
            com.mf = true;
            Ok(com)
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            if self.mf {
                // SAFETY: `MFStartup` succeeded on this thread.
                let _ = unsafe { MFShutdown() };
            }
            // SAFETY: `CoInitializeEx` succeeded on this thread.
            unsafe { CoUninitialize() };
        }
    }

    /// The array `MFEnumDeviceSources` allocates: every activation object released, then
    /// the array freed, in `drop`.
    struct Devices {
        ptr: *mut Option<IMFActivate>,
        count: u32,
    }

    impl Devices {
        fn enumerate() -> windows::core::Result<Self> {
            let mut attributes: Option<IMFAttributes> = None;
            // SAFETY: out pointer to a local.
            unsafe { MFCreateAttributes(&mut attributes, 1) }?;
            let attributes = attributes.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
            // SAFETY: both arguments are constants of the SDK.
            unsafe {
                attributes.SetGUID(
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
                )
            }?;
            let mut devices = Self {
                ptr: std::ptr::null_mut(),
                count: 0,
            };
            // SAFETY: out pointers to `devices`' fields; on success the array is ours to
            // release and free, which `drop` does.
            unsafe { MFEnumDeviceSources(&attributes, &mut devices.ptr, &mut devices.count) }?;
            Ok(devices)
        }

        fn as_slice(&self) -> &[Option<IMFActivate>] {
            if self.ptr.is_null() {
                return &[];
            }
            // SAFETY: `MFEnumDeviceSources` returned an array of `count` initialised
            // elements at `ptr`, alive until `drop`.
            unsafe { std::slice::from_raw_parts(self.ptr, self.count as usize) }
        }

        fn get(&self, n: usize) -> Step<IMFActivate> {
            self.as_slice()
                .get(n)
                .cloned()
                .flatten()
                .ok_or(("choosing the camera (no such index)", E_POINTER.into()))
        }
    }

    impl Drop for Devices {
        fn drop(&mut self) {
            if self.ptr.is_null() {
                return;
            }
            // SAFETY: the array holds `count` initialised elements; each is dropped
            // (released) once, then the array itself is freed with the allocator that made
            // it, and never touched again.
            unsafe {
                std::ptr::drop_in_place(std::ptr::slice_from_raw_parts_mut(
                    self.ptr,
                    self.count as usize,
                ));
                CoTaskMemFree(Some(self.ptr as *const c_void));
            }
        }
    }

    /// An activated camera: shut down (which releases the device and turns its light off)
    /// in `drop`, after the reader that reads it.
    struct Camera {
        reader: Option<IMFSourceReader>,
        source: IMFMediaSource,
        activate: IMFActivate,
    }

    impl Camera {
        fn open(activate: IMFActivate, advanced: bool) -> Step<Self> {
            // SAFETY: a live activation object from `MFEnumDeviceSources`.
            let source: IMFMediaSource = at("IMFActivate::ActivateObject", unsafe {
                activate.ActivateObject()
            })?;
            let mut camera = Self {
                reader: None,
                source,
                activate,
            };
            let mut attributes: Option<IMFAttributes> = None;
            if advanced {
                // SAFETY: out pointer to a local.
                at("MFCreateAttributes", unsafe {
                    MFCreateAttributes(&mut attributes, 1)
                })?;
                if let Some(attributes) = &attributes {
                    // SAFETY: an SDK constant and a plain value.
                    at("SetUINT32(ENABLE_ADVANCED_VIDEO_PROCESSING)", unsafe {
                        attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)
                    })?;
                }
            }
            // SAFETY: a live source; the attributes are optional.
            let reader = at("MFCreateSourceReaderFromMediaSource", unsafe {
                MFCreateSourceReaderFromMediaSource(&camera.source, attributes.as_ref())
            })?;
            camera.reader = Some(reader);
            Ok(camera)
        }

        fn reader(&self) -> &IMFSourceReader {
            // `open` only returns a camera with a reader.
            self.reader.as_ref().expect("reader set by open")
        }
    }

    impl Drop for Camera {
        fn drop(&mut self) {
            self.reader = None;
            // SAFETY: live objects; shutting down twice is harmless (the second call
            // returns `MF_E_SHUTDOWN`, ignored).
            unsafe {
                let _ = self.source.Shutdown();
                let _ = self.activate.ShutdownObject();
            }
        }
    }

    fn string(attributes: &IMFAttributes, key: &GUID) -> windows::core::Result<String> {
        let mut value = PWSTR::null();
        let mut len = 0u32;
        // SAFETY: out pointers to locals; the string is freed below with `CoTaskMemFree`.
        unsafe { attributes.GetAllocatedString(key, &mut value, &mut len) }?;
        // SAFETY: `value` is a NUL-terminated string from the call above.
        let text = unsafe { value.to_string() }.unwrap_or_default();
        // SAFETY: allocated by `GetAllocatedString` with the COM allocator; freed once.
        unsafe { CoTaskMemFree(Some(value.0 as *const c_void)) };
        Ok(text)
    }

    fn short_hash(text: &str) -> String {
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        format!("{:08x}", hasher.finish() as u32)
    }

    fn list() -> Step<()> {
        let devices = at("MFEnumDeviceSources", Devices::enumerate())?;
        println!(
            "{} video capture source(s); nothing activated",
            devices.count
        );
        for (n, activate) in devices.as_slice().iter().enumerate() {
            let Some(activate) = activate else {
                println!("[{n}] (null activation object)");
                continue;
            };
            let name = string(activate, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME)
                .unwrap_or_else(|e| format!("(no name: 0x{:08X})", e.code().0 as u32));
            let link = string(
                activate,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
            )
            .map(|link| short_hash(&link))
            .unwrap_or_else(|e| format!("(no link: 0x{:08X})", e.code().0 as u32));
            println!("[{n}] {name:?} id#{link}");
        }
        Ok(())
    }

    fn subtype_name(subtype: &GUID) -> String {
        let known = [
            (MFVideoFormat_NV12, "NV12"),
            (MFVideoFormat_YUY2, "YUY2"),
            (MFVideoFormat_MJPG, "MJPG"),
            (MFVideoFormat_I420, "I420"),
            (MFVideoFormat_RGB24, "RGB24"),
            (MFVideoFormat_RGB32, "RGB32"),
        ];
        if let Some((_, name)) = known.iter().find(|(guid, _)| guid == subtype) {
            return (*name).to_owned();
        }
        // A FOURCC subtype keeps its code in the first field.
        let fourcc: String = subtype
            .data1
            .to_le_bytes()
            .iter()
            .map(|b| {
                if b.is_ascii_graphic() {
                    *b as char
                } else {
                    '?'
                }
            })
            .collect();
        format!("{fourcc} ({subtype:?})")
    }

    /// Size and rate of a media type: `(width, height, numerator, denominator)`.
    fn size_and_rate(media_type: &IMFMediaType) -> (u32, u32, u32, u32) {
        // SAFETY: SDK constants; a missing attribute is an error, read as 0.
        let size = unsafe { media_type.GetUINT64(&MF_MT_FRAME_SIZE) }.unwrap_or(0);
        // SAFETY: as above.
        let rate = unsafe { media_type.GetUINT64(&MF_MT_FRAME_RATE) }.unwrap_or(0);
        (
            (size >> 32) as u32,
            size as u32,
            (rate >> 32) as u32,
            rate as u32,
        )
    }

    fn describe(media_type: &IMFMediaType) -> String {
        // SAFETY: an SDK constant.
        let subtype = unsafe { media_type.GetGUID(&MF_MT_SUBTYPE) }
            .map(|s| subtype_name(&s))
            .unwrap_or_else(|_| "(no subtype)".to_owned());
        let (w, h, num, den) = size_and_rate(media_type);
        let fps = if den == 0 {
            0.0
        } else {
            f64::from(num) / f64::from(den)
        };
        format!("{subtype} {w}x{h} @ {fps:.2} fps ({num}/{den})")
    }

    fn modes(n: usize) -> Step<()> {
        let devices = at("MFEnumDeviceSources", Devices::enumerate())?;
        let camera = Camera::open(devices.get(n)?, false)?;
        let mut i = 0u32;
        loop {
            // SAFETY: a live reader; the index runs until `MF_E_NO_MORE_TYPES`.
            match unsafe { camera.reader().GetNativeMediaType(VIDEO_STREAM, i) } {
                Ok(media_type) => println!("[{i}] {}", describe(&media_type)),
                Err(e) if e.code() == MF_E_NO_MORE_TYPES => break,
                Err(e) => return Err(("IMFSourceReader::GetNativeMediaType", e)),
            }
            i += 1;
        }
        println!("{i} native media type(s)");
        Ok(())
    }

    fn capture(n: usize, seconds: u64) -> Step<()> {
        let devices = at("MFEnumDeviceSources", Devices::enumerate())?;
        let opened = Instant::now();
        let camera = Camera::open(devices.get(n)?, true)?;
        let reader = camera.reader();
        // SAFETY: a live reader.
        let native = at("IMFSourceReader::GetCurrentMediaType (native)", unsafe {
            reader.GetCurrentMediaType(VIDEO_STREAM)
        })?;
        println!("device's current type: {}", describe(&native));
        // SAFETY: plain call; Media Foundation is started.
        let nv12 = at("MFCreateMediaType", unsafe { MFCreateMediaType() })?;
        // SAFETY: SDK constants on a fresh media type.
        at("SetGUID(MF_MT_MAJOR_TYPE)", unsafe {
            nv12.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
        })?;
        // SAFETY: as above.
        at("SetGUID(MF_MT_SUBTYPE)", unsafe {
            nv12.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
        })?;
        // SAFETY: a live reader and media type.
        at("IMFSourceReader::SetCurrentMediaType(NV12)", unsafe {
            reader.SetCurrentMediaType(VIDEO_STREAM, None, &nv12)
        })?;
        // SAFETY: a live reader.
        let current = at("IMFSourceReader::GetCurrentMediaType (NV12)", unsafe {
            reader.GetCurrentMediaType(VIDEO_STREAM)
        })?;
        println!("delivered type: {}", describe(&current));
        let (width, height, _, _) = size_and_rate(&current);
        let luma = width as usize * height as usize;

        let deadline = Duration::from_secs(seconds);
        let mut first: Option<Duration> = None;
        let mut frames = 0u64;
        let mut brightness_sum = 0f64;
        let started = Instant::now();
        while started.elapsed() < deadline {
            let mut flags = 0u32;
            let mut sample: Option<IMFSample> = None;
            // SAFETY: out pointers to locals; synchronous mode (no callback attribute).
            let read = unsafe {
                reader.ReadSample(
                    VIDEO_STREAM,
                    0,
                    None,
                    Some(&mut flags),
                    None,
                    Some(&mut sample),
                )
            };
            if let Err(e) = read {
                let lost = mf_errors::is_device_lost(e.code().0);
                println!("read failed after {frames} frame(s); device lost: {lost}");
                return Err(("IMFSourceReader::ReadSample", e));
            }
            if (flags & MF_SOURCE_READERF_ERROR.0 as u32) != 0 {
                println!("stream error flag after {frames} frame(s)");
                break;
            }
            if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                println!("end of stream after {frames} frame(s)");
                break;
            }
            let Some(sample) = sample else {
                continue;
            };
            first.get_or_insert_with(|| opened.elapsed());
            frames += 1;
            if let Some(mean) = mean_luma(&sample, luma) {
                brightness_sum += mean;
            }
        }
        let elapsed = started.elapsed().as_secs_f64();
        println!(
            "{width}x{height} NV12: {frames} frame(s) in {elapsed:.1} s = {:.2} fps; first frame {} after activation; mean brightness {:.1}/255",
            if elapsed > 0.0 {
                frames as f64 / elapsed
            } else {
                0.0
            },
            first.map_or_else(|| "never".to_owned(), |d| format!("{} ms", d.as_millis())),
            if frames > 0 {
                brightness_sum / frames as f64
            } else {
                0.0
            },
        );
        drop(camera);
        println!("source shut down");
        Ok(())
    }

    /// The mean of the first `luma` bytes of the sample (the Y plane of NV12), or `None`
    /// when the buffer cannot be read. Only this number leaves the function.
    fn mean_luma(sample: &IMFSample, luma: usize) -> Option<f64> {
        // SAFETY: a live sample.
        let buffer = unsafe { sample.ConvertToContiguousBuffer() }.ok()?;
        let mut data: *mut u8 = std::ptr::null_mut();
        let mut len = 0u32;
        // SAFETY: out pointers to locals; unlocked below on every path.
        unsafe { buffer.Lock(&mut data, None, Some(&mut len)) }.ok()?;
        let count = luma.min(len as usize);
        let mean = if data.is_null() || count == 0 {
            None
        } else {
            // SAFETY: `Lock` gave `len` readable bytes at `data` until `Unlock`.
            let bytes = unsafe { std::slice::from_raw_parts(data, count) };
            let sum: u64 = bytes.iter().map(|&b| u64::from(b)).sum();
            Some(sum as f64 / count as f64)
        };
        // SAFETY: locked above.
        let _ = unsafe { buffer.Unlock() };
        mean
    }
}
