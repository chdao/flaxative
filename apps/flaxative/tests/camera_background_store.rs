//! The store of custom camera backgrounds (camera backgrounds plan Task 9; spec §7, §12, Review
//! Focus 4): `camera_backgrounds_rt::BackgroundStore` in a temporary directory, with PNG,
//! JPEG, GIF and WebP bytes made by `image` here, and MP4 clips of flat colours made with the
//! playback tests' encoder (plan Task 13). No network, no camera, no picture of anyone.
//! The store in the running client (thumbnails on the bus, a custom background in the room) is
//! tested in `camera_backgrounds.rs`, with its test camera.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::time::{Duration, Instant};

use flaxative::camera_backgrounds_rt::{
    BackgroundStore, INDEX_FILE, MAX_VIDEO_DURATION, Sniffed, THUMBNAIL_SIZE, VideoBackground,
    check, sniff, video_players_open,
};
use flaxative::upload_rt::PastedImages;
use flaxative_camera_fx::Planes;
use flaxative_camera_fx::background::BackgroundSource;
use flaxative_core::chat::port::FileSource;
use flaxative_core::voice::camera::backgrounds::{
    BackgroundId, ImportFailure, MAX_BACKGROUND_BYTES, MediaKind,
};
use flaxative_media_playback::{
    MAX_PLAYERS, MemorySource, OpenOptions, PlaybackError, Player, PlayerEvent,
};
use flaxative_platform::Paths;
use image::{ImageFormat, Rgba, RgbaImage};

const NOW: u64 = 1_765_000_000_000;

fn picture(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        Rgba([(x * 7 % 256) as u8, (y * 5 % 256) as u8, 90, 255])
    })
}

fn encoded(format: ImageFormat) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    let picture = picture(64, 48);
    if format == ImageFormat::Jpeg {
        image::DynamicImage::ImageRgba8(picture)
            .to_rgb8()
            .write_to(&mut bytes, format)
            .expect("encode");
    } else {
        picture.write_to(&mut bytes, format).expect("encode");
    }
    bytes.into_inner()
}

fn png() -> Vec<u8> {
    encoded(ImageFormat::Png)
}

/// A file named `name` in `dir` holding `bytes`.
fn file(dir: &Path, name: &str, bytes: &[u8]) -> FileSource {
    let path = dir.join(name);
    fs::write(&path, bytes).expect("write");
    FileSource::Path(path)
}

struct Dirs {
    _root: tempfile::TempDir,
    store: PathBuf,
    picked: PathBuf,
}

