//! Which audio input belongs to the same physical device as a video device (capture card
//! spec §5.1): a capture card's sound arrives as a USB audio input next to its video node,
//! and a device share's sound is that input, found here, or none.
//!
//! Opens nothing: on Linux it compares id strings, then reads directory entries, small
//! attribute files and symbolic links under `sys/` (and the `dev/v4l/by-id` link the
//! listing already reads); on Windows it asks the configuration manager for the devices'
//! container ids, which reads the device tree and opens no device.
//!
//! | OS | Rule | Fallback |
//! |---|---|---|
//! | Linux | udev names both halves of a USB device from one string: the video id `…/by-id/usb-<vendor>_<model>[_<serial>]-video-index<N>` pairs with the input `pipewire:alsa_input.usb-<same string>-…` | sysfs: the USB device above `sys/class/video4linux/video<N>/device` is the one above `sys/class/sound/card<M>/device`, and the input is that card's ALSA id (`alsa:…CARD=<id>…`) |
//! | Windows | the video device and the audio endpoint have the same `ContainerId` ([`ContainerIds`]); the computer's own container never pairs (it holds every built-in device) | the input whose name contains the video device's name ("Digital Audio Interface (USB Video)") |
//!
//! Two inputs that match: the first in the list's order. A PCIe card has no USB parent and,
//! usually, no pair: the user picks the input.

use super::CameraDevice;

/// The id of the input in `inputs` (`(id, name)`, as the audio device list gives them) that
/// belongs to the same physical device as `video`, by this OS's rules; `None` when none
/// does (and on other systems). Opens nothing.
#[must_use]
pub fn paired_input(video: &CameraDevice, inputs: &[(String, String)]) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        paired_input_linux(std::path::Path::new("/"), video, inputs)
    }
    #[cfg(windows)]
    {
        paired_input_windows(&win::SystemContainers, video, inputs)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = (video, inputs);
        None
    }
}

/// Linux's rules over the machine whose file system is at `root` (`/` for this one): the
/// udev string, then the USB device in sysfs. Reads entries, attributes and links; opens
/// nothing under `dev/`.
#[cfg(target_os = "linux")]
#[must_use]
pub fn paired_input_linux(
    root: &std::path::Path,
    video: &CameraDevice,
    inputs: &[(String, String)],
) -> Option<String> {
    pair_by_udev_string(&video.id, inputs).or_else(|| sysfs::pair(root, &video.id, inputs))
}

/// The ids of the sound cards on the USB device of the video device `video_id`, under the
/// file system at `root` (Linux; the probe's `pair` prints them). Empty when the device is
/// not on USB or has no sound card. Opens nothing.
#[cfg(target_os = "linux")]
#[must_use]
pub fn usb_sound_cards(root: &std::path::Path, video_id: &str) -> Vec<String> {
    sysfs::usb_device_of_video(root, video_id)
        .map(|usb| sysfs::cards_on(root, &usb))
        .unwrap_or_default()
}

/// The udev rule alone (Linux): the first input whose PipeWire node name is
/// `alsa_input.<key>-…`, where `<key>` is [`udev_key`] of `video_id`.
#[must_use]
pub fn pair_by_udev_string(video_id: &str, inputs: &[(String, String)]) -> Option<String> {
    let key = udev_key(video_id)?;
    inputs
        .iter()
        .find(|(id, _)| {
            id.strip_prefix("pipewire:alsa_input.")
                .and_then(|node| node.strip_prefix(key))
                .is_some_and(|rest| rest.starts_with('-'))
        })
        .map(|(id, _)| id.clone())
}

/// `usb-<vendor>_<model>[_<serial>]` of a `…/by-id/usb-…-video-index<N>` video id: the string
/// udev builds both halves of a USB device's names from. `None` for any other id (a node
/// without a by-id link, a Windows id). It may carry the device's serial number: never log
/// it (spec §8.5).
#[must_use]
pub fn udev_key(video_id: &str) -> Option<&str> {
    let name = video_id.rsplit('/').next()?;
    let (key, index) = name.rsplit_once("-video-index")?;
    let numbered = !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit());
    (numbered && key.len() > "usb-".len() && key.starts_with("usb-")).then_some(key)
}

