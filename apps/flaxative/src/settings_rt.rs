//! What the runtime carries out for the settings write queue, the Privacy page and the data
//! requests (Settings plan, Task 14; spec §5.3, §9):
//!
//! | Asked for | Carried out with |
//! |---|---|
//! | `WriteUserSettings { seq, patch, prefs_base }` | `PATCH /users/@me/settings`, with `synced_preferences_base_hash` = [`base_hash`] of `prefs_base` when there is one; answered `UserSettingsWritten { seq }` |
//! | `FetchUserSettings` | `GET /users/@me/settings` (after a `SYNCED_PREFERENCES_CONFLICT`) |
//! | `SetVoiceActivitySharing` | `PUT /users/@me/settings/voice-activity-sharing` |
//! | `RequestHarvest`, `FetchLatestHarvest`, `FetchHarvestDownload` | `/users/@me/harvest…` |
//! | `BulkDeleteMyMessages` | `POST /users/@me/messages/bulk-delete-mine`, with the identity check |
//!
//! The queue paces itself (one write in flight, 500 ms apart, `flaxative_core::settings::queue`):
//! nothing here waits or sends twice. The data calls are sent once and not shown to
//! `--record`; the export link goes to the store in `HarvestDownload` (its `Debug` is its
//! name) and from there to `Effect::OpenUrl`, which no line of the runtime logs.

use flaxative_core::admin::SudoAnswer;
use flaxative_core::{ApiRequest, ApiResult};
use fluxer_api::{ApiClient, ApiError};
use fluxer_proto::models::{BulkDeleteMyMessagesRequest, VoiceActivitySharingRequest};
use sha2::{Digest, Sha256};

use crate::admin_rt::SudoScope;

/// `synced_preferences_base_hash`: the lowercase hex SHA-256 of the snapshot's decoded bytes
/// (`hashSyncedPreferencesSnapshot`; zero bytes when there is no stored snapshot).
#[must_use]
pub fn base_hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether [`perform`] carries `req` out.
#[must_use]
pub fn handles(req: &ApiRequest) -> bool {
    matches!(
        req,
        ApiRequest::WriteUserSettings { .. }
            | ApiRequest::FetchUserSettings
            | ApiRequest::SetVoiceActivitySharing { .. }
            | ApiRequest::RequestHarvest { .. }
            | ApiRequest::FetchLatestHarvest
            | ApiRequest::FetchHarvestDownload { .. }
            | ApiRequest::BulkDeleteMyMessages { .. }
    )
}

/// Makes the REST call for one of the settings and data requests ([`handles`]), once. Any
/// other request fails with 501 `CLIENT_NOT_WIRED` without calling the server.
///
/// # Errors
///
/// The server's refusal or the transport's failure, as `fluxer-api` reports it.
pub async fn perform(
    client: &ApiClient,
    sudo: &SudoScope,
    req: ApiRequest,
) -> Result<ApiResult, ApiError> {
    Ok(match req {
        ApiRequest::WriteUserSettings {
            seq,
            mut patch,
            prefs_base,
        } => {
            if let Some(base) = prefs_base {
                patch.synced_preferences_base_hash = Some(base_hash(&base.0));
            }
            ApiResult::UserSettingsWritten {
                seq,
                settings: Box::new(client.patch_user_settings(&patch).await?),
            }
        }
        ApiRequest::FetchUserSettings => {
            ApiResult::UserSettingsFetched(Box::new(client.user_settings().await?))
        }
        ApiRequest::SetVoiceActivitySharing {
            share_voice_activity,
        } => ApiResult::VoiceActivitySharingSet(Box::new(
            client
                .set_voice_activity_sharing(&VoiceActivitySharingRequest {
                    share_voice_activity,
                })
                .await?,
        )),
        ApiRequest::RequestHarvest { filter } => ApiResult::HarvestRequested(match filter {
            Some(filter) => client.request_filtered_harvest(&filter).await?,
            None => client.request_harvest().await?,
        }),
        ApiRequest::FetchLatestHarvest => {
            ApiResult::LatestHarvest(client.latest_harvest().await?.map(Box::new))
        }
        ApiRequest::FetchHarvestDownload { harvest_id } => ApiResult::HarvestDownload {
            harvest_id,
            download: client.harvest_download(harvest_id).await?,
        },
        ApiRequest::BulkDeleteMyMessages {
            filter,
            sudo: answer,
        } => {
            let request = BulkDeleteMyMessagesRequest {
                filter: *filter,
                sudo: answer
                    .map(SudoAnswer::into_verification)
                    .unwrap_or_default(),
            };
            let answered = sudo.client(client).bulk_delete_my_messages(&request).await;
            drop(request);
            let answered = answered.inspect_err(|error| sudo.failed(error))?;
            sudo.received(answered.token);
            ApiResult::MessagesDeletionRequested
        }
        _ => {
            return Err(ApiError::Http {
                status: 501,
                code: Some("CLIENT_NOT_WIRED".to_owned()),
                message: "not a settings request".to_owned(),
            });
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_hash_is_lowercase_hex_sha256() {
        assert_eq!(
            base_hash(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            base_hash(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
