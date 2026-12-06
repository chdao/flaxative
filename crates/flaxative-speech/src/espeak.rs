//! eSpeak NG (GPL-3.0-or-later, `tools/espeak-ng`) through hand-written FFI (read aloud spec
//! §8.1): `espeak_Initialize` (synchronous, no audio device), `espeak_SetSynthCallback`,
//! `espeak_SetVoiceByName`, `espeak_SetParameter` (`espeakRATE`), `espeak_Synth` and
//! `espeak_TextToPhonemes` (IPA). eSpeak NG keeps global state, so there is one [`Espeak`] per
//! process and every call holds its lock.

use std::cell::RefCell;
use std::ffi::{CString, c_char, c_int, c_short, c_uint, c_void};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

/// What went wrong. Its text never holds the text being spoken.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EspeakError {
    /// The data directory cannot be named to the C library.
    #[error("eSpeak NG: unusable data path ({0})")]
    Library(String),
    /// `espeak_Initialize` failed (its return value).
    #[error("eSpeak NG did not initialise ({0})")]
    Init(i32),
    /// The data directory has no `phontab` (`espeak_Initialize` with `DONT_EXIT` does not say).
    #[error("eSpeak NG's data is missing")]
    NoData,
    /// The voice does not exist in the data.
    #[error("eSpeak NG has no voice {0}")]
    Voice(String),
    /// `espeak_Synth` or a parameter call failed (eSpeak's error code).
    #[error("eSpeak NG synthesis failed ({0})")]
    Synth(i32),
}

/// What the synthesis callback tells eSpeak NG.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Abort,
}

/// `AUDIO_OUTPUT_SYNCHRONOUS`: samples come back through the callback, no audio device.
const AUDIO_OUTPUT_SYNCHRONOUS: c_int = 2;
/// `espeakINITIALIZE_DONT_EXIT`: an error returns instead of ending the process.
const INITIALIZE_DONT_EXIT: c_int = 0x8000;
/// `espeakRATE` of `espeak_PARAMETER`.
const PARAMETER_RATE: c_int = 1;
/// `espeakCHARS_UTF8`.
const CHARS_UTF8: c_uint = 1;
/// `espeakPHONEMES_IPA`: what `phonemizer` 1.2.1 asks the phoneme trace for.
const PHONEMES_IPA: c_int = 0x02;
/// `POS_CHARACTER` of `espeak_POSITION_TYPE`.
const POS_CHARACTER: c_int = 1;
/// `EE_OK`.
const EE_OK: c_int = 0;

type SynthCallback = unsafe extern "C" fn(*mut c_short, c_int, *mut c_void) -> c_int;

unsafe extern "C" {
    fn espeak_Initialize(
        output: c_int,
        buflength: c_int,
        path: *const c_char,
        options: c_int,
    ) -> c_int;
    fn espeak_SetSynthCallback(callback: Option<SynthCallback>);
    fn espeak_SetVoiceByName(name: *const c_char) -> c_int;
    fn espeak_SetParameter(parameter: c_int, value: c_int, relative: c_int) -> c_int;
    fn espeak_Synth(
        text: *const c_void,
        size: usize,
        position: c_uint,
        position_type: c_int,
        end_position: c_uint,
        flags: c_uint,
        unique_identifier: *mut c_uint,
        user_data: *mut c_void,
    ) -> c_int;
    fn espeak_TextToPhonemes(
        textptr: *mut *const c_void,
        textmode: c_int,
        phonememode: c_int,
    ) -> *const c_char;
}

/// The one eSpeak NG of the process.
pub struct Espeak {
    rate: u32,
    lock: Mutex<()>,
}

impl std::fmt::Debug for Espeak {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Espeak")
            .field("sample_rate", &self.rate)
            .finish()
    }
}

static INSTANCE: OnceLock<Result<Espeak, EspeakError>> = OnceLock::new();

