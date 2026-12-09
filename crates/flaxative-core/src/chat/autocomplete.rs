//! The composer's autocomplete (Text chat spec §3.2, §6.2 "Autocomplete"): trigger detection
//! on the text before the cursor, with the original's patterns and priority
//! (`fork:fluxer_app/src/features/messaging/utils/SlashCommandUtils.ts:5-14`), and the result
//! lists: members (recent authors first for an empty query), roles (by position), `@everyone`/`@here`, channels
//! (viewable, by position), emoji (frecency first), stickers, saved media and commands, at
//! most [`MAX_RESULTS`] per kind.
//!
//! The popup's state ([`AutocompleteState`]) lives with the composer, which moves the
//! selection and applies a pick (`chat::composer`).

use std::collections::{BTreeSet, HashSet};
use std::ops::Range;

use flaxative_emoji::{MatchTier, SkinTone, dataset, match_tier, normalize_query, search_with};
use fluxer_proto::models::GuildEmoji;
use fluxer_proto::{ChannelType, Permissions, Snowflake};

use super::ChatCtx;
use super::composer::MentionKind;
use super::expressions::{Expressions, global_expressions};
use super::port::EmojiRef;
use super::settings::ChatSettings;
use crate::app::App;
use crate::guilds::Guilds;
use crate::session::Session;

/// At most this many results per kind (the original slices each list to 10).
pub const MAX_RESULTS: usize = 10;

/// The open autocomplete popup.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AutocompleteState {
    /// The composer it belongs to.
    pub channel_id: Option<Snowflake>,
    /// The highlighted result, an index into the results of all sections in order.
    pub selected: usize,
    /// Escape closed it; it stays closed until the trigger text changes.
    pub dismissed: bool,
    /// The trigger the popup is for.
    pub trigger: Option<Trigger>,
}

impl AutocompleteState {
    /// Follows the trigger text: a new trigger selects the first result and clears
    /// `dismissed`; the same trigger keeps both. `None` (nothing to complete) also resets them.
    pub fn follow(&mut self, trigger: Option<Trigger>) {
        if self.trigger != trigger {
            self.trigger = trigger;
            self.selected = 0;
            self.dismissed = false;
        }
    }
}

/// Where emoji would be used: in a channel's composer, or outside any channel (the profile's
/// bio), where a custom emoji is usable only with global expressions
/// ([`usable`](super::expressions::usable) with no channel).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Channel(Snowflake),
    Anywhere,
}

/// What the text before the cursor asks to complete, with the query typed after the trigger.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Trigger {
    /// `@q` at the start of a word.
    Mention(String),
    /// `#q` at the start of a word.
    Channel(String),
    /// `:qq` (two or more of `[a-z0-9_+~-]`, any case) at the start of a word.
    Emoji(String),
    /// `/q` as the whole text.
    Command(String),
    /// `/gif q` or `/klipy q` as the whole text.
    Gif(String),
    /// `/sticker q` as the whole text.
    Sticker(String),
    /// `/saved q` as the whole text.
    Saved(String),
    /// `+:q` as the whole text: react to the last message.
    React(String),
}

/// The kinds of results, in the order the popup shows their sections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SectionKind {
    Members,
    Roles,
    /// `@everyone` and `@here`.
    Special,
    Channels,
    Emoji,
    Stickers,
    /// Saved media.
    Memes,
    Commands,
}

/// The popup as the composer shows it (`selectors::composer`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutocompleteModel {
    /// Non-empty sections, in order.
    pub sections: Vec<AutocompleteSection>,
    /// The highlighted result, counting through the sections in order.
    pub selected: usize,
}

/// One section of the popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AutocompleteSection {
    pub kind: SectionKind,
    pub items: Vec<AutocompleteItem>,
}

/// One result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutocompleteItem {
    Member {
        user_id: Snowflake,
        /// The name shown and inserted: nickname, display name or username.
        name: String,
        username: String,
    },
    Role {
        id: Snowflake,
        name: String,
        color: u32,
    },
    Everyone,
    Here,
    Channel {
        id: Snowflake,
        name: String,
    },
    Emoji {
        emoji: EmojiRef,
        /// The shortcode name, without colons.
        name: String,
    },
    Sticker {
        id: Snowflake,
        name: String,
        animated: bool,
    },
    Meme {
        id: Snowflake,
        name: String,
    },
    Command {
        /// With the slash: `/shrug`.
        name: &'static str,
        /// What a simple command inserts (`¯\_(ツ)_/¯`); `None` for an action command, which
        /// inserts its name.
        content: Option<&'static str>,
    },
}

