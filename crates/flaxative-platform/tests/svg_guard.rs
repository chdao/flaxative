//! Server SVGs (#1531): real Twemoji pass the image cache byte for byte and draw as before;
//! hostile ones (a picture by file path or data URL, a reference to another document, `<use>`
//! that multiply, a huge size) are refused, finally, and never kept.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use flaxative_platform::decode_pool::DecodeKind;
use flaxative_platform::images::{
    DEFAULT_MAX_MEM_BYTES, ImageCache, ImageCacheError, decode_server_image,
};
use flaxative_platform::svg_guard::{self, SvgRefusal};
use flaxative_ui::images::LoadedImage;
use resvg::{tiny_skia, usvg};
use url::Url;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/twemoji");

fn twemoji() -> Vec<(String, Vec<u8>)> {
    let mut files: Vec<(String, Vec<u8>)> = std::fs::read_dir(FIXTURES)
        .expect("fixtures")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "svg"))
        .map(|path| {
            let name = path
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned();
            (name, std::fs::read(&path).expect("read fixture"))
        })
        .collect();
    files.sort();
    assert!(files.len() >= 7, "the Twemoji fixtures are there");
    files
}

/// `source` drawn at `side` x `side` as iced's `svg` widget draws it: parsed with usvg's
/// default options, scaled to fit.
fn raster(source: &[u8], side: u32) -> Vec<u8> {
    let tree = usvg::Tree::from_data(source, &usvg::Options::default()).expect("parses");
    let mut pixmap = tiny_skia::Pixmap::new(side, side).expect("pixmap");
    let size = tree.size();
    let scale = (side as f32 / size.width()).min(side as f32 / size.height());
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    pixmap.take()
}

#[test]
fn real_twemoji_pass_byte_for_byte_and_draw_as_before() {
    for (name, source) in twemoji() {
        assert_eq!(svg_guard::check(&source), Ok(()), "{name}");
        let loaded = decode_server_image(&source, DecodeKind::Emoji).expect(&name);
        let LoadedImage::Svg(kept) = loaded else {
            panic!("{name}: not an SVG");
        };
        assert_eq!(&kept[..], &source[..], "{name}: handed over unchanged");
        for side in [22, 48, 96] {
            let before = raster(&source, side);
            let after = raster(&kept, side);
            assert_eq!(before, after, "{name} at {side} px");
            assert!(
                after.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0),
                "{name} at {side} px draws something"
            );
        }
    }
}

/// Every Twemoji of a directory passes (the whole static set, when it is upgraded). Ignored:
/// it needs the set, named in `FLUXER_TWEMOJI_DIR`:
///
/// ```text
/// FLUXER_TWEMOJI_DIR=/path/to/fluxer_static/emoji \
///   cargo test -p flaxative-platform --test svg_guard -- --ignored --nocapture
/// ```
#[test]
#[ignore = "checks the Twemoji set named in FLUXER_TWEMOJI_DIR"]
fn every_twemoji_of_a_set_passes() {
    let Ok(dir) = std::env::var("FLUXER_TWEMOJI_DIR") else {
        eprintln!("FLUXER_TWEMOJI_DIR is not set: nothing checked");
        return;
    };
    let mut checked = 0;
    let mut refused = Vec::new();
    for entry in std::fs::read_dir(&dir).expect("read the set") {
        let path = entry.expect("entry").path();
        if path.extension().is_none_or(|ext| ext != "svg") {
            continue;
        }
        let source = std::fs::read(&path).expect("read");
        checked += 1;
        if let Err(refusal) = svg_guard::check(&source) {
            refused.push(format!("{}: {refusal}", path.display()));
        }
    }
    println!("{checked} SVGs checked, {} refused", refused.len());
    assert!(refused.is_empty(), "{refused:#?}");
}

