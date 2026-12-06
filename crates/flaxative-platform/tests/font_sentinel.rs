//! The name fonts' crash sentinel (hostile-server review of member cosmetics, finding 2): a
//! font handed to the UI is recorded by its hash before iced registers it; when the run ends
//! without `end_run_cleanly`, the next run refuses that font, so a font that crashes the client
//! when a name is drawn cannot crash it at every start.
//!
//! Every server here is local (wiremock); nothing names the live instance.

use flaxative_platform::cosmetic_fonts::{FontRefusal, FontSentinel};
use flaxative_platform::images::{DEFAULT_MAX_MEM_BYTES, ImageCache, ImageCacheError};
use flaxative_platform::media_source::MediaHttp;
use flaxative_ui::images::{ImageLoader, RestrictedBytes, RestrictedKind};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[path = "common/sfnt.rs"]
#[allow(
    dead_code,
    reason = "the font validation tests use more of the helpers"
)]
mod sfnt;

const ROUTE: &str = "/media/cosmetic-fonts/1/aa.ttf";
const OTHER_ROUTE: &str = "/media/cosmetic-fonts/1/bb.otf";

async fn media_with_font() -> MockServer {
    let media = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(ROUTE))
        .respond_with(ResponseTemplate::new(200).set_body_raw(sfnt::fixture(sfnt::TTF), "font/ttf"))
        .mount(&media)
        .await;
    media
}

fn font_url(media: &MockServer) -> Url {
    Url::parse(&format!("{}{ROUTE}", media.uri())).expect("url")
}

/// One run: a cache with the sentinel in `dir`.
fn run(dir: &tempfile::TempDir, media: &MockServer) -> (ImageCache, MediaHttp) {
    let http = MediaHttp::new();
    let cache =
        ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http).with_font_sentinel();
    http.set_media_hosts([&Url::parse(&format!("{}/media/", media.uri())).expect("url")]);
    (cache, http)
}

async fn load(cache: &ImageCache, media: &MockServer) -> Result<[u8; 32], ImageCacheError> {
    match cache
        .get_restricted(&font_url(media), RestrictedKind::Font)
        .await?
    {
        RestrictedBytes::Font(font) => Ok(font.hash),
        RestrictedBytes::Image(_) => panic!("an image for a font"),
    }
}

