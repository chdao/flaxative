//! Crossposted copies in the channels that follow an announcement channel
//! (`fork:fluxer_app/src/features/channel/components/UserMessage.tsx:74,527-531,575`,
//! `ChannelUserTag.tsx`, `CrosspostCommunityPopout.tsx`,
//! `CrosspostCommunityCard.{tsx,module.css}`, `channel/utils/CrosspostUtils.ts`).
//!
//! A copy (`IS_CROSSPOST`) carries the "Community" badge after its author's name, has no
//! reply line, and reads "[Original message deleted]" once its source is gone; those are
//! drawn by [`message_row`](crate::widgets::message_row). A click on its author opens
//! `CrosspostCommunityCard` beside it (`position="right-start"`) instead of a profile: the
//! source community's banner, icon, name and description, its online and member counts, and
//! "Go to community" when the user is in it, "Join community" when it can be joined through
//! discovery; a loading state, "This community is no longer available" (403 or 404) and
//! "Couldn't load this community. Try again in a moment.". What the store fetched is
//! [`crosspost_card`](flaxative_core::selectors::crosspost_card)'s.
//!
//! "Join community" opens the community in the web app, behind the external-link warning,
//! as an invite URL in a link channel does (spec §18.2.3: this client has no invite modal).
//! Icons are drawn as the community's acronym; the banner as its tint.

use flaxative_core::chat::SourceCard;
use flaxative_core::selectors::crosspost_card;
use flaxative_core::{App, UserAction};
use flaxative_i18n::{msg, t, tf};
use fluxer_proto::models::MessageFlags;
use fluxer_proto::{Message as ProtoMessage, Snowflake};
use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Column, column, container, row, space, stack, text};
use iced::{Center, Fill, Padding, Rectangle, border};

use crate::Element;
use crate::screens::main::acronym;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::tokens::DARK;
use crate::theme::{Theme, palette};
use crate::widgets::button as buttons;

/// The author badge of a copy (`UserTag variant="community"`).
pub const COMMUNITY_TAG: &str = msg!("Community");
/// `SOURCE_DELETED_CONTENT_DESCRIPTOR`: a copy's text once its source was deleted.
pub const SOURCE_DELETED: &str = msg!("[Original message deleted]");
/// `GO_TO_COMMUNITY_DESCRIPTOR`.
pub const GO_TO: &str = msg!("Go to community");
/// `JOIN_COMMUNITY_DESCRIPTOR`.
pub const JOIN: &str = msg!("Join community");
/// `COMMUNITY_UNAVAILABLE_DESCRIPTOR`.
pub const UNAVAILABLE: &str = msg!("This community is no longer available");
/// `COMMUNITY_LOAD_FAILED_DESCRIPTOR`.
pub const FAILED: &str = msg!("Couldn't load this community. Try again in a moment.");

/// `.card { width: 18.75rem; --crosspost-card-banner-height: 7.5rem }`.
pub const WIDTH: f32 = 300.0;
const BANNER: f32 = 120.0;
/// `ICON_SIZE_PX`; `.icon { top: calc(banner - 1.75rem); box-shadow: 0 0 0 0.1875rem }`.
const ICON: f32 = 56.0;
const ICON_RING: f32 = 3.0;
/// `.nameText { font-size: 1rem; line-height: 1.25 }`.
const NAME_SIZE: f32 = 16.0;
/// `.description { font-size: 0.875rem; line-height: 1.5 }`, `.notice` 0.875 rem.
const BODY_SIZE: f32 = 14.0;
/// `.statText { font-size: 0.75rem }`, `.statDot { 0.5rem }`.
const STAT_SIZE: f32 = 12.0;
const DOT: f32 = 8.0;

/// What the card's body shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardState {
    Loading,
    Ready,
    Unavailable,
    Failed,
}

/// The card's button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardAction {
    /// "Go to community": the user is in it.
    GoTo(Snowflake),
    /// "Join community": it can be joined through discovery.
    Join(Snowflake),
}

/// What the card shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardModel {
    pub guild_id: Option<Snowflake>,
    /// The community's name; before it is known, the copy's author without its channel
    /// (`getCrosspostSourceDisplayName`).
    pub name: String,
    pub description: Option<String>,
    /// "312 online", when both counts are known.
    pub online: Option<String>,
    /// "1,820 members".
    pub members: Option<String>,
    pub state: CardState,
    /// The unavailable or failed line.
    pub notice: Option<&'static str>,
    pub action: Option<CardAction>,
}

/// The open card: the copy it is for and where its author was clicked.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub channel_id: Snowflake,
    pub message_id: Snowflake,
    pub anchor: Rectangle,
}

/// What the user did on the card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Message {
    GoTo(Snowflake),
    Join(Snowflake),
    /// A click beside it, Escape.
    Close,
}

/// Whether `message` is a crossposted copy.
#[must_use]
pub const fn is_copy(message: &ProtoMessage) -> bool {
    message.flags & MessageFlags::IS_CROSSPOST.bits() != 0
}

