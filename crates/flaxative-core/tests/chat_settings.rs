//! The chat settings (Text chat spec §3.8 and §6.2 "Settings", Text chat plan Task 19): the
//! synced display settings, read from the account's settings and written with
//! `PATCH /users/@me/settings`, and the local ones in `LocalSettings::chat`.

use flaxative_core::MachineSettings;
use flaxative_core::chat::search::{RecentSearch, RecentSearchScope};
use flaxative_core::chat::settings::display;
use flaxative_core::chat::{ChatSettingChange, ChatSettings, DisplaySettings, LocalChatSettings};
use flaxative_core::{
    ApiRequest, ApiResult, App, Auth, CoreConfig, CoreError, CoreEvent, Effect, LocalSettings,
    PersistOp, PersistResult, UserAction,
};
use fluxer_proto::models::{RenderSpoilers, UserSettingsPatch};
use fluxer_proto::prefs::SyncedPreferences;
use fluxer_proto::{GatewayEvent, LoginResponse, ReadyPayload, Snowflake, UserSettings, WellKnown};
use secrecy::SecretString;
use serde_json::Value;
use url::Url;
use uuid::Uuid;

const WELL_KNOWN: &str = include_str!("../../../fixtures/rest/well_known.json");
const LOGIN_OK: &str = include_str!("../../../fixtures/rest/login_ok.json");
const READY: &str = include_str!("../../../fixtures/gateway/ready.json");
const SETTINGS_UPDATE: &str =
    include_str!("../../../fixtures/gateway/user_settings_update_prefs.json");

fn new_app() -> App {
    App::new(CoreConfig::new(
        Url::parse("https://fluxer.forked.io").expect("instance URL"),
    ))
}

fn ready() -> ReadyPayload {
    let frame: Value = serde_json::from_str(READY).expect("ready fixture");
    serde_json::from_value(frame["d"].clone()).expect("ready payload")
}

fn settings_update() -> UserSettings {
    let frame: Value = serde_json::from_str(SETTINGS_UPDATE).expect("fixture");
    serde_json::from_value(frame["d"].clone()).expect("user settings")
}

fn local_settings() -> LocalSettings {
    LocalSettings::new(Uuid::from_u128(7), "status-token-fixture".to_owned())
}

/// Loaded from `settings`, logged in, `READY` received.
fn app_loaded(settings: LocalSettings) -> App {
    let mut app = new_app();
    app.apply(CoreEvent::Persisted(PersistResult::Loaded {
        token: None,
        settings,
        cached_ready: None,
    }));
    let login: LoginResponse = serde_json::from_str(LOGIN_OK).expect("login_ok fixture");
    let well_known: WellKnown = serde_json::from_str(WELL_KNOWN).expect("well_known fixture");
    app.apply(CoreEvent::User(UserAction::SubmitLogin {
        login: "charles@example.com".to_owned(),
        password: SecretString::from("correct horse"),
    }));
    app.apply(CoreEvent::Api(ApiResult::Discover(well_known)));
    app.apply(CoreEvent::Api(ApiResult::Login(login)));
    assert!(matches!(app.session.auth, Auth::LoggedIn { .. }));
    app.apply(CoreEvent::Gateway(GatewayEvent::Ready(Box::new(ready()))));
    app
}

fn set(app: &mut App, change: ChatSettingChange) -> Vec<Effect> {
    app.apply(CoreEvent::User(UserAction::SetChatSetting(change)))
}

fn patches(effects: &[Effect]) -> Vec<(flaxative_core::EffectId, UserSettingsPatch)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::PatchUserSettings(patch),
            } => Some((*id, (**patch).clone())),
            _ => None,
        })
        .collect()
}

/// The settings queue's writes among `effects`: `seq`, body and base bytes.
fn queue_writes(effects: &[Effect]) -> Vec<(u64, UserSettingsPatch, Option<Vec<u8>>)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Api {
                req:
                    ApiRequest::WriteUserSettings {
                        seq,
                        patch,
                        prefs_base,
                    },
                ..
            } => Some((
                *seq,
                (**patch).clone(),
                prefs_base.as_ref().map(|base| base.0.clone()),
            )),
            _ => None,
        })
        .collect()
}

