//! What a decode of a server image may cost, and the pool of bytes decodes share (cosmetics
//! re-check 3, finding 1).
//!
//! Every server image has a kind ([`DecodeKind`]): what it is for says the largest canvas the
//! client can legitimately receive for it (the media proxy's sizes), and a header declaring a
//! larger one is refused before anything is decoded ([`DecodeKind::admit`]). A decode then
//! reserves what it may hold at most ([`Cost`]: the decoder's own budgets, its output and the
//! conversion to RGBA, and an animation's frames) from one pool of [`DECODE_POOL_BYTES`] before
//! it starts ([`DecodeSlot::acquire`]): it waits while the pool is short, and one larger than the
//! whole pool is refused. At most [`MAX_CONCURRENT_DECODES`] run at once besides.

use url::Url;

/// Bytes the decodes running at once may hold in all: each reserves its [`Cost`] first.
pub const DECODE_POOL_BYTES: u64 = 512 * 1024 * 1024;

/// How many decodes may run at once, whatever they cost.
pub const MAX_CONCURRENT_DECODES: usize = 4;

/// The pixel buffers' budget of the WebP decoder per canvas pixel, and its fixed part
/// (`third_party/image-webp`, `budget.rs`): the decoder's own rule, given to it again as its
/// memory limit so it never exceeds what was reserved.
const WEBP_PIXEL_BYTES: u64 = 16;
const WEBP_PIXEL_FIXED: u64 = 4 << 20;
/// The WebP decoder's budget of prefix codes, transforms and colour cache per canvas pixel,
/// and its fixed part (`budget.rs`, `Budget::for_codes`).
const WEBP_CODE_BYTES: u64 = 1;
const WEBP_CODE_FIXED: u64 = 4 << 20;

/// The most decoded frames one animation keeps (`images::MAX_ANIMATION_BYTES`).
const ANIMATION_BYTES: u64 = 48 * 1024 * 1024;
/// The most frames one animation has (`images::MAX_FRAMES`).
const ANIMATION_FRAMES: u64 = 1000;

/// What a server image is for, which bounds its canvas: the largest edge the client can
/// legitimately receive for it. The client asks the media proxy for a size (or a box) for each,
/// and the proxy never serves more than its own maximum for the kind of asset
/// (`fluxer_media_proxy/src/constants.rs`, `dims_for`; it serves the original only when the
/// original is no larger than what was asked). See `docs/acceptance/member-cosmetics.md`,
/// "Per-kind caps", for where each number comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DecodeKind {
    /// Avatars (user, member, notification icons), guild icons and group DM icons
    /// (`avatars/`, `icons/`): the client asks for at most 1024 (`snap_icon_image_size`), the
    /// proxy serves avatars and guild icons at most 1024.
    Icon,
    /// Profile and community banners and splashes (`banners/`, `splashes/`,
    /// `embed-splashes/`): the client asks for at most 2048 (`snap_wide_asset_image_size`),
    /// the proxy serves at most 2400.
    Banner,
    /// Custom emoji, stickers and role icons (`emojis/`, `stickers/`, `role-icons/`), and
    /// Twemoji (`.svg`; a raster in its place is decoded as an emoji): the client asks for at
    /// most 320, the proxy serves at most 512.
    Emoji,
    /// Badges and instance branding (`custom-badges/`, `branding/`): the proxy serves at
    /// most 4096.
    Badge,
    /// A picture asked for in a box (`width` and `height` in its URL): attachments, embeds,
    /// the media viewer (fitted in 2048 x 2048, `media_viewer::MAX_REQUEST`), forum cards. The
    /// proxy serves it within the box; the largest box the client asks for is the viewer's.
    Boxed,
    /// A server URL loaded as it is, with no size asked: favourite memes (the original
    /// attachment), the GIF picker's previews, embeds' author and footer icons, badges
    /// elsewhere. 4096, the proxy's largest asset size.
    Unsized,
    /// An original file decoded whole: "Copy image" (the proxy's original, then the
    /// attachment's) and the upload tray's previews (local files): the proxy's largest
    /// edge, 16384, within the decode pool.
    Original,
    /// Game icons (`game-icons/`, game icons spec §7.2) and the cover pictures beside them
    /// (#1523): the client asks for at most 128 (a cover), the proxy serves icons at most 64
    /// and covers at most 128.
    GameIcon,
}

impl DecodeKind {
    /// The largest edge of a canvas of this kind.
    #[must_use]
    pub const fn max_edge(self) -> u32 {
        match self {
            Self::Icon => 1024,
            Self::Banner => 2400,
            Self::Emoji => 512,
            Self::Badge | Self::Unsized => 4096,
            Self::Boxed => 2048,
            Self::Original => 16384,
            Self::GameIcon => 128,
        }
    }