fn hostile() -> Vec<(&'static str, String, SvgRefusal)> {
    let svg = |body: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 36 36">{body}</svg>"#
        )
    };
    let mut laughs = String::from(r#"<defs><path id="l0" d="M0 0h36v36H0z"/>"#);
    for level in 1..=9 {
        laughs.push_str(&format!(r#"<g id="l{level}">"#));
        for _ in 0..10 {
            laughs.push_str(&format!(r##"<use href="#l{}"/>"##, level - 1));
        }
        laughs.push_str("</g>");
    }
    laughs.push_str(r##"</defs><use href="#l9"/>"##);
    vec![
        (
            "picture by file path",
            svg(r#"<image width="36" height="36" href="/dev/zero"/>"#),
            SvgRefusal::Element,
        ),
        (
            "picture by data URL",
            svg(
                r#"<image width="36" height="36" xlink:href="data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="/>"#,
            ),
            SvgRefusal::Element,
        ),
        (
            "use of another document",
            svg(r#"<use xlink:href="/tmp/other.svg#shape"/>"#),
            SvgRefusal::ExternalReference,
        ),
        (
            "fill from another document",
            svg(r#"<path d="M0 0h36v36H0z" fill="url(file:///dev/zero#g)"/>"#),
            SvgRefusal::ExternalReference,
        ),
        (
            "nested uses (a billion copies)",
            svg(&laughs),
            SvgRefusal::TooManyNodes,
        ),
        (
            "entity expansion",
            r#"<?xml version="1.0"?><!DOCTYPE svg [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;">]><svg xmlns="http://www.w3.org/2000/svg"><title>&b;</title></svg>"#
                .to_owned(),
            SvgRefusal::Malformed,
        ),
        (
            "huge size",
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="1000000" height="1000000"><path d="M0 0h1v1z"/></svg>"#
                .to_owned(),
            SvgRefusal::Size,
        ),
        (
            "script",
            svg("<script>alert(1)</script>"),
            SvgRefusal::Element,
        ),
        (
            "foreign object",
            svg(r#"<foreignObject width="36" height="36"/>"#),
            SvgRefusal::Element,
        ),
        (
            "external stylesheet",
            format!(
                "<?xml-stylesheet href=\"file:///etc/passwd\"?>{}",
                svg(r#"<path d="M0 0h1v1z"/>"#)
            ),
            SvgRefusal::ProcessingInstruction,
        ),
    ]
}

#[test]
fn hostile_svgs_are_refused_finally_by_the_decode() {
    for (what, source, refusal) in hostile() {
        assert_eq!(svg_guard::check(source.as_bytes()), Err(refusal), "{what}");
        match decode_server_image(source.as_bytes(), DecodeKind::Emoji) {
            Err(error @ ImageCacheError::SvgRefused(got)) => {
                assert_eq!(got, refusal, "{what}");
                assert!(error.is_final(), "{what}: never asked again");
            }
            other => panic!("{what}: {other:?}"),
        }
    }
}

/// A unique scratch directory, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "fluxer-svg-guard-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn cached_files(&self) -> usize {
        std::fs::read_dir(self.0.join("images")).map_or(0, |entries| entries.count())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn url(server: &MockServer, route: &str) -> Url {
    Url::parse(&format!("{}{route}", server.uri())).expect("url")
}

/// From a static host: a hostile emoji is refused and kept neither in memory nor on disk (each
/// load asks again and is refused again), also when only its content type says SVG (a long
/// comment pushes `<svg` past the sniffed head); a real one is kept.
#[tokio::test]
async fn the_image_cache_refuses_and_does_not_keep_a_hostile_emoji() {
    let server = MockServer::start().await;
    let evil = hostile()[0].1.clone();
    let late = format!("<!--{}-->{evil}", " ".repeat(8192));
    for (route, body, mime) in [
        ("/emoji/evil.svg", evil.clone(), "image/svg+xml"),
        ("/emoji/late.svg", late, "image/svg+xml"),
    ] {
        Mock::given(method("GET"))
            .and(path(route))
            .respond_with(ResponseTemplate::new(200).set_body_raw(body.into_bytes(), mime))
            .expect(2)
            .mount(&server)
            .await;
    }
    let real = std::fs::read(Path::new(FIXTURES).join("1f600.svg")).expect("fixture");
    Mock::given(method("GET"))
        .and(path("/emoji/1f600.svg"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(real.clone(), "image/svg+xml"))
        .expect(1)
        .mount(&server)
        .await;

    let dir = TempDir::new("cache");
    // The static host is a media host (#1497: ordinary loads come from them only).
    let http = flaxative_platform::media_source::MediaHttp::new();
    http.set_media_hosts([&Url::parse(&server.uri()).expect("url")]);
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
    for route in ["/emoji/evil.svg", "/emoji/late.svg"] {
        for _ in 0..2 {
            assert!(
                matches!(
                    cache.get(&url(&server, route)).await,
                    Err(ImageCacheError::SvgRefused(SvgRefusal::Element))
                ),
                "{route}"
            );
        }
    }
    assert_eq!(dir.cached_files(), 0, "nothing hostile on disk");
    let loaded = cache
        .get(&url(&server, "/emoji/1f600.svg"))
        .await
        .expect("a real Twemoji");
    assert_eq!(loaded, LoadedImage::Svg(std::sync::Arc::from(&real[..])));
    assert_eq!(dir.cached_files(), 1, "the real one is kept");
}
