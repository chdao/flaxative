//! The real Media Foundation calls (Windows only). Compiled and linted by the Windows runner;
//! no agent has run them (the camera plan's Global Constraints): Charles checks them with
//! `tests/camera_real_win.rs` and the probe (`examples/camera_probe_win.rs`, Camera 2), whose
//! calls these follow.
//!
//! Every COM object is held by a `windows` crate interface (released when dropped) or by a
//! wrapper here that undoes what it did in `Drop`: [`ComThread`] (`CoUninitialize`),
//! [`Activations`] (the array of `MFEnumDeviceSources`), [`WinSource`]
//! (`IMFMediaSource::Shutdown`, `IMFActivate::ShutdownObject`), the buffer locks, and
//! [`WinWatch`] (`CM_Unregister_Notification`).
//!
//! Media Foundation is started once for the process and left running (#1262): `MFShutdown`
//! "should be called during app uninitialization", not after every capture, where it could
//! tear the platform down while the system still releases the source just shut down.
//!
//! Only the capture thread shuts the source down (in [`WinSource`]'s `drop`, after its last
//! read). Another thread only cancels a pending read, with `IMFSourceReader::Flush`
//! ("cancels all pending sample requests"); a source shut down under a pending synchronous
//! `ReadSample` may leave that read blocked for good, holding the device.

use std::ffi::c_void;
use std::marker::PhantomData;
use std::sync::{Arc, OnceLock};

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL,
    CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER,
    CM_NOTIFY_FILTER_0, CM_NOTIFY_FILTER_0_0, CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
    CM_Register_Notification, CM_Unregister_Notification, CR_SUCCESS, HCMNOTIFICATION,
};
use windows::Win32::Foundation::{E_FAIL, E_POINTER, E_UNEXPECTED};
use windows::Win32::Media::KernelStreaming::{KSCATEGORY_CAPTURE, KSCATEGORY_VIDEO_CAMERA};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer2, IMFActivate, IMFAttributes, IMFMediaBuffer, IMFMediaSource, IMFMediaType,
    IMFSample, IMFSourceReader, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MF_E_NO_MORE_TYPES,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR, MF_VERSION, MF2DBuffer_LockFlags_Read,
    MFCreateAttributes, MFCreateMediaType, MFCreateSourceReaderFromMediaSource,
    MFEnumDeviceSources, MFMediaType_Video, MFSTARTUP_NOSOCKET, MFStartup, MFVideoFormat_NV12,
};
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::core::{GUID, Interface, PWSTR};

use super::super::format::FrameInterval;
use super::{
    Cancel, E_NOT_FOUND, Hresult, MfDevice, MfIo, MfSource, MfType, Notify, OpenDevices, ReadFlags,
    Sample, same_link,
};

/// The first video stream of a source reader, as the `u32` its methods take.
const VIDEO_STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// Every stream of a source reader.
const ALL_STREAMS: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;

/// A native type whose attributes could not be read: listed, never chosen.
const UNKNOWN_TYPE: MfType = MfType::new(
    0,
    0,
    0,
    FrameInterval {
        numerator: 0,
        denominator: 0,
    },
);

/// The devices this process has open.
static OPEN: OpenDevices = OpenDevices::new();

fn code(error: &windows::core::Error) -> Hresult {
    error.code().0
}

/// The real Media Foundation.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowsIo;

impl WindowsIo {
    /// Whether Media Foundation starts on this machine (it does not on an "N" edition of
    /// Windows without the Media Feature Pack); the reason when it does not. Activates
    /// nothing.
    pub fn available() -> Result<(), String> {
        on_own_thread(|| ComThread::init().map(drop)).map_err(|hr| {
            format!(
                "Media Foundation is not available (0x{:08X}); on an N edition of Windows, install the Media Feature Pack",
                hr as u32
            )
        })
    }
}

