//! Avatar and guild icon URLs: the same strings the web app's `AvatarUtils.ts` and
//! `MediaProxyUtils.ts` produce for the same inputs (device pixel ratio 1).

use flaxative_core::media_urls::{
    AvatarSource, MediaProxyOptions, build_media_proxy_url, default_avatar_index, guild_icon_url,
    snap_icon_image_size, snap_media_proxy_image_size,
};
use flaxative_core::media_urls::{MediaProxyQuality, avatar_url};
use fluxer_proto::{Endpoints, Guild, Snowflake, UserPartial, WellKnown};

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const GUILD: &str = include_str!("../../../fixtures/rest/guild.json");

fn endpoints() -> Endpoints {
    serde_json::from_str::<WellKnown>(WELL_KNOWN)
        .expect("well_known fixture")
        .endpoints
}

fn user(id: u64, avatar: Option<&str>) -> UserPartial {
    serde_json::from_value(serde_json::json!({
        "id": id.to_string(),
        "username": "ada",
        "discriminator": "0001",
        "avatar": avatar,
    }))
    .expect("user")
}

fn url_of(source: AvatarSource) -> String {
    match source {
        AvatarSource::Url(url) => url.to_string(),
        AvatarSource::Default(index) => panic!("expected a URL, got default avatar {index}"),
    }
}

/// `getUserAvatarURL({id: '1533494601170563073', avatar: 'a1b2c3d4e5f60718'}, false, 40)` with
/// `RuntimeConfig.mediaEndpoint = 'https://fluxer.forked.io/media'` and `devicePixelRatio` 1:
/// `snapIconImageSize(40)` clamps to the 128 px floor of the icon range.
#[test]
fn avatar_url_matches_web_app_for_known_hash() {
    let source = avatar_url(
        &endpoints(),
        &user(1_533_494_601_170_563_073, Some("a1b2c3d4e5f60718")),
        40,
    );
    assert_eq!(
        url_of(source),
        "https://fluxer.forked.io/media/avatars/1533494601170563073/a1b2c3d4e5f60718.webp?size=128"
    );
}

#[test]
fn avatar_url_snaps_size_to_the_ladder_within_the_icon_range() {
    let user = user(1_533_494_601_170_563_073, Some("a1b2c3d4e5f60718"));
    let size_of = |size: u16| {
        let url = url_of(avatar_url(&endpoints(), &user, size));
        url.rsplit_once("size=").expect("size").1.to_owned()
    };
    assert_eq!(size_of(0), "128");
    assert_eq!(size_of(128), "128");
    assert_eq!(size_of(129), "160");
    assert_eq!(size_of(160), "160");
    assert_eq!(size_of(200), "240");
    assert_eq!(size_of(1024), "1024");
    assert_eq!(size_of(u16::MAX), "1024");
}

/// The static request strips the `a_` marker and never asks for animation.
#[test]
fn animated_avatar_hash_is_requested_static() {
    let source = avatar_url(
        &endpoints(),
        &user(1_533_494_601_170_563_073, Some("a_a1b2c3d4e5f60718")),
        160,
    );
    assert_eq!(
        url_of(source),
        "https://fluxer.forked.io/media/avatars/1533494601170563073/a1b2c3d4e5f60718.webp?size=160"
    );
}

#[test]
fn trailing_slash_on_the_media_endpoint_is_dropped() {
    let mut endpoints = endpoints();
    endpoints.media = "https://media.example/".to_owned();
    let source = avatar_url(&endpoints, &user(42, Some("abc")), 40);
    assert_eq!(
        url_of(source),
        "https://media.example/avatars/42/abc.webp?size=128"
    );
}

/// `getDefaultAvatarIndex`: `Number(BigInt(id) % 6n)`.
#[test]
fn default_avatar_index_matches() {
    assert_eq!(default_avatar_index(Snowflake(0)), 0);
    assert_eq!(default_avatar_index(Snowflake(5)), 5);
    assert_eq!(default_avatar_index(Snowflake(6)), 0);
    assert_eq!(
        default_avatar_index(Snowflake(1_234_567_890_123_456_789)),
        3
    );
    assert_eq!(
        default_avatar_index(Snowflake(1_422_219_538_120_359_936)),
        0
    );
    assert_eq!(default_avatar_index(Snowflake(u64::MAX)), 3);

    let no_avatar = user(1_234_567_890_123_456_789, None);
    assert_eq!(
        avatar_url(&endpoints(), &no_avatar, 40),
        AvatarSource::Default(3)
    );
    let empty_avatar = user(1_234_567_890_123_456_789, Some(""));
    assert_eq!(
        avatar_url(&endpoints(), &empty_avatar, 40),
        AvatarSource::Default(3)
    );
}

