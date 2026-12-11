//! What the update button, the Updates settings and the client info footer show (update
//! §4.7, §6). Texts from the original's `UpdaterIcon.tsx`, `UpdaterModalCommands.tsx` and
//! `ClientInfo.tsx` where it has them, the rest from update §4.4/§6.

use flaxative_i18n::{msg, t, tf};
use fluxer_proto::update::{ChangeKind, ChangelogVersion, Channel, ReleaseVersion};

use crate::app::App;
use crate::update::{DisabledReason, UpdatePhase, UpdateStatus};

/// The glyph of the update button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateIcon {
    /// `DownloadSimple`: an update is there to install.
    Download,
    /// `ArrowClockwise`, spinning: downloading or installing.
    Spinning,
    /// `DownloadSimple` in the danger colour: a user-started action failed.
    Error,
}

/// The header's update button.
#[derive(Clone, Debug, PartialEq)]
pub struct UpdateButtonModel {
    pub icon: UpdateIcon,
    pub tooltip: String,
    pub enabled: bool,
    /// 0 to 1 while a user-started download runs with a known size.
    pub progress: Option<f32>,
}

/// The update button, or `None` when it is hidden: disabled, idle, checking, up to date, and
/// during background downloads and after background failures (update §4.7). A background
/// download of a newer release while one is ready keeps the button (#740).
#[must_use]
pub fn update_button(app: &App) -> Option<UpdateButtonModel> {
    let model = |icon, tooltip: &'static str, enabled, progress| UpdateButtonModel {
        icon,
        tooltip: t(tooltip).to_owned(),
        enabled,
        progress,
    };
    match &app.machine.update.status {
        UpdateStatus::Available { .. } | UpdateStatus::Ready { .. } => Some(model(
            UpdateIcon::Download,
            msg!("Update available"),
            true,
            None,
        )),
        UpdateStatus::Downloading {
            user_started: false,
            ..
        } if app.machine.update.staged().is_some() => Some(model(
            UpdateIcon::Download,
            msg!("Update available"),
            true,
            None,
        )),
        UpdateStatus::Downloading {
            received,
            total,
            user_started: true,
            ..
        } => {
            let (mut tooltip, progress) = match percent(*received, *total) {
                Some(percent) => (
                    tf!("Updating… {percent}%", percent = percent),
                    Some(fraction(*received, *total)),
                ),
                None => (t(msg!("Updating…")).to_owned(), None),
            };
            // A newer release downloading before an install: a click stops it and installs
            // the update already downloaded (#744).
            let skip = app.machine.update.can_skip_download();
            if let (true, Some(staged)) = (skip, app.machine.update.staged()) {
                tooltip = tf!(
                    "{tooltip} — click to install {version} now",
                    tooltip = tooltip,
                    version = staged.version.to_string()
                );
            }
            Some(UpdateButtonModel {
                icon: UpdateIcon::Spinning,
                tooltip,
                enabled: skip,
                progress,
            })
        }
        UpdateStatus::Applying { .. } => {
            Some(model(UpdateIcon::Spinning, msg!("Updating…"), false, None))
        }
        UpdateStatus::Failed {
            user_started: true, ..
        } => Some(model(UpdateIcon::Error, msg!("Update failed"), true, None)),
        _ => None,
    }
}

/// Whole percent received, `None` without a size.
fn percent(received: u64, total: u64) -> Option<u64> {
    (total > 0).then(|| (u128::from(received.min(total)) * 100 / u128::from(total)) as u64)
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "a progress bar needs no more than f32 precision"
)]
fn fraction(received: u64, total: u64) -> f32 {
    (received.min(total) as f64 / total as f64) as f32
}

/// Advanced → "Updates" (update §6.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateSettingsModel {
    /// "Current version 2026.1113.412 (Nightly)", or "Development build".
    pub version_line: String,
    /// The section shows only "This is a development build. It does not update itself."
    /// (and [`Self::install_location`]).
    pub development_build: bool,
    /// The folder the running app is installed in, shown under the version with a button
    /// that opens it (#614); `None` until the runtime said where it is.
    pub install_location: Option<String>,
    /// The channel followed.
    pub channel: Channel,
    /// Whether the stable channel has a release: `Some(false)` disables the option with "No
    /// stable release yet"; `None` until it was checked.
    pub stable_published: Option<bool>,
    /// "Install updates automatically when quitting".
    pub automatic: bool,
    /// What the last check found or the update is doing.
    pub status_line: Option<String>,
    /// "Check for updates" can be clicked.
    pub check_enabled: bool,
    /// "What's new" under the status line; `None` when the last check brought no changelog
    /// for it.
    pub whats_new: Option<WhatsNew>,
}