/// Whether the source of the copy `message` was deleted.
#[must_use]
pub const fn source_deleted(message: &ProtoMessage) -> bool {
    is_copy(message) && message.flags & MessageFlags::SOURCE_MESSAGE_DELETED.bits() != 0
}

/// `communityNameFromAuthor`: "Fluxer News #announcements" is "Fluxer News".
fn community_name(author: &str) -> String {
    match author.rsplit_once(" #") {
        Some((name, channel))
            if !channel.is_empty() && !channel.contains([' ', '#']) && !name.trim().is_empty() =>
        {
            name.trim().to_owned()
        }
        _ => author.to_owned(),
    }
}

/// A count as the original formats it in English: "1,820".
fn grouped(count: u32) -> String {
    let digits = count.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The card of the copy `message_id` in `channel_id`; `None` when it is not a copy.
#[must_use]
pub fn model(app: &App, channel_id: Snowflake, message_id: Snowflake) -> Option<CardModel> {
    let message = &app
        .messages
        .by_channel
        .get(&channel_id)?
        .items
        .get(&message_id)?
        .message;
    let card = crosspost_card(app, message)?;
    let fetched = match &card.card {
        SourceCard::Ready(guild) => Some(guild.as_ref()),
        SourceCard::Loading | SourceCard::Unavailable | SourceCard::Failed => None,
    };
    let counts = fetched.and_then(|guild| {
        Some((
            guild.approximate_presence_count?,
            guild.approximate_member_count?,
        ))
    });
    let (online, members) = counts.map_or((None, None), |(online, members)| {
        (
            Some(tf!(
                msg!("{renderedOnlineCount} online"),
                renderedOnlineCount = grouped(online)
            )),
            Some(tf!(
                msg!("{renderedMemberCount} {memberCount, plural, one {member} other {members}}"),
                renderedMemberCount = grouped(members),
                memberCount = members
            )),
        )
    });
    let fallback = community_name(&message.author.username);
    let local = card
        .source_guild
        .filter(|_| card.joined)
        .and_then(|guild| app.guilds.by_id.get(&guild));
    let (name, state, action) = match (card.source_guild, local, &card.card) {
        (None, _, _) => (fallback, CardState::Unavailable, None),
        (Some(guild), Some(record), _) => (
            record.guild.name.clone(),
            CardState::Ready,
            Some(CardAction::GoTo(guild)),
        ),
        (Some(_), None, SourceCard::Loading) => (fallback, CardState::Loading, None),
        (Some(_), None, SourceCard::Unavailable) => (fallback, CardState::Unavailable, None),
        (Some(_), None, SourceCard::Failed) => (fallback, CardState::Failed, None),
        // The fetched card's id, as the original joins (`guildId = data.id`).
        (Some(_), None, SourceCard::Ready(source)) => (
            source.name.clone(),
            CardState::Ready,
            source.discoverable.then_some(CardAction::Join(source.id)),
        ),
    };
    let ready = state == CardState::Ready;
    Some(CardModel {
        guild_id: card.source_guild,
        name,
        description: fetched.and_then(|guild| guild.description.clone()),
        online: online.filter(|_| ready),
        members: members.filter(|_| ready),
        notice: match state {
            CardState::Unavailable => Some(UNAVAILABLE),
            CardState::Failed => Some(FAILED),
            CardState::Loading | CardState::Ready => None,
        },
        state,
        action,
    })
}

/// Applies `message` to the open card and says what the store is told.
pub fn update(state: &mut Option<State>, message: Message, app: &App) -> Vec<UserAction> {
    let actions = match message {
        Message::Close => Vec::new(),
        Message::GoTo(guild) => vec![UserAction::OpenGuild(guild)],
        // The web app's page of the community, behind the external-link warning.
        Message::Join(guild) => {
            let base = app
                .session
                .endpoints
                .as_ref()
                .map_or(app.session.instance.as_str(), |endpoints| {
                    endpoints.webapp.as_str()
                })
                .trim_end_matches('/')
                .to_owned();
            vec![UserAction::OpenExternal {
                url: format!("{base}/channels/{guild}"),
            }]
        }
    };
    *state = None;
    actions
}

/// The card of `model`.
pub fn view<'a>(model: &CardModel) -> Element<'a, Message> {
    let spacing = DARK.spacing;
    let banner = container(space())
        .width(Fill)
        .height(BANNER)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_tertiary.into()),
            ..container::Style::default()
        });
    let icon = container(
        container(
            text(acronym(&model.name))
                .size(ICON * 0.36)
                .font(FONT_SANS_MEDIUM)
                .style(palette::text::default),
        )
        .center(ICON)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            border: border::rounded(f32::MAX),
            ..container::Style::default()
        }),
    )
    .padding(ICON_RING)
    .style(|theme: &Theme| container::Style {
        background: Some(theme.colors().background_secondary.into()),
        border: border::rounded(f32::MAX),
        ..container::Style::default()
    });
    let mut body = Column::new().spacing(spacing.s2).push(
        text(model.name.clone())
            .size(NAME_SIZE)
            .line_height(LineHeight::Relative(1.25))
            .font(FONT_SANS_SEMIBOLD)
            .wrapping(Wrapping::None)
            .style(palette::text::default),
    );
    if let Some(description) = &model.description {
        body = body.push(
            text(description.clone())
                .size(BODY_SIZE)
                .line_height(LineHeight::Relative(1.5))
                .style(palette::text::secondary),
        );
    }
    match model.state {
        CardState::Loading => {
            body = body.push(container(loading()).center_x(Fill).padding(spacing.s1));
        }
        CardState::Unavailable | CardState::Failed => {
            if let Some(notice) = model.notice {
                body = body.push(
                    text(t(notice))
                        .size(BODY_SIZE)
                        .line_height(LineHeight::Relative(1.3))
                        .style(|theme: &Theme| text::Style {
                            color: Some(theme.colors().text_tertiary),
                        }),
                );
            }
        }
        CardState::Ready => {}
    }
    let mut card = Column::new().push(
        stack![
            column![banner, space().height(ICON / 2.0 + ICON_RING)],
            container(icon).padding(Padding {
                top: BANNER - ICON / 2.0 - ICON_RING,
                left: spacing.s4 - ICON_RING,
                ..Padding::ZERO
            }),
        ]
        .width(Fill),
    );
    card = card.push(container(body).width(Fill).padding(Padding {
        top: spacing.s2,
        right: spacing.s4,
        bottom: spacing.s4,
        left: spacing.s4,
    }));
    if let (Some(online), Some(members)) = (&model.online, &model.members) {
        let stat = |label: String, online: bool| {
            row![
                container(space())
                    .width(DOT)
                    .height(DOT)
                    .style(move |theme: &Theme| container::Style {
                        background: Some(
                            if online {
                                theme.colors().status_online
                            } else {
                                theme.colors().text_tertiary_secondary
                            }
                            .into()
                        ),
                        border: border::rounded(f32::MAX),
                        ..container::Style::default()
                    }),
                text(label)
                    .size(STAT_SIZE)
                    .wrapping(Wrapping::None)
                    .style(|theme: &Theme| text::Style {
                        color: Some(theme.colors().text_tertiary),
                    }),
            ]
            .spacing(spacing.s1)
            .align_y(Center)
        };
        card = card.push(
            column![
                separator(),
                container(
                    row![stat(online.clone(), true), stat(members.clone(), false)]
                        .spacing(spacing.s3)
                )
                .padding(Padding {
                    top: spacing.s3,
                    right: spacing.s4,
                    bottom: spacing.s3,
                    left: spacing.s4,
                }),
            ]
            .width(Fill),
        );
    }
    if let Some(action) = model.action {
        let (label, message) = match action {
            CardAction::GoTo(guild) => (t(GO_TO), Message::GoTo(guild)),
            CardAction::Join(guild) => (t(JOIN), Message::Join(guild)),
        };
        card = card.push(
            container(buttons::primary(label).width(Fill).on_press(message)).padding(Padding {
                top: 0.0,
                right: spacing.s4,
                bottom: spacing.s4,
                left: spacing.s4,
            }),
        );
    }
    container(card)
        .width(WIDTH)
        .clip(true)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(colors.background_secondary.into()),
                text_color: Some(colors.text_primary),
                border: border::rounded(DARK.radii.lg)
                    .width(1)
                    .color(colors.background_modifier_accent),
                ..container::Style::default()
            }
        })
        .into()
}