/// Server data must never panic the client: a media endpoint that is empty or not a URL
/// falls back to the default avatar (the web app renders an empty `src`).
#[test]
fn unusable_media_endpoint_falls_back_to_default_avatar() {
    let user = user(7, Some("abc"));
    for media in ["", "not a url", "/relative/media"] {
        let mut endpoints = endpoints();
        endpoints.media = media.to_owned();
        assert_eq!(
            avatar_url(&endpoints, &user, 40),
            AvatarSource::Default(1),
            "{media:?}"
        );
        let guild: Guild = serde_json::from_str(GUILD).expect("guild fixture");
        assert_eq!(guild_icon_url(&endpoints, &guild, 44), None, "{media:?}");
    }
}

/// `getGuildIconURL({id, icon})`: `icons/{id}/{hash}.webp`, size snapped like avatars.
#[test]
fn guild_icon_url_matches_web_app() {
    let mut guild: Guild = serde_json::from_str(GUILD).expect("guild fixture");
    guild.icon = Some("0f1e2d3c4b5a6978".to_owned());
    let url = guild_icon_url(&endpoints(), &guild, 160).expect("icon url");
    assert_eq!(
        url.as_str(),
        "https://fluxer.forked.io/media/icons/1533494601170563073/0f1e2d3c4b5a6978.webp?size=160"
    );

    guild.icon = Some("a_0f1e2d3c4b5a6978".to_owned());
    let url = guild_icon_url(&endpoints(), &guild, 44).expect("icon url");
    assert_eq!(
        url.as_str(),
        "https://fluxer.forked.io/media/icons/1533494601170563073/0f1e2d3c4b5a6978.webp?size=128"
    );

    guild.icon = None;
    assert_eq!(guild_icon_url(&endpoints(), &guild, 160), None);
    guild.icon = Some(String::new());
    assert_eq!(guild_icon_url(&endpoints(), &guild, 160), None);
}

#[test]
fn snapping_follows_the_media_proxy_size_ladder() {
    assert_eq!(snap_media_proxy_image_size(0), 16);
    assert_eq!(snap_media_proxy_image_size(16), 16);
    assert_eq!(snap_media_proxy_image_size(17), 20);
    assert_eq!(snap_media_proxy_image_size(40), 40);
    assert_eq!(snap_media_proxy_image_size(41), 44);
    assert_eq!(snap_media_proxy_image_size(5000), 8192);
    assert_eq!(snap_media_proxy_image_size(u32::MAX), 16384);

    assert_eq!(snap_icon_image_size(40), 128);
    assert_eq!(snap_icon_image_size(300), 300);
    assert_eq!(snap_icon_image_size(4000), 1024);
}

/// `buildMediaProxyURL`: parameters are set in the web app's order and `animated` is removed
/// unless it is explicitly `true`.
#[test]
fn build_media_proxy_url_appends_parameters_like_the_web_app() {
    let plain = build_media_proxy_url(
        "https://media.example/attachments/1/2/cat.png?animated=true&ex=1",
        &MediaProxyOptions::default(),
    )
    .expect("url");
    assert_eq!(
        plain.as_str(),
        "https://media.example/attachments/1/2/cat.png?ex=1"
    );

    let full = build_media_proxy_url(
        "https://media.example/attachments/1/2/cat.png?width=1",
        &MediaProxyOptions {
            width: Some(319.2),
            height: Some(200.0),
            format: Some("webp".to_owned()),
            quality: Some(MediaProxyQuality::Lossless),
            animated: Some(true),
        },
    )
    .expect("url");
    assert_eq!(
        full.as_str(),
        "https://media.example/attachments/1/2/cat.png?width=320&format=webp&height=200&quality=lossless&animated=true"
    );

    // Non-finite and non-positive dimensions are ignored.
    let ignored = build_media_proxy_url(
        "https://media.example/a.png",
        &MediaProxyOptions {
            width: Some(f64::NAN),
            height: Some(0.0),
            ..MediaProxyOptions::default()
        },
    )
    .expect("url");
    assert_eq!(ignored.as_str(), "https://media.example/a.png");

    // SVGs are served as they are.
    let svg = build_media_proxy_url(
        "https://media.example/logo.SVG?animated=true",
        &MediaProxyOptions {
            width: Some(64.0),
            ..MediaProxyOptions::default()
        },
    )
    .expect("url");
    assert_eq!(svg.as_str(), "https://media.example/logo.SVG?animated=true");

    assert_eq!(
        build_media_proxy_url("", &MediaProxyOptions::default()),
        None
    );
    assert_eq!(
        build_media_proxy_url("nope", &MediaProxyOptions::default()),
        None
    );
}

