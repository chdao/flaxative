//! Back in the voice channel after a restart the app performs itself: the updater's
//! (#784) and the one the user asks for (#1261).
//!
//! A restart of the app's own, while the user is in voice, first writes where they are
//! ([`VoiceRejoin`], the `[rejoin_voice]` table of the local settings): the channel, the
//! guild (none for a DM call), the self-mute and self-deafen switches, the account and the
//! time. The restarts are:
//!
//! - an install that relaunches the app ([`UpdateCommand::Apply`] with `relaunch`);
//! - [`ShellCommand::Restart`], whatever asks for it (today the tray's "Restart
//!   Flaxative"): the decision is made on the effect, so a new trigger is covered too.
//!
//! The settings write is queued just before that effect, in the same batch, so it is sent to
//! local storage before the runtime stops: the runtime ends its loop after the batch, closes
//! the gateway, then lets every queued write land before it installs or relaunches, and only
//! then is the process replaced. The channel written is the one the connection is heading
//! for or is in: while still connecting, or in the middle of a move between channels, that
//! is the channel the user asked for last. Nothing else writes it: a normal quit (the tray's
//! "Quit", the window's close, the quit for another process's update relaunch), the install
//! on quit (no relaunch), a crash, a logout and a start the user makes never join voice by
//! themselves.
//!
//! The next start reads it once, at the first live `READY` (the cached `READY` is not
//! enough: joining needs the live gateway, and only the live `READY` says the channel is
//! still there and the user may still connect), and forgets it whatever it decides:
//!
//! - written for another account of the client (the intent names the [`AccountKey`] whose
//!   call it was, multi-instance spec §8; one without a key is the first account's): left
//!   for that account's first live `READY`;
//! - written by another user, or more than [`REJOIN_EXPIRY`] ago, or the user is in
//!   voice already, on this account or another (joined by hand before the live `READY`; the
//!   [`Client`](crate::Client) checks the other accounts): nothing;
//! - a guild voice channel that is gone, no longer voice, or that the user may no longer
//!   view or connect to: nothing (logged, nothing shown);
//! - otherwise the switches are put back and the channel is joined as a click would
//!   ([`UserAction::JoinVoice`]); a full channel gets the usual "Voice channel full" modal and
//!   a refusal by the server the usual "Connection failed".
//! - A DM call is joined again only if the call is still going, as the original's
//!   `CallState.hasActiveCall` check: the gateway announces calls after the `READY`, so the
//!   intent waits for that call's `CALL_CREATE`/`CALL_UPDATE`, within the same expiry; joining
//!   a DM without a call would start a new one and ring the other side. Any voice action of
//!   the user's own meanwhile drops it.
//!
//! An install that fails ([`UpdateEvent::ApplyFailed`]) forgets the intent, since the app
//! goes on running, unless a [`ShellCommand::Restart`] was asked in this run: that restart
//! relaunches whether the install on its way out works or not. A logout always forgets it.
//!
//! Screen share and camera are not restarted, by either restart: a share needs the system
//! picker and the user's consent again, and a new join starts with the camera off. The
//! update's in-call restart confirmation says so; the tray's "Restart" asks nothing.
//!
//! The original (`VoiceSessionRestore.ts`) keeps a snapshot of the voice session all the
//! time (a heartbeat every minute, on `beforeunload`), for any restart, its tray's "Restart"
//! (`DesktopTray.ts` `restartFromTray`) included, and after one shows a nagbar ("…
//! restarted while you were connected to …", "Reconnect" / "Not now"); it never joins by
//! itself. Its snapshot decays after 5 minutes, the expiry used here. This client joins
//! without a click, but only after a restart of its own, as #784 and #1261 ask.

use std::time::Duration;

use fluxer_proto::{ChannelType, GatewayEvent, Permissions, Snowflake};

use crate::channels::Channels;
use crate::client::AccountKey;
use crate::effect::Effect;
use crate::event::{CoreEvent, UserAction};
use crate::guilds::Guilds;
use crate::machine::settings::MachineSettings;
use crate::persist::{PersistOp, VoiceRejoin};
use crate::shell::ShellCommand;
use crate::update::{UpdateCommand, UpdateEvent};
use crate::voice::{LocalVoiceState, Voice, VoiceConnection};