/// The commands of the original (`fork:fluxer_app/src/features/devtools/hooks/useCommands.tsx`),
/// in its order: the name and what a simple command inserts.
pub const COMMANDS: &[(&str, Option<&str>)] = &[
    ("/shrug", Some("¯\\_(ツ)_/¯")),
    ("/tableflip", Some("(╯°□°)╯︵ ┻━┻")),
    ("/unflip", Some("┬─┬ ノ( ゜-゜ノ)")),
    ("/me", None),
    ("/spoiler", None),
    ("/tts", None),
    ("/nick", None),
    ("/kick", None),
    ("/ban", None),
    ("/msg", None),
    ("/saved", None),
    ("/sticker", None),
    ("/gif", None),
];

/// The trigger in `text` before `cursor` (a byte offset; one off a character boundary is
/// moved back to one, one past the end is the end).
#[must_use]
pub fn query(text: &str, cursor: usize) -> Option<Trigger> {
    detect(text, cursor).map(|(trigger, _)| trigger)
}

/// [`query`] with the byte range of the text a pick replaces.
pub(crate) fn detect(text: &str, cursor: usize) -> Option<(Trigger, Range<usize>)> {
    let mut end = cursor.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let before = &text[..end];

    if let Some(q) = react_query(before) {
        return Some((Trigger::React(q.to_owned()), 0..end));
    }
    // The last word: what follows the last whitespace.
    let word_start = before
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8());
    let word = &before[word_start..];
    if let Some(q) = word.strip_prefix('@') {
        return Some((Trigger::Mention(q.to_owned()), word_start..end));
    }
    if let Some(q) = word.strip_prefix('#') {
        return Some((Trigger::Channel(q.to_owned()), word_start..end));
    }
    if let Some(q) = word.strip_prefix(':')
        && q.chars().count() >= 2
        && q.chars().all(is_emoji_query_char)
    {
        return Some((Trigger::Emoji(q.to_owned()), word_start..end));
    }
    let start = before.len() - before.trim_start().len();
    let rest = &before[start..];
    if let Some(q) = rest.strip_prefix("/saved") {
        return Some((Trigger::Saved(q.trim_start().to_owned()), start..end));
    }
    for gif in ["/gif", "/klipy"] {
        if let Some(q) = rest.strip_prefix(gif) {
            return Some((Trigger::Gif(q.trim_start().to_owned()), start..end));
        }
    }
    if let Some(q) = rest.strip_prefix("/sticker") {
        return Some((Trigger::Sticker(q.trim_start().to_owned()), start..end));
    }
    if let Some(q) = rest.strip_prefix('/')
        && !q.chars().any(char::is_whitespace)
    {
        return Some((Trigger::Command(q.to_owned()), start..end));
    }
    None
}

/// The `:query` before `cursor` and the byte range a pick replaces; nothing for any other
/// trigger (`@`, `#`, `/` and `+:` complete nothing outside the composer, bio editor spec §5.6).
#[must_use]
pub fn emoji_trigger(text: &str, cursor: usize) -> Option<(String, Range<usize>)> {
    match detect(text, cursor)? {
        (Trigger::Emoji(query), range) => Some((query, range)),
        _ => None,
    }
}

/// `^\s*\+:([a-z0-9_+~-]*):?$`, any case (`EMOJI_REACTION_REGEX`).
pub(crate) fn react_query(text: &str) -> Option<&str> {
    let rest = text.trim_start().strip_prefix("+:")?;
    let name = rest.strip_suffix(':').unwrap_or(rest);
    name.chars().all(is_emoji_query_char).then_some(name)
}

fn is_emoji_query_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '+' | '~' | '-')
}

/// What the results are built from; the composer's reducer and [`results`] share it.
pub(crate) struct Sources<'a> {
    pub ctx: &'a ChatCtx<'a>,
    pub expressions: &'a Expressions,
    pub settings: &'a ChatSettings,
}