// --- Animated variants, member avatars, banners, group DM icons -------------------------
//
// The expected strings are what `fluxer_app/src/features/user/utils/AvatarUtils.ts` builds
// with `RuntimeConfig.mediaEndpoint` = the fixture's `endpoints.media` (shaped like a real
// instance's discovery document: `https://<host>/media`) and `devicePixelRatio` 1.

use flaxative_core::media_urls::{
    Avatar, DEFAULT_AVATAR_PRIMARY_COLORS, MediaImage, channel_icon, default_avatar_primary_color,
    guild_banner, guild_icon, is_animated_hash, member_avatar, snap_wide_asset_image_size,
    user_avatar,
};

const MEDIA: &str = "https://fluxer.forked.io/media";

fn remote(avatar: Avatar) -> MediaImage {
    match avatar {
        Avatar::Remote(image) => image,
        Avatar::Default(index) => panic!("expected a remote avatar, got default {index}"),
    }
}

/// `getUserAvatarURL(user, false)` and `getUserAvatarURL(user, true)` for an `a_` hash: the
/// still file name drops the marker, the animated one keeps it and adds `animated=true`.
#[test]
fn animated_user_avatar_has_both_variants() {
    let user = user(1_533_494_601_170_563_073, Some("a_0f1e2d3c4b5a6978"));
    let image = remote(user_avatar(&endpoints(), &user, 160));
    assert_eq!(
        image.still.as_str(),
        format!("{MEDIA}/avatars/1533494601170563073/0f1e2d3c4b5a6978.webp?size=160")
    );
    assert_eq!(
        image.animated.as_ref().map(url::Url::as_str),
        Some(
            format!(
                "{MEDIA}/avatars/1533494601170563073/a_0f1e2d3c4b5a6978.webp?size=160&animated=true"
            )
            .as_str()
        )
    );
    assert_eq!(image.pick(false), &image.still);
    assert_eq!(Some(image.pick(true)), image.animated.as_ref());
}

#[test]
fn still_avatar_has_no_animated_variant() {
    let user = user(42, Some("0f1e2d3c4b5a6978"));
    let image = remote(user_avatar(&endpoints(), &user, 160));
    assert_eq!(image.animated, None);
    assert_eq!(image.pick(true), &image.still);
}

#[test]
fn user_without_avatar_gets_the_default_and_its_colour() {
    let user = user(1_533_494_601_170_563_073, None);
    assert_eq!(user_avatar(&endpoints(), &user, 160), Avatar::Default(5));
    assert_eq!(default_avatar_primary_color(user.id), 0x006a_7282);
    assert_eq!(DEFAULT_AVATAR_PRIMARY_COLORS.len(), 6);
}

/// `getGuildMemberAvatarURL`: the member's per-guild avatar wins over the user's.
#[test]
fn member_avatar_uses_the_guild_path_then_falls_back() {
    let guild = Snowflake(1_554_245_914_976_059_392);
    let user = user(1_533_494_601_170_563_073, Some("a_0f1e2d3c4b5a6978"));
    let image = remote(member_avatar(
        &endpoints(),
        guild,
        &user,
        Some("a_1122334455667788"),
        160,
    ));
    assert_eq!(
        image.still.as_str(),
        format!(
            "{MEDIA}/guilds/1554245914976059392/users/1533494601170563073/avatars/1122334455667788.webp?size=160"
        )
    );
    assert_eq!(
        image.animated.as_ref().map(url::Url::as_str),
        Some(format!(
            "{MEDIA}/guilds/1554245914976059392/users/1533494601170563073/avatars/a_1122334455667788.webp?size=160&animated=true"
        ).as_str())
    );
    assert_eq!(
        member_avatar(&endpoints(), guild, &user, None, 160),
        user_avatar(&endpoints(), &user, 160)
    );
}