    /// The kind of the ordinary load of `url`, from what the client asked for: a box
    /// (`width` and `height` in the query, which the client sets on every attachment and embed
    /// URL), else the asset path the client built (`flaxative_core::media_urls`), else a Twemoji
    /// SVG, else [`DecodeKind::Unsized`]. A URL the server wrote can only make its own picture
    /// smaller than what the client asks for elsewhere (a picture over its kind is refused):
    /// no path or query gives more than [`DecodeKind::Unsized`] but a box (2048).
    #[must_use]
    pub fn of_url(url: &Url) -> Self {
        let positive = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .and_then(|(_, value)| value.parse::<u32>().ok())
                .is_some_and(|value| value > 0)
        };
        if positive("width") && positive("height") {
            return Self::Boxed;
        }
        if let Some(segments) = url.path_segments() {
            for segment in segments {
                match segment {
                    // A message's file or a proxied external URL: whatever its path says next.
                    "attachments" | "external" => break,
                    "avatars" | "icons" => return Self::Icon,
                    "banners" | "splashes" | "embed-splashes" => return Self::Banner,
                    "emojis" | "stickers" | "role-icons" => return Self::Emoji,
                    "custom-badges" | "branding" | "branding-backdrops" => return Self::Badge,
                    "game-icons" => return Self::GameIcon,
                    _ => {}
                }
            }
        }
        if url.path().to_ascii_lowercase().ends_with(".svg") {
            return Self::Emoji;
        }
        Self::Unsized
    }

    /// Refuses a `width` x `height` canvas over this kind's [`max_edge`](Self::max_edge).
    ///
    /// # Errors
    ///
    /// [`TooLarge`] with what was declared and the kind's limit.
    pub fn admit(self, width: u32, height: u32) -> Result<(), TooLarge> {
        let max_edge = self.max_edge();
        if width > max_edge || height > max_edge {
            return Err(TooLarge {
                width,
                height,
                max_edge,
            });
        }
        Ok(())
    }
}

/// A canvas over its kind's largest edge ([`DecodeKind::admit`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLarge {
    pub width: u32,
    pub height: u32,
    pub max_edge: u32,
}

/// What one decode may hold at most, reserved from the pool before it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cost {
    /// The whole reservation.
    pub total: u64,
    /// The WebP decoder's memory limit (its pixel buffers' budget); for other formats, the
    /// `image` decoders' `max_alloc`.
    pub decoder_limit: u64,
}

impl Cost {
    /// A WebP of a `width` x `height` canvas: the decoder's pixel budget (16 bytes per canvas
    /// pixel and 4 MiB, at most what the pool has left beside the rest) and its code budget
    /// (1 byte per pixel and 4 MiB), its output (3 or 4 bytes per pixel) and the conversion of
    /// an RGB output to RGBA, and for an animation the frames kept (48 MiB at most), the canvas
    /// the decoder keeps between frames and one frame more.
    #[must_use]
    pub fn webp(width: u32, height: u32, alpha: bool, animated: bool) -> Self {
        let pixels = u64::from(width) * u64::from(height);
        let output = pixels * if alpha { 4 } else { 3 };
        let rgba = if alpha { 0 } else { pixels * 4 };
        let codes = pixels * WEBP_CODE_BYTES + WEBP_CODE_FIXED;
        let others = codes + output + rgba + animation_bytes(pixels, animated);
        let pixel_budget = (pixels * WEBP_PIXEL_BYTES + WEBP_PIXEL_FIXED)
            .min(DECODE_POOL_BYTES.saturating_sub(others));
        Self {
            total: others + pixel_budget,
            decoder_limit: pixel_budget,
        }
    }

    /// Another format (PNG, JPEG, GIF) whose decoder outputs `native` bytes: the output, as
    /// much again for the decoder's own work (JPEG's component planes, PNG's rows), the
    /// conversion to RGBA unless the output is RGBA already, and for an animation as
    /// [`Cost::webp`].
    ///
    /// An animation's decoder (GIF, APNG) also composes each frame on the canvas, and its
    /// limit allows for that: the canvas it keeps between frames (APNG keeps two), the frame
    /// as read (at most `native`), the frame in RGBA and the composed canvas (`image`'s
    /// `GifFrameIterator` and `ApngDecoder`), so three RGBA canvases and `native`. A limit of
    /// twice `native` refused every frame that is not the whole canvas, and a GIF written as
    /// most are, its later frames only the rectangle that changed, played its first frame
    /// only (#1513).
    #[must_use]
    pub fn other(width: u32, height: u32, native: u64, rgba8: bool, animated: bool) -> Self {
        let pixels = u64::from(width) * u64::from(height);
        let rgba = if rgba8 { 0 } else { pixels * 4 };
        let still = native.saturating_mul(2);
        let decoder_limit = if animated {
            still.max(pixels.saturating_mul(12).saturating_add(native))
        } else {
            still
        };
        Self {
            total: decoder_limit
                .saturating_add(rgba)
                .saturating_add(animation_bytes(pixels, animated)),
            decoder_limit,
        }
    }
}