/// How long after it was written the intent still joins. A restart takes seconds (the
/// AppImage is swapped and re-executed, Velopack applies and restarts, the client starts
/// itself again), and the live
/// `READY` follows a few seconds later; five minutes leaves room for a slow disk or network
/// but not for a relaunch that failed and a start the user makes much later, which must
/// not join voice by surprise. The original's `VOICE_SESSION_RESTORE_DECAY_MS` is the same.
pub const REJOIN_EXPIRY: Duration = Duration::from_secs(5 * 60);

/// What an account asks of the stored rejoin intent, which belongs to the machine
/// ([`MachineRequest::Rejoin`](crate::machine::MachineRequest::Rejoin), multi-instance plan
/// Task 10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RejoinRequest {
    /// Write this intent (before a restart of the app's own, while in voice).
    Remember(VoiceRejoin),
    /// Forget the stored intent, for this reason (the install failed, the account logged
    /// out).
    Forget(&'static str),
}

/// Applies `request` to the machine's settings, saving them when they change.
pub(crate) fn apply(
    settings: Option<&mut MachineSettings>,
    request: RejoinRequest,
    effects: &mut Vec<Effect>,
) {
    match request {
        RejoinRequest::Remember(intent) => {
            if let Some(settings) = settings
                && settings.rejoin_voice.as_deref() != Some(&intent)
            {
                settings.rejoin_voice = Some(Box::new(intent));
                effects.push(Effect::Persist(PersistOp::SaveMachineSettings(Box::new(
                    settings.clone(),
                ))));
            }
        }
        RejoinRequest::Forget(why) => forget(settings, why, effects),
    }
}

/// The rejoin's part of the store: a DM call waiting to be announced, and whether this run
/// asked for a [`ShellCommand::Restart`].
#[derive(Clone, Debug, PartialEq, Default)]
pub(crate) struct Rejoin {
    awaiting_call: Option<VoiceRejoin>,
    restarting: bool,
}

/// What the store reads to decide.
pub(crate) struct Ctx<'a> {
    /// The account this store is.
    pub key: AccountKey,
    /// The first account in rail order: whose an intent without a key is.
    pub first: AccountKey,
    pub me: Snowflake,
    pub guilds: &'a Guilds,
    pub channels: &'a Channels,
    /// The store's clock, in Unix milliseconds.
    pub now_ms: u64,
}

/// Where the user is in voice, for the intent: any connection that is not idle or failed.
fn voice_target(voice: &Voice) -> Option<(Option<Snowflake>, Snowflake)> {
    match &voice.connection {
        VoiceConnection::Idle | VoiceConnection::Failed { .. } => None,
        connection => connection
            .target()
            .map(|target| (target.guild_id, target.channel_id)),
    }
}

/// A restart of the app's own: an install that relaunches, or [`ShellCommand::Restart`].
pub(crate) fn restarts(effect: &Effect) -> bool {
    matches!(
        effect,
        Effect::Update(UpdateCommand::Apply { relaunch: true, .. })
            | Effect::Shell(ShellCommand::Restart)
    )
}

/// Before a restart of the app's own, while in voice: writes the intent, queued just before
/// the first effect that restarts so it is sent to local storage first.
pub(crate) fn remember(
    settings: Option<&mut MachineSettings>,
    (voice, local): (&Voice, LocalVoiceState),
    key: AccountKey,
    me: Option<Snowflake>,
    now_ms: u64,
    effects: &mut Vec<Effect>,
) {
    let Some(at) = effects.iter().position(restarts) else {
        return;
    };
    let (Some(settings), Some(intent)) = (settings, intent_of((voice, local), key, me, now_ms))
    else {
        return;
    };
    write(settings, intent);
    effects.insert(
        at,
        Effect::Persist(PersistOp::SaveMachineSettings(Box::new(settings.clone()))),
    );
}

