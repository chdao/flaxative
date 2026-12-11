//! The icons at the end of a voice participant's row: camera, muted, deafened, live
//! (`fork:fluxer_app/src/features/app/components/layout/VoiceStateIcons.{tsx,module.css}`);
//! the "LIVE" badge last, as [`live_badge`] draws it.
//!
//! [`VoiceStateIcons`] is what is known about the participant; [`VoiceStateIcons::shown`]
//! is the testable half, the icons in the order they are drawn; [`view`] draws them, each
//! with the web app's tooltip.

use flaxative_i18n::{msg, t, tc};
use iced::widget::tooltip::Position;
use iced::widget::{Row, svg};
use iced::{Center, Color};

use crate::Element;
use crate::theme::Theme;
use crate::theme::icons::{self, IconName};
use crate::theme::palette;
use crate::widgets::live_badge::{self, LiveBadgeTone};
use crate::widgets::tooltip::tooltip_for;

/// `.icon { height: 1rem; width: 1rem }`.
pub(crate) const ICON_SIZE: f32 = 16.0;
/// `.container { gap: 0.25rem }`.
pub(crate) const GAP: f32 = 4.0;
/// `.iconGuildAction { color: rgb(239 68 68) }`: muted or deafened by a moderator, or not
/// allowed to speak. The fork writes this colour out; it is not a theme token.
pub const GUILD_ACTION_COLOR: Color = palette::RED_500;
/// `.liveBadge { background-color: rgb(220 38 38) }`, see [`live_badge`].
pub const LIVE_COLOR: Color = live_badge::COLOR;

/// What a participant's voice state says, as far as the icons go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VoiceStateIcons {
    /// The camera is on.
    pub camera: bool,
    pub self_mute: bool,
    pub self_deaf: bool,
    /// Muted by a moderator.
    pub server_mute: bool,
    /// Deafened by a moderator.
    pub server_deaf: bool,
    /// Not allowed to speak in the channel.
    pub permission_mute: bool,
    /// A screen share is on.
    pub live: bool,
}

/// Why an icon is shown, which is its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// The user's own doing: `--text-primary-muted`.
    Muted,
    /// A moderator's or a permission's: [`GUILD_ACTION_COLOR`].
    GuildAction,
}

/// One of the icons, left to right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateIcon {
    Camera,
    /// The struck-through microphone.
    Microphone(Tone),
    /// The struck-through speaker.
    Speaker(Tone),
    /// The "LIVE" badge.
    Live,
}

impl VoiceStateIcons {
    /// The icons to draw, in order. Empty for somebody with nothing to show: the row then
    /// has no icon area at all.
    #[must_use]
    pub fn shown(&self) -> Vec<StateIcon> {
        let mut shown = Vec::new();
        if self.camera {
            shown.push(StateIcon::Camera);
        }
        if self.server_mute || self.permission_mute {
            shown.push(StateIcon::Microphone(Tone::GuildAction));
        } else if self.self_mute {
            shown.push(StateIcon::Microphone(Tone::Muted));
        }
        if self.server_deaf {
            shown.push(StateIcon::Speaker(Tone::GuildAction));
        } else if self.self_deaf {
            shown.push(StateIcon::Speaker(Tone::Muted));
        }
        if self.live {
            shown.push(StateIcon::Live);
        }
        shown
    }

    /// The tooltip of the microphone icon; `current_user` when the row is the logged-in
    /// user's own. In the interface language.
    #[must_use]
    pub fn mute_label(&self, current_user: bool) -> &'static str {
        if self.server_mute {
            t(msg!("Muted by moderators"))
        } else if self.permission_mute {
            if current_user {
                t(msg!("You can't speak in this channel"))
            } else {
                t(msg!("This participant can't speak in this channel"))
            }
        } else {
            tc("microphone-state", msg!(ctx: "microphone-state", "Muted"))
        }
    }

    /// The tooltip of the speaker icon, in the interface language.
    #[must_use]
    pub fn deafen_label(&self, current_user: bool) -> &'static str {
        t(match (self.server_deaf, current_user) {
            (true, true) => msg!("You were deafened by moderators"),
            (true, false) => msg!("This participant was deafened by moderators"),
            (false, true) => msg!("You are deafened"),
            (false, false) => msg!("This participant is deafened"),
        })
    }
}