/// How many lines "What's new" shows folded when the update has no highlights (and at most
/// as many highlights).
pub const WHATS_NEW_FOLDED: usize = 5;
/// The toggle that unfolds "What's new".
pub const SHOW_ALL_CHANGES: &str = msg!("Show all changes");
/// The toggle that folds it again.
pub const SHOW_FEWER_CHANGES: &str = msg!("Show fewer changes");

/// One line of "What's new": plain text and the issue number it may end with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeLine {
    pub text: String,
    pub issue: Option<u32>,
    /// A highlight (`### Highlights`), drawn stronger.
    pub highlight: bool,
}

/// "What's new" of the Updates section, from the changelog of the last manifest fetched.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhatsNew {
    /// "What's new" (an update is offered) or "What's new in 2026.1202.589" (the version
    /// running, as an expander).
    pub title: String,
    /// The title is a button that opens and closes the lines (up to date).
    pub expander: bool,
    /// The expander is open, or the list unfolded.
    pub expanded: bool,
    /// The lines shown now: highlights first, then fixes, then the rest, newest version
    /// first within each.
    pub lines: Vec<ChangeLine>,
    /// "Show all changes" / "Show fewer changes" under the lines, with the value it sends;
    /// `None` when nothing is folded away (and for the expander).
    pub toggle: Option<(&'static str, bool)>,
}

/// "What's new" for a build at `installed`: with an update to `offered`, the lines of every
/// version newer than `installed` up to `offered`, folded to the highlights (at most
/// [`WHATS_NEW_FOLDED`]) or, without highlights, the first [`WHATS_NEW_FOLDED`] lines, unless
/// `expanded`; without one, `installed`'s own lines behind a "What's new in <installed>"
/// expander. `None` when there is nothing to show.
#[must_use]
pub fn whats_new(
    changelog: &[ChangelogVersion],
    installed: ReleaseVersion,
    offered: Option<ReleaseVersion>,
    expanded: bool,
) -> Option<WhatsNew> {
    let lines = |pick: &dyn Fn(ReleaseVersion) -> bool| -> Vec<ChangeLine> {
        let mut picked: Vec<(ChangeKind, ChangeLine)> = Vec::new();
        let mut versions: Vec<&ChangelogVersion> =
            changelog.iter().filter(|v| pick(v.version)).collect();
        versions.sort_by_key(|v| std::cmp::Reverse(v.version));
        for version in versions {
            for entry in &version.entries {
                picked.push((
                    entry.kind,
                    ChangeLine {
                        text: entry.text.clone(),
                        issue: entry.issue,
                        highlight: entry.kind == ChangeKind::Highlight,
                    },
                ));
            }
        }
        // Stable: the version order stays within a kind.
        picked.sort_by_key(|(kind, _)| *kind);
        picked.into_iter().map(|(_, line)| line).collect()
    };
    match offered {
        Some(offered) => {
            let all = lines(&|v| v > installed && v <= offered);
            if all.is_empty() {
                return None;
            }
            let highlights = all.iter().take_while(|line| line.highlight).count();
            let folded = if highlights > 0 {
                highlights.min(WHATS_NEW_FOLDED)
            } else {
                WHATS_NEW_FOLDED.min(all.len())
            };
            let foldable = folded < all.len();
            let shown = if expanded || !foldable {
                all
            } else {
                all.into_iter().take(folded).collect()
            };
            Some(WhatsNew {
                title: t(msg!("What's new")).to_owned(),
                expander: false,
                expanded: expanded && foldable,
                lines: shown,
                toggle: foldable.then_some(if expanded {
                    (t(SHOW_FEWER_CHANGES), false)
                } else {
                    (t(SHOW_ALL_CHANGES), true)
                }),
            })
        }
        None => {
            let all = lines(&|v| v == installed);
            if all.is_empty() {
                return None;
            }
            Some(WhatsNew {
                title: tf!(
                    "What's new in {installed}",
                    installed = installed.to_string()
                ),
                expander: true,
                expanded,
                lines: if expanded { all } else { Vec::new() },
                toggle: None,
            })
        }
    }
}