/// The intent the account `key` (signed in as `me`) writes before a restart: where its
/// connection is or is heading for; `None` outside voice or logged out.
pub(crate) fn intent_of(
    (voice, local): (&Voice, LocalVoiceState),
    key: AccountKey,
    me: Option<Snowflake>,
    now_ms: u64,
) -> Option<VoiceRejoin> {
    let (guild_id, channel_id) = voice_target(voice)?;
    Some(VoiceRejoin {
        user_id: me?,
        guild_id,
        channel_id,
        self_mute: local.self_mute,
        self_deaf: local.self_deaf,
        at_ms: now_ms,
        account: Some(key),
    })
}

/// Writes `intent` into the machine's settings (the caller saves them).
pub(crate) fn write(settings: &mut MachineSettings, intent: VoiceRejoin) {
    tracing::info!(
        account = ?intent.account.map(|key| key.to_string()),
        guild = ?intent.guild_id,
        channel = %intent.channel_id,
        "restart: the voice channel is joined again after it"
    );
    settings.rejoin_voice = Some(Box::new(intent));
}

/// Forgets a stored intent: the install failed, or the account logged out.
pub(crate) fn forget(settings: Option<&mut MachineSettings>, why: &str, effects: &mut Vec<Effect>) {
    if let Some(settings) = settings
        && settings.rejoin_voice.take().is_some()
    {
        tracing::info!(why, "voice rejoin after the restart forgotten");
        effects.push(Effect::Persist(PersistOp::SaveMachineSettings(Box::new(
            settings.clone(),
        ))));
    }
}

fn fresh(intent: &VoiceRejoin, now_ms: u64) -> bool {
    let expiry = u64::try_from(REJOIN_EXPIRY.as_millis()).unwrap_or(u64::MAX);
    now_ms.abs_diff(intent.at_ms) <= expiry
}

impl Rejoin {
    /// Notes a [`ShellCommand::Restart`] among the effects of this event.
    pub(crate) fn note_restart(&mut self, effects: &[Effect]) {
        if effects
            .iter()
            .any(|effect| matches!(effect, Effect::Shell(ShellCommand::Restart)))
        {
            self.restarting = true;
        }
    }

    /// Whether the event makes a stored intent obsolete in this run: a failed install, unless
    /// a restart was asked, which relaunches all the same.
    pub(crate) fn forgets(&self, event: &CoreEvent) -> Option<&'static str> {
        match event {
            CoreEvent::Update(UpdateEvent::ApplyFailed(_)) if !self.restarting => {
                Some("the install failed")
            }
            _ => None,
        }
    }

    /// The first live `READY`: takes the stored intent (written back without it) and decides.
    /// Returns the join to apply after this event, if any.
    pub(crate) fn on_live_ready(
        &mut self,
        settings: Option<&mut MachineSettings>,
        (voice, local): (&Voice, &mut LocalVoiceState),
        ctx: &Ctx<'_>,
        effects: &mut Vec<Effect>,
    ) -> Vec<CoreEvent> {
        let Some(settings) = settings else {
            return Vec::new();
        };
        // Another account's call waits for that account's `READY` (spec §8).
        let whose = settings
            .rejoin_voice
            .as_ref()
            .map(|intent| intent.account.unwrap_or(ctx.first));
        if whose.is_some_and(|whose| whose != ctx.key) {
            return Vec::new();
        }
        let Some(mut intent) = settings.rejoin_voice.take().map(|intent| *intent) else {
            return Vec::new();
        };
        intent.account = Some(ctx.key);
        let channel = intent.channel_id;
        let guild = intent.guild_id;
        let decision = if voice_target(voice).is_some() {
            Decision::Skip("the user is in voice already")
        } else {
            decide(&intent, ctx)
        };
        let follow_ups = match decision {
            Decision::Skip(reason) => {
                tracing::info!(?guild, %channel, reason, "voice not joined after the restart");
                Vec::new()
            }
            Decision::AwaitCall => {
                tracing::info!(%channel, "after the restart: waiting for the DM call to rejoin");
                self.awaiting_call = Some(intent);
                Vec::new()
            }
            Decision::Join => join(&intent, settings, local),
        };
        effects.push(Effect::Persist(PersistOp::SaveMachineSettings(Box::new(
            settings.clone(),
        ))));
        follow_ups
    }

    /// Any other event of the account `key`: a DM call waiting to be announced on that
    /// account is joined once it is, while the intent is fresh; a voice action of the user's
    /// own, on any account, or that account's logout drops it. Another account's calls and
    /// logout leave it waiting (its channel ids may be the same, spec §8).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn reduce(
        &mut self,
        event: &CoreEvent,
        key: AccountKey,
        logged_in: bool,
        settings: Option<&mut MachineSettings>,
        local: &mut LocalVoiceState,
        now_ms: u64,
        effects: &mut Vec<Effect>,
    ) -> Vec<CoreEvent> {
        let Some(intent) = self.awaiting_call else {
            return Vec::new();
        };
        let own = intent.account.is_none_or(|whose| whose == key);
        if !own {
            if matches!(
                event,
                CoreEvent::User(
                    UserAction::JoinVoice { .. }
                        | UserAction::StartCall(_)
                        | UserAction::AcceptCall(_)
                )
            ) {
                tracing::info!(account = %key, "the user joined voice on another account; the DM call is not rejoined");
                self.awaiting_call = None;
            }
            return Vec::new();
        }
        if !logged_in {
            self.awaiting_call = None;
            return Vec::new();
        }
        match event {
            CoreEvent::User(
                UserAction::JoinVoice { .. }
                | UserAction::LeaveVoice
                | UserAction::StartCall(_)
                | UserAction::AcceptCall(_)
                | UserAction::DeclineCall(_),
            ) => {
                tracing::info!("the user acted in voice; the DM call is not rejoined");
                self.awaiting_call = None;
                Vec::new()
            }
            CoreEvent::Gateway(GatewayEvent::CallCreate(call) | GatewayEvent::CallUpdate(call))
                if call.channel_id == intent.channel_id =>
            {
                self.awaiting_call = None;
                if !fresh(&intent, now_ms) {
                    tracing::info!(channel = %intent.channel_id, "the DM call came too late to rejoin");
                    return Vec::new();
                }
                let Some(settings) = settings else {
                    return Vec::new();
                };
                let follow_ups = join(&intent, settings, local);
                effects.push(Effect::Persist(PersistOp::SaveMachineSettings(Box::new(
                    settings.clone(),
                ))));
                follow_ups
            }
            _ => Vec::new(),
        }
    }
}