/// Runs `f` on a new thread with nothing initialised (COM is the thread's business).
fn on_own_thread<T: Send>(f: impl FnOnce() -> Result<T, Hresult> + Send) -> Result<T, Hresult> {
    std::thread::scope(|scope| scope.spawn(f).join().unwrap_or(Err(E_UNEXPECTED.0)))
}

impl MfIo for WindowsIo {
    type Thread = ComThread;
    type Source = WinSource;
    type Watch = WinWatch;

    fn open_devices(&self) -> &OpenDevices {
        &OPEN
    }

    fn enumerate(&self) -> Result<Vec<MfDevice>, Hresult> {
        // The caller's thread may have COM in any state: enumerate on one of our own.
        on_own_thread(|| {
            let _com = ComThread::init()?;
            let activations = Activations::enumerate().map_err(|e| code(&e))?;
            Ok(activations
                .as_slice()
                .iter()
                .flatten()
                .filter_map(|activate| {
                    // A source without a symbolic link cannot be opened by id: not listed.
                    let link = string(
                        activate,
                        &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                    )
                    .ok()?;
                    let name =
                        string(activate, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME).unwrap_or_default();
                    Some(MfDevice { name, link })
                })
                .collect())
        })
    }

    fn init_thread(&self) -> Result<ComThread, Hresult> {
        ComThread::init()
    }

    fn activate(&self, link: &str) -> Result<WinSource, Hresult> {
        let activations = Activations::enumerate().map_err(|e| code(&e))?;
        let activate = activations
            .as_slice()
            .iter()
            .flatten()
            .find(|activate| {
                string(
                    activate,
                    &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
                )
                .is_ok_and(|l| same_link(&l, link))
            })
            .cloned()
            .ok_or(E_NOT_FOUND)?;
        drop(activations);
        WinSource::open(activate).map_err(|e| code(&e))
    }

    fn watch(&self, notify: Notify) -> Result<WinWatch, Hresult> {
        WinWatch::register(notify)
    }
}

/// `MFStartup` once for the process: its result, kept.
static MF_STARTED: OnceLock<Result<(), Hresult>> = OnceLock::new();

/// COM (multithreaded) on the current thread, undone in `drop`, with Media Foundation started
/// for the process (once, never shut down: see the module). Not `Send`: it is dropped on the
/// thread that made it.
pub struct ComThread {
    _not_send: PhantomData<*const ()>,
}

impl ComThread {
    fn init() -> Result<ComThread, Hresult> {
        // SAFETY: paired with `CoUninitialize` in `drop`, on this thread (`ComThread` is not
        // `Send`).
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(|e| code(&e))?;
        // On an error below, `thread` is dropped, which uninitialises COM.
        let thread = ComThread {
            _not_send: PhantomData,
        };
        let started = MF_STARTED.get_or_init(|| {
            // SAFETY: COM is initialised on this thread; called once for the process, and the
            // platform stays started until the process ends (`MFShutdown` is for the app's
            // uninitialisation).
            unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) }.map_err(|e| code(&e))
        });
        (*started)?;
        Ok(thread)
    }
}

impl Drop for ComThread {
    fn drop(&mut self) {
        // SAFETY: `CoInitializeEx` succeeded on this thread.
        unsafe { CoUninitialize() };
    }
}

/// The array `MFEnumDeviceSources` allocates: every activation object released, then the
/// array freed, in `drop`. Creating one activates nothing.
struct Activations {
    ptr: *mut Option<IMFActivate>,
    count: u32,
}

impl Activations {
    fn enumerate() -> windows::core::Result<Activations> {
        let mut attributes: Option<IMFAttributes> = None;
        // SAFETY: an out pointer to a local.
        unsafe { MFCreateAttributes(&mut attributes, 1) }?;
        let attributes = attributes.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
        // SAFETY: both arguments are constants of the SDK.
        unsafe {
            attributes.SetGUID(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            )
        }?;
        let mut activations = Activations {
            ptr: std::ptr::null_mut(),
            count: 0,
        };
        // SAFETY: out pointers to `activations`' fields; on success the array is ours to
        // release and free, which `drop` does.
        unsafe { MFEnumDeviceSources(&attributes, &mut activations.ptr, &mut activations.count) }?;
        Ok(activations)
    }