/// The results for `trigger` in the composer of `channel`; sections without results are
/// left out. Nothing while logged out.
#[must_use]
pub fn results(app: &App, channel: Snowflake, trigger: &Trigger) -> Vec<AutocompleteSection> {
    let Some(ctx) = ChatCtx::of(app) else {
        return Vec::new();
    };
    let sources = Sources {
        ctx: &ctx,
        expressions: &app.chat.expressions,
        settings: &app.chat.settings,
    };
    build(&sources, channel, trigger)
}

/// The emoji section for `query` in `place`, as the composer's `:` trigger lists it; empty
/// when nothing matches or while logged out.
#[must_use]
pub fn emoji_results(app: &App, place: Place, query: &str) -> Vec<AutocompleteSection> {
    let Some(ctx) = ChatCtx::of(app) else {
        return Vec::new();
    };
    let items = match place {
        Place::Channel(_) => {
            let sources = Sources {
                ctx: &ctx,
                expressions: &app.chat.expressions,
                settings: &app.chat.settings,
            };
            emoji(&sources, place, query)
        }
        Place::Anywhere => {
            return emoji_results_anywhere(
                &app.guilds,
                &app.chat.expressions,
                &app.chat.settings,
                &app.session,
                query,
            );
        }
    };
    emoji_section(items)
}

/// [`emoji_results`] outside any channel, from the parts of the store it reads: the bio
/// editor's reducer, which has no [`App`], lists the same results as the selector.
pub(crate) fn emoji_results_anywhere(
    guilds: &Guilds,
    expressions: &Expressions,
    settings: &ChatSettings,
    session: &Session,
    query: &str,
) -> Vec<AutocompleteSection> {
    if session.user().is_none() {
        return Vec::new();
    }
    let custom = || {
        custom_emoji_anywhere(guilds, expressions, session)
            .into_iter()
            .map(|(guild, emoji)| (Some(guild), emoji))
            .collect()
    };
    emoji_section(emoji_items(custom, expressions, settings, query))
}

fn emoji_section(items: Vec<AutocompleteItem>) -> Vec<AutocompleteSection> {
    if items.is_empty() {
        Vec::new()
    } else {
        vec![section(SectionKind::Emoji, items)]
    }
}

pub(crate) fn build(
    sources: &Sources<'_>,
    channel: Snowflake,
    trigger: &Trigger,
) -> Vec<AutocompleteSection> {
    let mut sections = match trigger {
        Trigger::Mention(q) => mentions(sources, channel, q),
        Trigger::Channel(q) => vec![section(
            SectionKind::Channels,
            channels(sources, channel, q),
        )],
        Trigger::Emoji(q) | Trigger::React(q) => {
            vec![section(
                SectionKind::Emoji,
                emoji(sources, Place::Channel(channel), q),
            )]
        }
        Trigger::Sticker(q) => vec![section(
            SectionKind::Stickers,
            stickers(sources, channel, q),
        )],
        Trigger::Saved(q) => vec![section(SectionKind::Memes, memes(sources, q))],
        Trigger::Command(q) => vec![section(
            SectionKind::Commands,
            commands(q, can_send_tts(sources, channel)),
        )],
        // GIF results come from the GIF search (the picker's), not from the store.
        Trigger::Gif(_) => Vec::new(),
    };
    sections.retain(|section| !section.items.is_empty());
    sections
}

/// The result at `index`, counting through every section in order.
pub(crate) fn nth(sections: &[AutocompleteSection], index: usize) -> Option<&AutocompleteItem> {
    sections
        .iter()
        .flat_map(|section| &section.items)
        .nth(index)
}

fn section(kind: SectionKind, items: Vec<AutocompleteItem>) -> AutocompleteSection {
    AutocompleteSection { kind, items }
}

/// How well `name` matches the lowercased `query`: a prefix (0), a word start (1), anywhere
/// (2).
fn name_rank(name: &str, query: &str) -> Option<u8> {
    if query.is_empty() {
        return Some(0);
    }
    let name = name.to_lowercase();
    if name.starts_with(query) {
        Some(0)
    } else if name
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| word.starts_with(query))
    {
        Some(1)
    } else if name.contains(query) {
        Some(2)
    } else {
        None
    }
}

