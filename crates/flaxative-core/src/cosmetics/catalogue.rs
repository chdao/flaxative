//! The instance catalogue (`GET /cosmetics/catalogue`): the banners and fonts anyone on the
//! instance may wear. It has no event; the store fetches it again at `READY`, when a picker
//! opens, and when a member wears a font it does not list (at most once a minute; spec §5.5).

use fluxer_proto::Snowflake;
use fluxer_proto::models::CosmeticsCatalogue;

/// Where the catalogue stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum CatalogueState {
    /// Never fetched, or the last fetch failed before one arrived.
    #[default]
    NotLoaded,
    /// The first fetch is on its way. A refetch keeps [`CatalogueState::Loaded`] shown.
    Loading,
    /// The last answer.
    Loaded(CosmeticsCatalogue),
}

impl CatalogueState {
    /// The catalogue, once one arrived.
    #[must_use]
    pub fn loaded(&self) -> Option<&CosmeticsCatalogue> {
        match self {
            Self::Loaded(catalogue) => Some(catalogue),
            Self::NotLoaded | Self::Loading => None,
        }
    }

    /// Whether the catalogue lists the font `id`. `false` until one arrived.
    #[must_use]
    pub fn knows_font(&self, id: Snowflake) -> bool {
        self.loaded()
            .is_some_and(|catalogue| catalogue.fonts.iter().any(|font| font.id == id))
    }
}