fn hex(hash: &[u8; 32]) -> String {
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The sentinel's line for `hash` after `strikes` unclean runs that used it.
fn line(hash: &[u8; 32], strikes: u32) -> String {
    format!("{} {strikes}", hex(hash))
}

/// The media origin of `media`, as the loader names it (`Url::origin`).
fn media_origin(media: &MockServer) -> String {
    font_url(media).origin().ascii_serialization()
}

/// The sentinel's line for the media origin `origin` after `strikes` unclean runs that used
/// its fonts: the SHA-256 of the origin, never the origin itself.
fn origin_line(origin: &str, strikes: u32) -> String {
    use sha2::Digest as _;
    let hash: [u8; 32] = sha2::Sha256::digest(origin.as_bytes()).into();
    format!("origin {} {strikes}", hex(&hash))
}

#[tokio::test]
async fn one_unclean_run_does_not_hide_a_font_and_a_second_does() {
    let media = media_with_font().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let sentinel = dir.path().join(FontSentinel::FILE_NAME);
    let origin = media_origin(&media);

    // Run 1 uses the font, then ends without a clean exit (a power cut, a crash, a kill).
    let (first, _http) = run(&dir, &media);
    let hash = load(&first, &media).await.expect("the font");
    let written = std::fs::read_to_string(&sentinel).expect("the sentinel is written");
    // Only the content hash and the origin's hash, with their counts: no URL, host or name.
    assert_eq!(
        written,
        format!("{}\n{}\n", line(&hash, 1), origin_line(&origin, 1)),
        "{written:?}"
    );
    assert!(!written.contains("127.0.0.1"), "{written:?}");
    drop(first);

    // Run 2 still uses it (one unclean end hides nothing), and records the second strike.
    let (second, _http) = run(&dir, &media);
    assert_eq!(load(&second, &media).await.expect("the font"), hash);
    let written = std::fs::read_to_string(&sentinel).expect("the sentinel is written");
    assert_eq!(
        written,
        format!("{}\n{}\n", line(&hash, 2), origin_line(&origin, 2)),
        "{written:?}"
    );
    drop(second);

    // Run 3 refuses it, through the loader too, as final; and ends cleanly.
    let (third, _http) = run(&dir, &media);
    assert_eq!(third.fonts_held_back(), 2, "the font and its origin");
    let result = load(&third, &media).await;
    assert!(
        matches!(
            result,
            Err(ImageCacheError::FontRefused(FontRefusal::CrashedLastRun))
        ),
        "{result:?}"
    );
    let loader: &dyn ImageLoader = &third;
    let error = loader
        .load_restricted(font_url(&media), RestrictedKind::Font)
        .await
        .expect_err("refused");
    assert!(error.is_refused(), "{error:?}");
    assert!(error.is_held_back_after_crashes(), "{error:?}");
    loader.end_run_cleanly();
    drop(third);

    // A clean run in which it was held back says nothing about the font: run 4 still holds
    // it back (second re-check, should-fix 5).
    let (fourth, _http) = run(&dir, &media);
    assert_eq!(fourth.fonts_held_back(), 2);
    assert!(load(&fourth, &media).await.is_err());
}

#[tokio::test]
async fn an_unclean_run_without_the_font_keeps_its_count() {
    let media = media_with_font().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (first, _http) = run(&dir, &media);
    let hash = load(&first, &media).await.expect("the font");
    drop(first);
    // Run 2 never draws it, and ends badly too.
    let (second, _http) = run(&dir, &media);
    drop(second);
    // Run 3 uses it: its second unclean end with it in use.
    let (third, _http) = run(&dir, &media);
    assert_eq!(load(&third, &media).await.expect("the font"), hash);
    let written = std::fs::read_to_string(dir.path().join(FontSentinel::FILE_NAME))
        .expect("the sentinel is written");
    assert!(written.contains(&line(&hash, 2)), "{written:?}");
}

/// Second re-check, should-fix 5: an instance that serves its bad font under a new URL with
/// one changed byte every session gives a new hash every run; its media origin is counted
/// all the same, and after two unclean ends all its name fonts are held back.
#[tokio::test]
async fn rotating_hashes_hold_back_their_origin() {
    let media = MockServer::start().await;
    for (route, name) in [(ROUTE, sfnt::TTF), (OTHER_ROUTE, sfnt::OTF)] {
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(ResponseTemplate::new(200).set_body_raw(sfnt::fixture(name), "font/ttf"))
            .mount(&media)
            .await;
    }
    let dir = tempfile::tempdir().expect("temp dir");
    let other = Url::parse(&format!("{}{OTHER_ROUTE}", media.uri())).expect("url");
    // Run 1 crashes with the first font, run 2 with the other one: no hash is counted twice.
    let (first, _http) = run(&dir, &media);
    let one = load(&first, &media).await.expect("the font");
    drop(first);
    let (second, _http) = run(&dir, &media);
    let two = match second
        .get_restricted(&other, RestrictedKind::Font)
        .await
        .expect("the other font")
    {
        RestrictedBytes::Font(font) => font.hash,
        RestrictedBytes::Image(_) => panic!("an image for a font"),
    };
    assert_ne!(one, two);
    drop(second);
    // Run 3 holds back every font of that origin, whatever its hash.
    let (third, _http) = run(&dir, &media);
    let sentinel = FontSentinel::open(dir.path());
    assert!(sentinel.is_origin_quarantined(&media_origin(&media)));
    assert!(!sentinel.is_font_quarantined(&one));
    assert!(!sentinel.is_font_quarantined(&two));
    assert!(sentinel.is_quarantined(&[7; 32], &media_origin(&media)));
    assert!(!sentinel.is_quarantined(&[7; 32], "https://media.elsewhere.example"));
    drop(sentinel);
    let result = third.get_restricted(&other, RestrictedKind::Font).await;
    assert!(
        matches!(
            result,
            Err(ImageCacheError::FontRefused(FontRefusal::CrashedLastRun))
        ),
        "{result:?}"
    );
}

#[tokio::test]
async fn a_bad_exit_while_held_back_keeps_the_font_out() {
    let media = media_with_font().await;
    let dir = tempfile::tempdir().expect("temp dir");
    for _ in 0..2 {
        let (crashed, _http) = run(&dir, &media);
        load(&crashed, &media).await.expect("the font");
        drop(crashed);
    }
    // Run 3 refuses it and ends badly too (for another reason).
    let (third, _http) = run(&dir, &media);
    assert!(load(&third, &media).await.is_err());
    drop(third);
    // So run 4 still refuses it.
    let (fourth, _http) = run(&dir, &media);
    assert!(load(&fourth, &media).await.is_err());
}

/// A clean exit with the font in use takes back its count; after
/// `FontSentinel::FORGET_AFTER` (3) of them in a row nothing is left (cosmetics re-check 3,
/// finding 4: one clean exit no longer erases a key).
#[tokio::test]
async fn clean_exits_with_the_font_in_use_leave_nothing_behind() {
    let media = media_with_font().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join(FontSentinel::FILE_NAME);
    let mut hash = None;
    for clean in 1..=FontSentinel::FORGET_AFTER {
        let (cache, _http) = run(&dir, &media);
        hash = Some(load(&cache, &media).await.expect("the font"));
        cache.end_run_cleanly();
        drop(cache);
        let left = std::fs::read_to_string(&file).unwrap_or_default();
        if clean < FontSentinel::FORGET_AFTER {
            let hash = hash.expect("a hash");
            assert!(
                left.contains(&format!("{} 0 0 0 {clean}", hex(&hash))),
                "after {clean} clean exits: {left:?}"
            );
        } else {
            assert!(!file.exists(), "forgotten: {left:?}");
        }
    }
    let (again, _http) = run(&dir, &media);
    assert_eq!(
        load(&again, &media).await.expect("the font"),
        hash.expect("a hash")
    );
}

/// A font that ends the process while it is validated (a stack overflow, an aborted
/// allocation: no `catch_unwind` sees them) is counted like one that crashes it when drawn:
/// the loader records it before it validates it (cosmetics re-check 3, finding 4). Here the
/// validation refuses the bytes; that it was recorded first shows in the file, and after two
/// runs that ended badly with it the font is refused without being validated again.
#[tokio::test]
async fn a_font_is_recorded_before_it_is_validated() {
    let media = MockServer::start().await;
    let bytes = b"not a font, but the validation has to read it".to_vec();
    Mock::given(method("GET"))
        .and(path(ROUTE))
        .respond_with(ResponseTemplate::new(200).set_body_raw(bytes.clone(), "font/ttf"))
        .mount(&media)
        .await;
    let hash: [u8; 32] = {
        use sha2::Digest as _;
        sha2::Sha256::digest(&bytes).into()
    };
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join(FontSentinel::FILE_NAME);
    for unclean in 1..=2 {
        let (cache, _http) = run(&dir, &media);
        let result = load(&cache, &media).await;
        assert!(
            matches!(
                result,
                Err(ImageCacheError::FontRefused(FontRefusal::BadMagic))
            ),
            "{result:?}"
        );
        assert_eq!(cache.fonts_validated(), 1);
        let written = std::fs::read_to_string(&file).expect("recorded before validation");
        assert!(written.contains(&line(&hash, unclean)), "{written:?}");
        drop(cache); // the process ended while it validated
    }
    let (third, _http) = run(&dir, &media);
    let result = load(&third, &media).await;
    assert!(
        matches!(
            result,
            Err(ImageCacheError::FontRefused(FontRefusal::CrashedLastRun))
        ),
        "{result:?}"
    );
    assert_eq!(third.fonts_validated(), 0, "not validated again");
}

#[tokio::test]
async fn without_the_sentinel_nothing_is_written() {
    let media = media_with_font().await;
    let dir = tempfile::tempdir().expect("temp dir");
    let http = MediaHttp::new();
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
    http.set_media_hosts([&Url::parse(&format!("{}/media/", media.uri())).expect("url")]);
    load(&cache, &media).await.expect("the font");
    assert!(!dir.path().join(FontSentinel::FILE_NAME).exists());
}

#[test]
fn a_damaged_sentinel_is_read_leniently() {
    let dir = tempfile::tempdir().expect("temp dir");
    let twice = [0xab_u8; 32];
    let once = [0xcd_u8; 32];
    // A bare hash (an older client's line) counts once.
    let text = format!(
        "not a hash\n{} 2\n\u{0}zz\n{}\n{} x\n{}",
        hex(&twice),
        hex(&once),
        hex(&[0xef; 32]),
        "f".repeat(70)
    );
    std::fs::write(dir.path().join(FontSentinel::FILE_NAME), text).expect("write");
    let sentinel = FontSentinel::open(dir.path());
    assert!(sentinel.is_font_quarantined(&twice));
    assert!(!sentinel.is_font_quarantined(&once));
    assert!(!sentinel.is_font_quarantined(&[0xef; 32]));
    assert!(!sentinel.is_font_quarantined(&[0; 32]));
    assert_eq!(sentinel.held_back(), 1);
}

#[test]
fn records_from_many_threads_all_reach_the_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    let sentinel = std::sync::Arc::new(FontSentinel::open(dir.path()));
    let threads: Vec<_> = (0..16u8)
        .map(|thread| {
            let sentinel = std::sync::Arc::clone(&sentinel);
            std::thread::spawn(move || {
                for index in 0..8u8 {
                    let mut hash = [0_u8; 32];
                    hash[0] = thread;
                    hash[1] = index;
                    sentinel.record(&hash, "https://media.example");
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().expect("thread");
    }
    let written = std::fs::read_to_string(dir.path().join(FontSentinel::FILE_NAME))
        .expect("the sentinel is written");
    // The 128 fonts and their one origin.
    assert_eq!(written.lines().count(), 129, "{written}");
    let leftovers: Vec<_> = std::fs::read_dir(dir.path())
        .expect("dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name())
        .filter(|name| name != FontSentinel::FILE_NAME)
        .collect();
    assert!(leftovers.is_empty(), "temporary files left: {leftovers:?}");
}

#[test]
fn past_the_bound_the_oldest_entry_goes() {
    let dir = tempfile::tempdir().expect("temp dir");
    let sentinel = FontSentinel::open(dir.path());
    let hash = |index: usize| {
        let mut hash = [0_u8; 32];
        hash[..8].copy_from_slice(&(index as u64).to_le_bytes());
        hash
    };
    for index in 0..=FontSentinel::MAX_ENTRIES {
        sentinel.record(&hash(index), "https://media.example");
    }
    let written = std::fs::read_to_string(dir.path().join(FontSentinel::FILE_NAME))
        .expect("the sentinel is written");
    assert_eq!(
        written
            .lines()
            .filter(|line| !line.starts_with("origin "))
            .count(),
        FontSentinel::MAX_ENTRIES
    );
    assert!(!written.contains(&hex(&hash(0))), "the oldest went");
    assert!(
        written.contains(&hex(&hash(FontSentinel::MAX_ENTRIES))),
        "the newest is kept"
    );
}

const ORIGIN: &str = "https://media.example";

/// One run of a client whose name font `hash` crashes it whenever it is drawn: the run uses
/// the font unless the sentinel holds it back, and ends badly if it used it. Returns whether
/// it crashed.
fn run_with_a_crashing_font(dir: &std::path::Path, hash: &[u8; 32]) -> bool {
    let sentinel = FontSentinel::open(dir);
    if sentinel.is_quarantined(hash, ORIGIN) {
        sentinel.end_cleanly();
        false
    } else {
        sentinel.record(hash, ORIGIN);
        true
    }
}

/// Second re-check, should-fix 5: a font that always crashes the client cannot come back
/// every third start. It crashes at starts 1 and 2, is held back for 4 clean runs, tried
/// again (crash), held back for 8, then 16, then 32: ever more rarely.
#[test]
fn a_font_that_always_crashes_comes_back_ever_more_rarely() {
    let dir = tempfile::tempdir().expect("temp dir");
    let crashes: Vec<usize> = (1..=70)
        .filter(|_| run_with_a_crashing_font(dir.path(), &[0x42; 32]))
        .collect();
    assert_eq!(crashes, [1, 2, 7, 16, 33, 66], "the starts that crashed");
}

/// The state table of the sentinel's documentation (`FontSentinel`), row by row, on one key.
#[test]
fn the_state_table_row_by_row() {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join(FontSentinel::FILE_NAME);
    let font = [0x11_u8; 32];
    let read = || std::fs::read_to_string(&file).unwrap_or_default();
    let font_line = || {
        read()
            .lines()
            .find(|line| line.starts_with(&hex(&font)))
            .map(str::to_owned)
    };

    // No entry, used: count 1, written when used.
    let run = FontSentinel::open(dir.path());
    run.record(&font, ORIGIN);
    assert_eq!(font_line(), Some(line(&font, 1)));
    drop(run); // unclean
    // Count 1, not used, clean end: unchanged.
    let run = FontSentinel::open(dir.path());
    assert!(!run.is_quarantined(&font, ORIGIN));
    run.end_cleanly();
    assert_eq!(font_line(), Some(line(&font, 1)));
    // Count 1, not used, unclean end: unchanged.
    drop(FontSentinel::open(dir.path()));
    assert_eq!(font_line(), Some(line(&font, 1)));
    // Count 1, used: count 2.
    let run = FontSentinel::open(dir.path());
    run.record(&font, ORIGIN);
    assert_eq!(font_line(), Some(line(&font, 2)));
    drop(run); // unclean
    // Count 2: held back; an unclean end leaves it as it is.
    let run = FontSentinel::open(dir.path());
    assert!(run.is_font_quarantined(&font));
    drop(run);
    assert_eq!(font_line(), Some(line(&font, 2)));
    // Held back, clean ends: one clean run held back each, until release_after(0) = 4.
    for held in 1..FontSentinel::release_after(0) {
        let run = FontSentinel::open(dir.path());
        assert!(
            run.is_font_quarantined(&font),
            "still held after {held} clean runs"
        );
        run.end_cleanly();
        assert_eq!(font_line(), Some(format!("{} 2 {held} 0", hex(&font))));
    }
    let run = FontSentinel::open(dir.path());
    assert!(run.is_font_quarantined(&font));
    run.end_cleanly();
    // Released on probation: count 1, level 1.
    assert_eq!(font_line(), Some(format!("{} 1 0 1", hex(&font))));
    let run = FontSentinel::open(dir.path());
    assert!(!run.is_font_quarantined(&font), "tried again");
    // Count 1, used: count 2, streak 0, written when used; a clean end: count 1, streak 1.
    run.record(&font, ORIGIN);
    assert_eq!(font_line(), Some(format!("{} 2 0 1", hex(&font))));
    run.end_cleanly();
    assert_eq!(font_line(), Some(format!("{} 1 0 1 1", hex(&font))));
    // Used again, an unclean end: count 2, the streak broken: held back.
    let run = FontSentinel::open(dir.path());
    run.record(&font, ORIGIN);
    assert_eq!(font_line(), Some(format!("{} 2 0 1", hex(&font))));
    drop(run);
    let run = FontSentinel::open(dir.path());
    assert!(run.is_font_quarantined(&font), "held back again");
    run.end_cleanly();
    // Held back for release_after(1) = 8 clean runs, then on probation at level 2.
    for _ in 1..FontSentinel::release_after(1) {
        let run = FontSentinel::open(dir.path());
        assert!(run.is_font_quarantined(&font));
        run.end_cleanly();
    }
    assert_eq!(font_line(), Some(format!("{} 1 0 2", hex(&font))));
    // Used, clean ends: count 1 then 0 at the first, kept with its level; forgotten after
    // FORGET_AFTER (3) in a row, with its origin, used too.
    for clean in 1..=FontSentinel::FORGET_AFTER {
        let run = FontSentinel::open(dir.path());
        assert!(!run.is_font_quarantined(&font));
        run.record(&font, ORIGIN);
        run.end_cleanly();
        if clean < FontSentinel::FORGET_AFTER {
            assert_eq!(font_line(), Some(format!("{} 1 0 2 {clean}", hex(&font))));
        }
    }
    assert_eq!(font_line(), None);
    assert!(!file.exists(), "nothing left: the file is removed");
}

/// One run of a server that alternates: in odd runs the name font `font(run)` crashes the
/// client whenever it is drawn, in even runs `font(run)` is harmless and the run ends cleanly.
/// The run uses its font unless the sentinel holds it back. Returns whether it crashed.
fn alternating_run(dir: &std::path::Path, run: usize, font: impl Fn(usize) -> [u8; 32]) -> bool {
    let sentinel = FontSentinel::open(dir);
    let hash = font(run);
    if sentinel.is_quarantined(&hash, ORIGIN) {
        sentinel.end_cleanly();
        return false;
    }
    sentinel.record(&hash, ORIGIN);
    if run % 2 == 1 {
        true
    } else {
        sentinel.end_cleanly();
        false
    }
}

/// Cosmetics re-check 3, finding 4: a server alternating a crashing session and a clean one
/// with the same font (the crash is in the name text, which it also controls: a crashing name
/// in odd sessions, a harmless one in even ones) crashed the client at every other start
/// forever, each clean run erasing the font's entry. Now the second crash holds it back, and
/// it comes back ever more rarely: starts 1, 3, then 9, 19, 37.
#[test]
fn alternating_name_texts_cannot_crash_every_other_start() {
    let dir = tempfile::tempdir().expect("temp dir");
    let crashes: Vec<usize> = (1..=40)
        .filter(|run| alternating_run(dir.path(), *run, |_| [0x51; 32]))
        .collect();
    assert_eq!(crashes, [1, 3, 9, 19, 37], "the starts that crashed");
}

/// The same with a new crashing font every odd session (a new hash each time) and a benign
/// font of its own in the even ones: the origin's count catches it.
#[test]
fn alternating_sessions_with_new_fonts_cannot_crash_every_other_start() {
    let dir = tempfile::tempdir().expect("temp dir");
    let font = |run: usize| {
        let mut hash = [0_u8; 32];
        if run % 2 == 1 {
            hash[..8].copy_from_slice(&(run as u64).to_le_bytes());
        } else {
            hash = [0xbe; 32];
        }
        hash
    };
    let crashes: Vec<usize> = (1..=40)
        .filter(|run| alternating_run(dir.path(), *run, font))
        .collect();
    assert_eq!(crashes, [1, 3, 9, 19, 37], "the starts that crashed");
}

/// Any alternation of unclean and clean runs with a key in use reaches the threshold: an
/// unclean run every `FORGET_AFTER` + 1 runs, at most, can crash it for long.
#[test]
fn unclean_ends_closer_than_forget_after_are_always_held_back() {
    for gap in 1..FontSentinel::FORGET_AFTER as usize {
        let dir = tempfile::tempdir().expect("temp dir");
        let font = [0x77_u8; 32];
        let mut crashes = Vec::new();
        for run in 1..=30_usize {
            let sentinel = FontSentinel::open(dir.path());
            if sentinel.is_quarantined(&font, ORIGIN) {
                sentinel.end_cleanly();
                continue;
            }
            sentinel.record(&font, ORIGIN);
            // One unclean run, then `gap` clean ones, and again.
            if (run - 1) % (gap + 1) == 0 {
                crashes.push(run);
            } else {
                sentinel.end_cleanly();
            }
        }
        assert_eq!(crashes[..2], [1, gap + 2], "gap {gap}: {crashes:?}");
        // The third crash comes only after it was held back (four clean runs at least).
        assert!(crashes.len() < 2 || crashes.get(2).is_none_or(|third| *third >= gap + 2 + 5));
    }
}

/// The origin's key follows the same table: the second unclean end with any of its fonts in
/// use holds back all of them; a clean run with one of its fonts in use takes back only its
/// own count.
#[test]
fn an_origin_counts_its_fonts_unclean_ends() {
    let dir = tempfile::tempdir().expect("temp dir");
    let run = FontSentinel::open(dir.path());
    run.record(&[1; 32], ORIGIN);
    run.record(&[2; 32], ORIGIN);
    drop(run);
    // Counted once for the run, though two of its fonts were in use.
    let run = FontSentinel::open(dir.path());
    assert!(!run.is_origin_quarantined(ORIGIN));
    run.record(&[3; 32], ORIGIN);
    run.end_cleanly();
    let run = FontSentinel::open(dir.path());
    assert!(
        !run.is_origin_quarantined(ORIGIN),
        "a clean run with it in use took back its own count"
    );
    run.record(&[4; 32], ORIGIN);
    drop(run);
    // The first unclean end is still counted (cosmetics re-check 3, finding 4): the second
    // holds the origin back.
    let run = FontSentinel::open(dir.path());
    assert!(run.is_origin_quarantined(ORIGIN));
    assert!(
        run.is_quarantined(&[6; 32], ORIGIN),
        "a font never seen, of that origin"
    );
    assert!(!run.is_quarantined(&[6; 32], "https://other.example"));
}
