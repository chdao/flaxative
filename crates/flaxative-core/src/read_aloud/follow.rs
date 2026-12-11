//! Where read aloud meets the store's reducers (read aloud Decision 2): after an event, an
//! account's `MESSAGE_CREATE`, deletes, channel switch, speed change and logout become
//! [`ReadAloudRequest`]s for the machine-wide speaker; the machine-scoped inputs (the user's
//! read-aloud actions, the speech runtime's events, the `[read_aloud]` table's changes and
//! self-deafen) drive the speaker on the machine directly.

use std::sync::Arc;

use fluxer_proto::{GatewayEvent, Message, Snowflake};

use super::format::{SAMPLE_LINE, speak_message_text, utterance};
use super::locale::speech_locale;
use super::machine::{Item, Kind, ReadAloudAction, ReadAloudRequest, Source, SpeechEvent, context};
use super::rules::{Hear, hear};
use super::settings::snap_rate;
use crate::app::App;
use crate::client::ClientView;
use crate::effect::Effect;
use crate::event::{CoreEvent, UserAction};
use crate::settings::SettingsAction;
use crate::settings::local::{LocalChange, ReadAloudLocal};

/// What read aloud needs to compare after the reducers.
pub(crate) struct Before {
    selected: Option<Snowflake>,
    rate: f64,
    logged_in: bool,
    self_deaf: bool,
    settings: ReadAloudLocal,
}

/// What an event is to read aloud.
pub(crate) enum Trigger {
    None,
    Created(Box<Message>),
    Deleted(Vec<Snowflake>),
    Action(ReadAloudAction),
    Speech(SpeechEvent),
    SettingsChanged,
}

fn rate(app: &App) -> f64 {
    snap_rate(crate::selectors::settings_pages::accessibility(app).tts_rate)
}

fn settings(app: &App) -> ReadAloudLocal {
    app.machine
        .settings
        .as_ref()
        .map(|settings| settings.read_aloud)
        .unwrap_or_default()
}

pub(crate) fn before(app: &App) -> Before {
    Before {
        selected: app.ui.selected_channel,
        rate: rate(app),
        logged_in: app.session.user().is_some(),
        self_deaf: app.machine.voice.local.self_deaf,
        settings: settings(app),
    }
}

pub(crate) fn trigger(event: &CoreEvent) -> Trigger {
    match event {
        CoreEvent::Gateway(GatewayEvent::MessageCreate(message)) => {
            Trigger::Created(message.clone())
        }
        CoreEvent::Gateway(GatewayEvent::MessageDelete { id, .. }) => Trigger::Deleted(vec![*id]),
        CoreEvent::Gateway(GatewayEvent::MessageDeleteBulk { ids, .. }) => {
            Trigger::Deleted(ids.clone())
        }
        CoreEvent::User(UserAction::ReadAloud(action)) => Trigger::Action(*action),
        CoreEvent::User(UserAction::Settings(SettingsAction::Local(
            LocalChange::NaturalVoice(_) | LocalChange::NarratorVoice(_),
        ))) => Trigger::SettingsChanged,
        CoreEvent::Speech(event) => Trigger::Speech(*event),
        _ => Trigger::None,
    }
}

/// The guild of channel `channel` in `app`'s store.
fn guild_of(app: &App, channel: Snowflake) -> Option<Snowflake> {
    app.channels.by_id.get(&channel).and_then(|c| c.guild_id)
}