/// `.footer { border-top }`.
fn separator<'a>() -> Element<'a, Message> {
    container(space())
        .width(Fill)
        .height(1)
        .style(|theme: &Theme| container::Style {
            background: Some(theme.colors().background_modifier_accent.into()),
            ..container::Style::default()
        })
        .into()
}

/// `Spinner size="small"`, still: three dots.
fn loading<'a>() -> Element<'a, Message> {
    let dot = || {
        container(space())
            .width(6)
            .height(6)
            .style(|theme: &Theme| container::Style {
                background: Some(theme.colors().text_tertiary.into()),
                border: border::rounded(f32::MAX),
                ..container::Style::default()
            })
    };
    row![dot(), dot(), dot()].spacing(4).into()
}

/// `base` with the card of `state` beside the author that opened it; a click elsewhere
/// closes it.
pub fn over<'a, M: Clone + 'a>(
    base: Element<'a, M>,
    app: &App,
    state: &State,
    wrap: impl Fn(Message) -> M + Clone + 'a,
) -> Element<'a, M> {
    let Some(model) = model(app, state.channel_id, state.message_id) else {
        return crate::widgets::covered::alone(base);
    };
    let close = wrap(Message::Close);
    crate::widgets::popout::view_at(
        base,
        view(&model).map(wrap),
        state.anchor,
        crate::widgets::popout::Placement::RightStart,
        close,
    )
}
