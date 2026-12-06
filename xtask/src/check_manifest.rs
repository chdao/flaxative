//! `cargo xtask check-manifest <file> --channel <nightly|stable> --feed-base <url>`: reads an
//! update manifest with the client's own parser (`fluxer_proto::update::parse_manifest`, Text
//! chat 69), as a client would read it from `<feed-base>/<channel>.json`, and prints its
//! version. `tools/release/promote-stable.sh` runs it on the manifest it is about to publish as
//! the stable feed (auto-update spec §3.4 step 2), so a manifest the client would refuse is
//! never published.

use std::path::Path;

use anyhow::{Context, Result, anyhow};
use fluxer_proto::update::{Channel as ProtoChannel, ReleaseVersion, parse_manifest};
use url::Url;

use crate::package::Channel;

/// Checks the manifest at `file` and prints its version on stdout.
pub fn run(file: &Path, channel: Channel, feed_base: &str) -> Result<()> {
    let bytes = std::fs::read(file).with_context(|| format!("read {}", file.display()))?;
    let version = check(&bytes, channel, feed_base)?;
    println!("{version}");
    Ok(())
}

/// The manifest's version when `bytes` is a manifest the client accepts from the feed of
/// `channel` under `feed_base`; otherwise the `ManifestError`.
pub fn check(bytes: &[u8], channel: Channel, feed_base: &str) -> Result<ReleaseVersion> {
    let (expected, name) = match channel {
        Channel::Nightly => (ProtoChannel::Nightly, "nightly"),
        Channel::Stable => (ProtoChannel::Stable, "stable"),
    };
    let feed_url = format!("{}/{name}.json", feed_base.trim_end_matches('/'));
    let feed_url =
        Url::parse(&feed_url).with_context(|| format!("--feed-base {feed_base} is not a URL"))?;
    let manifest = parse_manifest(bytes, &feed_url, expected)
        .map_err(|err| anyhow!("not a valid {name} feed manifest: {err}"))?;
    Ok(manifest.version)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEED_BASE: &str =
        "https://git.forked.io/charles/fluxer-native/releases/download/update-feed";

    /// The fixture release's `latest.json` (`xtask/tests/fixtures/release/promote/`), on `channel`.
    fn manifest(channel: &str) -> Vec<u8> {
        let text =
            include_str!("../tests/fixtures/release/promote/native-2026.1113.412/latest.json");
        let mut value: serde_json::Value = serde_json::from_str(text).expect("fixture JSON");
        value["channel"] = channel.into();
        serde_json::to_vec(&value).expect("JSON")
    }

    #[test]
    fn check_manifest_accepts_a_stable_manifest_and_prints_the_version() {
        let version = check(&manifest("stable"), Channel::Stable, FEED_BASE).expect("valid");
        assert_eq!(version.to_string(), "2026.1113.412");
        // A trailing slash on the base is the same feed.
        let version = check(
            &manifest("stable"),
            Channel::Stable,
            &format!("{FEED_BASE}/"),
        )
        .expect("valid");
        assert_eq!(version.to_string(), "2026.1113.412");
        // The nightly manifest on its own feed, too.
        check(&manifest("nightly"), Channel::Nightly, FEED_BASE).expect("valid nightly");
    }

    #[test]
    fn check_manifest_refuses_a_channel_mismatch() {
        let err = check(&manifest("nightly"), Channel::Stable, FEED_BASE)
            .expect_err("a nightly manifest is not a stable feed");
        assert!(err.to_string().contains("another channel"), "{err:#}");
        let err = check(&manifest("stable"), Channel::Nightly, FEED_BASE).expect_err("mismatch");
        assert!(err.to_string().contains("another channel"), "{err:#}");
    }

    #[test]
    fn check_manifest_refuses_assets_off_the_feed_origin_and_bad_input() {
        // The asset URLs are on git.forked.io; a feed elsewhere does not vouch for them.
        let err = check(
            &manifest("stable"),
            Channel::Stable,
            "https://example.com/releases/download/update-feed",
        )
        .expect_err("foreign origin");
        assert!(err.to_string().contains("asset"), "{err:#}");
        assert!(check(b"{", Channel::Stable, FEED_BASE).is_err());
        assert!(check(&manifest("stable"), Channel::Stable, "not a url").is_err());
    }
}