fn mentions(sources: &Sources<'_>, channel_id: Snowflake, q: &str) -> Vec<AutocompleteSection> {
    let ctx = sources.ctx;
    let query = q.to_lowercase();
    let Some(channel) = ctx.channels.by_id.get(&channel_id) else {
        return Vec::new();
    };

    // Recent authors of the channel, newest first.
    let mut recent: Vec<Snowflake> = Vec::new();
    if let Some(messages) = ctx.messages.by_channel.get(&channel_id) {
        for record in messages.items.values().rev() {
            let author = record.message.author.id;
            if !recent.contains(&author) {
                recent.push(author);
            }
        }
    }

    // Candidates: the guild's members, or the DM's recipients and the user.
    let mut candidates: Vec<(Snowflake, String, String)> = Vec::new();
    let mut seen = HashSet::new();
    let mut add =
        |user_id: Snowflake, nick: Option<&str>, fallback: Option<(&str, Option<&str>)>| {
            if !seen.insert(user_id) {
                return;
            }
            let user = ctx.users.get(user_id);
            let username = user
                .map(|user| user.username.clone())
                .or_else(|| fallback.map(|(username, _)| username.to_owned()))
                .unwrap_or_default();
            let global = user
                .and_then(|user| user.global_name.clone())
                .or_else(|| fallback.and_then(|(_, global)| global.map(str::to_owned)));
            let name = nick
                .map(str::to_owned)
                .or(global)
                .unwrap_or_else(|| username.clone());
            if !name.is_empty() {
                candidates.push((user_id, name, username));
            }
        };
    let guild = channel
        .guild_id
        .and_then(|guild| ctx.guilds.by_id.get(&guild));
    if let Some(record) = guild {
        let mut members: Vec<_> = record.members.iter().collect();
        members.sort_by_key(|(id, _)| **id);
        for (user_id, member) in members {
            add(*user_id, member.nick.as_deref(), None);
        }
    } else {
        for recipient in &channel.recipients {
            add(
                recipient.id,
                channel.nicks.get(&recipient.id).map(String::as_str),
                Some((&recipient.username, recipient.global_name.as_deref())),
            );
        }
        add(
            ctx.me.id,
            None,
            Some((&ctx.me.username, ctx.me.global_name.as_deref())),
        );
    }

    let mut members: Vec<(usize, u8, String, AutocompleteItem)> = candidates
        .into_iter()
        .filter_map(|(user_id, name, username)| {
            let rank = name_rank(&name, &query)
                .into_iter()
                .chain(name_rank(&username, &query))
                .min()?;
            // Recent authors come first only for an empty query (spec §3.2, #347); a typed
            // query ranks by how well the name matches.
            let recency = if query.is_empty() {
                recent
                    .iter()
                    .position(|id| *id == user_id)
                    .unwrap_or(usize::MAX)
            } else {
                usize::MAX
            };
            Some((
                recency,
                rank,
                name.to_lowercase(),
                AutocompleteItem::Member {
                    user_id,
                    name,
                    username,
                },
            ))
        })
        .collect();
    members.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let members = members
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, _, _, item)| item)
        .collect();

    let mention_everyone = guild.is_some()
        && ctx
            .guilds
            .permissions_in(ctx.me.id, channel)
            .contains(Permissions::MENTION_EVERYONE);
    let mut roles: Vec<(i32, AutocompleteItem)> = guild
        .map(|record| {
            record
                .roles
                .values()
                .filter(|role| role.id != record.guild.id)
                .filter(|role| role.mentionable || mention_everyone)
                .filter(|role| name_rank(&role.name, &query).is_some())
                .map(|role| {
                    (
                        role.position,
                        AutocompleteItem::Role {
                            id: role.id,
                            name: role.name.clone(),
                            color: role.color,
                        },
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    roles.sort_by_key(|role| std::cmp::Reverse(role.0));
    let roles = roles
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, item)| item)
        .collect();

    let mut special = Vec::new();
    if mention_everyone {
        if "everyone".starts_with(&query) {
            special.push(AutocompleteItem::Everyone);
        }
        if "here".starts_with(&query) {
            special.push(AutocompleteItem::Here);
        }
    }
    vec![
        section(SectionKind::Members, members),
        section(SectionKind::Roles, roles),
        section(SectionKind::Special, special),
    ]
}

fn channels(sources: &Sources<'_>, channel_id: Snowflake, q: &str) -> Vec<AutocompleteItem> {
    let ctx = sources.ctx;
    let query = q.to_lowercase();
    let Some(guild_id) = ctx
        .channels
        .by_id
        .get(&channel_id)
        .and_then(|channel| channel.guild_id)
    else {
        return Vec::new();
    };
    let mut found: Vec<_> = ctx
        .channels
        .by_id
        .values()
        .filter(|channel| channel.guild_id == Some(guild_id))
        .filter(|channel| {
            matches!(
                channel.r#type,
                ChannelType::GuildText | ChannelType::GuildAnnouncement
            )
        })
        .filter(|channel| {
            ctx.guilds
                .permissions_in(ctx.me.id, channel)
                .contains(Permissions::VIEW_CHANNEL)
        })
        .filter_map(|channel| {
            let name = channel.name.clone()?;
            // A custom emoji matches by its `:name:`, never by its id's digits.
            let rank = name_rank(&crate::channel_name::plain(&name), &query)?;
            Some((rank, channel.position.unwrap_or(0), channel.id, name))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    found
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, _, id, name)| AutocompleteItem::Channel { id, name })
        .collect()
}

/// The custom emoji usable in `channel_id`, with its guild: those of the channel's guild.
/// Another guild's emoji need premium with `USE_EXTERNAL_EMOJIS`, and premium is not
/// modelled yet (see [`limits`](super::limits)), so they never are; nor in a DM.
pub(crate) fn usable_custom_emoji(
    ctx: &ChatCtx<'_>,
    expressions: &Expressions,
    channel_id: Snowflake,
) -> (Option<Snowflake>, Vec<GuildEmoji>) {
    let Some(guild_id) = ctx
        .channels
        .by_id
        .get(&channel_id)
        .and_then(|channel| channel.guild_id)
    else {
        return (None, Vec::new());
    };
    (
        Some(guild_id),
        guild_emojis(ctx.guilds, expressions, guild_id),
    )
}

/// The custom emoji usable outside any channel: every emoji of every guild the user is in
/// when the account has global expressions, none otherwise (`ExpressionPermissionUtils.ts:68-106`
/// with no channel and no guild). A typed `:name:` outside any channel resolves against it.
pub(crate) fn usable_custom_emoji_anywhere(
    guilds: &Guilds,
    expressions: &Expressions,
    session: &Session,
) -> Vec<GuildEmoji> {
    custom_emoji_anywhere(guilds, expressions, session)
        .into_iter()
        .map(|(_, emoji)| emoji)
        .collect()
}

/// [`usable_custom_emoji_anywhere`] with each emoji's guild, guilds by id.
fn custom_emoji_anywhere(
    guilds: &Guilds,
    expressions: &Expressions,
    session: &Session,
) -> Vec<(Snowflake, GuildEmoji)> {
    if !global_expressions(session, &BTreeSet::new()) {
        return Vec::new();
    }
    let mut ids: Vec<Snowflake> = guilds.by_id.keys().copied().collect();
    ids.sort_unstable();
    ids.into_iter()
        .flat_map(|guild_id| {
            guild_emojis(guilds, expressions, guild_id)
                .into_iter()
                .map(move |emoji| (guild_id, emoji))
        })
        .collect()
}

/// A guild's emoji: the expressions' list, or the guild record's while that is empty.
pub(crate) fn guild_emojis(
    guilds: &Guilds,
    expressions: &Expressions,
    guild_id: Snowflake,
) -> Vec<GuildEmoji> {
    expressions
        .guild_emojis
        .get(&guild_id)
        .filter(|emojis| !emojis.is_empty())
        .cloned()
        .or_else(|| {
            guilds
                .by_id
                .get(&guild_id)
                .map(|record| record.guild.emojis.clone())
        })
        .unwrap_or_default()
}

/// The frecency's "now": the store has no clock, so the newest use stands in for it, and
/// scores rank the uses against each other as the original's would at that moment.
fn frecency_now(expressions: &Expressions) -> i64 {
    expressions
        .frecency
        .entries()
        .values()
        .map(|(_, last)| *last)
        .max()
        .unwrap_or(0)
}

fn emoji(sources: &Sources<'_>, place: Place, q: &str) -> Vec<AutocompleteItem> {
    let custom = || match place {
        Place::Channel(channel_id) => {
            let (guild, emojis) = usable_custom_emoji(sources.ctx, sources.expressions, channel_id);
            emojis.into_iter().map(|emoji| (guild, emoji)).collect()
        }
        Place::Anywhere => {
            custom_emoji_anywhere(sources.ctx.guilds, sources.expressions, sources.ctx.session)
                .into_iter()
                .map(|(guild, emoji)| (Some(guild), emoji))
                .collect()
        }
    };
    emoji_items(custom, sources.expressions, sources.settings, q)
}

/// The emoji results for `q`: the custom emoji `custom` lists (each with its guild, asked for
/// only when custom emoji are completed) and the Unicode emoji, frecency first.
fn emoji_items(
    custom: impl FnOnce() -> Vec<(Option<Snowflake>, GuildEmoji)>,
    expressions: &Expressions,
    settings: &ChatSettings,
    q: &str,
) -> Vec<AutocompleteItem> {
    let now = frecency_now(expressions);
    let query = normalize_query(q);
    let tone = expressions.skin_tone;
    // (match tier, frecency, name, item)
    let mut found: Vec<(Option<MatchTier>, f64, String, AutocompleteItem)> = Vec::new();

    if settings.autocomplete_custom_emojis {
        for (guild, emoji) in custom() {
            let tier = match_tier(&[emoji.name.as_str()], &[], &query);
            if tier.is_none() && !query.is_empty() {
                continue;
            }
            let key = format!("custom:{}:{}", guild.unwrap_or_default(), emoji.id);
            found.push((
                tier,
                expressions.frecency.score(&key, now),
                emoji.name.clone(),
                AutocompleteItem::Emoji {
                    emoji: EmojiRef::Custom {
                        id: emoji.id,
                        name: emoji.name.clone(),
                        animated: emoji.animated,
                    },
                    name: emoji.name,
                },
            ));
        }
    }
    if settings.autocomplete_default_emojis {
        let score = |name: &str| expressions.frecency.score(&format!("unicode:{name}"), now);
        for emoji in search_with(&query, MAX_RESULTS * 4, |emoji| score(emoji.name())) {
            let names: Vec<&str> = emoji.names().iter().map(String::as_str).collect();
            let keywords: Vec<&str> = emoji.keywords().iter().map(String::as_str).collect();
            let surrogates = if tone == SkinTone::Default {
                emoji.surrogates().to_owned()
            } else {
                emoji.with_skin(tone).into_owned()
            };
            found.push((
                match_tier(&names, &keywords, &query),
                score(emoji.name()),
                emoji.name().to_owned(),
                AutocompleteItem::Emoji {
                    emoji: EmojiRef::Unicode(surrogates),
                    name: emoji.name().to_owned(),
                },
            ));
        }
    }
    // Used emoji first, by score; then by match quality and name, as the search ranks.
    found.sort_by(|a, b| {
        let used = |score: f64| score > 0.0;
        used(b.1)
            .cmp(&used(a.1))
            .then_with(|| b.1.total_cmp(&a.1))
            .then_with(|| a.0.cmp(&b.0))
            .then_with(|| flaxative_emoji::compare_names(&a.2, &b.2))
    });
    found
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, _, _, item)| item)
        .collect()
}

