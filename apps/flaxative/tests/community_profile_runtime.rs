//! The community profile's save in the runtime (Community profiles plan, Task 8; spec §5.6,
//! §7) against an in-process `DevServer` playing `fixtures/scenarios/community_profile.toml`.
//!
//! The store does not emit `ApiRequest::UpdateOwnMemberProfile` before the community reducer
//! (plan Task 6), so the requests are made with [`profile_rt::perform`], the function the
//! runtime routes them to, with a client signed in to the devserver and the runtime's own
//! file reader. The client's observer (the runtime's `--record` hook) says what was sent; the
//! devserver's profile answer and picture routes say what it stored. The log of the whole
//! process is captured (one global subscriber for this binary) and must hold no content.
//! Nothing here needs a display or leaves the loopback interface.

#![cfg(feature = "devserver")]

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use flaxative::admin_rt::SudoTokens;
use flaxative::profile_rt;
use flaxative::upload_rt::{FileReader, UploadReader};
use flaxative_core::chat::{FileRef, FileSource};
use flaxative_core::{ApiRequest, ApiResult};
use fluxer_api::{ApiClient, ApiError};
use fluxer_devserver::images::{Kind, encode, frames};
use fluxer_devserver::{DEMO_LOGIN, DEMO_PASSWORD, DevServer};
use fluxer_proto::{
    GuildMember, LoginRequest, LoginResponse, MEMBER_BIO_MAX, MemberProfilePatch, Snowflake,
    UserProfileQuery, UserProfileResponse,
};
use secrecy::SecretString;
use uuid::Uuid;

/// The signed-in user (charlie).
const ME: Snowflake = Snowflake(1_554_240_000_000_000_001);
/// "Forked", where the user may change their nickname.
const FORKED: Snowflake = Snowflake(1_554_245_914_976_059_392);

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

/// Everything the process logs, at every level, from every thread.
fn logs() -> &'static Arc<Mutex<Vec<u8>>> {
    static LOGS: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    LOGS.get_or_init(|| {
        let logs: Arc<Mutex<Vec<u8>>> = Arc::default();
        let writer = {
            let logs = Arc::clone(&logs);
            move || Capture(Arc::clone(&logs))
        };
        let subscriber = tracing_subscriber::fmt()
            .with_env_filter("trace,hyper=info,h2=info,rustls=info,reqwest=info")
            .with_writer(writer)
            .with_ansi(false)
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one subscriber");
        logs
    })
}

struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A devserver, a client signed in to it whose exchanges are seen, and a folder for the
/// picked files.
struct Direct {
    _server: DevServer,
    client: ApiClient,
    files: FileReader,
    tokens: SudoTokens,
    /// The method and path of every exchange that got a response, in order.
    sent: Arc<Mutex<Vec<(String, String)>>>,
    dir: tempfile::TempDir,
}

impl Direct {
    async fn start() -> Self {
        logs();
        let server = DevServer::spawn(&fixtures(), "community_profile");
        let sent: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let tap = Arc::clone(&sent);
        let api = ApiClient::new(server.instance_url.clone(), Uuid::nil()).with_observer(Arc::new(
            move |exchange| {
                tap.lock()
                    .unwrap()
                    .push((exchange.method.to_owned(), exchange.url.path().to_owned()));
            },
        ));
        let LoginResponse::Ok(session) = api
            .login(&LoginRequest {
                login: DEMO_LOGIN.to_owned(),
                password: DEMO_PASSWORD.to_owned(),
            })
            .await
            .expect("the demo login")
        else {
            panic!("the demo login asked for MFA");
        };
        Self {
            _server: server,
            client: api.with_token(SecretString::from(session.token)),
            files: FileReader::default(),
            tokens: SudoTokens::new(),
            sent,
            dir: tempfile::tempdir().expect("temp dir"),
        }
    }