fn dirs() -> Dirs {
    let root = tempfile::tempdir().expect("temp dir");
    let store = Paths::under(&root.path().join("home")).camera_backgrounds_dir();
    let picked = root.path().join("picked");
    fs::create_dir_all(&picked).expect("picked");
    Dirs {
        _root: root,
        store,
        picked,
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map(|read| {
            read.flatten()
                .map(|item| item.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn the_folder_is_data_not_cache() {
    let paths = Paths::under(Path::new("/root-of-test"));
    assert_eq!(
        paths.camera_backgrounds_dir(),
        paths.data_dir.join("camera-backgrounds")
    );
}

#[test]
fn sniff_decides_by_bytes() {
    assert_eq!(sniff(&png()), Some(Sniffed::Png));
    assert_eq!(sniff(&encoded(ImageFormat::Jpeg)), Some(Sniffed::Jpeg));
    assert_eq!(sniff(&encoded(ImageFormat::Gif)), Some(Sniffed::Gif));
    assert_eq!(
        sniff(&encoded(ImageFormat::WebP)),
        Some(Sniffed::WebP { animated: false })
    );
    assert_eq!(sniff(b"\0\0\0\x18ftypmp42\0\0\0\0"), Some(Sniffed::Mp4));
    assert_eq!(sniff(&[0x1A, 0x45, 0xDF, 0xA3, 0x01]), Some(Sniffed::WebM));
    assert_eq!(sniff(b"hello, this is text"), None);
    assert_eq!(sniff(b""), None);
    // A `VP8X` header with the animation flag, and an `ANMF` chunk after a plain one.
    let mut animated = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x02".to_vec();
    animated.extend_from_slice(&[0; 9]);
    assert_eq!(sniff(&animated), Some(Sniffed::WebP { animated: true }));
    let mut anmf = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\x00".to_vec();
    anmf.extend_from_slice(&[0; 9]);
    anmf.extend_from_slice(b"ANIM\x06\0\0\0\0\0\0\0\0\0ANMF\0\0\0\0");
    assert_eq!(sniff(&anmf), Some(Sniffed::WebP { animated: true }));
    // A chunk size that runs past the end ends the walk.
    let torn = b"RIFF\0\0\0\0WEBPVP8 \xff\xff\xff\xff".to_vec();
    assert_eq!(sniff(&torn), Some(Sniffed::WebP { animated: false }));
    assert_eq!(Sniffed::Gif.kind(), MediaKind::Animated);
    assert_eq!(Sniffed::Mp4.kind(), MediaKind::Video);
    assert_eq!(Sniffed::Png.kind(), MediaKind::Static);
}

#[test]
fn import_list_delete_round_trip() {
    let dirs = dirs();
    let mut store = BackgroundStore::open(dirs.store.clone());
    assert!(store.list().is_empty());
    assert!(!dirs.store.exists(), "opening writes nothing");

    let mut added = Vec::new();
    for (i, (name, format, kind)) in [
        ("a.png", ImageFormat::Png, MediaKind::Static),
        ("b.jpeg", ImageFormat::Jpeg, MediaKind::Static),
        ("c.gif", ImageFormat::Gif, MediaKind::Animated),
        ("d.webp", ImageFormat::WebP, MediaKind::Static),
    ]
    .into_iter()
    .enumerate()
    {
        let entry = store
            .import(&file(&dirs.picked, name, &encoded(format)), NOW + i as u64)
            .unwrap_or_else(|failure| panic!("{name}: {failure:?}"));
        assert_eq!(entry.kind, kind, "{name}");
        assert_eq!(entry.created_at_ms, NOW + i as u64);
        let (stored_kind, bytes) = store.bytes(&entry.id).expect("stored");
        assert_eq!(stored_kind, kind);
        assert_eq!(&*bytes, &encoded(format)[..], "a copy of the file");
        let thumbnail = store.thumbnail(&entry.id).expect("a thumbnail");
        assert_eq!((thumbnail.width, thumbnail.height), THUMBNAIL_SIZE);
        added.push(entry);
    }
    assert_eq!(store.list(), added);
    assert_eq!(
        names(&dirs.store),
        [
            INDEX_FILE.to_owned(),
            format!("{}.gif", added[2].id.0),
            format!("{}.jpg", added[1].id.0),
            format!("{}.png", added[0].id.0),
            format!("{}.webp", added[3].id.0),
        ]
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
    );

    store.delete(&added[1].id).expect("deleted");
    assert_eq!(store.list().len(), 3);
    assert!(store.bytes(&added[1].id).is_none());
    assert!(!dirs.store.join(format!("{}.jpg", added[1].id.0)).exists());
    assert_eq!(store.delete(&added[1].id), Err(()), "only once");
    // The picked files are the user's: never touched.
    assert_eq!(names(&dirs.picked).len(), 4);
}

#[test]
fn the_index_survives_a_reopen() {
    let dirs = dirs();
    let mut store = BackgroundStore::open(dirs.store.clone());
    let first = store
        .import(&file(&dirs.picked, "one.png", &png()), NOW)
        .expect("added");
    let second = store
        .import(
            &file(&dirs.picked, "two.gif", &encoded(ImageFormat::Gif)),
            NOW + 5,
        )
        .expect("added");
    drop(store);
    let reopened = BackgroundStore::open(dirs.store.clone());
    assert_eq!(reopened.list(), vec![first.clone(), second]);
    assert!(reopened.bytes(&first.id).is_some());
    let index = fs::read_to_string(dirs.store.join(INDEX_FILE)).expect("index");
    assert!(index.contains("[[background]]"), "{index}");
    assert!(index.contains("created_at_ms"), "{index}");
}

#[test]
fn a_stray_file_is_swept_and_an_entry_without_a_file_is_dropped() {
    let dirs = dirs();
    let mut store = BackgroundStore::open(dirs.store.clone());
    let kept = store
        .import(&file(&dirs.picked, "kept.png", &png()), NOW)
        .expect("added");
    let lost = store
        .import(&file(&dirs.picked, "lost.png", &png()), NOW + 1)
        .expect("added");
    drop(store);
    fs::remove_file(dirs.store.join(format!("{}.png", lost.id.0))).expect("remove");
    fs::write(dirs.store.join("stray.png"), png()).expect("stray");
    fs::write(dirs.store.join("0011223344556677.png.part"), b"half").expect("torn write");
    fs::create_dir(dirs.store.join("a-folder")).expect("folder");

    let reopened = BackgroundStore::open(dirs.store.clone());
    assert_eq!(reopened.list(), vec![kept.clone()]);
    // `names` sorts, and the random id may come before or after "a-folder".
    let mut expected = vec![
        format!("{}.png", kept.id.0),
        "a-folder".to_owned(),
        INDEX_FILE.to_owned(),
    ];
    expected.sort();
    assert_eq!(
        names(&dirs.store),
        expected,
        "strays removed, a folder left alone"
    );
    // The index no longer names the lost one.
    let index = fs::read_to_string(dirs.store.join(INDEX_FILE)).expect("index");
    assert!(!index.contains(&lost.id.0));
}

#[test]
fn a_torn_index_is_an_empty_gallery_not_a_panic() {
    for torn in [
        &b"[[background]]\nid = \"0123"[..],
        b"\xff\xfe not text",
        b"background = 3",
        b"[[background]]\nid = \"../../etc\"\ncreated_at_ms = 1\nkind = \"static\"\next = \"png\"\n",
        b"[[background]]\nid = \"0123456789abcdef\"\ncreated_at_ms = 1\nkind = \"static\"\next = \"exe\"\n",
    ] {
        let dirs = dirs();
        fs::create_dir_all(&dirs.store).expect("folder");
        fs::write(dirs.store.join(INDEX_FILE), torn).expect("index");
        fs::write(dirs.store.join("0123456789abcdef.exe"), b"x").expect("file");
        let mut store = BackgroundStore::open(dirs.store.clone());
        assert!(store.list().is_empty());
        // And it works from there.
        store
            .import(&file(&dirs.picked, "new.png", &png()), NOW)
            .expect("added after a torn index");
        assert_eq!(BackgroundStore::open(dirs.store.clone()).list().len(), 1);
    }
}

/// A PNG of `width × height` that is only its header (and the end): it says its size and
/// holds no pixel.
fn png_header(width: u32, height: u32) -> Vec<u8> {
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let mut crc_input = kind.to_vec();
        crc_input.extend_from_slice(data);
        out.extend_from_slice(&crc_input);
        out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[test]
fn import_refusals() {
    // The MP4 below is opened by a player.
    let _players = players();
    let dirs = dirs();
    let mut store = BackgroundStore::open(dirs.store.clone());

    // 10 MiB and one byte: too large, decided by its size (a sparse file, never read).
    let huge = dirs.picked.join("huge.png");
    fs::File::create(&huge)
        .and_then(|file| file.set_len(MAX_BACKGROUND_BYTES + 1))
        .expect("sparse file");
    assert_eq!(
        store.import(&FileSource::Path(huge), NOW),
        Err(ImportFailure::TooLarge)
    );
    // Exactly 10 MiB is not too large (it is refused for what it holds).
    let limit = dirs.picked.join("limit.png");
    fs::File::create(&limit)
        .and_then(|file| file.set_len(MAX_BACKGROUND_BYTES))
        .expect("sparse file");
    assert_eq!(
        store.import(&FileSource::Path(limit), NOW),
        Err(ImportFailure::Unsupported)
    );

    // Text named `.png`.
    assert_eq!(
        store.import(&file(&dirs.picked, "text.png", b"not a picture"), NOW),
        Err(ImportFailure::Unsupported)
    );
    // A truncated JPEG.
    let jpeg = encoded(ImageFormat::Jpeg);
    assert_eq!(
        store.import(&file(&dirs.picked, "cut.jpg", &jpeg[..jpeg.len() / 8]), NOW),
        Err(ImportFailure::Unsupported)
    );
    // A 20,000 × 20,000 PNG of a few bytes: refused from its header, before decoding.
    let bomb = png_header(20_000, 20_000);
    assert!(bomb.len() < 100);
    assert_eq!(
        store.import(&file(&dirs.picked, "bomb.png", &bomb), NOW),
        Err(ImportFailure::Unsupported)
    );
    // An MP4 that is a header and nothing more: it does not open.
    let mut mp4 = b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2".to_vec();
    mp4.extend_from_slice(&[0; 64]);
    assert_eq!(
        store.import(&file(&dirs.picked, "clip.mp4", &mp4), NOW),
        Err(ImportFailure::Unsupported)
    );
    // A file that is not there, a folder, and text that is no file.
    assert_eq!(
        store.import(&FileSource::Path(dirs.picked.join("missing.png")), NOW),
        Err(ImportFailure::Failed)
    );
    assert_eq!(
        store.import(&FileSource::Path(dirs.picked.clone()), NOW),
        Err(ImportFailure::Failed)
    );
    assert_eq!(
        store.import(&FileSource::Text("hello".to_owned()), NOW),
        Err(ImportFailure::Unsupported)
    );
    assert!(store.list().is_empty());
    assert!(!dirs.store.exists(), "nothing refused was written");

    // A PNG named `.txt`: the bytes decide.
    let entry = store
        .import(&file(&dirs.picked, "picture.txt", &png()), NOW)
        .expect("a PNG whatever its name");
    assert_eq!(entry.kind, MediaKind::Static);
    assert!(dirs.store.join(format!("{}.png", entry.id.0)).exists());
}

#[cfg(unix)]
#[test]
fn files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let dirs = dirs();
    let mut store = BackgroundStore::open(dirs.store.clone());
    let picked = file(&dirs.picked, "open.png", &png());
    if let FileSource::Path(path) = &picked {
        fs::set_permissions(path, fs::Permissions::from_mode(0o644)).expect("chmod");
    }
    let entry = store.import(&picked, NOW).expect("added");
    let mode = |path: PathBuf| fs::metadata(path).expect("metadata").permissions().mode() & 0o777;
    assert_eq!(mode(dirs.store.join(format!("{}.png", entry.id.0))), 0o600);
    assert_eq!(mode(dirs.store.join(INDEX_FILE)), 0o600);
    assert_eq!(mode(dirs.store.clone()), 0o700);
}

#[test]
fn ids_are_16_hex_digits() {
    let dirs = dirs();
    let mut store = BackgroundStore::open(dirs.store.clone());
    let mut ids = std::collections::BTreeSet::new();
    for i in 0..8 {
        let entry = store
            .import(&file(&dirs.picked, "same.png", &png()), NOW + i)
            .expect("added");
        assert_eq!(entry.id.0.len(), 16, "{:?}", entry.id);
        assert!(
            entry
                .id
                .0
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        ids.insert(entry.id.0);
    }
    assert_eq!(ids.len(), 8, "each import has its own id");
}

#[test]
fn delete_refuses_outside_the_folder() {
    let dirs = dirs();
    let mut store = BackgroundStore::open(dirs.store.clone());
    let entry = store
        .import(&file(&dirs.picked, "mine.png", &png()), NOW)
        .expect("added");
    // Files beside and above the folder that a crafted id could name.
    fs::write(dirs.store.join("0123456789abcdef.png"), png()).expect("beside");
    let outside = dirs.picked.join("outside.png");
    fs::write(&outside, png()).expect("outside");
    for id in [
        "../picked/outside",
        "../../picked/outside.png",
        "0123456789abcdef",
        "",
        "/etc/passwd",
        "0123456789ABCDEF",
        "index",
    ] {
        assert_eq!(
            store.delete(&BackgroundId(id.to_owned())),
            Err(()),
            "{id:?}"
        );
    }
    assert!(outside.exists());
    assert!(dirs.store.join("0123456789abcdef.png").exists());
    assert!(dirs.store.join(INDEX_FILE).exists());
    assert_eq!(store.list(), vec![entry]);
}

#[test]
fn replace_removes_the_old_one_only_after_the_new_one_is_stored() {
    let dirs = dirs();
    let mut store = BackgroundStore::open(dirs.store.clone());
    let old = store
        .import(&file(&dirs.picked, "old.png", &png()), NOW)
        .expect("added");
    // A refused file: the old one stays.
    assert_eq!(
        store.replace(&old.id, &file(&dirs.picked, "bad.png", b"text"), NOW + 1),
        Err(ImportFailure::Unsupported)
    );
    assert_eq!(store.list(), vec![old.clone()]);
    assert!(store.bytes(&old.id).is_some());
    // A good one: stored, then the old one goes.
    let (new, replaced) = store
        .replace(
            &old.id,
            &file(&dirs.picked, "new.gif", &encoded(ImageFormat::Gif)),
            NOW + 2,
        )
        .expect("replaced");
    assert!(replaced);
    assert_eq!(store.list(), vec![new.clone()]);
    assert!(store.bytes(&old.id).is_none());
    assert_eq!(
        names(&dirs.store),
        vec![format!("{}.gif", new.id.0), INDEX_FILE.to_owned()]
    );
}

#[test]
fn check_is_bounded_and_says_the_type() {
    let dirs = dirs();
    let checked = check(
        &file(&dirs.picked, "x.webp", &encoded(ImageFormat::WebP)),
        &PastedImages::default(),
    )
    .expect("ok");
    assert_eq!(checked.sniffed(), Sniffed::WebP { animated: false });
    let printed = format!("{checked:?}");
    assert!(
        !printed.contains("x.webp") && printed.contains("WebP"),
        "{printed}"
    );
}

#[test]
fn debug_holds_no_path_name_or_id() {
    let dirs = dirs();
    let mut store = BackgroundStore::open(dirs.store.clone());
    let entry = store
        .import(&file(&dirs.picked, "holiday-at-home.png", &png()), NOW)
        .expect("added");
    let printed = format!("{store:?} {entry:?} {:?}", entry.id);
    assert_eq!(format!("{store:?}"), "BackgroundStore(1 entries)");
    assert!(!printed.contains(&entry.id.0), "{printed}");
    assert!(!printed.contains("holiday"), "{printed}");
    assert!(
        !printed.contains(&dirs.store.display().to_string()),
        "{printed}"
    );
}

/// A GIF of `canvas` whose frames are each one pixel at the origin of one colour, shown for
/// their delay in centiseconds.
fn gif(canvas: (u16, u16), frames: &[(u16, [u8; 3])]) -> Vec<u8> {
    let mut out = b"GIF89a".to_vec();
    out.extend_from_slice(&canvas.0.to_le_bytes());
    out.extend_from_slice(&canvas.1.to_le_bytes());
    out.extend_from_slice(&[0x00, 0, 0]);
    for &(delay, [r, g, b]) in frames {
        out.extend_from_slice(&[0x21, 0xF9, 4, 0x00]);
        out.extend_from_slice(&delay.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&[0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0x80, r, g, b, 0, 0, 0]);
        out.extend_from_slice(&[0x02, 0x02, 0x44, 0x01, 0x00]);
    }
    out.push(0x3B);
    out
}

/// A GIF the GIF picker downloaded is kept in memory (`Desktop::keep_downloaded`, a
/// `FileSource::Clipboard` handle into `PastedImages`) and checked as a file on disk is: the
/// same size limit, before anything is decoded, then the same type and decoding checks.
#[test]
fn a_kept_file_is_checked_as_a_file_on_disk_is() {
    let pasted = PastedImages::default();
    let bytes = gif((1, 1), &[(30, [255, 0, 0]), (30, [0, 0, 255])]);
    let handle = pasted.keep(bytes.clone().into());
    let checked = check(&FileSource::Clipboard(handle), &pasted).expect("a kept GIF");
    assert_eq!(checked.sniffed(), Sniffed::Gif);
    assert_eq!(checked.sniffed().kind(), MediaKind::Animated);
    let dirs = dirs();
    let mut store = BackgroundStore::open(dirs.store.clone());
    let entry = store.add(&checked, NOW).expect("stored");
    assert_eq!(entry.kind, MediaKind::Animated);
    let thumbnail = store.thumbnail(&entry.id).expect("a thumbnail");
    assert_eq!((thumbnail.width, thumbnail.height), THUMBNAIL_SIZE);
    assert_eq!(
        names(&dirs.store),
        vec![format!("{}.gif", entry.id.0), INDEX_FILE.to_owned()]
    );

    // A handle no longer kept (or never kept) fails.
    pasted.forget(handle);
    assert!(matches!(
        check(&FileSource::Clipboard(handle), &pasted),
        Err(ImportFailure::Failed)
    ));
    assert!(matches!(
        check(&FileSource::Clipboard(u64::MAX), &pasted),
        Err(ImportFailure::Failed)
    ));

    // Over 10 MiB is too large, whatever it holds, and is not decoded: a GIF header followed
    // by bytes that would not decode is "too large", not "unsupported".
    let mut huge = bytes[..13].to_vec();
    huge.resize(usize::try_from(MAX_BACKGROUND_BYTES).expect("fits") + 1, 0);
    let huge = pasted.keep(huge.into());
    assert!(matches!(
        check(&FileSource::Clipboard(huge), &pasted),
        Err(ImportFailure::TooLarge)
    ));
    // At the limit it is read, and then it does not decode.
    let mut limit = bytes[..13].to_vec();
    limit.resize(usize::try_from(MAX_BACKGROUND_BYTES).expect("fits"), 0);
    let limit = pasted.keep(limit.into());
    assert!(matches!(
        check(&FileSource::Clipboard(limit), &pasted),
        Err(ImportFailure::Unsupported)
    ));
    // Text is still no picture.
    assert!(matches!(
        check(&FileSource::Text("GIF89a".to_owned()), &pasted),
        Err(ImportFailure::Unsupported)
    ));
}

#[test]
fn an_animated_gif_is_imported_with_its_first_frame_as_thumbnail() {
    let dirs = dirs();
    let mut store = BackgroundStore::open(dirs.store.clone());
    let bytes = gif((1, 1), &[(30, [255, 0, 0]), (30, [0, 0, 255])]);
    let entry = store
        .import(&file(&dirs.picked, "red-blue.gif", &bytes), NOW)
        .expect("imported");
    assert_eq!(entry.kind, MediaKind::Animated);
    let thumbnail = store.thumbnail(&entry.id).expect("a thumbnail");
    assert_eq!((thumbnail.width, thumbnail.height), THUMBNAIL_SIZE);
    let luma = match &thumbnail.data {
        flaxative_video::FrameData::I420 { y, .. } => y.first().copied(),
        _ => None,
    };
    assert!(
        luma.is_some_and(|y| (76..=88).contains(&y)),
        "the first frame (red): {luma:?}"
    );

    // A canvas too large by its header, a GIF with no frame, and one cut before its first
    // frame ends are unsupported.
    for (name, bytes) in [
        ("huge.gif", gif((8193, 1), &[(2, [1, 2, 3])])),
        ("empty.gif", gif((4, 4), &[])),
        ("cut.gif", gif((1, 1), &[(2, [1, 2, 3])])[..30].to_vec()),
    ] {
        assert_eq!(
            store.import(&file(&dirs.picked, name, &bytes), NOW),
            Err(ImportFailure::Unsupported),
            "{name}"
        );
    }
    assert_eq!(store.list().len(), 1);
}

// --- Video backgrounds (camera backgrounds plan Task 13) --------------------------------------

#[allow(dead_code)]
#[path = "../../../crates/flaxative-media-playback/tests/support/clips.rs"]
mod clips;

/// Players are limited per process (`MAX_PLAYERS`): the tests that open one (a video's import
/// opens one too) run one at a time.
fn players() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Red and blue in BT.601 limited range (Y, Cb, Cr).
const RED: [u8; 3] = [81, 90, 240];
const BLUE: [u8; 3] = [41, 240, 110];
const RED_LUMA: std::ops::RangeInclusive<u8> = 74..=88;

/// An MP4 of `frames` red frames at 30 frames a second, 64 × 36, without sound.
fn red_mp4(frames: u32) -> Vec<u8> {
    clips::make_flat_segments(64, 36, 30, &[(frames, RED)])
}

/// The playback tests' WebM: VP9 and Opus, one second of `testsrc2` at 64 × 64.
fn webm() -> Vec<u8> {
    include_bytes!("../../../crates/flaxative-media-playback/tests/fixtures/vp9_opus_64x64.webm")
        .to_vec()
}

fn first_luma(frame: &flaxative_video::VideoFrame) -> Option<u8> {
    match &frame.data {
        flaxative_video::FrameData::I420 { y, .. } => y.first().copied(),
        _ => None,
    }
}

/// Asks `source` for frames of 160 × 90 until `want` accepts one, at most `limit`.
fn frame_until(
    source: &mut dyn BackgroundSource,
    limit: Duration,
    mut want: impl FnMut(Option<&Planes>) -> bool,
) -> bool {
    let until = Instant::now() + limit;
    let start = Instant::now();
    while Instant::now() < until {
        let planes = source.frame(start.elapsed(), 160, 90);
        if want(planes.as_ref()) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// Waits until no video background's player is open (another test's may be closing).
fn no_video_players() -> bool {
    let until = Instant::now() + Duration::from_secs(10);
    while video_players_open() != 0 {
        if Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

#[test]
fn an_mp4_is_imported_as_video_with_a_thumbnail() {
    let _players = players();
    let dirs = dirs();
    let mut store = BackgroundStore::open(dirs.store.clone());
    let checked = check(
        &file(&dirs.picked, "clip.mp4", &red_mp4(15)),
        &PastedImages::default(),
    )
    .expect("checked");
    assert_eq!(checked.sniffed(), Sniffed::Mp4);
    // A name that says nothing: the bytes decide.
    let entry = store
        .import(&file(&dirs.picked, "clip.bin", &red_mp4(15)), NOW)
        .expect("imported");
    assert_eq!(entry.kind, MediaKind::Video);
    assert!(dirs.store.join(format!("{}.mp4", entry.id.0)).exists());
    let thumbnail = store.thumbnail(&entry.id).expect("a thumbnail");
    assert_eq!((thumbnail.width, thumbnail.height), THUMBNAIL_SIZE);
    let luma = first_luma(&thumbnail);
    assert!(
        luma.is_some_and(|y| RED_LUMA.contains(&y)),
        "the first frame (red): {luma:?}"
    );
    // The import's player is closed once it is checked; it was never a background's.
    assert_eq!(video_players_open(), 0);
    let (kind, bytes) = store.bytes(&entry.id).expect("the stored bytes");
    assert_eq!(kind, MediaKind::Video);
    assert_eq!(&bytes[..], &red_mp4(15)[..]);
}

#[test]
fn a_webm_is_imported_as_video() {
    let _players = players();
    let dirs = dirs();
    let mut store = BackgroundStore::open(dirs.store.clone());
    let entry = store
        .import(&file(&dirs.picked, "clip.webm", &webm()), NOW)
        .expect("imported");
    assert_eq!(entry.kind, MediaKind::Video);
    assert!(dirs.store.join(format!("{}.webm", entry.id.0)).exists());
    let thumbnail = store.thumbnail(&entry.id).expect("a thumbnail");
    assert_eq!((thumbnail.width, thumbnail.height), THUMBNAIL_SIZE);
}

#[test]
fn a_61_second_video_is_unsupported() {
    let _players = players();
    let dirs = dirs();
    let mut store = BackgroundStore::open(dirs.store.clone());
    assert_eq!(MAX_VIDEO_DURATION, Duration::from_secs(60));
    // Two frames a second, tiny: 61 s and 59 s.
    let long = clips::make_flat_segments(16, 16, 2, &[(122, RED)]);
    assert_eq!(
        store.import(&file(&dirs.picked, "long.mp4", &long), NOW),
        Err(ImportFailure::Unsupported)
    );
    let short = clips::make_flat_segments(16, 16, 2, &[(118, RED)]);
    let entry = store
        .import(&file(&dirs.picked, "short.mp4", &short), NOW)
        .expect("59 s is a background");
    assert_eq!(entry.kind, MediaKind::Video);
    assert_eq!(store.list().len(), 1);
}

#[test]
fn a_truncated_mp4_is_unsupported() {
    let _players = players();
    let dirs = dirs();
    let mut store = BackgroundStore::open(dirs.store.clone());
    // The muxer writes the index last: cut, the file has none.
    let whole = red_mp4(30);
    for cut in [whole.len() / 2, 40, 12] {
        assert_eq!(
            store.import(&file(&dirs.picked, "cut.mp4", &whole[..cut]), NOW),
            Err(ImportFailure::Unsupported),
            "cut at {cut}"
        );
    }
    // A WebM cut short of its first frame.
    let webm = webm();
    assert_eq!(
        store.import(&file(&dirs.picked, "cut.webm", &webm[..200]), NOW),
        Err(ImportFailure::Unsupported)
    );
    assert!(store.list().is_empty());
    assert_eq!(video_players_open(), 0);
}

#[test]
fn a_video_background_plays_and_loops() {
    let _players = players();
    assert!(no_video_players());
    // Red for 300 ms, blue for 300 ms.
    let clip = clips::make_flat_segments(64, 36, 30, &[(9, RED), (9, BLUE)]);
    let mut video = VideoBackground::open(clip.into());
    assert!(video.is_playing());
    assert_eq!(video_players_open(), 1);
    let luma = |planes: Option<&Planes>| planes.and_then(|planes| planes.y().first().copied());
    // The first picture is waited for: the first frame asked for has it.
    let first = video.frame(Duration::ZERO, 160, 90);
    assert!(first.is_some(), "the first frame is waited for");
    let size = first
        .as_ref()
        .map(|planes| (planes.width(), planes.height()));
    assert_eq!(size, Some((160, 90)), "covering the camera's frame");
    for (range, what) in [
        (RED_LUMA, "red"),
        (35..=47, "blue"),
        (RED_LUMA, "red again (the loop)"),
    ] {
        assert!(
            frame_until(&mut video, Duration::from_secs(10), |planes| {
                luma(planes).is_some_and(|y| range.contains(&y))
            }),
            "{what}"
        );
    }
    drop(video);
    assert_eq!(video_players_open(), 0, "dropped, the player is closed");
}

#[test]
fn no_audio_is_opened() {
    let _players = players();
    assert!(no_video_players());
    // A clip with a tone: played without an `AudioOut`, its pictures follow the wall clock.
    let clip = clips::make_clip(clips::ClipSpec {
        audio_hz: Some(48_000),
        ..clips::ClipSpec::video(64, 36, 30, 30)
    });
    let mut video = VideoBackground::open(clip.into());
    assert!(!video.plays_sound(), "a video background is never heard");
    let mut seen: Vec<Planes> = Vec::new();
    assert!(
        frame_until(&mut video, Duration::from_secs(10), |planes| {
            if let Some(planes) = planes
                && !seen.contains(planes)
            {
                seen.push(planes.clone());
            }
            seen.len() >= 3
        }),
        "the pictures move on without sound: {} seen",
        seen.len()
    );
}

#[test]
fn a_video_that_stops_decoding_is_unavailable_not_raw() {
    let _players = players();
    assert!(no_video_players());
    // Its index is whole (at the front) but its data is cut: it plays what is there, then the
    // player fails. Long enough (720 frames at 120 a second) that the player's read-ahead
    // (256 packets) reaches the cut only once it plays.
    let whole = clips::faststart(&clips::make_clip(clips::ClipSpec::video(64, 36, 120, 720)));
    let mdat = whole
        .windows(4)
        .position(|window| window == b"mdat")
        .expect("the data box");
    let cut = &whole[..mdat + (whole.len() - mdat) / 2];
    let mut video = VideoBackground::open(Arc::from(cut));
    assert!(
        frame_until(&mut video, Duration::from_secs(10), |planes| planes
            .is_some()),
        "it plays the start"
    );
    assert!(
        frame_until(&mut video, Duration::from_secs(10), |planes| planes
            .is_none()),
        "then gives no picture: the effect blurs the whole frame (spec §5.5)"
    );
    assert!(!video.is_playing());
    assert_eq!(video_players_open(), 0, "the failed player is closed");
    for _ in 0..10 {
        assert!(video.frame(Duration::ZERO, 160, 90).is_none(), "for good");
    }
}

#[test]
fn the_background_counts_as_one_player() {
    let _players = players();
    assert!(no_video_players());
    let clip: Arc<[u8]> = red_mp4(15).into();
    let open = || {
        let (events_tx, events) = mpsc::channel();
        let player = Player::open(
            Arc::new(MemorySource(Arc::clone(&clip))),
            OpenOptions::default(),
            Box::new(|_| {}),
            None,
            events_tx,
        );
        (player, events)
    };
    let opened = |events: &mpsc::Receiver<PlayerEvent>| loop {
        match events.recv_timeout(Duration::from_secs(10)) {
            Ok(PlayerEvent::Opened(_)) => return Ok(()),
            Ok(PlayerEvent::Error(error)) => return Err(error),
            Ok(_) => {}
            Err(_) => panic!("no answer from the player"),
        }
    };
    // Message videos playing: all the players but one.
    let mut others = Vec::new();
    for _ in 0..MAX_PLAYERS - 1 {
        let (player, events) = open();
        opened(&events).expect("a message video opens");
        others.push(player);
    }
    // The background still opens.
    let mut video = VideoBackground::open(Arc::clone(&clip));
    assert!(
        video.frame(Duration::ZERO, 160, 90).is_some(),
        "the background plays"
    );
    // One more message video is refused, as without a background.
    let (refused, events) = open();
    assert_eq!(
        opened(&events),
        Err(PlaybackError::Unsupported("too many players".into()))
    );
    drop(refused);
    // With every player taken, a background fails closed (no picture), and an import says to
    // try again.
    drop(video);
    let (last, events) = open();
    opened(&events).expect("the background's place is free again");
    others.push(last);
    let mut refused_background = VideoBackground::open(Arc::clone(&clip));
    let picture = refused_background.frame(Duration::ZERO, 160, 90);
    assert!(picture.is_none(), "no player: no picture");
    assert!(!refused_background.is_playing());
    let dirs = dirs();
    assert_eq!(
        check(
            &file(&dirs.picked, "clip.mp4", &clip),
            &PastedImages::default()
        )
        .map(|checked| checked.sniffed()),
        Err(ImportFailure::Failed)
    );
    drop(others);
}
