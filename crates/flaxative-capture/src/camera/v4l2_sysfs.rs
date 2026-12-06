//! The cameras of a Linux machine, read from sysfs without opening a device (Camera spec
//! §7.2, §13.1; *spikes §1*).
//!
//! Every V4L2 device node has a directory `sys/class/video4linux/<node>` with a `name` (the
//! driver's name for the device, the product string for a USB camera) and an `index` (the
//! node's number among the nodes of the same physical device). A UVC camera registers two
//! nodes since Linux 4.16: the video capture node with index 0 and a metadata capture node
//! with index 1. So the capture node of each camera is its `video<N>` node with index 0.
//! Sub-device (`v4l-subdev<N>`), VBI, radio, software-radio and touch nodes live in the same
//! class directory under other prefixes and are never listed.
//!
//! `/dev/v4l/by-id/<id>` is udev's stable name of a USB node (vendor, product and serial),
//! a symbolic link to `../../video<N>`; it survives re-plugging into another port, so it is
//! the camera's id where it exists (Camera spec §5.2). It carries a serial number: log it only
//! as a short hash (§13.5).
//!
//! Everything here is pure over a root directory (`/` on a real machine, a temporary tree in
//! tests): it reads directory entries, small attribute files and symbolic links, and never
//! opens anything under `dev/`.

use std::fs;
use std::path::{Path, PathBuf};

/// One `video<N>` entry of `sys/class/video4linux`, listed or not: what the probe prints so
/// that Charles's output can answer spec §19 Q4.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SysfsNode {
    /// `video<N>`.
    pub node: String,
    /// `N`.
    pub number: u32,
    /// The `name` attribute, cleaned ([`clean_name`]); empty when unreadable.
    pub name: String,
    /// The `index` attribute; `None` when missing or unreadable.
    pub index: Option<u32>,
}

impl SysfsNode {
    /// Whether this node is a camera's capture node: index 0, or no index attribute at all
    /// (kernels without it have one node per device).
    #[must_use]
    pub fn is_capture(&self) -> bool {
        self.index.unwrap_or(0) == 0
    }
}

/// Every `video<N>` node under `root/sys/class/video4linux`, by `N`. Empty when the
/// directory does not exist (no V4L2 in the kernel, a container).
#[must_use]
pub fn nodes(root: &Path) -> Vec<SysfsNode> {
    let Ok(entries) = fs::read_dir(root.join(CLASS_DIR)) else {
        return Vec::new();
    };
    let mut nodes: Vec<SysfsNode> = entries
        .flatten()
        .filter_map(|entry| {
            let node = entry.file_name().to_str()?.to_string();
            let number = node_number(&node)?;
            let dir = entry.path();
            let name = fs::read_to_string(dir.join("name"))
                .map(|raw| clean_name(&raw))
                .unwrap_or_default();
            let index = fs::read_to_string(dir.join("index"))
                .ok()
                .and_then(|raw| raw.trim().parse().ok());
            Some(SysfsNode {
                node,
                number,
                name,
                index,
            })
        })
        .collect();
    nodes.sort_by_key(|node| node.number);
    nodes
}

/// The cameras: `(name, node, by_id)` for every capture node ([`SysfsNode::is_capture`]) by
/// node number, where `node` is `root/dev/video<N>` and `by_id` the `root/dev/v4l/by-id`
/// link that points at it, if any. Opens nothing.
#[must_use]
pub fn list(root: &Path) -> Vec<(String, PathBuf, Option<PathBuf>)> {
    let links = by_id_links(root);
    nodes(root)
        .into_iter()
        .filter(SysfsNode::is_capture)
        .map(|node| {
            let by_id = links
                .iter()
                .find(|(target, _)| *target == node.node)
                .map(|(_, link)| link.clone());
            (node.name, root.join("dev").join(&node.node), by_id)
        })
        .collect()
}