/// A refused `sanitize_urls` write shows the account's value again (#1212): the queue's
/// rollback, as the chat settings' own was.
#[test]
fn a_refused_sanitize_urls_write_goes_back() {
    let mut app = app_loaded(local_settings());
    app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        settings_update(),
    )));
    let before = display(&app).sanitize_urls;
    let effects = set(&mut app, ChatSettingChange::SanitizeUrls(!before));
    assert_eq!(display(&app).sanitize_urls, !before, "shown at once");
    let id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Api {
                id,
                req: ApiRequest::WriteUserSettings { .. },
            } => Some(*id),
            _ => None,
        })
        .expect("a queue write");
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Http {
            status: 400,
            code: Some("INVALID_FORM_BODY".to_owned()),
            message: "Invalid form body".to_owned(),
        },
    });
    assert_eq!(
        display(&app).sanitize_urls,
        before,
        "the account's value again"
    );
}

fn saved_settings(effects: &[Effect]) -> Vec<MachineSettings> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Persist(PersistOp::SaveMachineSettings(settings)) => {
                Some(settings.as_ref().clone())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn synced_display_settings_read_and_patch() {
    let mut app = app_loaded(local_settings());
    // `READY`'s settings say nothing about them: the original's defaults.
    assert_eq!(display(&app), DisplaySettings::default());
    assert_eq!(
        DisplaySettings::default(),
        DisplaySettings {
            render_embeds: true,
            inline_attachment_media: true,
            inline_embed_media: true,
            render_reactions: true,
            render_spoilers: RenderSpoilers::OnClick,
            sanitize_urls: false,
            default_hide_muted_channels: false,
        }
    );

    // Another client changed them.
    let mut remote = settings_update();
    remote.apply(&UserSettingsPatch {
        render_embeds: Some(false),
        render_spoilers: Some(RenderSpoilers::Always),
        ..UserSettingsPatch::default()
    });
    app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(
        remote.clone(),
    )));
    let shown = display(&app);
    assert!(!shown.render_embeds);
    assert_eq!(shown.render_spoilers, RenderSpoilers::Always);
    assert_eq!(
        shown.sanitize_urls,
        remote.synced_prefs().expect("prefs").sanitize_urls
    );

    // A change shows at once and sends only that field; nothing local is saved.
    let effects = set(&mut app, ChatSettingChange::RenderEmbeds(true));
    let sent = patches(&effects);
    assert_eq!(
        sent.iter().map(|(_, patch)| patch).collect::<Vec<_>>(),
        vec![&UserSettingsPatch {
            render_embeds: Some(true),
            ..UserSettingsPatch::default()
        }]
    );
    assert!(saved_settings(&effects).is_empty());
    assert!(display(&app).render_embeds);

    let cases = [
        (
            ChatSettingChange::InlineAttachmentMedia(false),
            UserSettingsPatch {
                inline_attachment_media: Some(false),
                ..UserSettingsPatch::default()
            },
        ),
        (
            ChatSettingChange::InlineEmbedMedia(false),
            UserSettingsPatch {
                inline_embed_media: Some(false),
                ..UserSettingsPatch::default()
            },
        ),
        (
            ChatSettingChange::RenderReactions(false),
            UserSettingsPatch {
                render_reactions: Some(false),
                ..UserSettingsPatch::default()
            },
        ),
        (
            ChatSettingChange::RenderSpoilers(RenderSpoilers::IfModerator),
            UserSettingsPatch {
                render_spoilers: Some(RenderSpoilers::IfModerator),
                ..UserSettingsPatch::default()
            },
        ),
    ];
    for (change, expected) in cases {
        let effects = set(&mut app, change.clone());
        let sent = patches(&effects);
        assert_eq!(sent.len(), 1, "{change:?}");
        assert_eq!(sent[0].1, expected, "{change:?}");
    }
    let shown = display(&app);
    assert!(!shown.inline_attachment_media);
    assert!(!shown.inline_embed_media);
    assert!(!shown.render_reactions);
    assert_eq!(shown.render_spoilers, RenderSpoilers::IfModerator);

    // A failed write goes back to what the account has.
    let effects = set(&mut app, ChatSettingChange::RenderEmbeds(false));
    let (id, _) = patches(&effects)[0].clone();
    assert!(!display(&app).render_embeds);
    app.apply(CoreEvent::EffectFailed {
        id,
        error: CoreError::Network("offline".to_owned()),
    });
    assert!(display(&app).render_embeds);

    // The answer to a write is the account's settings: they become what is shown, and
    // the changes still on their way are dropped (their own answers carry them).
    let mut answer = remote.clone();
    answer.apply(&UserSettingsPatch {
        render_reactions: Some(true),
        inline_embed_media: Some(true),
        inline_attachment_media: Some(true),
        render_spoilers: Some(RenderSpoilers::OnClick),
        render_embeds: Some(true),
        ..UserSettingsPatch::default()
    });
    app.apply(CoreEvent::Api(ApiResult::UserSettingsPatched {
        id: flaxative_core::EffectId(0),
        settings: Box::new(answer),
    }));
    let shown = display(&app);
    assert!(shown.render_reactions);
    assert_eq!(shown.render_spoilers, RenderSpoilers::OnClick);

    // "Strip tracking parameters" lives in the synced preferences: the settings queue writes
    // it (#1212), the snapshot rebuilt on the account's with only that field changed and
    // the base it was built on; no `PatchUserSettings` carries it.
    let before = remote.synced_prefs().expect("prefs");
    let effects = set(
        &mut app,
        ChatSettingChange::SanitizeUrls(!before.sanitize_urls),
    );
    assert!(patches(&effects).is_empty(), "{effects:?}");
    let sent = queue_writes(&effects);
    assert_eq!(sent.len(), 1, "{effects:?}");
    let (seq, patch, base) = sent[0].clone();
    assert_eq!(
        UserSettingsPatch {
            synced_preferences: None,
            ..patch.clone()
        },
        UserSettingsPatch::default()
    );
    assert_eq!(
        base,
        Some(before.to_bytes()),
        "built on the account's snapshot"
    );
    let encoded = patch
        .synced_preferences
        .clone()
        .flatten()
        .expect("synced preferences sent");
    let after = SyncedPreferences::decode(&encoded).expect("decodes");
    assert_eq!(after.sanitize_urls, !before.sanitize_urls);
    assert_eq!(after.emoji_picker, before.emoji_picker);
    assert_eq!(after.favorite_gifs, before.favorite_gifs);
    assert_eq!(after.skin_tone, before.skin_tone);
    // Shown at once, and still while the answer of another write arrives.
    assert_eq!(display(&app).sanitize_urls, !before.sanitize_urls);
    app.apply(CoreEvent::Api(ApiResult::UserSettingsPatched {
        id: flaxative_core::EffectId(0),
        settings: Box::new(remote.clone()),
    }));
    assert_eq!(display(&app).sanitize_urls, !before.sanitize_urls);
    // Its own answer: the account has it.
    let mut written = remote.clone();
    written.apply(&patch);
    app.apply(CoreEvent::Api(ApiResult::UserSettingsWritten {
        seq,
        settings: Box::new(written),
    }));
    assert_eq!(display(&app).sanitize_urls, !before.sanitize_urls);
    // Setting it to what is shown sends nothing.
    let effects = set(
        &mut app,
        ChatSettingChange::SanitizeUrls(!before.sanitize_urls),
    );
    assert!(queue_writes(&effects).is_empty(), "{effects:?}");

    // A snapshot that does not decode is never written over.
    let mut broken = remote;
    broken.apply(&UserSettingsPatch {
        synced_preferences: Some(Some("%%% not base64 %%%".to_owned())),
        ..UserSettingsPatch::default()
    });
    app.apply(CoreEvent::Gateway(GatewayEvent::UserSettingsUpdate(broken)));
    let effects = set(&mut app, ChatSettingChange::SanitizeUrls(true));
    assert!(patches(&effects).is_empty(), "{effects:?}");
    assert!(queue_writes(&effects).is_empty(), "{effects:?}");

    // Setting a value to what it already is sends nothing (the account has embeds off).
    assert!(!display(&app).render_embeds);
    let effects = set(&mut app, ChatSettingChange::RenderEmbeds(false));
    assert!(patches(&effects).is_empty(), "{effects:?}");
}