    /// `UpdateOwnMemberProfile` for Forked, as the runtime carries it out.
    async fn save(
        &self,
        patch: MemberProfilePatch,
        avatar: Option<FileRef>,
        banner: Option<FileRef>,
    ) -> Result<ApiResult, ApiError> {
        let files: &dyn UploadReader = &self.files;
        let req = ApiRequest::UpdateOwnMemberProfile {
            guild_id: FORKED,
            patch: Box::new(patch),
            avatar,
            banner,
        };
        assert!(profile_rt::handles(&req), "the runtime routes it here");
        profile_rt::perform(&self.client, files, &self.tokens.scope(None), req).await
    }

    /// [`save`](Self::save) that succeeds: the member answered.
    async fn saved(
        &self,
        patch: MemberProfilePatch,
        avatar: Option<FileRef>,
        banner: Option<FileRef>,
    ) -> GuildMember {
        match self.save(patch, avatar, banner).await {
            Ok(ApiResult::OwnMemberProfileSaved { guild_id, member }) => {
                assert_eq!(guild_id, FORKED, "the answer names its community");
                *member
            }
            other => panic!("not saved: {other:?}"),
        }
    }

    /// The devserver's `GET /users/{me}/profile?guild_id=` for Forked.
    async fn profile(&self) -> UserProfileResponse {
        self.client
            .user_profile(
                ME,
                &UserProfileQuery {
                    guild_id: Some(FORKED),
                    ..UserProfileQuery::default()
                },
            )
            .await
            .expect("the profile")
    }

    /// `GET /media/{path}` of the devserver: the bytes it serves.
    async fn media(&self, path: &str) -> Vec<u8> {
        self.client
            .fetch_media(&format!("{}media/{path}", self.client.instance()))
            .await
            .expect("the picture is served")
            .to_vec()
    }

    /// The `PATCH` exchanges seen so far.
    fn patches(&self) -> Vec<String> {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|(method, _)| method == "PATCH")
            .map(|(_, path)| path.clone())
            .collect()
    }

    /// Writes `bytes` as a picked file called `name`.
    fn pick(&self, id: u64, name: &str, content_type: &str, bytes: &[u8]) -> FileRef {
        let path = self.dir.path().join(name);
        std::fs::write(&path, bytes).expect("write the picked file");
        file(id, path, name, content_type, bytes.len() as u64)
    }
}

fn file(id: u64, path: PathBuf, name: &str, content_type: &str, size: u64) -> FileRef {
    FileRef {
        id,
        source: FileSource::Path(path),
        name: name.to_owned(),
        size,
        content_type: content_type.to_owned(),
    }
}

/// A picture of `seed` in `content_type`: its bytes.
fn picture(kind: Kind, seed: &str, content_type: &str) -> Vec<u8> {
    let image = frames(kind, seed, false).remove(0);
    encode(&image, content_type).1
}

