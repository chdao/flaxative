//! DXGI adapters and H.264 encoder transforms.

use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIDevice, IDXGIFactory1,
};
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, MF_TRANSFORM_FLAGS_Attribute, MFCreateAttributes, MFMediaType_Video,
    MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_ADAPTER_LUID, MFT_ENUM_FLAG, MFT_ENUM_FLAG_ASYNCMFT,
    MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_LOCALMFT, MFT_ENUM_FLAG_SORTANDFILTER,
    MFT_ENUM_FLAG_SYNCMFT, MFT_ENUM_HARDWARE_VENDOR_ID_Attribute, MFT_FRIENDLY_NAME_Attribute,
    MFT_REGISTER_TYPE_INFO, MFTEnum2, MFTEnumEx, MFVideoFormat_H264,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::core::{GUID, Interface, PWSTR};

use super::Context;
use super::com::Apartment;
use crate::{Adapter, MfError, TransformInfo};

/// A NUL-terminated UTF-16 buffer as text.
pub(crate) fn text(wide: &[u16]) -> String {
    let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

/// A user-mode driver version as DXGI packs it: four 16-bit fields.
pub(crate) fn driver_version(packed: i64) -> String {
    let packed = packed as u64;
    format!(
        "{}.{}.{}.{}",
        packed >> 48,
        (packed >> 32) & 0xffff,
        (packed >> 16) & 0xffff,
        packed & 0xffff
    )
}

pub(crate) fn adapters() -> Vec<Adapter> {
    // SAFETY: plain DXGI enumeration; every out-value is owned by the call's result.
    let factory: IDXGIFactory1 = match unsafe { CreateDXGIFactory1() } {
        Ok(factory) => factory,
        Err(error) => {
            tracing::info!(%error, "voice: no DXGI factory");
            return Vec::new();
        }
    };
    let mut found = Vec::new();
    for index in 0.. {
        // SAFETY: as above; DXGI_ERROR_NOT_FOUND ends the list.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        // SAFETY: as above.
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        let mut outputs = Vec::new();
        for output in 0.. {
            // SAFETY: as above.
            let Ok(output) = (unsafe { adapter.EnumOutputs(output) }) else {
                break;
            };
            // SAFETY: as above.
            if let Ok(desc) = unsafe { output.GetDesc() } {
                outputs.push(text(&desc.DeviceName));
            }
        }
        // The documented way to read the user-mode driver's version: "interface not
        // supported" except for IDXGIDevice, which answers it.
        // SAFETY: a GUID that lives across the call.
        let driver = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }
            .ok()
            .map(driver_version);
        found.push(Adapter {
            luid: (u64::from(desc.AdapterLuid.HighPart as u32) << 32)
                | u64::from(desc.AdapterLuid.LowPart),
            vendor: desc.VendorId,
            device: desc.DeviceId,
            name: text(&desc.Description).trim().to_owned(),
            software: desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0,
            outputs,
            driver_version: driver,
            dedicated_memory: desc.DedicatedVideoMemory as u64,
        });
    }
    found
}

/// A string attribute of an activation object.
pub(crate) fn string_attribute(activate: &IMFActivate, key: &GUID) -> Option<String> {
    let mut text = PWSTR::null();
    let mut length = 0u32;
    // SAFETY: the string MediaFoundation allocates is read and freed here.
    unsafe {
        activate
            .GetAllocatedString(key, &mut text, &mut length)
            .ok()?;
        let value = text.to_string().ok();
        CoTaskMemFree(Some(text.0.cast_const().cast()));
        value
    }
}

/// The friendly name of a transform.
pub(crate) fn friendly_name(activate: &IMFActivate) -> String {
    string_attribute(activate, &MFT_FRIENDLY_NAME_Attribute)
        .unwrap_or_else(|| "unnamed H.264 encoder MFT".to_owned())
}