    fn as_slice(&self) -> &[Option<IMFActivate>] {
        if self.ptr.is_null() {
            return &[];
        }
        // SAFETY: `MFEnumDeviceSources` returned an array of `count` initialised elements at
        // `ptr`, alive until `drop`.
        unsafe { std::slice::from_raw_parts(self.ptr, self.count as usize) }
    }
}

impl Drop for Activations {
    fn drop(&mut self) {
        if self.ptr.is_null() {
            return;
        }
        // SAFETY: the array holds `count` initialised elements; each is dropped (released)
        // once, then the array itself is freed with the allocator that made it, and never
        // touched again.
        unsafe {
            std::ptr::drop_in_place(std::ptr::slice_from_raw_parts_mut(
                self.ptr,
                self.count as usize,
            ));
            CoTaskMemFree(Some(self.ptr as *const c_void));
        }
    }
}

/// A string attribute of an activation object.
fn string(attributes: &IMFActivate, key: &GUID) -> windows::core::Result<String> {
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

/// The FourCC of a video subtype GUID (`{XXXXXXXX-0000-0010-8000-00AA00389B71}`); another
/// GUID is 0 (an unknown layout, listed and never chosen).
fn subtype_fourcc(subtype: &GUID) -> u32 {
    let base = MFVideoFormat_NV12;
    if subtype.data2 == base.data2 && subtype.data3 == base.data3 && subtype.data4 == base.data4 {
        subtype.data1
    } else {
        0
    }
}

fn media_type(kind: &IMFMediaType) -> windows::core::Result<MfType> {
    // SAFETY: SDK constants on a live media type.
    let subtype = unsafe { kind.GetGUID(&MF_MT_SUBTYPE) }?;
    // SAFETY: as above.
    let size = unsafe { kind.GetUINT64(&MF_MT_FRAME_SIZE) }?;
    // SAFETY: as above; a type without a rate has none (an invalid interval).
    let rate = unsafe { kind.GetUINT64(&MF_MT_FRAME_RATE) }.unwrap_or(0);
    // SAFETY: as above; the stride is optional.
    let stride = unsafe { kind.GetUINT32(&MF_MT_DEFAULT_STRIDE) }.ok();
    Ok(MfType::from_attributes(
        subtype_fourcc(&subtype),
        size,
        rate,
        stride,
    ))
}

/// A `Send` handle on a source reader, for [`MfSource::canceller`].
struct SharedReader(IMFSourceReader);

// SAFETY: the source reader was created in the multithreaded apartment (the capture thread
// initialises COM with `COINIT_MULTITHREADED`), whose objects are called from any of its
// threads, and `IMFSourceReader::Flush` exists to cancel "all pending sample requests", that
// is a `ReadSample` in progress on another thread. The handle is only used to call `Flush`,
// from a thread that initialised COM in the same apartment (`MfCamera::stop`'s cancel
// thread), and holds a reference, so the reader outlives every call.
unsafe impl Send for SharedReader {}
// SAFETY: as above; `Flush` takes `&self`.
unsafe impl Sync for SharedReader {}

impl SharedReader {
    fn flush(&self) {
        // SAFETY: a live reader (this handle holds a reference); a reader whose source was
        // shut down answers `MF_E_SHUTDOWN`, ignored.
        let _ = unsafe { self.0.Flush(ALL_STREAMS) };
    }
}

/// An activated camera and its reader: the reader released, then the source shut down
/// (which releases the device and turns its light off), in `drop`.
pub struct WinSource {
    reader: Option<IMFSourceReader>,
    native: Vec<IMFMediaType>,
    source: IMFMediaSource,
    activate: IMFActivate,
}

impl WinSource {
    fn open(activate: IMFActivate) -> windows::core::Result<WinSource> {
        // SAFETY: a live activation object from `MFEnumDeviceSources`.
        let source: IMFMediaSource = unsafe { activate.ActivateObject() }?;
        let mut camera = WinSource {
            reader: None,
            native: Vec::new(),
            source,
            activate,
        };
        let mut attributes: Option<IMFAttributes> = None;
        // SAFETY: an out pointer to a local.
        unsafe { MFCreateAttributes(&mut attributes, 1) }?;
        let attributes = attributes.ok_or_else(|| windows::core::Error::from(E_POINTER))?;
        // SAFETY: an SDK constant and a plain value.
        unsafe { attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1) }?;
        // SAFETY: a live source and attributes. On an error `camera` is dropped, which shuts
        // the source down.
        let reader = unsafe { MFCreateSourceReaderFromMediaSource(&camera.source, &attributes) }?;
        // Only the first video stream is read.
        // SAFETY: a live reader; the stream constants are the SDK's.
        unsafe { reader.SetStreamSelection(ALL_STREAMS, false) }?;
        // SAFETY: as above.
        unsafe { reader.SetStreamSelection(VIDEO_STREAM, true) }?;
        camera.reader = Some(reader);
        Ok(camera)
    }

    fn reader(&self) -> Result<&IMFSourceReader, Hresult> {
        self.reader.as_ref().ok_or(E_POINTER.0)
    }
}