fn stickers(sources: &Sources<'_>, channel_id: Snowflake, q: &str) -> Vec<AutocompleteItem> {
    if !sources.settings.autocomplete_stickers {
        return Vec::new();
    }
    let ctx = sources.ctx;
    let query = q.to_lowercase();
    let Some(guild_id) = ctx
        .channels
        .by_id
        .get(&channel_id)
        .and_then(|channel| channel.guild_id)
    else {
        return Vec::new();
    };
    let stickers = sources
        .expressions
        .guild_stickers
        .get(&guild_id)
        .filter(|stickers| !stickers.is_empty())
        .cloned()
        .or_else(|| {
            ctx.guilds
                .by_id
                .get(&guild_id)
                .map(|record| record.guild.stickers.clone())
        })
        .unwrap_or_default();
    let mut found: Vec<_> = stickers
        .into_iter()
        .filter_map(|sticker| {
            let rank = std::iter::once(name_rank(&sticker.name, &query))
                .chain(sticker.tags.iter().map(|tag| name_rank(tag, &query)))
                .flatten()
                .min()?;
            Some((rank, sticker))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
    found
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, sticker)| AutocompleteItem::Sticker {
            id: sticker.id,
            name: sticker.name,
            animated: sticker.animated,
        })
        .collect()
}