/// The H.264 encoder transforms of `flags`, best first: of the adapter `luid` (`MFTEnum2`,
/// which requires `MFT_ENUM_FLAG_HARDWARE` with a LUID) or of any (`MFTEnumEx`).
/// MediaFoundation must be started on this thread.
pub(crate) fn activates(
    luid: Option<u64>,
    flags: MFT_ENUM_FLAG,
) -> Result<Vec<IMFActivate>, MfError> {
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let mut raw: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: the out-pointers are valid; the array MediaFoundation allocates is read once and
    // freed with CoTaskMemFree, its entries moved out first. The attribute store lives across
    // the call.
    unsafe {
        match luid {
            Some(luid) => {
                let mut attributes = None;
                MFCreateAttributes(&mut attributes, 1).context("MFCreateAttributes")?;
                let attributes = attributes.ok_or(MfError::NotFound(String::new()))?;
                attributes
                    .SetBlob(&MFT_ENUM_ADAPTER_LUID, &luid.to_le_bytes())
                    .context("adapter LUID")?;
                MFTEnum2(
                    MFT_CATEGORY_VIDEO_ENCODER,
                    flags,
                    None,
                    Some(&output),
                    &attributes,
                    &mut raw,
                    &mut count,
                )
                .context("MFTEnum2")?;
            }
            None => {
                MFTEnumEx(
                    MFT_CATEGORY_VIDEO_ENCODER,
                    flags,
                    None,
                    Some(&output),
                    &mut raw,
                    &mut count,
                )
                .context("MFTEnumEx")?;
            }
        }
        if raw.is_null() {
            return Ok(Vec::new());
        }
        let entries = std::slice::from_raw_parts_mut(raw, count as usize);
        let found = entries.iter_mut().filter_map(Option::take).collect();
        CoTaskMemFree(Some(raw.cast_const().cast()));
        Ok(found)
    }
}

/// The flags hardware transforms are listed with.
pub(crate) fn hardware_flags() -> MFT_ENUM_FLAG {
    MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER
}

/// The flags software (synchronous, in-process) transforms are listed with.
pub(crate) fn software_flags() -> MFT_ENUM_FLAG {
    MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT | MFT_ENUM_FLAG_SORTANDFILTER
}

fn info_of(activate: &IMFActivate, luid: Option<u64>) -> TransformInfo {
    // SAFETY: a plain attribute read.
    let flags = unsafe { activate.GetUINT32(&MF_TRANSFORM_FLAGS_Attribute) }.unwrap_or(0);
    TransformInfo {
        name: friendly_name(activate),
        vendor: string_attribute(activate, &MFT_ENUM_HARDWARE_VENDOR_ID_Attribute),
        luid,
        hardware: flags & MFT_ENUM_FLAG_HARDWARE.0 as u32 != 0,
        asynchronous: flags & MFT_ENUM_FLAG_ASYNCMFT.0 as u32 != 0,
    }
}

pub(crate) fn transforms(luids: &[u64], software: bool) -> Vec<TransformInfo> {
    let _apartment = match Apartment::enter() {
        Ok(apartment) => apartment,
        Err(error) => {
            tracing::info!(%error, "voice: MediaFoundation is not available");
            return Vec::new();
        }
    };
    let mut found = Vec::new();
    for &luid in luids {
        match activates(Some(luid), hardware_flags()) {
            Ok(list) => found.extend(list.iter().map(|activate| {
                let mut info = info_of(activate, Some(luid));
                // Listed as hardware by MFTEnum2 whatever its flags attribute says.
                info.hardware = true;
                info
            })),
            Err(error) => tracing::info!(
                %error,
                luid = format!("{luid:016x}"),
                "voice: no encoder transforms listed for the adapter"
            ),
        }
    }
    if found.is_empty() {
        match activates(None, hardware_flags()) {
            Ok(list) => found.extend(list.iter().map(|activate| {
                let mut info = info_of(activate, None);
                info.hardware = true;
                info
            })),
            Err(error) => tracing::info!(%error, "voice: no hardware encoder transforms"),
        }
    }
    if software {
        match activates(None, software_flags()) {
            Ok(list) => found.extend(list.iter().map(|activate| info_of(activate, None))),
            Err(error) => tracing::info!(%error, "voice: no software encoder transforms"),
        }
    }
    found
}