/// The icons of `icons` in a row; nothing wide for somebody with nothing to show.
pub fn view<'a, Message: 'a>(icons: VoiceStateIcons, current_user: bool) -> Element<'a, Message> {
    icons
        .shown()
        .into_iter()
        .fold(Row::new().spacing(GAP).align_y(Center), |row, icon| {
            row.push(match icon {
                StateIcon::Camera => {
                    glyph(IconName::VideoCamera, Tone::Muted, t(msg!("Camera on")))
                }
                StateIcon::Microphone(tone) => glyph(
                    IconName::MicrophoneSlash,
                    tone,
                    icons.mute_label(current_user),
                ),
                StateIcon::Speaker(tone) => glyph(
                    IconName::SpeakerSlash,
                    tone,
                    icons.deafen_label(current_user),
                ),
                StateIcon::Live => live_badge::live_badge(LiveBadgeTone::Default),
            })
        })
        .into()
}

fn glyph<'a, Message: 'a>(icon: IconName, tone: Tone, label: &str) -> Element<'a, Message> {
    let glyph = svg(icons::svg(icon))
        .width(ICON_SIZE)
        .height(ICON_SIZE)
        .style(move |theme: &Theme, _| svg::Style {
            color: Some(match tone {
                Tone::Muted => theme.colors().text_primary_muted,
                Tone::GuildAction => GUILD_ACTION_COLOR,
            }),
        });
    tooltip_for(glyph, label, Position::Top).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_come_in_the_web_apps_order_and_tones() {
        assert_eq!(VoiceStateIcons::default().shown(), []);
        let everything = VoiceStateIcons {
            camera: true,
            self_mute: true,
            self_deaf: true,
            live: true,
            ..VoiceStateIcons::default()
        };
        assert_eq!(
            everything.shown(),
            [
                StateIcon::Camera,
                StateIcon::Microphone(Tone::Muted),
                StateIcon::Speaker(Tone::Muted),
                StateIcon::Live,
            ]
        );
        // A moderator's mute wins over the user's own, one icon either way.
        let moderated = VoiceStateIcons {
            server_mute: true,
            server_deaf: true,
            ..everything
        };
        assert_eq!(
            moderated.shown(),
            [
                StateIcon::Camera,
                StateIcon::Microphone(Tone::GuildAction),
                StateIcon::Speaker(Tone::GuildAction),
                StateIcon::Live,
            ]
        );
        let suppressed = VoiceStateIcons {
            permission_mute: true,
            ..VoiceStateIcons::default()
        };
        assert_eq!(
            suppressed.shown(),
            [StateIcon::Microphone(Tone::GuildAction)]
        );
    }

    #[test]
    fn tooltips_are_the_web_apps() {
        let muted = VoiceStateIcons {
            self_mute: true,
            self_deaf: true,
            ..VoiceStateIcons::default()
        };
        assert_eq!(muted.mute_label(false), "Muted");
        assert_eq!(muted.deafen_label(true), "You are deafened");
        assert_eq!(muted.deafen_label(false), "This participant is deafened");

        let moderated = VoiceStateIcons {
            server_mute: true,
            server_deaf: true,
            permission_mute: true,
            ..muted
        };
        assert_eq!(moderated.mute_label(true), "Muted by moderators");
        assert_eq!(
            moderated.deafen_label(true),
            "You were deafened by moderators"
        );
        assert_eq!(
            moderated.deafen_label(false),
            "This participant was deafened by moderators"
        );

        let suppressed = VoiceStateIcons {
            permission_mute: true,
            ..VoiceStateIcons::default()
        };
        assert_eq!(
            suppressed.mute_label(true),
            "You can't speak in this channel"
        );
        assert_eq!(
            suppressed.mute_label(false),
            "This participant can't speak in this channel"
        );
    }

    #[test]
    fn view_builds_for_every_combination() {
        for bits in 0u8..128 {
            let icons = VoiceStateIcons {
                camera: bits & 1 != 0,
                self_mute: bits & 2 != 0,
                self_deaf: bits & 4 != 0,
                server_mute: bits & 8 != 0,
                server_deaf: bits & 16 != 0,
                permission_mute: bits & 32 != 0,
                live: bits & 64 != 0,
            };
            let _: Element<'_, ()> = view(icons, false);
            let _: Element<'_, ()> = view(icons, true);
        }
    }
}
