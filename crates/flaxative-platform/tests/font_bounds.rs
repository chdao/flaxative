//! Bounds on the name fonts a server can make the client fetch and validate (hostile-server
//! review of member cosmetics, finding 3): at most 512 distinct font files per media origin per
//! run (a safety ceiling far above any real catalogue), each set of bytes validated once
//! whatever its URL, at most two validations at a time (`cosmetic_fonts::ValidationGate`,
//! unit-tested there).
//!
//! Every server here is local (wiremock); nothing names the live instance.

use std::time::Duration;

use flaxative_platform::cosmetic_fonts::FontRefusal;
use flaxative_platform::images::{DEFAULT_MAX_MEM_BYTES, ImageCache, ImageCacheError};
use flaxative_platform::media_source::MediaHttp;
use flaxative_ui::images::RestrictedKind;
use url::Url;
use wiremock::matchers::{method, path_regex};
use wiremock::{Mock, MockServer, ResponseTemplate};

#[path = "common/sfnt.rs"]
#[allow(
    dead_code,
    reason = "the font validation tests use more of the helpers"
)]
mod sfnt;

async fn serving(body: Vec<u8>, times: u64) -> MockServer {
    let media = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path_regex("^/media/cosmetic-fonts/"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "font/ttf"))
        .expect(times)
        .mount(&media)
        .await;
    media
}

fn font_url(media: &MockServer, n: usize) -> Url {
    Url::parse(&format!(
        "{}/media/cosmetic-fonts/{n}/f{n}.ttf",
        media.uri()
    ))
    .expect("url")
}

fn cache_for(dir: &tempfile::TempDir, media: &[&MockServer]) -> (ImageCache, MediaHttp) {
    let http = MediaHttp::new();
    let cache = ImageCache::with_http(dir.path(), DEFAULT_MAX_MEM_BYTES, &http);
    let hosts: Vec<Url> = media
        .iter()
        .map(|server| Url::parse(&format!("{}/media/", server.uri())).expect("url"))
        .collect();
    http.set_media_hosts(hosts.iter());
    (cache, http)
}

/// The safety ceiling of font files per media origin per run, the catalogue's
/// (`flaxative_core::cosmetics::NAME_FONTS_PER_INSTANCE_CEILING`).
const CEILING: usize = flaxative_core::cosmetics::NAME_FONTS_PER_INSTANCE_CEILING;

/// Charles, 2026-11-27: the client loads every font the server offers. An instance may offer
/// more than the server's 24 today (he may raise it): 60 distinct files of one origin are all
/// fetched; a hostile one offering 2,000 has the first 512 fetched and the 513th refused before
/// any request, for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_font_file_of_an_origin_up_to_the_ceiling() {
    let font = sfnt::fixture(sfnt::TTF);
    let hostile = serving(font.clone(), CEILING as u64).await;
    let other = serving(font, 1).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &[&hostile, &other]);
    for n in 0..CEILING {
        cache
            .get_restricted(&font_url(&hostile, n), RestrictedKind::Font)
            .await
            .unwrap_or_else(|error| panic!("font {n} is fetched: {error:?}"));
    }
    // The same URL again is not another file.
    cache
        .get_restricted(&font_url(&hostile, 0), RestrictedKind::Font)
        .await
        .expect("a URL tried before");
    // The 513th (and every one after, up to the hostile catalogue's 2,000) is refused before
    // any request (the mock expects 512), for good.
    for n in [CEILING, CEILING + 1, 1_999] {
        let result = cache
            .get_restricted(&font_url(&hostile, n), RestrictedKind::Font)
            .await;
        assert!(
            matches!(
                result,
                Err(ImageCacheError::FontRefused(FontRefusal::TooManyFonts))
            ),
            "font {n}: {result:?}"
        );
        assert!(result.is_err_and(|error| error.is_final()));
    }
    // Another account's media host has its own count.
    cache
        .get_restricted(&font_url(&other, 0), RestrictedKind::Font)
        .await
        .expect("another origin");
    // The same bytes behind every URL were validated once.
    assert_eq!(cache.fonts_validated(), 1);
}