/// An animation's frames (at most [`ANIMATION_BYTES`]), the canvas a decoder keeps between
/// frames, and the frame decoded before the limit is checked.
fn animation_bytes(pixels: u64, animated: bool) -> u64 {
    if animated {
        (pixels * 4 * ANIMATION_FRAMES).min(ANIMATION_BYTES) + pixels * 8
    } else {
        0
    }
}

/// A decode costing more than the whole pool ([`DECODE_POOL_BYTES`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverPool(pub u64);

#[derive(Debug)]
struct Pool {
    /// Decodes running now.
    running: usize,
    /// Bytes they reserved.
    reserved: u64,
    /// The most decodes that ran at once, and the most bytes reserved at once.
    peak_running: usize,
    peak_reserved: u64,
}

static POOL: std::sync::Mutex<Pool> = std::sync::Mutex::new(Pool {
    running: 0,
    reserved: 0,
    peak_running: 0,
    peak_reserved: 0,
});
static FREED: std::sync::Condvar = std::sync::Condvar::new();

fn pool() -> std::sync::MutexGuard<'static, Pool> {
    POOL.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// One decode's place in the pool, held for the decode: its [`Cost`] reserved, one of the
/// [`MAX_CONCURRENT_DECODES`]. Decodes run on tokio's blocking pool, never on the UI thread.
#[derive(Debug)]
pub struct DecodeSlot {
    bytes: u64,
}

