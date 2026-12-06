//! User settings (`api/user/controllers/UserAccountController.ts`).

use fluxer_proto::UserSettings;
use fluxer_proto::models::UserSettingsPatch;
use reqwest::Method;

use crate::client::{ApiClient, Retry};
use crate::error::Result;

impl ApiClient {
    /// `PATCH /users/@me/settings`: changes the fields set in `patch` and returns every
    /// setting. A synced preferences write whose base hash is stale fails with the server's
    /// `SYNCED_PREFERENCES_CONFLICT` and is never retried here: the caller rebuilds it on the
    /// newest snapshot.
    pub async fn patch_user_settings(&self, patch: &UserSettingsPatch) -> Result<UserSettings> {
        let request = self
            .request(Method::PATCH, self.api_url("/users/@me/settings"))
            .json(patch);
        self.execute_json(request, Retry::Never).await
    }

    /// `GET /users/@me/settings`: every setting as the server holds it (the write queue reads
    /// it again after a `SYNCED_PREFERENCES_CONFLICT`, Settings plan Task 14).
    pub async fn user_settings(&self) -> Result<UserSettings> {
        let request = self.request(Method::GET, self.api_url("/users/@me/settings"));
        self.execute_json(request, Retry::Once).await
    }
}