fn memes(sources: &Sources<'_>, q: &str) -> Vec<AutocompleteItem> {
    if !sources.settings.autocomplete_memes {
        return Vec::new();
    }
    let query = q.to_lowercase();
    let mut found: Vec<_> = sources
        .expressions
        .memes
        .iter()
        .filter_map(|meme| Some((name_rank(&meme.name, &query)?, meme)))
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
    found
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, meme)| AutocompleteItem::Meme {
            id: meme.id,
            name: meme.name.clone(),
        })
        .collect()
}

/// Whether the user may send `/tts` in `channel` (`useCommands.ts:165-170`: the command is
/// listed only with `SEND_TTS_MESSAGES`; read aloud Task 14). A DM always allows it.
fn can_send_tts(sources: &Sources<'_>, channel: Snowflake) -> bool {
    let ctx = sources.ctx;
    ctx.channels.by_id.get(&channel).is_some_and(|channel| {
        channel.guild_id.is_none()
            || ctx
                .guilds
                .permissions_in(ctx.me.id, channel)
                .contains(fluxer_proto::Permissions::SEND_TTS_MESSAGES)
    })
}

/// `filterCommandsByQuery`: the name contains the query, any case; `/tts` only with
/// `can_tts`.
fn commands(q: &str, can_tts: bool) -> Vec<AutocompleteItem> {
    let query = q.to_lowercase();
    COMMANDS
        .iter()
        .filter(|(name, _)| can_tts || *name != "/tts")
        .filter(|(name, _)| name.to_lowercase().contains(&query))
        .take(MAX_RESULTS)
        .map(|(name, content)| AutocompleteItem::Command {
            name,
            content: *content,
        })
        .collect()
}