#[test]
fn local_chat_settings_defaults_and_persist() {
    // The original's defaults (`Accessibility.ts`, `ChatInputSettings.ts`,
    // `AdvancedSettings.ts`, `FavoriteGif.ts`, `Inbox.ts`).
    let defaults = ChatSettings::default();
    assert!(!defaults.convert_emoticons);
    assert!(defaults.scroll_to_bottom_on_send);
    assert!(defaults.auto_send_gifs);
    assert!(!defaults.save_gif_favorites_as_saved_media);
    assert!(!defaults.keep_attachments_on_empty_edit);
    assert!(!defaults.message_double_click_actions);
    assert!(defaults.show_message_action_bar);
    assert!(!defaults.show_message_action_bar_only_more);
    assert!(!defaults.show_send_button);
    assert!(!defaults.skip_mark_all_read_confirmation);
    // "Hide muted channels by default" is the account's since Daily use 22c
    // (`tests/trusted_domains.rs`).
    // `PrivacyPreferences.preuploadMessageAttachments`: unset, so it follows the account's age.
    assert_eq!(defaults.upload_attachments_before_sending, None);

    let mut app = app_loaded(local_settings());
    assert_eq!(app.chat.settings, defaults);

    // Every local change is kept and saved with the settings file, and nothing is sent.
    let changes = [
        ChatSettingChange::ConvertEmoticons(true),
        ChatSettingChange::ScrollToBottomOnSend(false),
        ChatSettingChange::AutoSendGifs(false),
        ChatSettingChange::SaveGifFavoritesAsSavedMedia(true),
        ChatSettingChange::KeepAttachmentsOnEmptyEdit(true),
        ChatSettingChange::MessageDoubleClickActions(true),
        ChatSettingChange::ShowMessageActionBar(false),
        ChatSettingChange::ShowMessageActionBarOnlyMore(true),
        ChatSettingChange::ShowMessageActionBarQuickReactions(false),
        ChatSettingChange::ShowMessageActionBarShiftExpand(false),
        ChatSettingChange::ShowGifButton(false),
        ChatSettingChange::ShowMemesButton(false),
        ChatSettingChange::ShowStickersButton(false),
        ChatSettingChange::ShowEmojiButton(false),
        ChatSettingChange::ShowSendButton(true),
        ChatSettingChange::ShowGifIndicator(false),
        ChatSettingChange::ShowAttachmentExpiryIndicator(false),
        ChatSettingChange::ShowMediaDeleteButton(false),
        ChatSettingChange::ShowMediaDownloadButton(false),
        ChatSettingChange::ShowMediaFavoriteButton(false),
        ChatSettingChange::ShowSuppressEmbedsButton(false),
        ChatSettingChange::AutocompleteDefaultEmojis(false),
        ChatSettingChange::AutocompleteCustomEmojis(false),
        ChatSettingChange::AutocompleteStickers(false),
        ChatSettingChange::AutocompleteMemes(false),
        ChatSettingChange::SkipMarkAllReadConfirmation(true),
        ChatSettingChange::UploadAttachmentsBeforeSending(true),
    ];
    let mut last_saved = None;
    for change in changes {
        let effects = set(&mut app, change.clone());
        assert!(patches(&effects).is_empty(), "{change:?}");
        let saved = saved_settings(&effects);
        assert_eq!(saved.len(), 1, "{change:?}: {effects:?}");
        assert_eq!(saved[0].chat.settings, app.chat.settings, "{change:?}");
        last_saved = saved.into_iter().next();
    }
    let flipped = ChatSettings {
        convert_emoticons: true,
        scroll_to_bottom_on_send: false,
        auto_send_gifs: false,
        save_gif_favorites_as_saved_media: true,
        keep_attachments_on_empty_edit: true,
        message_double_click_actions: true,
        show_message_action_bar: false,
        show_message_action_bar_only_more: true,
        show_message_action_bar_quick_reactions: false,
        show_message_action_bar_shift_expand: false,
        show_gif_button: false,
        show_memes_button: false,
        show_stickers_button: false,
        show_emoji_button: false,
        show_send_button: true,
        show_gif_indicator: false,
        show_attachment_expiry_indicator: false,
        show_media_delete_button: false,
        show_media_download_button: false,
        show_media_favorite_button: false,
        show_suppress_embeds_button: false,
        autocomplete_default_emojis: false,
        autocomplete_custom_emojis: false,
        autocomplete_stickers: false,
        autocomplete_memes: false,
        skip_mark_all_read_confirmation: true,
        upload_attachments_before_sending: Some(true),
    };
    assert_eq!(app.chat.settings, flipped);

    // The same value again writes nothing.
    let effects = set(&mut app, ChatSettingChange::ConvertEmoticons(true));
    assert!(saved_settings(&effects).is_empty(), "{effects:?}");

    // The next run starts with them, and logging out keeps them (they are the machine's).
    let saved = last_saved.expect("saved");
    let mut app = app_loaded(LocalSettings::join(
        saved,
        app.local.clone().expect("loaded"),
    ));
    assert_eq!(app.chat.settings, flipped);
    app.apply(CoreEvent::User(UserAction::Logout));
    assert_eq!(app.chat.settings, flipped);
}