/// The name rule alone (Windows' fallback): the first input whose name contains the video
/// device's name, ignoring case. An empty name pairs with nothing.
#[must_use]
pub fn pair_by_name(video: &CameraDevice, inputs: &[(String, String)]) -> Option<String> {
    let name = video.name.trim().to_lowercase();
    if name.is_empty() {
        return None;
    }
    inputs
        .iter()
        .find(|(_, input)| input.to_lowercase().contains(&name))
        .map(|(id, _)| id.clone())
}

/// The container id of a device (Windows' `DEVPKEY_Device_ContainerId`): every function of
/// one physical device (its video source and its audio endpoints) has the same one. Behind a
/// trait so that the rule is tested on every OS ([`MemoryContainers`]); the system's is
/// Windows only.
pub trait ContainerIds {
    /// The container of the video device with this id (a symbolic link on Windows).
    fn of_video(&self, video_id: &str) -> Option<String>;
    /// The container of the audio input with this id (`wasapi:<endpoint id>` on Windows).
    fn of_input(&self, input_id: &str) -> Option<String>;
}

/// The container id every built-in device of a Windows computer has (the computer itself):
/// never a pair, or an integrated webcam would pair with the built-in microphone.
pub const SYSTEM_CONTAINER: &str = "00000000-0000-0000-FFFF-FFFFFFFFFFFF";

/// [`ContainerIds`] from two tables, for tests.
#[derive(Clone, Debug, Default)]
pub struct MemoryContainers {
    /// `(video id, container)`.
    pub videos: Vec<(String, String)>,
    /// `(input id, container)`.
    pub inputs: Vec<(String, String)>,
}

impl ContainerIds for MemoryContainers {
    fn of_video(&self, video_id: &str) -> Option<String> {
        lookup(&self.videos, video_id)
    }

    fn of_input(&self, input_id: &str) -> Option<String> {
        lookup(&self.inputs, input_id)
    }
}

fn lookup(table: &[(String, String)], id: &str) -> Option<String> {
    table
        .iter()
        .find(|(key, _)| key == id)
        .map(|(_, container)| container.clone())
}

/// Windows' rules over `containers`: the same container id, then [`pair_by_name`].
#[must_use]
pub fn paired_input_windows(
    containers: &dyn ContainerIds,
    video: &CameraDevice,
    inputs: &[(String, String)],
) -> Option<String> {
    let by_container = containers
        .of_video(&video.id)
        .filter(|container| is_device_container(container))
        .and_then(|container| {
            inputs.iter().find(|(id, _)| {
                containers
                    .of_input(id)
                    .is_some_and(|input| input.eq_ignore_ascii_case(&container))
            })
        });
    match by_container {
        Some((id, _)) => Some(id.clone()),
        None => pair_by_name(video, inputs),
    }
}

/// Whether a container id names one physical device: not the computer's own container
/// ([`SYSTEM_CONTAINER`]) and not the nil GUID.
fn is_device_container(container: &str) -> bool {
    let container = container.trim_matches(['{', '}']);
    !container.eq_ignore_ascii_case(SYSTEM_CONTAINER)
        && !container.eq_ignore_ascii_case("00000000-0000-0000-0000-000000000000")
}

/// The sysfs rule (Linux): the USB device above the video node is the one above a sound
/// card, and the input is that card's ALSA device.
#[cfg(target_os = "linux")]
mod sysfs {
    use std::fs;
    use std::path::{Path, PathBuf};