#[tokio::test]
async fn a_refusal_is_remembered_by_content_hash() {
    let restricted = sfnt::with_fs_type(&sfnt::fixture(sfnt::TTF), 0x0002);
    let media = serving(restricted, 3).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &[&media]);
    for n in 0..3 {
        let result = cache
            .get_restricted(&font_url(&media, n), RestrictedKind::Font)
            .await;
        assert!(
            matches!(
                result,
                Err(ImageCacheError::FontRefused(
                    FontRefusal::EmbeddingRestricted
                ))
            ),
            "{result:?}"
        );
    }
    assert_eq!(cache.fonts_validated(), 1, "one validation for one file");
}

/// A name is checked in a font the cache handed out (hostile-server review, finding 2): within
/// the same gate, once per font and name, and only for bytes that are what their hash says.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_name_is_checked_once_per_font_and_name() {
    use flaxative_ui::images::{ImageLoader, RestrictedBytes};

    let media = serving(sfnt::fixture(sfnt::TTF), 1).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = cache_for(&dir, &[&media]);
    let Ok(RestrictedBytes::Font(font)) = cache
        .get_restricted(&font_url(&media, 0), RestrictedKind::Font)
        .await
    else {
        panic!("the fixture font loads");
    };
    assert_eq!(cache.fonts_validated(), 1);

    let check = |text: &str| cache.check_font_text(font.clone(), text.to_owned(), 1.0);
    assert_eq!(check("Alice").await, Ok(()));
    assert_eq!(check("Alice").await, Ok(()), "remembered");
    assert_eq!(
        cache.fonts_validated(),
        2,
        "one more run of the gate, for Alice"
    );
    assert_eq!(check("Bob").await, Ok(()));
    assert_eq!(cache.fonts_validated(), 3);

    // Cosmetics re-check, finding 5: at another window scale, the name is checked again, at
    // that size (16 px times it); a scale that is no size is refused without a thread.
    assert_eq!(
        cache
            .check_font_text(font.clone(), "Bob".to_owned(), 1.75 * 1.1)
            .await,
        Ok(())
    );
    assert_eq!(cache.fonts_validated(), 4);
    for bad in [0.0, -1.0, f32::NAN, f32::INFINITY, 100.0] {
        let refused = cache
            .check_font_text(font.clone(), "Bob".to_owned(), bad)
            .await
            .expect_err("no size");
        assert!(refused.is_refused(), "{bad}: {refused:?}");
    }
    assert_eq!(cache.fonts_validated(), 4);

    // Not a name: refused for good, without a thread.
    let empty = check("").await.expect_err("an empty name");
    assert!(empty.is_refused(), "{empty:?}");
    assert_eq!(cache.fonts_validated(), 4);

    // Bytes that are not what their hash says are refused before anything runs.
    let mut forged = font.clone();
    forged.hash[0] ^= 0xff;
    let forged = cache
        .check_font_text(forged, "Alice".to_owned(), 1.0)
        .await
        .expect_err("a forged hash");
    assert!(forged.is_refused(), "{forged:?}");
    assert_eq!(cache.fonts_validated(), 4);
}

/// A loader without the name check refuses: the name is drawn in the default font.
#[tokio::test]
async fn a_loader_that_cannot_check_refuses() {
    use flaxative_ui::images::{FontBytes, FontMetrics, ImageError, ImageLoader, LoadedImage};

    struct Plain;
    impl ImageLoader for Plain {
        fn load(
            &self,
            _url: Url,
        ) -> futures_util::future::BoxFuture<'static, Result<LoadedImage, ImageError>> {
            Box::pin(async { Err(ImageError("none".to_owned())) })
        }
    }
    let font = FontBytes {
        bytes: std::sync::Arc::from(sfnt::fixture(sfnt::TTF)),
        hash: [0; 32],
        metrics: FontMetrics {
            family: "Fixture".to_owned(),
            w_advance_16px: 10.0,
            x_height_ratio: 0.5,
        },
    };
    assert!(
        Plain
            .check_font_text(font, "Alice".to_owned(), 1.0)
            .await
            .is_err()
    );
}