impl Drop for WinSource {
    fn drop(&mut self) {
        self.reader = None;
        self.native.clear();
        // SAFETY: live objects; shutting down twice is harmless (the second call returns
        // `MF_E_SHUTDOWN`, ignored).
        unsafe {
            let _ = self.source.Shutdown();
            let _ = self.activate.ShutdownObject();
        }
    }
}

/// `IMF2DBuffer::Unlock2D` in `drop`.
struct Locked2D<'a>(&'a IMF2DBuffer2);

impl Drop for Locked2D<'_> {
    fn drop(&mut self) {
        // SAFETY: locked by `Lock2DSize` before this guard was made.
        let _ = unsafe { self.0.Unlock2D() };
    }
}

/// `IMFMediaBuffer::Unlock` in `drop`.
struct Locked<'a>(&'a IMFMediaBuffer);

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        // SAFETY: locked by `Lock` before this guard was made.
        let _ = unsafe { self.0.Unlock() };
    }
}

/// Calls `on_sample` with the bytes of `buffer`, locked for the call: through
/// `IMF2DBuffer2::Lock2DSize` (the real pitch, negative for a bottom-up image) where the
/// buffer has it, else `IMFMediaBuffer::Lock` (the type's stride).
fn with_bytes(
    buffer: &IMFMediaBuffer,
    timestamp: i64,
    on_sample: &mut dyn FnMut(Sample<'_>),
) -> windows::core::Result<()> {
    if let Ok(buffer2d) = buffer.cast::<IMF2DBuffer2>() {
        let mut scanline0: *mut u8 = std::ptr::null_mut();
        let mut pitch = 0i32;
        let mut start: *mut u8 = std::ptr::null_mut();
        let mut len = 0u32;
        // SAFETY: out pointers to locals; unlocked by the guard on every path.
        let locked = unsafe {
            buffer2d.Lock2DSize(
                MF2DBuffer_LockFlags_Read,
                &mut scanline0,
                &mut pitch,
                &mut start,
                &mut len,
            )
        };
        if locked.is_ok() {
            let _guard = Locked2D(&buffer2d);
            if !start.is_null() && len > 0 {
                // SAFETY: `Lock2DSize` gave `len` readable bytes from `start` until
                // `Unlock2D` (the guard, after the callback).
                let data = unsafe { std::slice::from_raw_parts(start, len as usize) };
                on_sample(Sample {
                    data,
                    stride: pitch,
                    timestamp,
                });
            }
            return Ok(());
        }
    }
    let mut data: *mut u8 = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: out pointers to locals; unlocked by the guard on every path.
    unsafe { buffer.Lock(&mut data, None, Some(&mut len)) }?;
    let _guard = Locked(buffer);
    if !data.is_null() && len > 0 {
        // SAFETY: `Lock` gave `len` readable bytes at `data` until `Unlock` (the guard).
        let bytes = unsafe { std::slice::from_raw_parts(data, len as usize) };
        on_sample(Sample {
            data: bytes,
            stride: 0,
            timestamp,
        });
    }
    Ok(())
}

impl MfSource for WinSource {
    fn native_types(&mut self) -> Result<Vec<MfType>, Hresult> {
        let reader = self.reader()?.clone();
        let mut native = Vec::new();
        let mut kinds = Vec::new();
        for index in 0u32.. {
            // SAFETY: a live reader; the index runs until `MF_E_NO_MORE_TYPES`.
            match unsafe { reader.GetNativeMediaType(VIDEO_STREAM, index) } {
                Ok(kind) => {
                    // A type without a size cannot be captured: listed as 0 × 0, never chosen.
                    kinds.push(media_type(&kind).unwrap_or(UNKNOWN_TYPE));
                    native.push(kind);
                }
                Err(e) if e.code() == MF_E_NO_MORE_TYPES => break,
                Err(e) => return Err(code(&e)),
            }
        }
        self.native = native;
        Ok(kinds)
    }

    fn select(&mut self, index: usize) -> Result<(), Hresult> {
        let kind = self.native.get(index).ok_or(E_FAIL.0)?;
        // SAFETY: a live reader and one of its native media types.
        unsafe { self.reader()?.SetCurrentMediaType(VIDEO_STREAM, None, kind) }
            .map_err(|e| code(&e))
    }

    fn request_nv12(&mut self) -> Result<(), Hresult> {
        let reader = self.reader()?;
        // SAFETY: plain call; Media Foundation is started on this thread.
        let nv12 = unsafe { MFCreateMediaType() }.map_err(|e| code(&e))?;
        // SAFETY: SDK constants on a fresh media type.
        unsafe { nv12.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video) }.map_err(|e| code(&e))?;
        // SAFETY: as above.
        unsafe { nv12.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12) }.map_err(|e| code(&e))?;
        // SAFETY: a live reader and media type.
        unsafe { reader.SetCurrentMediaType(VIDEO_STREAM, None, &nv12) }.map_err(|e| code(&e))
    }

    fn output_type(&mut self) -> Result<MfType, Hresult> {
        // SAFETY: a live reader.
        let kind =
            unsafe { self.reader()?.GetCurrentMediaType(VIDEO_STREAM) }.map_err(|e| code(&e))?;
        media_type(&kind).map_err(|e| code(&e))
    }

    fn read(&mut self, on_sample: &mut dyn FnMut(Sample<'_>)) -> Result<ReadFlags, Hresult> {
        let reader = self.reader()?;
        let mut flags = 0u32;
        let mut timestamp = 0i64;
        let mut sample: Option<IMFSample> = None;
        // SAFETY: out pointers to locals; synchronous mode (no callback attribute was set).
        unsafe {
            reader.ReadSample(
                VIDEO_STREAM,
                0,
                None,
                Some(&mut flags),
                Some(&mut timestamp),
                Some(&mut sample),
            )
        }
        .map_err(|e| code(&e))?;
        if let Some(sample) = sample {
            // SAFETY: a live sample; one buffer comes back as it is, several are copied
            // into one.
            let buffer = unsafe { sample.ConvertToContiguousBuffer() }.map_err(|e| code(&e))?;
            with_bytes(&buffer, timestamp, on_sample).map_err(|e| code(&e))?;
        }
        let has = |flag: i32| flags & (flag as u32) != 0;
        Ok(ReadFlags {
            end_of_stream: has(MF_SOURCE_READERF_ENDOFSTREAM.0),
            error: has(MF_SOURCE_READERF_ERROR.0),
            type_changed: has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0),
        })
    }

    fn canceller(&self) -> Cancel {
        match self.reader.clone() {
            Some(reader) => {
                let reader = SharedReader(reader);
                Arc::new(move || reader.flush())
            }
            // No reader: no read to cancel.
            None => Arc::new(|| {}),
        }
    }
}

