//! The guild banner of the sidebar (#208): its height (its own aspect, at most 30 % of the
//! window, at least the header), how it collapses as the channel list scrolls, and the
//! frosted header (`GuildBannerCollapse.ts`, `useGuildBannerPresentation.ts`).

use flaxative_ui::screens::main::{
    BANNER_DEFAULT_ASPECT, BannerLayout, banner_collapse_progress, banner_geometry,
    banner_glass_opacity,
};
use serde_json::json;

const HEADER: f32 = 56.0;

#[test]
fn height_is_the_aspect_capped_by_the_window() {
    // 240 px wide at 16:9: 135 px, the list scrolls 79 px before it is gone.
    let geometry = banner_geometry(240.0, Some(900.0), HEADER, 16.0 / 9.0);
    assert!((geometry.height - 135.0).abs() < 0.01, "{geometry:?}");
    assert!((geometry.collapse - 79.0).abs() < 0.01, "{geometry:?}");
    // A low window: 30 % of it.
    let low = banner_geometry(240.0, Some(400.0), HEADER, 16.0 / 9.0);
    assert!((low.height - 120.0).abs() < 0.01, "{low:?}");
    // Never lower than the header.
    let tiny = banner_geometry(240.0, Some(100.0), HEADER, 16.0 / 9.0);
    assert_eq!((tiny.height, tiny.collapse), (HEADER, 0.0));
    // An unknown window does not cap it.
    let open = banner_geometry(480.0, None, HEADER, 16.0 / 9.0);
    assert!((open.height - 270.0).abs() < 0.01, "{open:?}");
}

#[test]
fn collapse_and_glass_follow_the_scroll() {
    assert_eq!(banner_collapse_progress(0.0, 79.0), 0.0);
    assert!((banner_collapse_progress(39.5, 79.0) - 0.5).abs() < 0.001);
    assert_eq!(banner_collapse_progress(500.0, 79.0), 1.0);
    assert_eq!(
        banner_collapse_progress(10.0, 0.0),
        0.0,
        "nothing to collapse"
    );
    assert_eq!(banner_glass_opacity(0.0), 0.0);
    assert!((banner_glass_opacity(8.0) - 0.36).abs() < 0.001);
    assert!((banner_glass_opacity(40.0) - 0.72).abs() < 0.001);
}

#[test]
fn layout_uses_the_banners_own_aspect() {
    let guild = |extra: serde_json::Value| -> fluxer_proto::Guild {
        let mut value = json!({"id": "1", "name": "g", "owner_id": "2", "banner": "abc"});
        if let (Some(value), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
            value.extend(extra.clone());
        }
        serde_json::from_value(value).expect("a guild")
    };
    assert_eq!(
        BannerLayout::of(&guild(json!({}))).aspect,
        Some(BANNER_DEFAULT_ASPECT)
    );
    let wide = BannerLayout::of(&guild(json!({"banner_width": 960, "banner_height": 360})));
    assert!((wide.aspect.expect("an aspect") - 960.0 / 360.0).abs() < 0.001);
    // Clamped to the wide-asset range: 16:9 to 32:9.
    let square = BannerLayout::of(&guild(json!({"banner_width": 500, "banner_height": 500})));
    assert_eq!(square.aspect, Some(BANNER_DEFAULT_ASPECT));
    let strip = BannerLayout::of(&guild(json!({"banner_width": 1000, "banner_height": 100})));
    assert!((strip.aspect.expect("an aspect") - 32.0 / 9.0).abs() < 0.001);
    let detached = BannerLayout::of(&guild(json!({"features": ["DETACHED_BANNER"]})));
    assert!(detached.detached);
    assert_eq!(detached.aspect, None, "its own height then");
}
