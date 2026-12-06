//! External links (Text chat spec §18.2.3, §18.4 "chat::links"): the trusted-domain check
//! and the external-link warning of the original (`feat/messaging/utils/ExternalLinkUtils.tsx:
//! 24-45`, `feat/trusted_domain/state/TrustedDomain.ts`).
//!
//! [`UserAction::OpenExternal`] of an invite link of the instance opens the accept modal
//! ([`crate::invites`], Daily use 16a). Any other web link opens at once when its host is
//! trusted and otherwise shows the warning ([`Chat::link_warning`](super::Chat::link_warning)); "Visit
//! site" ([`UserAction::ConfirmExternal`]) opens it, with "Always trust" adding the host to
//! the trusted domains.
//! Trusted are the original's built-in hosts, the instance's own hosts, and the user's
//! patterns: a host, `*.domain` (the domain and every subdomain), or `*`, which is "Trust all
//! external links".
//!
//! The user's patterns are the account's (Daily use 22c, spec §3.1, §17 Q2, #417): read from
//! `user_settings.trusted_domains` (`READY`, `USER_SETTINGS_UPDATE`, the answer to a write)
//! and written whole with `PATCH /users/@me/settings`, so a host trusted here is trusted in
//! the original client and the other way round. A change shows at once and a failed write
//! goes back to what the account has, as [`SyncedDisplay`](super::settings::SyncedDisplay).
//! A list an earlier version kept in the local settings file ([`Links::local`]) is merged
//! into the account's once, on the first `READY`, and leaves the file only once the account
//! has it; should that write fail it is kept and merged on the next `READY`. "Always trust"
//! before the first `READY` (the account's list not known yet, and a write would replace
//! it) adds the host to that local list, so the merge carries it.

use url::Url;

use fluxer_proto::models::UserSettingsPatch;
use fluxer_proto::{GatewayEvent, UserSettings};

use super::settings::ChatSettingChange;
use super::{ChatCtx, Effects};
use crate::app::App;
use crate::effect::{ApiRequest, Effect};
use crate::event::{ApiResult, CoreEvent, UserAction};
use crate::ids::EffectId;
use crate::session::Session;

/// The pattern that trusts every host ("Trust all external links").
pub const TRUST_EVERYTHING: &str = "*";

/// `BUILT_IN_TRUST_PATTERNS` of `TrustedDomain.ts`.
pub const BUILT_IN_TRUSTED: [&str; 10] = [
    "fluxer.app",
    "*.fluxer.app",
    "fluxer.com",
    "*.fluxer.com",
    "fluxer.dev",
    "*.fluxer.dev",
    "fluxerstatus.com",
    "*.fluxerstatus.com",
    "fluxer.gg",
    "fluxer.gift",
];

/// At most this many patterns in the account's list (`UserRequestSchemas.ts:383-386`).
pub const MAX_TRUSTED_DOMAINS: usize = 1000;

/// The longest pattern the account's list takes, in characters.
pub const MAX_TRUSTED_DOMAIN_LEN: usize = 253;

/// The trusted domains: the account's, and a local list still to be merged into them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Links {
    /// The user's patterns as shown: the account's list with the writes on their way on top,
    /// oldest first.
    pub trusted_domains: Vec<String>,
    /// The list a settings file of an earlier version kept, and the hosts trusted before
    /// the account's list was known, until the account's list holds them all (what the
    /// persist reducer writes back to the file; empty once merged).
    pub local: Vec<String>,
    /// What the account's settings last said.
    account: Vec<String>,
    /// Whether the account's settings arrived since the login (else a write would replace
    /// a list this client has not seen).
    account_known: bool,
    /// Lists sent and not answered yet, oldest first.
    pending: Vec<(EffectId, Vec<String>)>,
    /// The merge of [`local`](Self::local) on its way.
    merging: Option<EffectId>,
}

/// The external-link warning (`ExternalLinkWarningModal`): "You are about to leave …".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkWarning {
    /// The link as given, shown under "Destination URL:" and opened by "Visit site".
    pub url: String,
    /// Its host, lower case, for "Always trust **{hostname}**".
    pub host: String,
}

impl Links {
    /// Takes over the list of the settings file, at startup, without the entries the
    /// account would refuse (empty or longer than [`MAX_TRUSTED_DOMAIN_LEN`]).
    pub(crate) fn load_local(&mut self, local: &[String]) {
        self.local.clear();
        for pattern in local {
            let pattern = pattern.trim();
            if pattern.is_empty() || pattern.chars().count() > MAX_TRUSTED_DOMAIN_LEN {
                tracing::warn!("dropping a local trusted domain the account would refuse");
            } else if !self.local.iter().any(|known| known == pattern) {
                self.local.push(pattern.to_owned());
            }
        }
    }