/// The synthesis callback's target, its lifetime erased while `espeak_Synth` runs.
type Sink = *mut (dyn FnMut(&[i16]) -> Flow + 'static);

thread_local! {
    /// The sink of the synthesis running on this thread (set only while `espeak_Synth` runs,
    /// under the lock).
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

unsafe extern "C" fn on_samples(wav: *mut c_short, count: c_int, _events: *mut c_void) -> c_int {
    if wav.is_null() || count <= 0 {
        return 0;
    }
    let Ok(len) = usize::try_from(count) else {
        return 0;
    };
    // SAFETY: eSpeak NG hands `count` valid samples at `wav` for the duration of this call.
    let samples = unsafe { std::slice::from_raw_parts(wav.cast_const(), len) };
    SINK.with(|sink| match *sink.borrow() {
        // SAFETY: the pointer was set by `Espeak::synth` on this thread from a live `&mut`
        // that outlives the `espeak_Synth` call this callback runs inside.
        Some(out) => match unsafe { (*out)(samples) } {
            Flow::Continue => 0,
            Flow::Abort => 1,
        },
        None => 0,
    })
}

/// Whether `dir` (the directory that holds `espeak-ng-data`, or that directory itself) has
/// eSpeak NG's phoneme tables.
#[must_use]
pub fn has_data(dir: &Path) -> bool {
    dir.join("espeak-ng-data").join("phontab").is_file() || dir.join("phontab").is_file()
}

/// `path` as the C library opens it: its bytes on Unix. On Windows the DLL (mingw-w64, the
/// ANSI C runtime) opens files in the ANSI code page, so a profile like `C:\Users\José` must
/// not reach it as UTF-8: the short (8.3) name when it is ASCII, else the path in the ANSI
/// code page when every character has one ([`ansi_candidate`]).
fn c_path(path: &Path) -> Result<CString, EspeakError> {
    #[cfg(windows)]
    {
        let bytes = windows_ansi::ansi_path(path)?;
        CString::new(bytes).map_err(|_| EspeakError::Library("NUL".to_owned()))
    }
    #[cfg(not(windows))]
    {
        use std::os::unix::ffi::OsStrExt;
        CString::new(path.as_os_str().as_bytes())
            .map_err(|_| EspeakError::Library("NUL".to_owned()))
    }
}

/// The bytes to hand an ANSI C runtime for a path: the short name if it is plain ASCII, else
/// the ANSI encoding if it lost nothing (`exact`), else none.
#[cfg_attr(not(windows), allow(dead_code))]
fn ansi_candidate(short: Option<&str>, ansi: Option<(Vec<u8>, bool)>) -> Option<Vec<u8>> {
    if let Some(short) = short.filter(|short| short.is_ascii()) {
        return Some(short.as_bytes().to_vec());
    }
    match ansi {
        Some((bytes, true)) => Some(bytes),
        _ => None,
    }
}

#[cfg(windows)]
mod windows_ansi {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::Path;

    use windows::Win32::Globalization::{CP_ACP, WC_NO_BEST_FIT_CHARS, WideCharToMultiByte};
    use windows::Win32::Storage::FileSystem::GetShortPathNameW;
    use windows::core::{BOOL, PCWSTR};

    use super::{EspeakError, ansi_candidate};

    pub(super) fn ansi_path(path: &Path) -> Result<Vec<u8>, EspeakError> {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        ansi_candidate(short_name(&wide).as_deref(), ansi(&wide)).ok_or_else(|| {
            EspeakError::Library("the path has characters the ANSI code page lacks".to_owned())
        })
    }

    /// The 8.3 name (none when short names are disabled on the volume).
    fn short_name(wide: &[u16]) -> Option<String> {
        // SAFETY: `wide` is NUL-terminated; a first call with no buffer asks for the length.
        let len = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), None) };
        if len == 0 {
            return None;
        }
        let mut buffer = vec![0u16; len as usize];
        // SAFETY: the buffer has the length the first call asked for.
        let written = unsafe { GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buffer)) };
        if written == 0 || written as usize >= buffer.len() {
            return None;
        }
        buffer.truncate(written as usize);
        std::ffi::OsString::from_wide(&buffer).into_string().ok()
    }

    /// The path in the ANSI code page, and whether nothing was replaced.
    fn ansi(wide: &[u16]) -> Option<(Vec<u8>, bool)> {
        let text = &wide[..wide.len() - 1];
        // SAFETY: valid input slice; no output buffer asks for the length.
        let len =
            unsafe { WideCharToMultiByte(CP_ACP, WC_NO_BEST_FIT_CHARS, text, None, None, None) };
        let len = usize::try_from(len).ok().filter(|len| *len > 0)?;
        let mut out = vec![0u8; len];
        let mut lossy = BOOL(0);
        // SAFETY: the buffer has the length the first call asked for.
        let written = unsafe {
            WideCharToMultiByte(
                CP_ACP,
                WC_NO_BEST_FIT_CHARS,
                text,
                Some(&mut out),
                None,
                Some(&mut lossy),
            )
        };
        let written = usize::try_from(written)
            .ok()
            .filter(|written| *written > 0)?;
        out.truncate(written);
        Some((out, !lossy.as_bool()))
    }
}