impl DecodeSlot {
    /// Waits until fewer than [`MAX_CONCURRENT_DECODES`] run and `bytes` are free in the pool,
    /// then reserves them.
    ///
    /// # Errors
    ///
    /// [`OverPool`] at once when `bytes` is more than the whole pool.
    pub fn acquire(bytes: u64) -> Result<Self, OverPool> {
        if bytes > DECODE_POOL_BYTES {
            return Err(OverPool(bytes));
        }
        let mut pool = pool();
        while pool.running >= MAX_CONCURRENT_DECODES || pool.reserved + bytes > DECODE_POOL_BYTES {
            pool = FREED
                .wait(pool)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        pool.running += 1;
        pool.reserved += bytes;
        pool.peak_running = pool.peak_running.max(pool.running);
        pool.peak_reserved = pool.peak_reserved.max(pool.reserved);
        Ok(Self { bytes })
    }
}

impl Drop for DecodeSlot {
    fn drop(&mut self) {
        let mut pool = pool();
        pool.running -= 1;
        pool.reserved -= self.bytes;
        // Any waiter may fit now, whatever it asks.
        FREED.notify_all();
    }
}

/// The most decodes that ran at once since the process started (at most
/// [`MAX_CONCURRENT_DECODES`]).
#[must_use]
pub fn peak_concurrent_decodes() -> usize {
    pool().peak_running
}

/// The most bytes the decodes running at once reserved since the process started (at most
/// [`DECODE_POOL_BYTES`]).
#[must_use]
pub fn peak_reserved_bytes() -> u64 {
    pool().peak_reserved
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(url: &str) -> DecodeKind {
        DecodeKind::of_url(&Url::parse(url).expect("a URL"))
    }

    #[test]
    fn decode_kind_of_game_icon_url_is_game_icon_128() {
        // Game icons client plan Task 5: the URL `media_urls::game_icon` builds, at every
        // size it asks for; without this the ordinary load of one would be `Unsized` (4096).
        // #1523: the cover pictures live beside the icons, up to 128.
        let media = "https://media.example";
        for size in [16, 32, 64, 80, 128] {
            assert_eq!(
                kind(&format!(
                    "{media}/game-icons/steam/3f9c0a7d12e4b8a6.webp?size={size}"
                )),
                DecodeKind::GameIcon
            );
        }
        assert_eq!(DecodeKind::GameIcon.max_edge(), 128);
        assert!(DecodeKind::GameIcon.admit(128, 128).is_ok());
        assert!(DecodeKind::GameIcon.admit(129, 128).is_err());
        assert!(DecodeKind::GameIcon.admit(128, 129).is_err());
        // Other kinds' mappings unchanged; a box still wins.
        assert_eq!(
            kind(&format!("{media}/avatars/1/abc.webp?size=128")),
            DecodeKind::Icon
        );
        assert_eq!(
            kind(&format!(
                "{media}/game-icons/steam/3f9c0a7d12e4b8a6.webp?width=10&height=10"
            )),
            DecodeKind::Boxed
        );
        assert_eq!(
            kind(&format!("{media}/attachments/1/2/game-icons.webp")),
            DecodeKind::Unsized
        );
    }

    #[test]
    fn each_url_the_client_builds_has_its_kind() {
        let media = "https://media.example";
        assert_eq!(
            kind(&format!("{media}/avatars/1/abc.webp?size=128")),
            DecodeKind::Icon
        );
        assert_eq!(
            kind(&format!(
                "{media}/guilds/1/users/2/avatars/a_b.webp?size=80&animated=true"
            )),
            DecodeKind::Icon
        );
        assert_eq!(
            kind(&format!("{media}/avatars/1/abc.png?size=128")),
            DecodeKind::Icon
        );
        assert_eq!(
            kind(&format!("{media}/icons/1/abc.webp?size=160")),
            DecodeKind::Icon
        );
        assert_eq!(
            kind(&format!("{media}/banners/1/abc.webp?size=480")),
            DecodeKind::Banner
        );
        assert_eq!(
            kind(&format!(
                "{media}/guilds/1/users/2/banners/abc.webp?size=600"
            )),
            DecodeKind::Banner
        );
        assert_eq!(
            kind(&format!("{media}/emojis/1.webp?animated=true&size=128")),
            DecodeKind::Emoji
        );
        assert_eq!(
            kind(&format!("{media}/stickers/1.webp?size=160")),
            DecodeKind::Emoji
        );
        assert_eq!(
            kind("https://static.example/emoji/1f600.svg"),
            DecodeKind::Emoji
        );
        assert_eq!(
            kind(&format!("{media}/custom-badges/1/abc.png")),
            DecodeKind::Badge
        );
        assert_eq!(
            kind(&format!(
                "{media}/attachments/1/2/avatars?width=1280&height=1024&format=webp"
            )),
            DecodeKind::Boxed
        );
        assert_eq!(
            kind(&format!("{media}/attachments/1/2/emojis.png")),
            DecodeKind::Unsized
        );
        assert_eq!(
            kind(&format!(
                "{media}/external/sig/https/example.com/icons/x.png"
            )),
            DecodeKind::Unsized
        );
        assert_eq!(
            kind(&format!("{media}/attachments/1/2/cat.png")),
            DecodeKind::Unsized
        );
        assert_eq!(
            kind(&format!(
                "{media}/attachments/1/2/cat.png?width=0&height=10"
            )),
            DecodeKind::Unsized
        );
    }

    #[test]
    fn a_canvas_over_its_kind_is_refused() {
        assert!(DecodeKind::Icon.admit(1024, 1024).is_ok());
        assert_eq!(
            DecodeKind::Icon.admit(1025, 16),
            Err(TooLarge {
                width: 1025,
                height: 16,
                max_edge: 1024
            })
        );
        assert!(DecodeKind::Emoji.admit(513, 1).is_err());
        assert!(DecodeKind::Original.admit(16384, 16384).is_ok());
        assert!(DecodeKind::Original.admit(16385, 1).is_err());
    }

    #[test]
    fn a_decode_costs_what_it_may_hold() {
        // 1024 x 1024 with alpha: 16 MiB + 4 MiB, 1 MiB + 4 MiB, 4 MiB of output.
        let cost = Cost::webp(1024, 1024, true, false);
        assert_eq!(cost.decoder_limit, 20 << 20);
        assert_eq!(cost.total, 29 << 20);
        // Without alpha, the RGB output and its RGBA conversion.
        assert_eq!(Cost::webp(1024, 1024, false, false).total, 32 << 20);
        // An animated GIF's decoder composes frames: three canvases and the frame, beside
        // the frames kept.
        let pixels = 320 * 320;
        let gif = Cost::other(320, 320, pixels * 4, true, true);
        assert_eq!(gif.decoder_limit, pixels * 16);
        assert_eq!(
            Cost::other(320, 320, pixels * 4, true, false).decoder_limit,
            pixels * 8
        );
        // The decoder's budget never takes the pool past full.
        let huge = Cost::webp(16383, 5461, false, false);
        assert!(huge.total > DECODE_POOL_BYTES);
        let large = Cost::webp(4800, 4800, true, false);
        assert!(large.total <= DECODE_POOL_BYTES, "{large:?}");
    }

    #[test]
    fn a_decode_larger_than_the_pool_is_refused_at_once() {
        assert_eq!(
            DecodeSlot::acquire(DECODE_POOL_BYTES + 1).map(|_| ()),
            Err(OverPool(DECODE_POOL_BYTES + 1))
        );
        let slot = DecodeSlot::acquire(DECODE_POOL_BYTES).expect("the whole pool");
        drop(slot);
    }
}