    /// Forgets the account's list (logout); the local list, not merged yet (a merge on its
    /// way included), stays.
    #[must_use]
    pub(crate) fn into_local(self) -> Self {
        Self {
            local: self.local,
            ..Self::default()
        }
    }

    pub(crate) fn reduce(
        &mut self,
        warning: &mut Option<LinkWarning>,
        event: &CoreEvent,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match event {
            CoreEvent::Gateway(GatewayEvent::Ready(ready)) => {
                // A new session: a merge of the last one may never be answered.
                self.merging = None;
                self.take_account(&ready.user_settings);
                self.merge_local(effects);
            }
            CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(settings)) => {
                self.take_account(settings);
            }
            CoreEvent::Api(ApiResult::UserSettingsPatched { settings, .. }) => {
                self.take_account(settings);
            }
            CoreEvent::EffectFailed { id, .. } => {
                self.pending.retain(|(sent, _)| sent != id);
                // The local list stays, for the next `READY`.
                self.merging.take_if(|sent| sent == id);
                self.show();
            }
            CoreEvent::User(UserAction::SetChatSetting(ChatSettingChange::TrustAllLinks(
                trust_all,
            ))) => {
                // `setTrustAllDomains`: `["*"]`, or nothing at all.
                if *trust_all != self.trusts_everything() {
                    let list = if *trust_all {
                        vec![TRUST_EVERYTHING.to_owned()]
                    } else {
                        Vec::new()
                    };
                    self.write(list, effects);
                }
            }
            CoreEvent::User(action) => self.reduce_action(warning, action, ctx, effects),
            _ => {}
        }
    }

    fn reduce_action(
        &mut self,
        warning: &mut Option<LinkWarning>,
        action: &UserAction,
        ctx: &ChatCtx<'_>,
        effects: &mut Effects<'_>,
    ) {
        match action {
            UserAction::OpenExternal { url } => {
                *warning = None;
                // An invite link of the instance opens the accept modal (`crate::invites`),
                // neither the browser nor the warning (`LinkRenderer.tsx:796`).
                if ctx
                    .session
                    .endpoints
                    .as_ref()
                    .is_some_and(|endpoints| crate::invites::link_code(url, endpoints).is_some())
                {
                    return;
                }
                let Some((parsed, host)) = web_link(url) else {
                    tracing::debug!("not opening a link that is not a web link");
                    return;
                };
                if self.is_trusted(&host, ctx.session) {
                    effects.push(Effect::OpenUrl(parsed));
                } else {
                    *warning = Some(LinkWarning {
                        url: url.clone(),
                        host,
                    });
                }
            }
            UserAction::ConfirmExternal { trust_host } => {
                let Some(shown) = warning.take() else {
                    return;
                };
                if *trust_host {
                    self.trust(&shown.host, effects);
                }
                if let Some((parsed, _)) = web_link(&shown.url) {
                    effects.push(Effect::OpenUrl(parsed));
                }
            }
            UserAction::CancelExternal => *warning = None,
            _ => {}
        }
    }

    /// The account's settings arrived: their list is what is shown now, and the local
    /// hosts they hold already need no merge.
    fn take_account(&mut self, settings: &UserSettings) {
        self.account = settings.trusted_domains();
        self.account_known = true;
        self.pending.clear();
        if covers_all(&self.account, &self.local) {
            self.local.clear();
            self.merging = None;
        }
        self.show();
    }

    /// Merges the local list into the account's (once; again only after a failed write).
    fn merge_local(&mut self, effects: &mut Effects<'_>) {
        if self.merging.is_some() || self.local.is_empty() {
            return;
        }
        let mut merged = self.trusted_domains.clone();
        for pattern in &self.local {
            if !merged.contains(pattern) {
                merged.push(pattern.clone());
            }
        }
        if merged.len() > MAX_TRUSTED_DOMAINS {
            tracing::warn!(
                dropped = merged.len() - MAX_TRUSTED_DOMAINS,
                "more trusted domains than the account takes"
            );
            merged.truncate(MAX_TRUSTED_DOMAINS);
        }
        if merged == self.trusted_domains {
            // Nothing the account would take.
            self.local.clear();
            return;
        }
        let id = self.write(merged, effects);
        self.merging = Some(id);
    }

    /// Sends the whole `list` (the server replaces it) and shows it at once.
    fn write(&mut self, list: Vec<String>, effects: &mut Effects<'_>) -> EffectId {
        let patch = UserSettingsPatch {
            trusted_domains: Some(list.clone()),
            ..UserSettingsPatch::default()
        };
        let id = effects.api(ApiRequest::PatchUserSettings(Box::new(patch)));
        self.pending.push((id, list));
        self.show();
        id
    }

    /// The list to show: the newest write on its way, else the account's.
    fn show(&mut self) {
        let shown = self.pending.last().map_or(&self.account, |(_, list)| list);
        if self.trusted_domains != *shown {
            self.trusted_domains.clone_from(shown);
        }
    }

    /// `TrustedDomain.addTrustedDomain`: nothing when everything is trusted already or the
    /// host is listed; else the whole list with the host added is written. Before the
    /// account's list is known the host joins the local list, merged on `READY`.
    fn trust(&mut self, host: &str, effects: &mut Effects<'_>) {
        if self.trusts_everything() || self.trusted_domains.iter().any(|known| known == host) {
            return;
        }
        if !self.account_known {
            if !self.local.iter().any(|known| known == host) {
                self.local.push(host.to_owned());
            }
            return;
        }
        let mut list = self.trusted_domains.clone();
        list.push(host.to_owned());
        self.write(list, effects);
    }

    /// "Trust all external links": the account's list holds `*` exactly
    /// (`trustAllDomains`: `includes('*')`).
    #[must_use]
    pub fn trusts_everything(&self) -> bool {
        self.trusted_domains
            .iter()
            .any(|pattern| pattern == TRUST_EVERYTHING)
    }

    /// `TrustedDomain.isTrustedDomain`: `host` (already comparable) is covered by `*`, a
    /// built-in pattern, one of the instance's hosts or one of the user's patterns.
    #[must_use]
    pub fn is_trusted(&self, host: &str, session: &Session) -> bool {
        if self.trusts_everything() {
            return true;
        }
        let instance = instance_hosts(session);
        BUILT_IN_TRUSTED
            .iter()
            .copied()
            .chain(instance.iter().map(String::as_str))
            .chain(self.trusted_domains.iter().map(String::as_str))
            // Not merged yet (before the first `READY`, or after a failed merge).
            .chain(self.local.iter().map(String::as_str))
            .any(|pattern| covers(pattern, host))
    }
}