/// A cache whose validations always run over the budget (a budget of zero): what a slow
/// machine, or a font that takes seconds to rasterise, makes of every validation.
fn slow_cache(dir: &tempfile::TempDir, media: &[&MockServer]) -> (ImageCache, MediaHttp) {
    use flaxative_platform::cosmetic_fonts::{
        MAX_OVER_BUDGET, MAX_RUNNING_VALIDATIONS, ValidationGate,
    };

    let (cache, http) = cache_for(dir, media);
    let gate = ValidationGate::with_budget(
        MAX_RUNNING_VALIDATIONS,
        MAX_OVER_BUDGET,
        std::time::Duration::ZERO,
    );
    (cache.with_validation_gate(gate), http)
}

/// Serves a distinct valid font (its own family name, `{prefix} {n}`, so its own bytes) at each
/// `/fN.ttf`.
async fn serving_distinct(prefix: &str, count: usize) -> MockServer {
    use wiremock::matchers::path;

    let media = MockServer::start().await;
    for n in 0..count {
        let font = sfnt::with_family(&sfnt::fixture(sfnt::TTF), &format!("{prefix} {n}"));
        Mock::given(method("GET"))
            .and(path(format!("/media/cosmetic-fonts/{n}/f{n}.ttf")))
            .respond_with(ResponseTemplate::new(200).set_body_raw(font, "font/ttf"))
            .mount(&media)
            .await;
    }
    media
}

/// Cosmetics re-check, finding 4: a font over the budget once may only have met a busy
/// machine, so it is tried again later; the same bytes over the budget twice are refused for
/// good.
#[tokio::test]
async fn a_font_over_the_budget_once_is_tried_again_then_refused() {
    let media = serving(sfnt::fixture(sfnt::TTF), 2).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = slow_cache(&dir, &[&media]);
    let first = cache
        .get_restricted(&font_url(&media, 0), RestrictedKind::Font)
        .await
        .expect_err("over the budget");
    assert!(
        matches!(first, ImageCacheError::FontRefused(FontRefusal::Slow)),
        "{first:?}"
    );
    assert!(!first.is_final(), "tried again later");
    let second = cache
        .get_restricted(&font_url(&media, 0), RestrictedKind::Font)
        .await
        .expect_err("over the budget again");
    assert!(
        matches!(
            second,
            ImageCacheError::FontRefused(FontRefusal::OverBudget)
        ),
        "{second:?}"
    );
    assert!(second.is_final());
    assert_eq!(cache.fonts_validated(), 2);
}

/// Cosmetics re-check, finding 4: fonts over the budget stop the server fonts of their own
/// media origin only; another account's origin goes on being validated.
#[tokio::test]
async fn fonts_over_the_budget_stop_only_their_origin() {
    use flaxative_platform::cosmetic_fonts::MAX_OVER_BUDGET;

    let hostile = serving_distinct("Hostile", MAX_OVER_BUDGET + 1).await;
    let honest = serving_distinct("Honest", 1).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = slow_cache(&dir, &[&hostile, &honest]);
    let load = |media: &MockServer, n: usize| {
        let url = font_url(media, n);
        let cache = cache.clone();
        async move { cache.get_restricted(&url, RestrictedKind::Font).await }
    };
    for n in 0..MAX_OVER_BUDGET {
        assert!(load(&hostile, n).await.is_err());
        let result = load(&hostile, n).await;
        assert!(
            matches!(
                result,
                Err(ImageCacheError::FontRefused(FontRefusal::OverBudget))
            ),
            "{result:?}"
        );
    }
    let stopped = load(&hostile, MAX_OVER_BUDGET).await;
    assert!(
        matches!(
            stopped,
            Err(ImageCacheError::FontRefused(
                FontRefusal::ServerFontsStopped
            ))
        ),
        "{stopped:?}"
    );
    // The honest origin's font is still validated (and only meets the slow machine).
    let other = load(&honest, 0).await;
    assert!(
        matches!(other, Err(ImageCacheError::FontRefused(FontRefusal::Slow))),
        "{other:?}"
    );
}

