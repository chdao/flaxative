//! What the runtime carries out for Settings → Profile (Profile plan, Task 8; spec §5.1, §7,
//! §10): `ApiRequest::UpdateProfile`.
//!
//! | Asked for | Carried out with |
//! |---|---|
//! | the changed members of the profile | `PATCH /users/@me` ([`ApiClient::update_profile`]), sent once |
//! | a picked avatar or banner | the file read through the [`UploadReader`] and put into the patch as `data:<type>;base64,…` ([`image_data_uri`]), its bytes untouched (a GIF stays the GIF) |
//! | the identity check (a username change) | the user's answer merged into the body and dropped; the sudo token held and sent as for the community's requests ([`SudoScope`]) |
//!
//! The answer is [`ApiResult::ProfileSaved`], never `Me` (spec §5.4 gap 2). A picked file that
//! cannot be read fails the save before anything is sent, with the same failure as a
//! community's icon. Nothing here logs: not the patch's texts, not a file's name or path, not
//! its bytes, not the answer (`UserPatch`, `UserPrivate` and `FileRef` hide those in `Debug`
//! besides, and `--record` replaces the content of `data:` URIs).

use flaxative_core::admin::SudoAnswer;
use flaxative_core::{ApiRequest, ApiResult};
use fluxer_api::{ApiClient, ApiError};

use crate::admin_rt::SudoScope;
use crate::dailyuse_rt::image_data_uri;
use crate::upload_rt::UploadReader;

/// Whether [`perform`] carries `req` out: `UpdateProfile`.
#[must_use]
pub fn handles(req: &ApiRequest) -> bool {
    matches!(req, ApiRequest::UpdateProfile { .. })
}

/// Saves the profile: reads the picked files, builds the patch, merges the identity check's
/// answer and sends `PATCH /users/@me` once, with the held sudo token if any. A token in the
/// answer is kept in `sudo`; a `SUDO_MODE_REQUIRED` refusal drops the held one. Any other
/// request fails with 501 `CLIENT_NOT_WIRED` without calling the server.
///
/// # Errors
///
/// A picked image that cannot be read (see [`image_data_uri`]; nothing is sent then), or
/// the server's refusal or the transport's failure as `fluxer-api` reports it (the field
/// messages of a refusal, `SUDO_MODE_REQUIRED`, a wrong answer, `RateLimited`).
pub async fn perform(
    client: &ApiClient,
    files: &dyn UploadReader,
    sudo: &SudoScope,
    req: ApiRequest,
) -> Result<ApiResult, ApiError> {
    let ApiRequest::UpdateProfile {
        mut patch,
        avatar,
        banner,
        sudo: answer,
    } = req
    else {
        return Err(ApiError::Http {
            status: 501,
            code: Some("CLIENT_NOT_WIRED".to_owned()),
            message: "not a profile request".to_owned(),
        });
    };
    // Both files are read before anything is sent: one that cannot be read fails the save
    // whole.
    if let Some(file) = avatar {
        patch.avatar = Some(Some(image_data_uri(files, &file).await?));
    }
    if let Some(file) = banner {
        patch.banner = Some(Some(image_data_uri(files, &file).await?));
    }
    let verification = answer.map(SudoAnswer::into_verification);
    let answered = sudo
        .client(client)
        .update_profile(&patch, verification.as_ref())
        .await;
    // The pictures and the password go as soon as the request is made.
    drop(patch);
    drop(verification);
    let answered = answered.inspect_err(|error| sudo.failed(error))?;
    sudo.received(answered.token);
    Ok(ApiResult::ProfileSaved(Box::new(answered.value)))
}