    pub(super) fn pair(root: &Path, video_id: &str, inputs: &[(String, String)]) -> Option<String> {
        let usb = usb_device_of_video(root, video_id)?;
        let cards = cards_on(root, &usb);
        inputs
            .iter()
            .find(|(id, _)| alsa_card(id).is_some_and(|card| cards.iter().any(|c| c == card)))
            .map(|(id, _)| id.clone())
    }

    /// The USB device directory above the video node of `video_id` (a `…/by-id/…` link, whose
    /// target is read without following it, or a `…/video<N>` node path).
    pub(super) fn usb_device_of_video(root: &Path, video_id: &str) -> Option<PathBuf> {
        let path = Path::new(video_id);
        let mut node = path.file_name()?.to_str()?.to_string();
        if !is_video_node(&node) {
            node = fs::read_link(path).ok()?.file_name()?.to_str()?.to_string();
            if !is_video_node(&node) {
                return None;
            }
        }
        usb_device(
            root,
            &root.join("sys/class/video4linux").join(node).join("device"),
        )
    }

    /// The `id`s of the sound cards whose USB device is `usb`.
    pub(super) fn cards_on(root: &Path, usb: &Path) -> Vec<String> {
        let Ok(entries) = fs::read_dir(root.join("sys/class/sound")) else {
            return Vec::new();
        };
        let mut cards: Vec<(u32, String)> = entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name();
                let number: u32 = name.to_str()?.strip_prefix("card")?.parse().ok()?;
                let dir = entry.path();
                if usb_device(root, &dir.join("device"))?.as_path() != usb {
                    return None;
                }
                let id = fs::read_to_string(dir.join("id")).ok()?.trim().to_string();
                (!id.is_empty()).then_some((number, id))
            })
            .collect();
        cards.sort();
        cards.into_iter().map(|(_, id)| id).collect()
    }

    fn is_video_node(name: &str) -> bool {
        name.strip_prefix("video")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    }

    /// The first directory at or above where `device` (a sysfs `device` link) leads that is a
    /// USB device (it has `idVendor`), inside `root/sys`.
    fn usb_device(root: &Path, device: &Path) -> Option<PathBuf> {
        let sys = fs::canonicalize(root.join("sys")).ok()?;
        let mut dir = fs::canonicalize(device).ok()?;
        while dir.starts_with(&sys) && dir != sys {
            if dir.join("idVendor").is_file() {
                return Some(dir);
            }
            if !dir.pop() {
                break;
            }
        }
        None
    }

    /// The card id of an ALSA input id (`alsa:sysdefault:CARD=<id>`, `alsa:hw:CARD=<id>,DEV=0`).
    fn alsa_card(input_id: &str) -> Option<&str> {
        let device = input_id.strip_prefix("alsa:")?;
        let (_, card) = device.split_once("CARD=")?;
        let card = card.split(',').next()?;
        (!card.is_empty()).then_some(card)
    }
}

