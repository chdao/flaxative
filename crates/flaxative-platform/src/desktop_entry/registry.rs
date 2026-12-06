//! String and binary values under `HKEY_CURRENT_USER`, behind a trait so the rules that
//! write them (URL schemes here, the `Run` value of autostart) are tested on every OS with
//! [`MemoryRegistry`]. `SystemRegistry` is the real registry, on Windows only.
//!
//! Keys are paths relative to `HKEY_CURRENT_USER` with `\` separators
//! (`Software\Classes\flaxative`); the name `""` is a key's default value. Like the registry,
//! key and value names are compared without ASCII case.

use std::collections::BTreeMap;
use std::io;
use std::sync::{Mutex, PoisonError};

/// Values under `HKEY_CURRENT_USER`.
pub trait Registry: Send + Sync {
    /// The `REG_SZ` value `name` of `key`; `None` when the key or the value is absent.
    ///
    /// # Errors
    ///
    /// The value has another type, or the registry refused.
    fn get_string(&self, key: &str, name: &str) -> io::Result<Option<String>>;

    /// Sets the `REG_SZ` value `name` of `key`, creating the key.
    ///
    /// # Errors
    ///
    /// The registry refused.
    fn set_string(&self, key: &str, name: &str, value: &str) -> io::Result<()>;

    /// The `REG_BINARY` value `name` of `key`; `None` when the key or the value is absent.
    ///
    /// # Errors
    ///
    /// The value has another type, or the registry refused.
    fn get_binary(&self, key: &str, name: &str) -> io::Result<Option<Vec<u8>>>;

    /// Sets the `REG_BINARY` value `name` of `key`, creating the key.
    ///
    /// # Errors
    ///
    /// The registry refused.
    fn set_binary(&self, key: &str, name: &str, value: &[u8]) -> io::Result<()>;

    /// Deletes the value `name` of `key`; an absent value or key is not an error.
    ///
    /// # Errors
    ///
    /// The registry refused.
    fn delete_value(&self, key: &str, name: &str) -> io::Result<()>;

    /// The `REG_DWORD` value `name` of `key`; `None` when the key or the value is absent
    /// (the theme switches the tray icon follows, Desktop shell 22).
    ///
    /// # Errors
    ///
    /// The value has another type, or the registry refused.
    fn get_dword(&self, key: &str, name: &str) -> io::Result<Option<u32>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    String(String),
    Binary(Vec<u8>),
    Dword(u32),
}

/// A registry in memory, for tests on every OS.
#[derive(Debug, Default)]
pub struct MemoryRegistry {
    values: Mutex<BTreeMap<(String, String), Value>>,
}

impl MemoryRegistry {
    fn slot(key: &str, name: &str) -> (String, String) {
        (key.to_ascii_lowercase(), name.to_ascii_lowercase())
    }

    fn get(&self, key: &str, name: &str) -> Option<Value> {
        self.values
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&Self::slot(key, name))
            .cloned()
    }

    /// Sets the `REG_DWORD` value `name` of `key`, as Windows' settings write them.
    pub fn set_dword(&self, key: &str, name: &str, value: u32) {
        self.set(key, name, Value::Dword(value));
    }

    fn set(&self, key: &str, name: &str, value: Value) {
        self.values
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(Self::slot(key, name), value);
    }
}

fn wrong_type() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "the value has another type")
}

impl Registry for MemoryRegistry {
    fn get_string(&self, key: &str, name: &str) -> io::Result<Option<String>> {
        match self.get(key, name) {
            None => Ok(None),
            Some(Value::String(value)) => Ok(Some(value)),
            Some(Value::Binary(_) | Value::Dword(_)) => Err(wrong_type()),
        }
    }

    fn set_string(&self, key: &str, name: &str, value: &str) -> io::Result<()> {
        self.set(key, name, Value::String(value.to_owned()));
        Ok(())
    }

    fn get_binary(&self, key: &str, name: &str) -> io::Result<Option<Vec<u8>>> {
        match self.get(key, name) {
            None => Ok(None),
            Some(Value::Binary(value)) => Ok(Some(value)),
            Some(Value::String(_) | Value::Dword(_)) => Err(wrong_type()),
        }
    }

    fn set_binary(&self, key: &str, name: &str, value: &[u8]) -> io::Result<()> {
        self.set(key, name, Value::Binary(value.to_vec()));
        Ok(())
    }

    fn delete_value(&self, key: &str, name: &str) -> io::Result<()> {
        self.values
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&Self::slot(key, name));
        Ok(())
    }

    fn get_dword(&self, key: &str, name: &str) -> io::Result<Option<u32>> {
        match self.get(key, name) {
            None => Ok(None),
            Some(Value::Dword(value)) => Ok(Some(value)),
            Some(Value::String(_) | Value::Binary(_)) => Err(wrong_type()),
        }
    }
}

#[cfg(windows)]
pub use system::SystemRegistry;

#[cfg(windows)]
mod system {
    use std::io;