#[test]
fn upload_before_sending_defaults_by_account_age() {
    // `PrivacyPreferences.ts`: unset, uploads start when added only for accounts created at or
    // after 2026-06-04T16:10:00Z; an explicit choice wins either way.
    let id_at = |unix_ms: u64| Snowflake((unix_ms - fluxer_proto::snowflake::FLUXER_EPOCH) << 22);
    let cutoff = 1_780_589_400_000; // 2026-06-04T16:10:00.000Z
    let mut settings = ChatSettings::default();
    assert!(!settings.uploads_before_sending(None));
    assert!(!settings.uploads_before_sending(Some(id_at(cutoff - 1))));
    assert!(settings.uploads_before_sending(Some(id_at(cutoff))));
    settings.upload_attachments_before_sending = Some(false);
    assert!(!settings.uploads_before_sending(Some(id_at(cutoff))));
    settings.upload_attachments_before_sending = Some(true);
    assert!(settings.uploads_before_sending(Some(id_at(cutoff - 1))));
    assert!(settings.uploads_before_sending(None));
}

#[test]
fn old_settings_files_load() {
    // A file from before text chat: the platform fills the `chat` section with the
    // defaults, and the store starts with them.
    let settings = local_settings();
    assert_eq!(*settings.chat, LocalChatSettings::default());
    let app = app_loaded(settings);
    assert_eq!(app.chat.settings, ChatSettings::default());
    assert_eq!(
        app.machine
            .settings
            .as_ref()
            .map(|s| s.chat.settings.clone()),
        Some(ChatSettings::default())
    );

    // A file with chat settings and drafts: both are kept, and a change keeps the drafts.
    let mut saved = local_settings();
    saved.chat.settings.show_send_button = true;
    saved.chat.recent_searches.insert(
        RecentSearchScope::Channel(Snowflake(1)),
        vec![RecentSearch {
            query: "from:ada".to_owned(),
            ts: 1,
        }],
    );
    let mut app = app_loaded(saved);
    assert!(app.chat.settings.show_send_button);
    let effects = set(&mut app, ChatSettingChange::ShowGifButton(false));
    let written = saved_settings(&effects);
    assert_eq!(written.len(), 1);
    assert!(written[0].chat.settings.show_send_button);
    assert!(!written[0].chat.settings.show_gif_button);
    assert_eq!(
        app.local.as_ref().expect("loaded").recent_searches
            [&RecentSearchScope::Channel(Snowflake(1))][0]
            .query,
        "from:ada"
    );
}