/// Cosmetics re-check, finding 4: name checks over the budget are not strikes against their
/// origin's fonts; a font whose names keep running over the budget has its later names refused
/// without running.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn name_checks_over_the_budget_do_not_stop_fonts() {
    use flaxative_platform::cosmetic_fonts::MAX_OVER_BUDGET;
    use flaxative_ui::images::{FontBytes, FontMetrics, ImageLoader};
    use sha2::Digest as _;

    let media = serving_distinct("Named", 1).await;
    let dir = tempfile::tempdir().expect("temp dir");
    let (cache, _http) = slow_cache(&dir, &[&media]);
    let bytes = sfnt::fixture(sfnt::TTF);
    let font = FontBytes {
        hash: sha2::Sha256::digest(&bytes).into(),
        bytes: bytes.into(),
        metrics: FontMetrics {
            family: sfnt::TTF_FAMILY.to_owned(),
            w_advance_16px: 10.0,
            x_height_ratio: 0.5,
        },
    };
    for n in 0..MAX_OVER_BUDGET * 3 {
        let result = cache
            .check_font_text(font.clone(), format!("Name {n}"), 1.0)
            .await;
        assert!(result.is_err(), "over the budget");
    }
    assert_eq!(
        cache.fonts_validated(),
        MAX_OVER_BUDGET,
        "after {MAX_OVER_BUDGET} names over the budget, the font's names are refused without running"
    );
    let result = cache
        .get_restricted(&font_url(&media, 0), RestrictedKind::Font)
        .await;
    assert!(
        matches!(result, Err(ImageCacheError::FontRefused(FontRefusal::Slow))),
        "the origin's fonts are still validated: {result:?}"
    );
}

/// Cosmetics re-check, finding 2: a name check that could not finish for a reason that may
/// pass (the validations were busy, or the machine slow once) comes back as a plain error, which
/// the UI asks again (`NAME_CHECK_TRIES`); only a final refusal is `ImageError::refused`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_name_check_that_may_pass_later_is_not_final() {
    use flaxative_platform::cosmetic_fonts::{MAX_OVER_BUDGET, ValidationGate};
    use flaxative_ui::images::{FontBytes, FontMetrics, ImageLoader};
    use sha2::Digest as _;

    let bytes = sfnt::fixture(sfnt::TTF);
    let font = FontBytes {
        hash: sha2::Sha256::digest(&bytes).into(),
        bytes: bytes.into(),
        metrics: FontMetrics {
            family: sfnt::TTF_FAMILY.to_owned(),
            w_advance_16px: 10.0,
            x_height_ratio: 0.5,
        },
    };
    let media = MockServer::start().await;
    let dir = tempfile::tempdir().expect("temp dir");

    // Busy: the only place is held for longer than a caller waits.
    let (cache, _http) = cache_for(&dir, &[&media]);
    let gate =
        ValidationGate::with_limits(1, MAX_OVER_BUDGET, Duration::from_secs(2), Duration::ZERO);
    let cache = cache.with_validation_gate(gate.clone());
    let holder = std::thread::spawn({
        let gate = gate.clone();
        move || gate.hold_for_tests(Duration::from_millis(500))
    });
    while gate.running() == 0 {
        std::thread::sleep(Duration::from_millis(5));
    }
    let busy = cache
        .check_font_text(font.clone(), "Alice".to_owned(), 1.0)
        .await
        .expect_err("busy");
    assert!(!busy.is_refused(), "a busy check is asked again: {busy:?}");
    holder.join().expect("holder");
    assert_eq!(
        cache
            .check_font_text(font.clone(), "Alice".to_owned(), 1.0)
            .await,
        Ok(()),
        "and passes once a place is free"
    );

    // Slow once: asked again too; a font whose names keep running over is refused for good.
    let (cache, _http) = slow_cache(&dir, &[&media]);
    let slow = cache
        .check_font_text(font.clone(), "Bob".to_owned(), 1.0)
        .await
        .expect_err("slow");
    assert!(!slow.is_refused(), "a slow check is asked again: {slow:?}");
    for _ in 1..MAX_OVER_BUDGET {
        let _ = cache
            .check_font_text(font.clone(), "Bob".to_owned(), 1.0)
            .await;
    }
    let refused = cache
        .check_font_text(font, "Bob".to_owned(), 1.0)
        .await
        .expect_err("over the budget for good");
    assert!(refused.is_refused(), "{refused:?}");
}