    use ::windows::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR,
    };
    use ::windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_WRITE, REG_BINARY, REG_OPTION_NON_VOLATILE, REG_ROUTINE_FLAGS,
        REG_SZ, REG_VALUE_TYPE, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegCloseKey,
        RegCreateKeyExW, RegDeleteKeyValueW, RegGetValueW, RegSetValueExW,
    };
    use ::windows::core::PCWSTR;

    use super::{Registry, wrong_type};

    /// The registry of the current user (`HKEY_CURRENT_USER`).
    #[derive(Debug, Clone, Copy, Default)]
    pub struct SystemRegistry;

    /// `text` as a NUL-terminated UTF-16 string.
    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn os_error(status: WIN32_ERROR) -> io::Error {
        io::Error::from_raw_os_error(status.0 as i32)
    }

    fn absent(status: WIN32_ERROR) -> bool {
        status == ERROR_FILE_NOT_FOUND || status == ERROR_PATH_NOT_FOUND
    }

    /// The raw bytes of a value of the type `flags` allows.
    fn get_raw(key: &str, name: &str, flags: REG_ROUTINE_FLAGS) -> io::Result<Option<Vec<u8>>> {
        let key = wide(key);
        let name = wide(name);
        // A value that grows between the two calls is asked for again.
        for _ in 0..4 {
            let mut size: u32 = 0;
            // SAFETY: `key` and `name` are NUL-terminated UTF-16 buffers that outlive the
            // call; with no data pointer the call only writes the size to `size`, a local.
            let status = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    PCWSTR(key.as_ptr()),
                    PCWSTR(name.as_ptr()),
                    flags,
                    None,
                    None,
                    Some(&raw mut size),
                )
            };
            if absent(status) {
                return Ok(None);
            }
            if status != ERROR_SUCCESS {
                return Err(os_error(status));
            }
            let mut data = vec![0u8; size as usize];
            // SAFETY: as above; `data` is `size` bytes long and `size` says so, so the call
            // writes at most that many bytes into it.
            let status = unsafe {
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    PCWSTR(key.as_ptr()),
                    PCWSTR(name.as_ptr()),
                    flags,
                    None,
                    Some(data.as_mut_ptr().cast()),
                    Some(&raw mut size),
                )
            };
            if status == ERROR_MORE_DATA {
                continue;
            }
            if absent(status) {
                return Ok(None);
            }
            if status != ERROR_SUCCESS {
                return Err(os_error(status));
            }
            data.truncate(size as usize);
            return Ok(Some(data));
        }
        Err(io::Error::other("the registry value keeps changing"))
    }

    fn set_raw(key: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> io::Result<()> {
        let key = wide(key);
        let name = wide(name);
        let mut handle = HKEY::default();
        // SAFETY: `key` is a NUL-terminated UTF-16 buffer that outlives the call; `handle`
        // is a local the call writes the opened key to.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(key.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &raw mut handle,
                None,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(os_error(status));
        }
        // SAFETY: `handle` was opened above with `KEY_WRITE`; `name` is NUL-terminated and
        // `data` is a valid slice for the call's duration.
        let status =
            unsafe { RegSetValueExW(handle, PCWSTR(name.as_ptr()), None, kind, Some(data)) };
        // SAFETY: `handle` was opened above and is closed once, here.
        let _ = unsafe { RegCloseKey(handle) };
        if status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(os_error(status))
        }
    }

    impl Registry for SystemRegistry {
        fn get_string(&self, key: &str, name: &str) -> io::Result<Option<String>> {
            let Some(bytes) = get_raw(key, name, RRF_RT_REG_SZ)? else {
                return Ok(None);
            };
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            let end = units
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(units.len());
            String::from_utf16(&units[..end])
                .map(Some)
                .map_err(|_| wrong_type())
        }

        fn set_string(&self, key: &str, name: &str, value: &str) -> io::Result<()> {
            let bytes: Vec<u8> = wide(value).into_iter().flat_map(u16::to_le_bytes).collect();
            set_raw(key, name, REG_SZ, &bytes)
        }

        fn get_binary(&self, key: &str, name: &str) -> io::Result<Option<Vec<u8>>> {
            get_raw(key, name, RRF_RT_REG_BINARY)
        }

        fn set_binary(&self, key: &str, name: &str, value: &[u8]) -> io::Result<()> {
            set_raw(key, name, REG_BINARY, value)
        }

        fn delete_value(&self, key: &str, name: &str) -> io::Result<()> {
            let key = wide(key);
            let name = wide(name);
            // SAFETY: both are NUL-terminated UTF-16 buffers that outlive the call.
            let status = unsafe {
                RegDeleteKeyValueW(
                    HKEY_CURRENT_USER,
                    PCWSTR(key.as_ptr()),
                    PCWSTR(name.as_ptr()),
                )
            };
            if status == ERROR_SUCCESS || absent(status) {
                Ok(())
            } else {
                Err(os_error(status))
            }
        }

        fn get_dword(&self, key: &str, name: &str) -> io::Result<Option<u32>> {
            let Some(bytes) = get_raw(key, name, RRF_RT_REG_DWORD)? else {
                return Ok(None);
            };
            let bytes: [u8; 4] = bytes.as_slice().try_into().map_err(|_| wrong_type())?;
            Ok(Some(u32::from_le_bytes(bytes)))
        }
    }
}