/// `getGuildIconURL({id, icon}, animated)`: always `MEDIA_PROXY_ICON_SIZE_DEFAULT` (160).
#[test]
fn guild_icon_variants() {
    let guild = Snowflake(1_554_245_914_976_059_392);
    let image = guild_icon(&endpoints(), guild, Some("a_99aabbccddeeff00")).expect("icon");
    assert_eq!(
        image.still.as_str(),
        format!("{MEDIA}/icons/1554245914976059392/99aabbccddeeff00.webp?size=160")
    );
    assert_eq!(
        image.animated.as_ref().map(url::Url::as_str),
        Some(
            format!(
                "{MEDIA}/icons/1554245914976059392/a_99aabbccddeeff00.webp?size=160&animated=true"
            )
            .as_str()
        )
    );
    assert_eq!(guild_icon(&endpoints(), guild, None), None);
    assert_eq!(guild_icon(&endpoints(), guild, Some("")), None);
}

/// `getGuildBannerURL`: `snapWideAssetImageSize(360)` is 480, the floor of the wide range.
#[test]
fn guild_banner_variants() {
    let guild = Snowflake(1_554_245_914_976_059_392);
    let image = guild_banner(&endpoints(), guild, Some("0011223344556677")).expect("banner");
    assert_eq!(
        image.still.as_str(),
        format!("{MEDIA}/banners/1554245914976059392/0011223344556677.webp?size=480")
    );
    assert_eq!(image.animated, None);
    let animated = guild_banner(&endpoints(), guild, Some("a_0011223344556677")).expect("banner");
    assert_eq!(
        animated.animated.as_ref().map(url::Url::as_str),
        Some(
            format!(
                "{MEDIA}/banners/1554245914976059392/a_0011223344556677.webp?size=480&animated=true"
            )
            .as_str()
        )
    );
    assert_eq!(snap_wide_asset_image_size(0), 480);
    assert_eq!(snap_wide_asset_image_size(5000), 2048);
}

#[test]
fn group_dm_icon() {
    let channel = Snowflake(1_554_245_923_565_993_984);
    let image = channel_icon(&endpoints(), channel, Some("0011223344556677"), 32).expect("icon");
    assert_eq!(
        image.still.as_str(),
        format!("{MEDIA}/icons/1554245923565993984/0011223344556677.webp?size=128")
    );
}

/// Hashes are server data: anything that is not one plain path segment gives no URL.
#[test]
fn hostile_hashes_give_no_url() {
    let guild = Snowflake(1);
    for hash in ["../x", "a/b", "a?b", "a#b", "a b", "a%2f", "é"] {
        assert_eq!(guild_icon(&endpoints(), guild, Some(hash)), None, "{hash}");
        assert_eq!(
            user_avatar(&endpoints(), &user(7, Some(hash)), 160),
            Avatar::Default(default_avatar_index(Snowflake(7))),
            "{hash}"
        );
    }
    assert!(is_animated_hash("a_1"));
    assert!(!is_animated_hash("ab"));
}

/// `buildCustomEmojiURL({id, animated, size})` (`feat/expressions/utils/CustomEmojiImageUrl.ts`):
/// `getEmojiURL` (`mediaUrl('emojis/{id}.webp', {animated})`, `AvatarUtils.ts:567-577`) with
/// `size` set after the proxy parameters. Messages use 128, jumbo emoji 240
/// (`EmojiDetector.ts:getEmojiRenderUrl`).
#[test]
fn custom_emoji_url_matches_web_app() {
    use flaxative_core::media_urls::custom_emoji;
    let id = Snowflake(1_533_494_601_170_563_073);
    assert_eq!(
        custom_emoji(&endpoints(), id, false, 128).map(|url| url.to_string()),
        Some("https://fluxer.forked.io/media/emojis/1533494601170563073.webp?size=128".to_owned())
    );
    assert_eq!(
        custom_emoji(&endpoints(), id, true, 240).map(|url| url.to_string()),
        Some(
            "https://fluxer.forked.io/media/emojis/1533494601170563073.webp?animated=true&size=240"
                .to_owned()
        )
    );
    let mut empty = endpoints();
    empty.media = String::new();
    assert_eq!(custom_emoji(&empty, id, false, 128), None);
}