/// Whether "Trust all external links" is on (the account's list holds `*`).
#[must_use]
pub fn trusts_all_links(app: &App) -> bool {
    app.chat.links.trusts_everything()
}

/// Whether `list` holds every pattern of `local`, or trusts everything.
fn covers_all(list: &[String], local: &[String]) -> bool {
    list.iter().any(|pattern| pattern == TRUST_EVERYTHING)
        || local.iter().all(|pattern| list.contains(pattern))
}

/// `url` as a web link and its comparable host; `None` for anything else.
fn web_link(url: &str) -> Option<(Url, String)> {
    let parsed = Url::parse(url.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = comparable(parsed.host_str()?);
    if host.is_empty() {
        return None;
    }
    Some((parsed, host))
}

/// `toComparableHost`: trimmed, lower case, without a trailing dot.
fn comparable(host: &str) -> String {
    let host = host.trim().to_lowercase();
    host.strip_suffix('.').map(str::to_owned).unwrap_or(host)
}

/// `coversHost`.
fn covers(pattern: &str, host: &str) -> bool {
    let pattern = comparable(pattern);
    if pattern == TRUST_EVERYTHING {
        return true;
    }
    match pattern.strip_prefix("*.") {
        None => host == pattern,
        Some(base) => {
            host == base
                || host
                    .strip_suffix(base)
                    .is_some_and(|rest| rest.ends_with('.'))
        }
    }
}

/// `configuredTrustedDomainPatterns`: the hosts of the instance and of its endpoints.
fn instance_hosts(session: &Session) -> Vec<String> {
    let mut hosts: Vec<String> = Vec::new();
    let mut add = |url: &str| {
        if let Some(host) = Url::parse(url)
            .ok()
            .and_then(|url| url.host_str().map(comparable))
            && !host.is_empty()
            && !hosts.contains(&host)
        {
            hosts.push(host);
        }
    };
    add(session.instance.as_str());
    if let Some(endpoints) = &session.endpoints {
        for url in [
            &endpoints.webapp,
            &endpoints.api_public,
            &endpoints.media,
            &endpoints.static_cdn,
        ] {
            add(url);
        }
        for url in [&endpoints.invite, &endpoints.marketing, &endpoints.gift]
            .into_iter()
            .flatten()
        {
            add(url);
        }
    }
    hosts
}