/// The Updates section of the Advanced settings.
#[must_use]
pub fn update_settings(app: &App) -> UpdateSettingsModel {
    let state = &app.machine.update;
    let build = state.build();
    let current = build.and_then(|build| build.version);
    let development_build = matches!(
        state.status,
        UpdateStatus::Disabled(DisabledReason::DevBuild)
    );
    let version_line = match (current, build) {
        (Some(version), Some(build)) => {
            tf!(
                "Current version {version} ({channel})",
                version = version.to_string(),
                channel = channel_label(build.channel)
            )
        }
        _ => t(msg!("Development build")).to_owned(),
    };
    let status_line = match &state.status {
        UpdateStatus::Disabled(DisabledReason::DevBuild) | UpdateStatus::Idle { .. } => None,
        UpdateStatus::Disabled(DisabledReason::NoPlatform) => {
            Some(t(msg!("Updates are not available on this platform.")).to_owned())
        }
        UpdateStatus::Checking { .. } => Some(t(msg!("Checking for updates…")).to_owned()),
        UpdateStatus::UpToDate { latest, .. } => match (latest, current) {
            (Some(latest), Some(current)) if *latest < current => Some(tf!(
                "The {channel} channel is at {latest}; you stay on {current} until it passes it.",
                channel = channel_label(state.channel()),
                latest = latest.to_string(),
                current = current.to_string()
            )),
            (_, Some(current)) => Some(tf!(
                "You're up to date — {current}",
                current = current.to_string()
            )),
            _ => Some(t(msg!("You're up to date")).to_owned()),
        },
        UpdateStatus::Available { release, .. } => Some(tf!(
            "Version {version} is available",
            version = release.version.to_string()
        )),
        UpdateStatus::Downloading {
            release,
            received,
            total,
            ..
        } => Some(match percent(*received, *total) {
            Some(percent) => tf!(
                "Downloading {version}… {percent}%",
                version = release.version.to_string(),
                percent = percent
            ),
            None => tf!(
                "Downloading {version}…",
                version = release.version.to_string()
            ),
        }),
        UpdateStatus::Ready { release, .. } => Some(tf!(
            "Version {version} is ready: restart to update",
            version = release.version.to_string()
        )),
        UpdateStatus::Applying { .. } => Some(t(msg!("Installing the update…")).to_owned()),
        UpdateStatus::Failed { during, .. } => Some(
            t(match during {
                UpdatePhase::Check => msg!("Couldn't check for updates"),
                UpdatePhase::Download => msg!("Couldn't download the update"),
                UpdatePhase::Apply => msg!("Couldn't install the update"),
            })
            .to_owned(),
        ),
    };
    let check_enabled = !matches!(
        state.status,
        UpdateStatus::Disabled(_)
            | UpdateStatus::Checking { .. }
            | UpdateStatus::Downloading { .. }
            | UpdateStatus::Applying { .. }
    );
    let whats_new = match (&state.status, current) {
        (UpdateStatus::Disabled(_), _) | (_, None) => None,
        (_, Some(current)) => whats_new(
            state.changelog(),
            current,
            state.release().map(|release| release.version),
            state.changelog_expanded,
        ),
    };
    UpdateSettingsModel {
        version_line,
        development_build,
        install_location: state.install_location().map(str::to_owned),
        channel: state.channel(),
        stable_published: state.stable_published,
        automatic: state.settings_view.automatic,
        status_line,
        check_enabled,
        whats_new,
    }
}

/// The settings sidebar footer (`ClientInfo.tsx`): "Nightly Flaxative 2026.1113.412
/// (5817ae6c0d1e)", then `os` on its own line. A development build reads "Development
/// Flaxative (5817ae6c0d1e)". `product` is `flaxative_platform`'s display name, never a literal
/// here. The same text is what a click copies.
#[must_use]
pub fn client_info(app: &App, product: &str, os: &str) -> String {
    let build = app.machine.update.build();
    let commit = build.map_or("unknown", |build| build.commit.as_str());
    let first = match build.and_then(|build| build.version.map(|v| (v, build.channel))) {
        Some((version, channel)) => tf!(
            "{channel} {product} {version} ({commit})",
            channel = channel_label(channel),
            product = product,
            version = version.to_string(),
            commit = commit
        ),
        None => tf!(
            "Development {product} ({commit})",
            product = product,
            commit = commit
        ),
    };
    if os.is_empty() {
        first
    } else {
        format!("{first}\n{os}")
    }
}

/// "Nightly", "Stable".
fn channel_label(channel: Channel) -> &'static str {
    match channel {
        Channel::Nightly => t(msg!("Nightly")),
        Channel::Stable => t(msg!("Stable")),
    }
}