/// Applies `trigger` and the changes since `before`: account requests go to
/// `app.read_aloud_requests`, the machine's speaker answers with effects.
pub(crate) fn follow(app: &mut App, before: Before, trigger: Trigger, effects: &mut Vec<Effect>) {
    let key = app.key();
    let mut requests = Vec::new();
    match trigger {
        Trigger::Created(message) => {
            let narration = settings(app).narration;
            if let Some(why) = hear(&ClientView::of_account(app), key, &message, narration) {
                let guild = guild_of(app, message.channel_id);
                if let Some(text) = utterance(app, &message, guild) {
                    let kind = match why {
                        Hear::Tts => Kind::Tts,
                        Hear::Narration {
                            current_channel_only,
                        } => Kind::Narration {
                            current_channel_only,
                        },
                    };
                    requests.push(ReadAloudRequest::Heard(Item {
                        source: Source::Message {
                            account: key,
                            channel: message.channel_id,
                            message: message.id,
                        },
                        kind,
                        text,
                        locale: speech_locale(&app.session),
                        rate: rate(app),
                    }));
                }
            }
        }
        Trigger::Deleted(messages) => requests.push(ReadAloudRequest::Deleted {
            account: key,
            messages,
        }),
        Trigger::Action(action) => machine_action(app, action, effects),
        Trigger::Speech(event) => {
            let machine = Arc::make_mut(&mut app.machine);
            let cx = context(machine);
            effects.extend(
                machine
                    .read_aloud
                    .on_event(event, &cx)
                    .into_iter()
                    .map(Effect::Speech),
            );
        }
        Trigger::SettingsChanged => {
            let locale = speech_locale(&app.session);
            let machine = Arc::make_mut(&mut app.machine);
            let cx = context(machine);
            effects.extend(
                machine
                    .read_aloud
                    .settings_changed(&before.settings, &cx, &locale)
                    .into_iter()
                    .map(Effect::Speech),
            );
        }
        Trigger::None => {}
    }
    if app.machine.voice.local.self_deaf && !before.self_deaf {
        let machine = Arc::make_mut(&mut app.machine);
        let cx = context(machine);
        effects.extend(
            machine
                .read_aloud
                .deafened(&cx)
                .into_iter()
                .map(Effect::Speech),
        );
    }
    if app.ui.selected_channel != before.selected {
        requests.push(ReadAloudRequest::ChannelSelected {
            account: key,
            channel: app.ui.selected_channel,
        });
    }
    if (rate(app) - before.rate).abs() > f64::EPSILON {
        requests.push(ReadAloudRequest::RateChanged {
            account: key,
            rate: rate(app),
        });
    }
    if before.logged_in && app.session.user().is_none() {
        requests.push(ReadAloudRequest::LoggedOut(key));
    }
    app.read_aloud_requests.extend(requests);
}

/// The user's read-aloud actions, on the machine's speaker, with the shown account's data.
fn machine_action(app: &mut App, action: ReadAloudAction, effects: &mut Vec<Effect>) {
    let key = app.key();
    let locale = speech_locale(&app.session);
    let rate = rate(app);
    let item = match action {
        ReadAloudAction::SpeakMessage {
            channel_id,
            message_id,
        } => {
            let guild = guild_of(app, channel_id);
            let text = app
                .messages
                .by_channel
                .get(&channel_id)
                .and_then(|messages| messages.items.get(&message_id))
                .and_then(|record| speak_message_text(app, &record.message, guild));
            text.map(|text| Item {
                source: Source::Manual {
                    account: key,
                    message: message_id,
                },
                kind: Kind::Manual,
                text,
                locale: locale.clone(),
                rate,
            })
        }
        ReadAloudAction::PlaySample => Some(Item {
            source: Source::Sample { account: key },
            kind: Kind::Manual,
            text: flaxative_i18n::t(SAMPLE_LINE).to_owned(),
            locale: locale.clone(),
            rate,
        }),
        ReadAloudAction::StopSpeaking
        | ReadAloudAction::StopSample
        | ReadAloudAction::LeftTtsPanel => None,
    };
    let machine = Arc::make_mut(&mut app.machine);
    let cx = context(machine);
    let commands = match action {
        ReadAloudAction::StopSpeaking => machine.read_aloud.stop_all(&cx),
        ReadAloudAction::StopSample | ReadAloudAction::LeftTtsPanel => {
            machine.read_aloud.stop_sample(&cx)
        }
        ReadAloudAction::SpeakMessage { .. } | ReadAloudAction::PlaySample => match item {
            Some(item) => machine.read_aloud.enqueue(item, &cx),
            None => Vec::new(),
        },
    };
    effects.extend(commands.into_iter().map(Effect::Speech));
}