/// Device interface notifications for cameras (`KSCATEGORY_VIDEO_CAMERA`) and capture
/// devices (`KSCATEGORY_CAPTURE`), unregistered in `drop`.
pub struct WinWatch {
    handles: Vec<HCMNOTIFICATION>,
    /// The `Notify` the callbacks receive as their context: a `Box<Notify>` from
    /// `Box::into_raw`, freed in `drop` after the registrations are gone.
    context: *mut Notify,
}

// SAFETY: the handles are process-wide tokens usable from any thread; the context is only
// read by the callbacks (it is `Sync`) and freed in `drop` after `CM_Unregister_Notification`,
// which waits for callbacks in progress.
unsafe impl Send for WinWatch {}

impl WinWatch {
    fn register(notify: Notify) -> Result<WinWatch, Hresult> {
        let mut watch = WinWatch {
            handles: Vec::new(),
            context: Box::into_raw(Box::new(notify)),
        };
        for class in [KSCATEGORY_VIDEO_CAMERA, KSCATEGORY_CAPTURE] {
            let filter = CM_NOTIFY_FILTER {
                cbSize: std::mem::size_of::<CM_NOTIFY_FILTER>() as u32,
                Flags: 0,
                FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
                Reserved: 0,
                u: CM_NOTIFY_FILTER_0 {
                    DeviceInterface: CM_NOTIFY_FILTER_0_0 { ClassGuid: class },
                },
            };
            let mut handle = HCMNOTIFICATION(std::ptr::null_mut());
            // SAFETY: a filter and an out pointer to locals; the context outlives the
            // registration (freed in `drop`, after unregistering); the callback matches
            // `PCM_NOTIFY_CALLBACK`. On an error `watch` is dropped, which unregisters what
            // was registered and frees the context.
            let result = unsafe {
                CM_Register_Notification(
                    &filter,
                    Some(watch.context as *const c_void),
                    Some(on_notification),
                    &mut handle,
                )
            };
            if result != CR_SUCCESS {
                return Err(E_FAIL.0);
            }
            watch.handles.push(handle);
        }
        Ok(watch)
    }
}

impl Drop for WinWatch {
    fn drop(&mut self) {
        for handle in self.handles.drain(..) {
            // SAFETY: registered by `CM_Register_Notification`, unregistered once. It waits
            // for callbacks in progress, so none runs after this loop.
            let _ = unsafe { CM_Unregister_Notification(handle) };
        }
        // SAFETY: made by `Box::into_raw` in `register`; no registration refers to it any
        // more; freed once.
        drop(unsafe { Box::from_raw(self.context) });
    }
}

/// `PCM_NOTIFY_CALLBACK`: a camera or capture device came or went.
unsafe extern "system" fn on_notification(
    _handle: HCMNOTIFICATION,
    context: *const c_void,
    action: CM_NOTIFY_ACTION,
    _data: *const CM_NOTIFY_EVENT_DATA,
    _size: u32,
) -> u32 {
    if (action == CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL
        || action == CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL)
        && !context.is_null()
    {
        // SAFETY: the context is the `Box<Notify>` of `WinWatch::register`, alive until the
        // registration is gone (see `WinWatch`'s `drop`).
        let notify = unsafe { &*context.cast::<Notify>() };
        notify();
    }
    // ERROR_SUCCESS
    0
}
