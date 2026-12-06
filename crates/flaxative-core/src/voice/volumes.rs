//! Per-user volume and local mute (the original's persisted `ParticipantVolume` store), and
//! the gain they turn into (Voice spec §5.2 "Gain").
//!
//! Both are the listener's own choices about other people: they belong to this machine, are
//! kept in the local settings and apply to every call.

use std::collections::{HashMap, HashSet};

use fluxer_proto::Snowflake;

/// The highest volume a user (or the output) can be set to, in percent.
pub const MAX_VOLUME_PERCENT: u8 = 200;
/// The volume of a user nothing was chosen for, in percent.
pub const DEFAULT_VOLUME_PERCENT: u8 = 100;

/// Gain at [`MAX_VOLUME_PERCENT`] on the curve.
const MAX_GAIN: f32 = 4.0;
/// Exponent of the quiet half of the curve: 0 % sits 1.2 decades below unity.
const QUIET_RANGE_EXPONENT: f32 = 1.2;

/// How loud the user wants to hear each other user, and whom they do not want to hear.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParticipantVolumes {
    /// Volume per user in percent, 0–200. A user without an entry is at 100 %.
    pub volumes: HashMap<Snowflake, u8>,
    /// Users muted for this listener only: their microphones are not received.
    pub local_mutes: HashSet<Snowflake>,
}

impl ParticipantVolumes {
    /// The volume of a user in percent, 0–200.
    #[must_use]
    pub fn volume(&self, user_id: Snowflake) -> u8 {
        self.volumes
            .get(&user_id)
            .map_or(DEFAULT_VOLUME_PERCENT, |percent| {
                (*percent).min(MAX_VOLUME_PERCENT)
            })
    }

    /// Whether the listener muted this user for themselves.
    #[must_use]
    pub fn is_locally_muted(&self, user_id: Snowflake) -> bool {
        self.local_mutes.contains(&user_id)
    }

    /// The volumes as loaded from the settings file, where anything can be written: nothing
    /// above [`MAX_VOLUME_PERCENT`].
    #[must_use]
    pub fn normalized(mut self) -> Self {
        for percent in self.volumes.values_mut() {
            *percent = (*percent).min(MAX_VOLUME_PERCENT);
        }
        self
    }

    /// Sets the volume of a user; the default is not stored.
    pub(crate) fn set_volume(&mut self, user_id: Snowflake, percent: u8) {
        let percent = percent.min(MAX_VOLUME_PERCENT);
        if percent == DEFAULT_VOLUME_PERCENT {
            self.volumes.remove(&user_id);
        } else {
            self.volumes.insert(user_id, percent);
        }
    }

    pub(crate) fn set_local_mute(&mut self, user_id: Snowflake, muted: bool) {
        if muted {
            self.local_mutes.insert(user_id);
        } else {
            self.local_mutes.remove(&user_id);
        }
    }
}

/// The gain of one volume slider (the original's `boostedVoiceVolumePercentToTrackVolume`,
/// facts §3):
///
/// - up to 100 %: `10^(((p - 100) / 100) * 1.2)`, so 50 % is `10^-0.6`;
/// - above 100 %: `4^((p - 100) / 100)`, so 150 % is 2 and 200 % (and anything beyond) is 4;
/// - exactly 0 % is silence.
///
/// `flaxative-audio` has the same curve for its own use; this crate does not depend on it.
#[must_use]
pub fn volume_gain(percent: u8) -> f32 {
    let percent = f32::from(percent.min(MAX_VOLUME_PERCENT));
    let unity = f32::from(DEFAULT_VOLUME_PERCENT);
    if percent == 0.0 {
        0.0
    } else if percent <= unity {
        10_f32.powf((percent - unity) / unity * QUIET_RANGE_EXPONENT)
    } else {
        MAX_GAIN.powf((percent - unity) / (f32::from(MAX_VOLUME_PERCENT) - unity))
    }
}

/// The playback gain of a remote user: the curve of their volume times the output volume.
/// As in the original (`composeVoiceVolumeGain`), the output volume goes through the same
/// curve, so 100 % leaves the user's gain as it is.
#[must_use]
pub fn participant_gain(user_percent: u8, output_percent: u8) -> f32 {
    volume_gain(user_percent) * volume_gain(output_percent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_volume_is_not_stored() {
        let mut volumes = ParticipantVolumes::default();
        let user = Snowflake(1);
        volumes.set_volume(user, 30);
        assert_eq!(volumes.volume(user), 30);
        volumes.set_volume(user, 100);
        assert_eq!(volumes, ParticipantVolumes::default());
        volumes.set_volume(user, 255);
        assert_eq!(volumes.volume(user), 200);
    }

    #[test]
    fn curve_is_monotonic_and_continuous_at_unity() {
        let mut last = -1.0;
        for percent in 0..=u8::MAX {
            let gain = volume_gain(percent);
            assert!(gain >= last, "{percent}");
            last = gain;
        }
        assert!((volume_gain(100) - 1.0).abs() < 1e-6);
        assert!((volume_gain(1) - 10_f32.powf(-1.188)).abs() < 1e-4);
    }
}