/// The configuration manager's container ids (Windows): `DEVPKEY_Device_ContainerId` of
/// the device node behind a video source's symbolic link and behind an audio endpoint.
/// Reads the device tree; opens no device. Compiled and linted on the Windows runner only.
#[cfg(windows)]
pub mod win {
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_DevNode_PropertyW, CM_Get_Device_Interface_PropertyW, CM_LOCATE_DEVNODE_NORMAL,
        CM_Locate_DevNodeW, CR_SUCCESS,
    };
    use windows::Win32::Devices::Properties::{
        DEVPKEY_Device_ContainerId, DEVPKEY_Device_InstanceId, DEVPROP_TYPE_GUID,
        DEVPROP_TYPE_STRING, DEVPROPTYPE,
    };
    use windows::core::{GUID, PCWSTR};

    use super::ContainerIds;

    /// The system's [`ContainerIds`].
    #[derive(Clone, Copy, Debug, Default)]
    pub struct SystemContainers;

    impl ContainerIds for SystemContainers {
        fn of_video(&self, video_id: &str) -> Option<String> {
            let instance = interface_instance(video_id)?;
            container(&instance).map(|guid| format!("{guid:?}"))
        }

        fn of_input(&self, input_id: &str) -> Option<String> {
            // `cpal` names a WASAPI endpoint `wasapi:<endpoint id>`; the endpoint's device
            // node is `SWD\MMDEVAPI\<endpoint id>`.
            let endpoint = input_id.strip_prefix("wasapi:")?;
            let instance = wide(&format!("SWD\\MMDEVAPI\\{endpoint}"));
            container(&instance).map(|guid| format!("{guid:?}"))
        }
    }

    /// `text` as a NUL-terminated UTF-16 string.
    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// The device instance id (NUL-terminated UTF-16) of the device interface `link`.
    fn interface_instance(link: &str) -> Option<Vec<u16>> {
        let link = wide(link);
        let mut kind = DEVPROPTYPE::default();
        let mut buffer = vec![0u16; 512];
        let mut size = (buffer.len() * 2) as u32;
        // SAFETY: `link` is NUL-terminated and outlives the call; `buffer` is writable for
        // `size` bytes; `kind` and `size` are valid for writes.
        let result = unsafe {
            CM_Get_Device_Interface_PropertyW(
                PCWSTR(link.as_ptr()),
                &DEVPKEY_Device_InstanceId,
                &mut kind,
                Some(buffer.as_mut_ptr().cast::<u8>()),
                &mut size,
                0,
            )
        };
        if result != CR_SUCCESS || kind != DEVPROP_TYPE_STRING {
            return None;
        }
        buffer.truncate((size as usize / 2).min(buffer.len()));
        if buffer.last() != Some(&0) {
            buffer.push(0);
        }
        Some(buffer)
    }

    /// The container id of the device node `instance` (NUL-terminated UTF-16).
    fn container(instance: &[u16]) -> Option<GUID> {
        if instance.last() != Some(&0) {
            return None;
        }
        let mut node = 0u32;
        // SAFETY: `instance` is NUL-terminated and outlives the call; `node` is valid for
        // writes.
        let result = unsafe {
            CM_Locate_DevNodeW(
                &mut node,
                PCWSTR(instance.as_ptr()),
                CM_LOCATE_DEVNODE_NORMAL,
            )
        };
        if result != CR_SUCCESS {
            return None;
        }
        let mut kind = DEVPROPTYPE::default();
        let mut guid = GUID::zeroed();
        let mut size = std::mem::size_of::<GUID>() as u32;
        // SAFETY: `guid` is writable for `size` bytes (one GUID); `kind` and `size` are
        // valid for writes.
        let result = unsafe {
            CM_Get_DevNode_PropertyW(
                node,
                &DEVPKEY_Device_ContainerId,
                &mut kind,
                Some((&raw mut guid).cast::<u8>()),
                &mut size,
                0,
            )
        };
        (result == CR_SUCCESS && kind == DEVPROP_TYPE_GUID).then_some(guid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str, name: &str) -> CameraDevice {
        CameraDevice {
            id: id.into(),
            name: name.into(),
        }
    }

    fn inputs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(id, name)| ((*id).to_string(), (*name).to_string()))
            .collect()
    }

    #[test]
    fn udev_key_of_by_id_paths() {
        assert_eq!(
            udev_key("/dev/v4l/by-id/usb-MACROSILICON_USB3.0_Video_26241327-video-index0"),
            Some("usb-MACROSILICON_USB3.0_Video_26241327")
        );
        assert_eq!(
            udev_key("/dev/v4l/by-id/usb-Elgato_Game_Capture_HD60_X-video-index2"),
            Some("usb-Elgato_Game_Capture_HD60_X")
        );
        assert_eq!(udev_key("/dev/video0"), None);
        assert_eq!(
            udev_key("/dev/v4l/by-id/pci-0000_01_00.0-video-index0"),
            None
        );
        assert_eq!(udev_key("/dev/v4l/by-id/usb-Cam-video-indexA"), None);
        assert_eq!(
            udev_key(r"\\?\usb#vid_534d&pid_2109&mi_00#{e5323777}\global"),
            None
        );
        assert_eq!(udev_key(""), None);
    }

    #[test]
    fn pair_by_udev_string() {
        let list = inputs(&[
            (
                "pipewire:alsa_input.pci-0000_00_1f.3.analog-stereo",
                "Built-in Audio",
            ),
            (
                "pipewire:alsa_input.usb-MACROSILICON_USB3.0_Video_26241327-02.analog-stereo",
                "USB3.0 Video Analog Stereo",
            ),
            (
                "pipewire:alsa_input.usb-MACROSILICON_USB3.0_Video_26241327_2-02.analog-stereo",
                "Another card whose serial extends this one's",
            ),
        ]);
        // With a serial.
        assert_eq!(
            super::pair_by_udev_string(
                "/dev/v4l/by-id/usb-MACROSILICON_USB3.0_Video_26241327-video-index0",
                &list
            )
            .as_deref(),
            Some("pipewire:alsa_input.usb-MACROSILICON_USB3.0_Video_26241327-02.analog-stereo")
        );
        // Without a serial; and two identical cards: the first input in list order.
        let list = inputs(&[
            (
                "pipewire:alsa_input.usb-Generic_USB_Video-02.mono-fallback",
                "first",
            ),
            (
                "pipewire:alsa_input.usb-Generic_USB_Video-02.mono-fallback.2",
                "second",
            ),
            (
                "pipewire:alsa_output.usb-Generic_USB_Video-02.analog-stereo",
                "not an input",
            ),
        ]);
        assert_eq!(
            super::pair_by_udev_string("/dev/v4l/by-id/usb-Generic_USB_Video-video-index0", &list)
                .as_deref(),
            Some("pipewire:alsa_input.usb-Generic_USB_Video-02.mono-fallback")
        );
        // A prefix of another device's string does not pair.
        let list = inputs(&[(
            "pipewire:alsa_input.usb-Generic_USB_Video_Pro-02.analog-stereo",
            "Pro",
        )]);
        assert_eq!(
            super::pair_by_udev_string("/dev/v4l/by-id/usb-Generic_USB_Video-video-index0", &list),
            None
        );
        // A node without a by-id link has no key.
        assert_eq!(super::pair_by_udev_string("/dev/video0", &list), None);
    }

    #[test]
    fn pair_by_name_on_windows_ids() {
        let usb_video = video(
            r"\\?\usb#vid_534d&pid_2109&mi_00#7&1&0&0000#{e5323777}\global",
            "USB Video",
        );
        let list = inputs(&[
            (
                "wasapi:{0.0.1.00000000}.{11111111-0000-0000-0000-000000000000}",
                "Microphone (Realtek(R) Audio)",
            ),
            (
                "wasapi:{0.0.1.00000000}.{22222222-0000-0000-0000-000000000000}",
                "Digital Audio Interface (USB Video)",
            ),
            (
                "wasapi:{0.0.1.00000000}.{33333333-0000-0000-0000-000000000000}",
                "Digital Audio Interface (2- USB Video)",
            ),
        ]);
        assert_eq!(
            pair_by_name(&usb_video, &list).as_deref(),
            Some("wasapi:{0.0.1.00000000}.{22222222-0000-0000-0000-000000000000}")
        );
        // Ignoring case.
        assert!(pair_by_name(&video("x", "usb video"), &list).is_some());
        // No name, no pair; a name nothing contains, no pair.
        assert_eq!(pair_by_name(&video("x", ""), &list), None);
        assert_eq!(pair_by_name(&video("x", "  "), &list), None);
        assert_eq!(pair_by_name(&video("x", "Cam Link 4K"), &list), None);
        // Without containers, Windows' rules fall back on the name.
        assert_eq!(
            paired_input_windows(&MemoryContainers::default(), &usb_video, &list),
            pair_by_name(&usb_video, &list)
        );
    }

    #[test]
    fn pair_by_container_id_first() {
        let card = video(
            r"\\?\usb#vid_0fd9&pid_0066#card#{e5323777}\global",
            "Game Capture HD60 S",
        );
        let list = inputs(&[
            ("wasapi:mic", "Microphone (Realtek(R) Audio)"),
            ("wasapi:card", "Line (Game Capture HD60 S Audio)"),
            ("wasapi:card-by-name", "Game Capture HD60 S"),
        ]);
        let containers = MemoryContainers {
            videos: vec![(
                card.id.clone(),
                "8D1FE0A4-1F6C-5D3A-9C4C-6E2B7A1E0F11".into(),
            )],
            inputs: vec![
                ("wasapi:mic".into(), SYSTEM_CONTAINER.into()),
                // Compared without regard to case.
                (
                    "wasapi:card".into(),
                    "8d1fe0a4-1f6c-5d3a-9c4c-6e2b7a1e0f11".into(),
                ),
            ],
        };
        assert_eq!(
            paired_input_windows(&containers, &card, &list).as_deref(),
            Some("wasapi:card")
        );
        // The computer's own container pairs nothing: an integrated webcam and the
        // built-in microphone share it.
        let webcam = video("webcam", "Integrated Camera");
        let containers = MemoryContainers {
            videos: vec![("webcam".into(), SYSTEM_CONTAINER.into())],
            inputs: vec![("wasapi:mic".into(), SYSTEM_CONTAINER.into())],
        };
        assert_eq!(paired_input_windows(&containers, &webcam, &list), None);
        let nil = "00000000-0000-0000-0000-000000000000";
        let containers = MemoryContainers {
            videos: vec![("webcam".into(), nil.into())],
            inputs: vec![("wasapi:mic".into(), nil.into())],
        };
        assert_eq!(paired_input_windows(&containers, &webcam, &list), None);
    }

    #[cfg(target_os = "linux")]
    mod sysfs {
        use std::fs;
        use std::os::unix::fs::symlink;

        use super::*;

        /// A machine with a USB capture card on `usb3/3-2` (video node `video2`, sound card
        /// `card2` with id `MS2130`), a webcam on `usb1/1-4` (`video0`, `card1` `Webcam`), the
        /// motherboard's sound (`card0` `PCH`, on PCI) and a PCIe capture card (`video4`, no
        /// sound card).
        fn machine() -> tempfile::TempDir {
            let root = tempfile::tempdir().unwrap();
            let r = root.path();
            let usb = |device: &str| {
                let dir = r.join("sys/devices/pci0000:00/0000:00:14.0").join(device);
                fs::create_dir_all(&dir).unwrap();
                fs::write(dir.join("idVendor"), "345f\n").unwrap();
            };
            usb("usb3");
            usb("usb3/3-2");
            usb("usb1");
            usb("usb1/1-4");
            // `class` holds links to the function's own directory, under its interface.
            let class = |class: &str, entry: &str, device: &str, attrs: &[(&str, &str)]| {
                let function = r.join("sys/devices").join(device).join(class).join(entry);
                fs::create_dir_all(&function).unwrap();
                for (name, value) in attrs {
                    fs::write(function.join(name), value).unwrap();
                }
                let link_dir = r.join("sys/class").join(class);
                fs::create_dir_all(&link_dir).unwrap();
                symlink(&function, link_dir.join(entry)).unwrap();
                // `device` points at the interface (or PCI function) above it.
                symlink(r.join("sys/devices").join(device), function.join("device")).unwrap();
            };
            class(
                "video4linux",
                "video2",
                "pci0000:00/0000:00:14.0/usb3/3-2/3-2:1.0",
                &[("name", "USB3.0 Video\n"), ("index", "0\n")],
            );
            class(
                "sound",
                "card2",
                "pci0000:00/0000:00:14.0/usb3/3-2/3-2:1.3",
                &[("id", "MS2130\n")],
            );
            class(
                "video4linux",
                "video0",
                "pci0000:00/0000:00:14.0/usb1/1-4/1-4:1.0",
                &[("name", "Integrated Camera\n"), ("index", "0\n")],
            );
            class(
                "sound",
                "card1",
                "pci0000:00/0000:00:14.0/usb1/1-4/1-4:1.2",
                &[("id", "Webcam\n")],
            );
            class(
                "sound",
                "card0",
                "pci0000:00/0000:00:1f.3",
                &[("id", "PCH\n")],
            );
            class(
                "video4linux",
                "video4",
                "pci0000:00/0000:00:1c.0/0000:03:00.0",
                &[("name", "Magewell Pro Capture\n"), ("index", "0\n")],
            );
            let by_id = r.join("dev/v4l/by-id");
            fs::create_dir_all(&by_id).unwrap();
            symlink(
                "../../video2",
                by_id.join("usb-MACROSILICON_USB3.0_Video-video-index0"),
            )
            .unwrap();
            root
        }

        fn alsa_inputs() -> Vec<(String, String)> {
            inputs(&[
                ("alsa:default", "Default"),
                ("alsa:sysdefault:CARD=PCH", "HDA Intel PCH"),
                ("alsa:sysdefault:CARD=Webcam", "Webcam"),
                ("alsa:sysdefault:CARD=MS2130", "MS2130"),
                ("alsa:hw:CARD=MS2130,DEV=0", "MS2130, USB Audio"),
            ])
        }

        #[test]
        fn pair_by_sysfs_parent() {
            let root = machine();
            let r = root.path();
            let by_id = r.join("dev/v4l/by-id/usb-MACROSILICON_USB3.0_Video-video-index0");
            let card = video(by_id.to_str().unwrap(), "USB3.0 Video");
            assert_eq!(
                paired_input_linux(r, &card, &alsa_inputs()).as_deref(),
                Some("alsa:sysdefault:CARD=MS2130")
            );
            // By node, without a by-id link.
            let webcam = video(r.join("dev/video0").to_str().unwrap(), "Integrated Camera");
            assert_eq!(
                paired_input_linux(r, &webcam, &alsa_inputs()).as_deref(),
                Some("alsa:sysdefault:CARD=Webcam")
            );
            // The udev rule comes first.
            let mut list = alsa_inputs();
            list.push((
                "pipewire:alsa_input.usb-MACROSILICON_USB3.0_Video-02.analog-stereo".into(),
                "USB3.0 Video".into(),
            ));
            assert_eq!(
                paired_input_linux(r, &card, &list).as_deref(),
                Some("pipewire:alsa_input.usb-MACROSILICON_USB3.0_Video-02.analog-stereo")
            );
        }

        #[test]
        fn usb_sound_cards_of_a_video_device() {
            let root = machine();
            let r = root.path();
            let by_id = r.join("dev/v4l/by-id/usb-MACROSILICON_USB3.0_Video-video-index0");
            assert_eq!(usb_sound_cards(r, by_id.to_str().unwrap()), ["MS2130"]);
            assert!(usb_sound_cards(r, r.join("dev/video4").to_str().unwrap()).is_empty());
        }

        #[test]
        fn pair_none_for_a_pci_card() {
            let root = machine();
            let r = root.path();
            let pci = video(
                r.join("dev/video4").to_str().unwrap(),
                "Magewell Pro Capture",
            );
            assert_eq!(paired_input_linux(r, &pci, &alsa_inputs()), None);
            // An unknown node and a fake id pair with nothing either.
            let gone = video(r.join("dev/video9").to_str().unwrap(), "Gone");
            assert_eq!(paired_input_linux(r, &gone, &alsa_inputs()), None);
            assert_eq!(
                paired_input_linux(r, &video("fake:card", "Fake"), &alsa_inputs()),
                None
            );
        }
    }
}
