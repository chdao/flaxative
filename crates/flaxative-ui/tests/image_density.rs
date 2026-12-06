//! Entity pictures at the window's density (#213): the web app asks for avatars, icons,
//! banners and splashes at `devicePixelRatio` times their CSS size (`snapMediaProxyImageSize`),
//! so a 2x display gets 320 px avatars. `Images` fetches and keeps them at its density, and
//! the screen keeps asking with the URLs the store builds.

use std::sync::{Arc, Mutex};

use flaxative_ui::images::{ImageError, ImageLoader, Images, LoadedImage, at_density};
use iced::futures::future::BoxFuture;
use image::RgbaImage;
use url::Url;

fn url(text: &str) -> Url {
    Url::parse(text).expect("a URL")
}

#[test]
fn entity_sizes_follow_the_density() {
    let cases = [
        // Avatars and icons: the icon range, 128 to 1024.
        (
            "https://media.example.invalid/avatars/1/abc.webp?size=160",
            2.0,
            Some("https://media.example.invalid/avatars/1/abc.webp?size=320"),
        ),
        (
            "https://media.example.invalid/icons/2/abc.webp?size=160&animated=true",
            2.0,
            Some("https://media.example.invalid/icons/2/abc.webp?size=320&animated=true"),
        ),
        (
            "https://media.example.invalid/guilds/3/users/4/avatars/abc.webp?size=160",
            1.5,
            Some("https://media.example.invalid/guilds/3/users/4/avatars/abc.webp?size=240"),
        ),
        (
            "https://media.example.invalid/avatars/1/abc.webp?size=1024",
            2.0,
            None,
        ),
        // Banners and splashes: the wide range, 480 to 2048.
        (
            "https://media.example.invalid/banners/5/abc.webp?size=480",
            2.0,
            Some("https://media.example.invalid/banners/5/abc.webp?size=1024"),
        ),
        (
            "https://media.example.invalid/guilds/3/users/4/banners/abc.webp?size=480",
            2.0,
            Some("https://media.example.invalid/guilds/3/users/4/banners/abc.webp?size=1024"),
        ),
        (
            "https://media.example.invalid/embed-splashes/6/abc.webp?size=1024",
            2.0,
            Some("https://media.example.invalid/embed-splashes/6/abc.webp?size=2048"),
        ),
        // At 1x, or for anything else, the URL stays.
        (
            "https://media.example.invalid/avatars/1/abc.webp?size=160",
            1.0,
            None,
        ),
        (
            "https://media.example.invalid/avatars/1/abc.webp",
            2.0,
            None,
        ),
        (
            "https://media.example.invalid/emojis/7.webp?size=96",
            2.0,
            None,
        ),
        (
            "https://media.example.invalid/attachments/8/9/cat.png?width=400",
            2.0,
            None,
        ),
        (
            "https://media.example.invalid/avatars/1/abc.webp?size=160",
            f32::NAN,
            None,
        ),
    ];
    for (from, density, expected) in cases {
        assert_eq!(
            at_density(&url(from), density).map(String::from),
            expected.map(str::to_owned),
            "{from} at {density}"
        );
    }
}

/// A loader that records the URLs it is asked for.
#[derive(Default)]
struct Recording(Mutex<Vec<Url>>);

impl ImageLoader for Recording {
    fn load(&self, url: Url) -> BoxFuture<'static, Result<LoadedImage, ImageError>> {
        self.0.lock().expect("lock").push(url);
        Box::pin(async { Err(ImageError("not in this test".to_owned())) })
    }
}

#[test]
fn images_fetch_and_keep_at_their_density() {
    let loader = Arc::new(Recording::default());
    let mut images = Images::new(loader.clone());
    let avatar = url("https://media.example.invalid/avatars/1/abc.webp?size=160");
    images.set_density(2.0);
    assert!((images.density() - 2.0).abs() < f32::EPSILON);
    let _ = images.request(&avatar);
    assert_eq!(
        loader.0.lock().expect("lock").as_slice(),
        [url(
            "https://media.example.invalid/avatars/1/abc.webp?size=320"
        )]
    );
    // Asked for, and drawn, by the store's URL.
    images.insert(avatar.clone(), LoadedImage::Still(RgbaImage::new(2, 2)));
    assert!(images.get(&avatar).is_some());
    // At another density it is another picture, fetched again.
    images.set_density(1.0);
    assert!(images.get(&avatar).is_none());
    let _ = images.request(&avatar);
    assert_eq!(
        loader.0.lock().expect("lock").last(),
        Some(&avatar),
        "the 1x picture"
    );
    // Back at 2x, the 2x picture is still there; forgetting the store's URL drops it.
    images.set_density(2.0);
    assert!(images.get(&avatar).is_some());
    images.forget(&avatar);
    assert!(images.get(&avatar).is_none());
    // A nonsense density is 1.
    images.set_density(f32::NAN);
    assert!((images.density() - 1.0).abs() < f32::EPSILON);
}