/// A device name as sysfs gives it, made presentable: surrounding whitespace, NULs and
/// control characters removed, and the UVC driver's `"<product>: <product, truncated>"`
/// form reduced to the product. Empty stays empty (the caller substitutes "Camera").
#[must_use]
pub fn clean_name(raw: &str) -> String {
    let printable: String = raw
        .chars()
        .map(|c| if c == '\t' || c == '\n' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    let name = printable.trim();
    if let Some((product, repeat)) = name.split_once(": ") {
        let repeat = repeat.trim();
        if !repeat.is_empty() && product.starts_with(repeat) {
            return product.trim().to_string();
        }
    }
    name.to_string()
}

const CLASS_DIR: &str = "sys/class/video4linux";
const BY_ID_DIR: &str = "dev/v4l/by-id";

/// `N` of a `video<N>` entry; `None` for any other entry of the class directory.
fn node_number(entry: &str) -> Option<u32> {
    let digits = entry.strip_prefix("video")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// `(target node, link)` for every link of `root/dev/v4l/by-id` whose target is a
/// `video<N>` name, by link name. Reads the links; follows none.
fn by_id_links(root: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(root.join(BY_ID_DIR)) else {
        return Vec::new();
    };
    let mut links: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let link = entry.path();
            let target = fs::read_link(&link).ok()?;
            let node = target.file_name()?.to_str()?.to_string();
            node_number(&node)?;
            Some((node, link))
        })
        .collect();
    links.sort_by(|a, b| a.1.cmp(&b.1));
    links
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// A sysfs class entry `video<n>` (or another prefix) with its attributes.
    fn class_node(root: &Path, dir: &str, name: Option<&str>, index: Option<&str>) {
        let path = root.join("sys/class/video4linux").join(dir);
        fs::create_dir_all(&path).unwrap();
        if let Some(name) = name {
            fs::write(path.join("name"), name).unwrap();
        }
        if let Some(index) = index {
            fs::write(path.join("index"), index).unwrap();
        }
        fs::write(path.join("dev"), "81:0\n").unwrap();
    }

    fn by_id(root: &Path, link: &str, target: &str) {
        let dir = root.join("dev/v4l/by-id");
        fs::create_dir_all(&dir).unwrap();
        symlink(target, dir.join(link)).unwrap();
    }

    /// A UVC camera (capture node and metadata node, both with by-id links), a
    /// v4l2loopback device (index 0, no by-id) and a sub-device.
    fn machine() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        class_node(r, "video0", Some("USB Camera\n"), Some("0\n"));
        class_node(r, "video1", Some("USB Camera\n"), Some("1\n"));
        class_node(
            r,
            "video10",
            Some("Dummy video device (0x0000)\n"),
            Some("0\n"),
        );
        class_node(r, "v4l-subdev0", Some("ov5640 1-003c\n"), None);
        by_id(r, "usb-0000_USB_Camera_SN1-video-index0", "../../video0");
        by_id(r, "usb-0000_USB_Camera_SN1-video-index1", "../../video1");
        root
    }

    #[test]
    fn sysfs_lists_capture_nodes_only() {
        let root = machine();
        let r = root.path();
        assert_eq!(
            list(r),
            vec![
                (
                    "USB Camera".to_string(),
                    r.join("dev/video0"),
                    Some(r.join("dev/v4l/by-id/usb-0000_USB_Camera_SN1-video-index0")),
                ),
                (
                    "Dummy video device (0x0000)".to_string(),
                    r.join("dev/video10"),
                    None,
                ),
            ]
        );
        // The probe's view: every video node, the metadata node marked as not a capture node,
        // the sub-device absent.
        let all = nodes(r);
        let names: Vec<(&str, bool)> = all
            .iter()
            .map(|n| (n.node.as_str(), n.is_capture()))
            .collect();
        assert_eq!(
            names,
            vec![("video0", true), ("video1", false), ("video10", true)]
        );
    }

    #[test]
    fn nodes_are_ordered_by_number_and_tolerate_missing_attributes() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        class_node(r, "video12", Some("B"), Some("0"));
        class_node(r, "video2", None, None);
        class_node(r, "video3", Some("C"), Some("garbage"));
        class_node(r, "videox", Some("not a node"), Some("0"));
        let all = nodes(r);
        assert_eq!(
            all,
            vec![
                SysfsNode {
                    node: "video2".into(),
                    number: 2,
                    name: String::new(),
                    index: None,
                },
                SysfsNode {
                    node: "video3".into(),
                    number: 3,
                    name: "C".into(),
                    index: None,
                },
                SysfsNode {
                    node: "video12".into(),
                    number: 12,
                    name: "B".into(),
                    index: Some(0),
                },
            ]
        );
        assert_eq!(list(r).len(), 3);
    }

    #[test]
    fn by_id_link_to_another_node_or_dangling_is_ignored() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        class_node(r, "video4", Some("Cam"), Some("0"));
        by_id(r, "usb-other-video-index0", "../../video40");
        by_id(r, "usb-cam-video-index0", "../../video4");
        assert_eq!(
            list(r),
            vec![(
                "Cam".to_string(),
                r.join("dev/video4"),
                Some(r.join("dev/v4l/by-id/usb-cam-video-index0")),
            )]
        );
    }

    #[test]
    fn sysfs_missing_dir_is_empty() {
        let root = tempfile::tempdir().unwrap();
        assert!(list(root.path()).is_empty());
        assert!(nodes(root.path()).is_empty());
        assert!(list(&root.path().join("does-not-exist")).is_empty());
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(
            clean_name("C922 Pro Stream Webcam\n"),
            "C922 Pro Stream Webcam"
        );
        assert_eq!(clean_name("  Cam\0\0"), "Cam");
        assert_eq!(clean_name("Bad\u{7}Name\t"), "BadName");
        // The UVC driver's "<product>: <product truncated to fit 31 bytes>".
        assert_eq!(
            clean_name("Integrated Camera: Integrated C"),
            "Integrated Camera"
        );
        assert_eq!(clean_name("HD Webcam: HD Webcam"), "HD Webcam");
        // A colon that is not that form stays.
        assert_eq!(clean_name("Cam Link 4K: Video"), "Cam Link 4K: Video");
        assert_eq!(clean_name("\n"), "");
    }
}