/// `getStickerURL({id, animated, size})` (`AvatarUtils.ts:583-603`): `size` is 320 or 160,
/// set before the proxy's `animated`.
#[test]
fn sticker_url_matches_web_app() {
    use flaxative_core::media_urls::sticker;
    let id = Snowflake(42);
    assert_eq!(
        sticker(&endpoints(), id, false, 320).map(|url| url.to_string()),
        Some("https://fluxer.forked.io/media/stickers/42.webp?size=320".to_owned())
    );
    assert_eq!(
        sticker(&endpoints(), id, true, 100).map(|url| url.to_string()),
        Some("https://fluxer.forked.io/media/stickers/42.webp?size=160&animated=true".to_owned())
    );
}

/// `getEmojiURL(unicode)` (`feat/expressions/utils/EmojiUtils.ts:27-53`):
/// `{staticCdn}/emoji/{codepoints}.svg?v=2`.
#[test]
fn twemoji_url_matches_web_app() {
    use flaxative_core::media_urls::twemoji;
    assert_eq!(
        twemoji(&endpoints(), "❤️").map(|url| url.to_string()),
        Some("https://fluxer.forked.io/emoji/2764.svg?v=2".to_owned())
    );
    assert_eq!(
        twemoji(&endpoints(), "👨‍👩‍👧").map(|url| url.to_string()),
        Some("https://fluxer.forked.io/emoji/1f468-200d-1f469-200d-1f467.svg?v=2".to_owned())
    );
    assert_eq!(twemoji(&endpoints(), ""), None);
    let mut empty = endpoints();
    empty.static_cdn = String::new();
    assert_eq!(twemoji(&empty, "❤️"), None);
}

/// #210: `getRoleIconURL`: `{media}/role-icons/{role}/{hash}.webp?size=..`, the size snapped
/// into 16–512; a `data:` icon or a bad hash gives nothing.
#[test]
fn role_icon_url() {
    let endpoints = endpoints();
    let role = Snowflake(1_554_245_914_976_059_999);
    let url = flaxative_core::media_urls::role_icon(&endpoints, role, "abc123", 40).expect("a URL");
    assert!(
        url.as_str()
            .contains(&format!("/role-icons/{}/abc123.webp?size=40", role.0)),
        "{url}"
    );
    let tiny = flaxative_core::media_urls::role_icon(&endpoints, role, "abc123", 4).expect("a URL");
    assert!(tiny.as_str().contains("size=16"), "{tiny}");
    let huge =
        flaxative_core::media_urls::role_icon(&endpoints, role, "abc123", 4000).expect("a URL");
    assert!(huge.as_str().contains("size=512"), "{huge}");
    assert!(
        flaxative_core::media_urls::role_icon(&endpoints, role, "data:image/png;base64,AA", 40)
            .is_none()
    );
    assert!(flaxative_core::media_urls::role_icon(&endpoints, role, "../x", 40).is_none());
}

/// #632: `getGuildEmbedSplashURL` (size 1024) for the invite card and `getGuildSplashURL`
/// (4096, snapped into the wide range: 2048) behind the accept modal.
#[test]
fn guild_splash_urls() {
    use flaxative_core::media_urls::{guild_embed_splash, guild_splash};
    let guild = Snowflake(1_554_245_914_976_059_392);
    let embed = guild_embed_splash(&endpoints(), guild, Some("0011223344556677")).expect("one");
    assert_eq!(
        embed.still.as_str(),
        format!("{MEDIA}/embed-splashes/1554245914976059392/0011223344556677.webp?size=1024")
    );
    let splash = guild_splash(&endpoints(), guild, Some("0011223344556677")).expect("one");
    assert_eq!(
        splash.still.as_str(),
        format!("{MEDIA}/splashes/1554245914976059392/0011223344556677.webp?size=2048")
    );
    assert_eq!(guild_embed_splash(&endpoints(), guild, None), None);
    assert_eq!(guild_splash(&endpoints(), guild, Some("")), None);
}
