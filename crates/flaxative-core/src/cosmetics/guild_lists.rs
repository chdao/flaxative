//! The community banner lists (`GET /guilds/{id}/nameplates`) the picker shows as one
//! section per community (spec §5.8, plan Decision 10): fetched once per community of the
//! account when the picker opens, in rail order and at most
//! [`GUILD_LISTS_IN_FLIGHT`](super::GUILD_LISTS_IN_FLIGHT) at a time, kept for the session and
//! replaced by every `GUILD_NAMEPLATES_UPDATE` (the user is a member of each).

use fluxer_proto::models::Nameplate;

/// Where one community's banner list stands.
#[derive(Clone, Debug, PartialEq)]
pub enum GuildNameplates {
    /// Waiting for a free slot: the picker asked for it while four others were on their way.
    Queued,
    /// The request is on its way.
    Loading,
    /// The community's banners, from the last answer or `GUILD_NAMEPLATES_UPDATE`. Empty for a
    /// community without banners (the picker gives it no section).
    Loaded(Vec<Nameplate>),
}

impl GuildNameplates {
    /// The banners, once the list arrived.
    #[must_use]
    pub fn nameplates(&self) -> Option<&[Nameplate]> {
        match self {
            Self::Loaded(nameplates) => Some(nameplates),
            Self::Queued | Self::Loading => None,
        }
    }
}