/// Whether `text` holds a run of `len` or more base64 characters (an image's body).
fn has_base64_run(text: &str, len: usize) -> bool {
    let mut run = 0;
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || c == '+' || c == '/' {
            run += 1;
            if run >= len {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_text_only_save_reaches_the_devserver() {
    let direct = Direct::start().await;
    let member = direct
        .saved(
            MemberProfilePatch {
                nick: Some(Some("Forked Charlie".to_owned())),
                bio: Some(Some("Builds the native client here.".to_owned())),
                pronouns: Some(Some("they/them".to_owned())),
                ..MemberProfilePatch::default()
            },
            None,
            None,
        )
        .await;
    assert_eq!(member.nick.as_deref(), Some("Forked Charlie"));
    let profile = direct.profile().await;
    let stored = profile.guild_member.expect("the member");
    assert_eq!(stored.nick.as_deref(), Some("Forked Charlie"), "stored");
    let stored = profile.guild_member_profile.expect("the member profile");
    assert_eq!(
        stored.bio.as_deref(),
        Some("Builds the native client here.")
    );
    assert_eq!(stored.pronouns.as_deref(), Some("they/them"));
    assert_eq!(
        direct.patches(),
        [format!("/api/v1/guilds/{FORKED}/members/@me")],
        "one request, to the community's member"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picked_png_and_a_picked_gif_are_sent_byte_for_byte() {
    let direct = Direct::start().await;
    let png = picture(Kind::Avatar, "community-avatar", "image/png");
    let gif = picture(Kind::Banner, "community-banner", "image/gif");
    let avatar = direct.pick(1, "avatar.png", "image/png", &png);
    let banner = direct.pick(2, "banner.gif", "image/gif", &gif);
    let member = direct
        .saved(MemberProfilePatch::default(), Some(avatar), Some(banner))
        .await;
    let avatar = member.avatar.expect("an avatar hash");
    let banner = member.banner.expect("a banner hash");
    assert!(!avatar.starts_with("a_"), "{avatar}");
    assert!(banner.starts_with("a_"), "a GIF stays a GIF: {banner}");
    assert_eq!(
        direct
            .media(&format!("guilds/{FORKED}/users/{ME}/avatars/{avatar}.webp"))
            .await,
        png,
        "the avatar, byte for byte"
    );
    assert_eq!(
        direct
            .media(&format!("guilds/{FORKED}/users/{ME}/banners/{banner}.webp"))
            .await,
        gif,
        "the banner, byte for byte"
    );
    assert_eq!(direct.patches().len(), 1, "one request for both");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_cannot_be_read_fails_before_anything_is_sent() {
    let direct = Direct::start().await;
    let png = picture(Kind::Avatar, "community-avatar", "image/png");
    let avatar = direct.pick(1, "avatar.png", "image/png", &png);
    let missing = file(
        2,
        direct.dir.path().join("gone.gif"),
        "gone.gif",
        "image/gif",
        10,
    );
    let result = direct
        .save(
            MemberProfilePatch {
                nick: Some(Some("Forked Charlie".to_owned())),
                ..MemberProfilePatch::default()
            },
            Some(avatar),
            Some(missing),
        )
        .await;
    assert!(result.is_err(), "{result:?}");
    assert!(direct.patches().is_empty(), "the devserver saw no PATCH");
    let profile = direct.profile().await;
    assert_ne!(
        profile.guild_member.expect("the member").nick.as_deref(),
        Some("Forked Charlie"),
        "nothing changed"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_keeps_its_field_paths() {
    let direct = Direct::start().await;
    let result = direct
        .save(
            MemberProfilePatch {
                bio: Some(Some("b".repeat(MEMBER_BIO_MAX + 1))),
                ..MemberProfilePatch::default()
            },
            None,
            None,
        )
        .await;
    // The runtime hands `ApiError::Invalid` to the store as `CoreError::Invalid`, its
    // fields as they are (`runtime::core_error`).
    let Err(ApiError::Invalid { fields, .. }) = result else {
        panic!("not a validation refusal: {result:?}");
    };
    assert!(
        fields.iter().any(|field| field.path == "bio"),
        "names the bio: {fields:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_logged() {
    let direct = Direct::start().await;
    let nick = "Lognick Quillfeather";
    let bio = "A bio that must never reach a log line.";
    let pronouns = "xe/xem-logcheck";
    let png = picture(Kind::Avatar, "community-log-avatar", "image/png");
    let avatar = direct.pick(1, "secret-avatar-name.png", "image/png", &png);
    let path = match &avatar.source {
        FileSource::Path(path) => path_text(path),
        FileSource::Clipboard(_) | FileSource::Text(_) => unreachable!("a picked file"),
    };
    direct
        .saved(
            MemberProfilePatch {
                nick: Some(Some(nick.to_owned())),
                bio: Some(Some(bio.to_owned())),
                pronouns: Some(Some(pronouns.to_owned())),
                ..MemberProfilePatch::default()
            },
            Some(avatar),
            None,
        )
        .await;
    // A refused save too: its message and paths, never its texts.
    let _ = direct
        .save(
            MemberProfilePatch {
                bio: Some(Some(format!("{bio}{}", "x".repeat(MEMBER_BIO_MAX)))),
                ..MemberProfilePatch::default()
            },
            None,
            None,
        )
        .await;
    let log = String::from_utf8_lossy(&logs().lock().unwrap()).into_owned();
    for content in [
        nick,
        bio,
        pronouns,
        path.as_str(),
        "secret-avatar-name",
        "base64",
    ] {
        assert!(!log.contains(content), "the log holds {content:?}");
    }
    assert!(
        !has_base64_run(&log, 200),
        "the log holds a picture's bytes"
    );
}