/// What picking `item` puts into the text in place of the trigger, and the span it records.
pub(crate) fn insertion(
    item: &AutocompleteItem,
    trigger: &Trigger,
) -> (String, Option<MentionKind>) {
    match item {
        AutocompleteItem::Member { user_id, name, .. } => {
            (format!("@{name}"), Some(MentionKind::User(*user_id)))
        }
        AutocompleteItem::Role { id, name, .. } => {
            (format!("@{name}"), Some(MentionKind::Role(*id)))
        }
        AutocompleteItem::Everyone => ("@everyone".to_owned(), Some(MentionKind::Everyone)),
        AutocompleteItem::Here => ("@here".to_owned(), Some(MentionKind::Here)),
        AutocompleteItem::Channel { id, name } => {
            // The composer's text draws no images: a custom emoji is its `:name:`.
            (
                format!("#{}", crate::channel_name::plain(name)),
                Some(MentionKind::Channel(*id)),
            )
        }
        AutocompleteItem::Emoji { emoji, name } => {
            if matches!(trigger, Trigger::React(_)) {
                return (format!("+:{name}:"), None);
            }
            match emoji {
                EmojiRef::Unicode(surrogates) => (surrogates.clone(), None),
                EmojiRef::Custom { .. } => {
                    (format!(":{name}:"), Some(MentionKind::Emoji(emoji.clone())))
                }
            }
        }
        AutocompleteItem::Command { name, content } => {
            ((*content).unwrap_or(name).to_owned(), None)
        }
        // Stickers and saved media are sent, not inserted; the composer handles them.
        AutocompleteItem::Sticker { .. } | AutocompleteItem::Meme { .. } => (String::new(), None),
    }
}

/// The Unicode emoji, or usable custom emoji, a shortcode names (`name`,
/// `name::skin-tone-N`, or a custom `name~2`), as typed `:name:` and the reaction shorthand
/// resolve it.
pub(crate) fn resolve_shortcode(shortcode: &str, custom: &[GuildEmoji]) -> Option<EmojiRef> {
    if let Some((emoji, tone)) = dataset().by_shortcode(shortcode) {
        return Some(EmojiRef::Unicode(emoji.with_skin(tone).into_owned()));
    }
    let name = shortcode.split('~').next().unwrap_or(shortcode);
    custom
        .iter()
        .find(|emoji| emoji.name == name)
        .map(|emoji| EmojiRef::Custom {
            id: emoji.id,
            name: emoji.name.clone(),
            animated: emoji.animated,
        })
}
