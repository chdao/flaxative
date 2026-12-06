//! What the instance lets this user stream (spec §3.3): the higher-quality entitlement, the
//! bitrate ceiling, and whether the instance has premium at all.
//!
//! The original (`VideoQualityEntitlement.ts`, `LimitResolverAdapter.ts`):
//!
//! - higher quality = a peer-to-peer channel, or the limit `feature_higher_video_quality`
//!   above 0 (fallback 0). This client never joins peer-to-peer, so the limit decides;
//! - ceiling = the limit `max_screen_share_bitrate` (fallback 9 000 000), floored; brought
//!   into 1–50 Mbit/s (`MIN_`/`MAX_SCREEN_SHARE_BITRATE_CEILING`);
//! - a limit that does not resolve, is not finite or is negative takes the fallback, as does
//!   an instance without limits.
//!
//! The limits are resolved for the user's traits, which `UserPrivate` does not model yet
//! (none: only unfiltered rules apply), and the features of the guild of the selected
//! channel, as the original's `LimitContext.current()`.

use std::collections::BTreeSet;

use fluxer_proto::limits::{self, FEATURE_HIGHER_VIDEO_QUALITY, MAX_SCREEN_SHARE_BITRATE};

use crate::app::App;
use crate::channels::Channels;
use crate::guilds::Guilds;
use crate::session::Session;
use crate::ui::UiState;

/// The bitrate ceiling without a limit, and the reference the bitrate table is written for
/// (`MAX_SCREEN_SHARE_BITRATE` of `LimitConstants.ts`), in bits per second.
pub const DEFAULT_BITRATE_CEILING: u32 = 9_000_000;
/// The lowest ceiling an instance can set (`MIN_SCREEN_SHARE_BITRATE_CEILING`).
pub const MIN_BITRATE_CEILING: u32 = 1_000_000;
/// The highest ceiling an instance can set (`MAX_SCREEN_SHARE_BITRATE_CEILING`).
pub const MAX_BITRATE_CEILING: u32 = 50_000_000;

/// What the instance lets this user stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct QualityEntitlement {
    /// Above 720p30, and a bitrate of one's own (`hasHigherVideoQuality`).
    pub higher_quality: bool,
    /// The most bits per second a share may use.
    pub bitrate_ceiling: u32,
    /// The instance has premium, so options above the free tier are shown with the premium
    /// badge (`shouldShowPremiumFeatures`); without it they are not offered.
    pub premium_exists: bool,
}

impl Default for QualityEntitlement {
    /// The original's fallbacks: no higher quality, the default ceiling, no premium.
    fn default() -> Self {
        Self {
            higher_quality: false,
            bitrate_ceiling: DEFAULT_BITRATE_CEILING,
            premium_exists: false,
        }
    }
}

/// What the instance lets the logged-in user stream right now.
#[must_use]
pub fn entitlement(app: &App) -> QualityEntitlement {
    QualityEntitlement::resolve(&app.session, &app.ui, &app.guilds, &app.channels)
}

impl QualityEntitlement {
    /// [`entitlement`], from the parts of the store it reads.
    pub(crate) fn resolve(
        session: &Session,
        ui: &UiState,
        guilds: &Guilds,
        channels: &Channels,
    ) -> Self {
        let premium_exists = session.premium_features;
        let Some(config) = session.limits.as_deref() else {
            return Self {
                premium_exists,
                ..Self::default()
            };
        };
        let traits = session.traits();
        let features: BTreeSet<String> = ui
            .selected_channel
            .and_then(|channel| channels.by_id.get(&channel))
            .and_then(|channel| channel.guild_id)
            .and_then(|guild| guilds.by_id.get(&guild))
            .map(|record| record.guild.features.iter().cloned().collect())
            .unwrap_or_default();
        // `LimitResolver.resolve`: not finite or negative → the fallback; otherwise floored.
        let resolve = |key: &str| {
            limits::resolve(config, key, &traits, &features)
                .filter(|value| value.is_finite() && *value >= 0.0)
                .map(f64::floor)
        };
        let higher_quality = resolve(FEATURE_HIGHER_VIDEO_QUALITY).is_some_and(|value| value > 0.0);
        let bitrate_ceiling =
            resolve(MAX_SCREEN_SHARE_BITRATE).map_or(DEFAULT_BITRATE_CEILING, ceiling_bps);
        Self {
            higher_quality,
            bitrate_ceiling,
            premium_exists,
        }
    }
}

/// A resolved ceiling as bits per second, within the range an instance can set.
fn ceiling_bps(value: f64) -> u32 {
    let clamped = value.clamp(
        f64::from(MIN_BITRATE_CEILING),
        f64::from(MAX_BITRATE_CEILING),
    );
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped into 1 000 000..=50 000 000 above"
    )]
    let bps = clamped as u32;
    bps
}