impl Espeak {
    /// Initialises eSpeak NG once per process with the data in `data_dir` (the directory that
    /// holds `espeak-ng-data`, or that directory itself). Later calls return the same instance
    /// (and the first call's error), whatever path they name.
    pub fn init(data_dir: &Path) -> Result<&'static Espeak, EspeakError> {
        INSTANCE
            .get_or_init(|| {
                // `espeak_Initialize` returns the sample rate even when it found no data.
                if !has_data(data_dir) {
                    return Err(EspeakError::NoData);
                }
                let path = c_path(data_dir)?;
                // SAFETY: a valid NUL-terminated path; synchronous mode starts no thread.
                let rate = unsafe {
                    espeak_Initialize(
                        AUDIO_OUTPUT_SYNCHRONOUS,
                        0,
                        path.as_ptr(),
                        INITIALIZE_DONT_EXIT,
                    )
                };
                if rate <= 0 {
                    return Err(EspeakError::Init(rate));
                }
                // SAFETY: a plain function pointer that lives for the whole program.
                unsafe { espeak_SetSynthCallback(Some(on_samples)) };
                Ok(Espeak {
                    rate: u32::try_from(rate).unwrap_or(22_050),
                    lock: Mutex::new(()),
                })
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    /// The rate of the samples [`Espeak::synth`] produces (22,050 Hz).
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn guard(&self) -> std::sync::MutexGuard<'_, ()> {
        self.lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn set_voice(voice: &str) -> Result<(), EspeakError> {
        let name = CString::new(voice).map_err(|_| EspeakError::Voice("(NUL)".to_owned()))?;
        // SAFETY: a valid NUL-terminated name; the caller holds the lock.
        let status = unsafe { espeak_SetVoiceByName(name.as_ptr()) };
        if status == EE_OK {
            Ok(())
        } else {
            Err(EspeakError::Voice(voice.to_owned()))
        }
    }

    /// The IPA phonemes of `text` in `voice` (`espeak_TextToPhonemes`, one call per clause,
    /// the clauses joined by a space, as the fork joins `phonemizer`'s lines).
    pub fn phonemize(&self, voice: &str, text: &str) -> Result<String, EspeakError> {
        let text = ffi_text(text);
        let _guard = self.guard();
        Self::set_voice(voice)?;
        let mut clauses: Vec<String> = Vec::new();
        let mut cursor: *const c_void = text.as_ptr().cast();
        // eSpeak NG advances `cursor` clause by clause and sets it to null at the end.
        while !cursor.is_null() {
            // SAFETY: `cursor` points into `text`, NUL-terminated, alive for the loop; the lock
            // is held. The returned string is eSpeak's own buffer, copied before the next call.
            let phonemes =
                unsafe { espeak_TextToPhonemes(&mut cursor, CHARS_UTF8 as c_int, PHONEMES_IPA) };
            if phonemes.is_null() {
                break;
            }
            // SAFETY: a NUL-terminated string from eSpeak NG.
            let clause = unsafe { std::ffi::CStr::from_ptr(phonemes) }.to_string_lossy();
            for line in clause.split('\n').filter(|line| !line.is_empty()) {
                clauses.push(line.to_owned());
            }
        }
        Ok(clauses.join(" "))
    }

    /// Speaks `text` with `voice` at `wpm` words per minute, handing each block of 16-bit mono
    /// samples (at [`Espeak::sample_rate`]) to `out`; [`Flow::Abort`] stops it.
    pub fn synth(
        &self,
        voice: &str,
        wpm: u32,
        text: &str,
        out: &mut dyn FnMut(&[i16]) -> Flow,
    ) -> Result<(), EspeakError> {
        let text = ffi_text(text);
        let _guard = self.guard();
        Self::set_voice(voice)?;
        let rate = c_int::try_from(wpm.clamp(80, 450)).unwrap_or(175);
        // SAFETY: plain values; the lock is held.
        let status = unsafe { espeak_SetParameter(PARAMETER_RATE, rate, 0) };
        if status != EE_OK {
            return Err(EspeakError::Synth(status));
        }
        // SAFETY: erases the closure's lifetime for the callback; the pointer is cleared below,
        // before `out` goes out of scope, and is used only on this thread during `espeak_Synth`.
        let out: Sink = unsafe {
            std::mem::transmute::<
                *mut (dyn FnMut(&[i16]) -> Flow + '_),
                *mut (dyn FnMut(&[i16]) -> Flow + 'static),
            >(out)
        };
        SINK.with(|sink| *sink.borrow_mut() = Some(out));
        let bytes = text.as_bytes_with_nul();
        // SAFETY: `bytes` is NUL-terminated UTF-8 alive for the call; synchronous mode returns
        // when synthesis is done or aborted; the lock is held.
        let status = unsafe {
            espeak_Synth(
                bytes.as_ptr().cast(),
                bytes.len(),
                0,
                POS_CHARACTER,
                0,
                CHARS_UTF8,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        SINK.with(|sink| *sink.borrow_mut() = None);
        // An abort from the callback is not an error (`EE_OK` either way in synchronous mode).
        if status == EE_OK {
            Ok(())
        } else {
            Err(EspeakError::Synth(status))
        }
    }
}

/// `text` as eSpeak NG may receive it: without NUL and without C0/C1 control characters
/// (except `\n` and `\t`), which C code would cut at or misread.
#[must_use]
pub fn ffi_text(text: &str) -> CString {
    let cleaned: String = text
        .chars()
        .filter(|&c| c == '\n' || c == '\t' || !c.is_control())
        .collect();
    // No NUL is left: `is_control` covers it.
    CString::new(cleaned).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Windows: an ASCII short name wins; else the ANSI bytes when nothing was lost; else none
    /// (and eSpeak NG reports an unusable path rather than reading UTF-8 as ANSI).
    #[test]
    fn ansi_candidate_prefers_ascii_short_names() {
        let ansi = |bytes: &[u8], exact| Some((bytes.to_vec(), exact));
        assert_eq!(
            ansi_candidate(
                Some(r"C:\Users\JOS~1\data"),
                ansi(b"C:\\Users\\Jos\xe9\\data", true)
            ),
            Some(br"C:\Users\JOS~1\data".to_vec())
        );
        // Short names disabled: the ANSI path, if it is exact.
        assert_eq!(
            ansi_candidate(None, ansi(b"C:\\Users\\Jos\xe9\\data", true)),
            Some(b"C:\\Users\\Jos\xe9\\data".to_vec())
        );
        // A short "name" that is the long one (non-ASCII), and a lossy ANSI path: nothing.
        assert_eq!(
            ansi_candidate(Some("C:\\Users\\Jos\u{e9}"), ansi(b"C:\\Users\\???", false)),
            None
        );
        assert_eq!(ansi_candidate(None, None), None);
    }

    /// Without `phontab` there is no data: `init` would "succeed" on nothing.
    #[test]
    fn has_data_needs_phontab() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!has_data(dir.path()));
        std::fs::create_dir_all(dir.path().join("espeak-ng-data")).unwrap();
        assert!(!has_data(dir.path()));
        std::fs::write(dir.path().join("espeak-ng-data/phontab"), b"x").unwrap();
        assert!(has_data(dir.path()));
        assert!(has_data(&dir.path().join("espeak-ng-data")));
    }
}