enum Decision {
    Join,
    AwaitCall,
    Skip(&'static str),
}

fn decide(intent: &VoiceRejoin, ctx: &Ctx<'_>) -> Decision {
    if intent.user_id != ctx.me {
        return Decision::Skip("written by another account");
    }
    if !fresh(intent, ctx.now_ms) {
        return Decision::Skip("expired");
    }
    let Some(channel) = ctx.channels.by_id.get(&intent.channel_id) else {
        return Decision::Skip("the channel is gone");
    };
    match intent.guild_id {
        Some(guild) => {
            if channel.guild_id != Some(guild) || channel.r#type != ChannelType::GuildVoice {
                return Decision::Skip("the channel is no longer a voice channel of the community");
            }
            let permissions = ctx.guilds.permissions_in(ctx.me, channel);
            if !permissions.contains(Permissions::VIEW_CHANNEL | Permissions::CONNECT) {
                return Decision::Skip("no permission to connect");
            }
            Decision::Join
        }
        None => {
            if channel.guild_id.is_some()
                || !matches!(channel.r#type, ChannelType::Dm | ChannelType::GroupDm)
            {
                return Decision::Skip("the DM is gone");
            }
            Decision::AwaitCall
        }
    }
}

/// Puts the switches back as they were and joins as a click would.
fn join(
    intent: &VoiceRejoin,
    settings: &mut MachineSettings,
    own: &mut LocalVoiceState,
) -> Vec<CoreEvent> {
    let local = LocalVoiceState {
        self_mute: intent.self_mute,
        self_deaf: intent.self_deaf,
    }
    .normalized();
    *own = local;
    settings.voice = local;
    tracing::info!(
        guild = ?intent.guild_id,
        channel = %intent.channel_id,
        self_mute = local.self_mute,
        self_deaf = local.self_deaf,
        "joining the voice channel again after the restart"
    );
    vec![CoreEvent::User(UserAction::JoinVoice {
        guild_id: intent.guild_id,
        channel_id: intent.channel_id,
    })]
}
