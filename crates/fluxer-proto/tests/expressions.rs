//! Guild emoji and stickers, GIFs, saved media ("memes") and the new chat dispatches against
//! the server-shaped fixtures of Text chat 3.

use std::path::PathBuf;

use fluxer_proto::gateway::{Envelope, GatewayEvent, GuildReadyData, ReadyPayload};
use fluxer_proto::models::{
    FavoriteMeme, Gif, GifFeatured, Guild, GuildEmoji, GuildSticker, UserSettings, WellKnown,
};
use fluxer_proto::prefs::SyncedPreferences;
use fluxer_proto::{ChannelType, Snowflake};
use serde_json::{Value, json};

fn read(dir: &str, name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(dir)
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn rest<T: serde::de::DeserializeOwned>(name: &str) -> T {
    serde_json::from_str(&read("rest", name)).unwrap_or_else(|e| panic!("parse {name}: {e}"))
}

fn envelope(name: &str) -> Envelope {
    serde_json::from_str(&read("gateway", &format!("{name}.json")))
        .unwrap_or_else(|e| panic!("parse {name}: {e}"))
}

fn dispatch(name: &str) -> GatewayEvent {
    let frame = envelope(name);
    let t = frame.t.expect("dispatch name");
    GatewayEvent::from_dispatch(&t, frame.d.expect("d")).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn sf(id: &str) -> Snowflake {
    id.parse().expect("snowflake")
}

#[test]
fn guild_emojis_typed_and_old_fixtures_parse() {
    // The REST guild (Foundation fixture) now has typed emojis.
    let guild: Guild = rest("guild.json");
    assert_eq!(
        guild.emojis,
        [GuildEmoji {
            id: sf("1539982384693272577"),
            name: "blobwave".to_owned(),
            animated: false,
        }]
    );
    assert!(guild.stickers.is_empty());

    // `GET /guilds/{id}/emojis` and `/stickers` answer with the uploader beside each entry.
    let emojis: Vec<GuildEmoji> = rest("guild_emojis.json");
    assert_eq!(emojis.len(), 2);
    assert_eq!(emojis[1].name, "partyparrot");
    assert!(emojis[1].animated);
    let stickers: Vec<GuildSticker> = rest("guild_stickers.json");
    assert_eq!(
        stickers[0],
        GuildSticker {
            id: sf("1540000000000000001"),
            name: "wave".to_owned(),
            description: "Says hi".to_owned(),
            tags: vec!["hello".to_owned(), "hi".to_owned()],
            animated: false,
        }
    );
    assert!(stickers[1].description.is_empty() && stickers[1].tags.is_empty());

    // Every READY / GUILD_CREATE fixture still parses; their lists are empty, but for the
    // custom emoji of the voice fixture's soundboard sound (Text chat 61).
    for name in ["ready", "voice_ready", "screenshare_ready"] {
        let frame = envelope(name);
        let ready: ReadyPayload = serde_json::from_value(frame.d.expect("d")).expect(name);
        let emojis: Vec<&str> = ready
            .guilds
            .iter()
            .flat_map(|g| g.emojis.iter().map(|emoji| emoji.name.as_str()))
            .collect();
        let expected: &[&str] = if name == "voice_ready" {
            &["trumpet"]
        } else {
            &[]
        };
        assert_eq!(emojis, expected, "{name}");
    }
    let GatewayEvent::GuildCreate(created) = dispatch("guild_create") else {
        panic!("GUILD_CREATE")
    };
    assert!(created.emojis.is_empty() && created.stickers.is_empty());

    // A malformed emoji costs that emoji, not the guild.
    let mut d = envelope("guild_create").d.expect("d");
    d["emojis"] = json!([
        {"id": "1", "name": "ok", "animated": true},
        {"id": "not a snowflake", "name": "bad"},
        {"name": "no id"}
    ]);
    d["stickers"] = json!([{"id": "2", "name": "s"}, 7]);
    let guild: GuildReadyData = serde_json::from_value(d).expect("guild still parses");
    assert_eq!(guild.emojis.len(), 1);
    assert!(guild.emojis[0].animated);
    assert_eq!(guild.stickers.len(), 1);
    assert_eq!(guild.stickers[0].name, "s");
}

#[test]
fn each_new_dispatch_fixture_parses() {
    let guild = sf("1533494601170563073");
    let thread = sf("1569900000000000006");
    let parent = sf("1533494601355112451");

    let GatewayEvent::GuildEmojisUpdate { guild_id, emojis } = dispatch("guild_emojis_update")
    else {
        panic!("GUILD_EMOJIS_UPDATE")
    };
    assert_eq!(guild_id, guild);
    assert_eq!(emojis.len(), 2);

    let GatewayEvent::GuildStickersUpdate { guild_id, stickers } =
        dispatch("guild_stickers_update")
    else {
        panic!("GUILD_STICKERS_UPDATE")
    };
    assert_eq!(guild_id, guild);
    assert_eq!(stickers[1].name, "dance");

    let GatewayEvent::ThreadCreate(created) = dispatch("thread_create") else {
        panic!("THREAD_CREATE")
    };
    assert_eq!(created.id, thread);
    assert_eq!(created.r#type, ChannelType::PublicThread);
    assert_eq!(created.parent_id, Some(parent));
    assert_eq!(created.message_count, Some(0));
    assert_eq!(created.member_count, Some(3));
    let meta = created.thread_metadata.as_ref().expect("thread_metadata");
    assert_eq!(meta.auto_archive_duration, 4320);
    assert!(!meta.archived);

    let GatewayEvent::ThreadUpdate(updated) = dispatch("thread_update") else {
        panic!("THREAD_UPDATE")
    };
    assert!(updated.thread_metadata.as_ref().expect("metadata").archived);
    assert_eq!(updated.name.as_deref(), Some("Text chat rollout (done)"));

    assert_eq!(
        dispatch("thread_delete"),
        GatewayEvent::ThreadDelete {
            id: thread,
            guild_id: guild,
            parent_id: Some(parent),
            r#type: ChannelType::PublicThread,
        }
    );

    let GatewayEvent::ThreadListSync(sync) = dispatch("thread_list_sync") else {
        panic!("THREAD_LIST_SYNC")
    };
    assert_eq!(sync.guild_id, guild);
    assert_eq!(sync.threads.len(), 1);
    assert_eq!(sync.members.len(), 1);
    assert_eq!(sync.members[0].id, Some(thread));
    assert!(sync.channel_ids.is_none());

    let GatewayEvent::ThreadMembersUpdate(members) = dispatch("thread_members_update") else {
        panic!("THREAD_MEMBERS_UPDATE")
    };
    assert_eq!((members.id, members.guild_id), (thread, guild));
    assert_eq!(members.member_count, 3);
    assert_eq!(
        members.added_members[0].user_id,
        Some(sf("1554240000000000002"))
    );
    assert_eq!(members.removed_member_ids, [sf("1554240000000000003")]);

    let GatewayEvent::ThreadMemberUpdate(member) = dispatch("thread_member_update") else {
        panic!("THREAD_MEMBER_UPDATE")
    };
    assert!(member.muted);
    assert_eq!(member.guild_id, Some(guild));
    let mute = member.mute_config.as_ref().expect("mute_config");
    assert_eq!(mute.selected_time_window, 86400);
    assert!(mute.end_time.is_some());

    let GatewayEvent::FavoriteMemeCreate(meme) = dispatch("favorite_meme_create") else {
        panic!("FAVORITE_MEME_CREATE")
    };
    assert_eq!(meme.name, "cat wave");
    // FAVORITE_MEME_UPDATE carries the same object (`FavoriteMemeService.ts:434-439`).
    let d = envelope("favorite_meme_create").d.expect("d");
    let GatewayEvent::FavoriteMemeUpdate(same) =
        GatewayEvent::from_dispatch("FAVORITE_MEME_UPDATE", d).expect("update")
    else {
        panic!("FAVORITE_MEME_UPDATE")
    };
    assert_eq!(same, meme);

    assert_eq!(
        dispatch("favorite_meme_delete"),
        GatewayEvent::FavoriteMemeDelete {
            meme_id: sf("1300000000000000002")
        }
    );

    // USER_SETTINGS_UPDATE carries the whole settings object, synced preferences included.
    let GatewayEvent::UserSettingsUpdate(settings) = dispatch("user_settings_update_prefs") else {
        panic!("USER_SETTINGS_UPDATE")
    };
    let prefs = settings.synced_prefs().expect("prefs decode");
    assert_eq!(prefs.skin_tone, "\u{1F3FD}");
    assert!(settings.sanitize_urls());
    let raw = read("prefs", "synced_preferences.b64");
    assert_eq!(
        prefs,
        SyncedPreferences::decode(raw.trim()).expect("fixture")
    );
}

#[test]
fn user_settings_without_or_with_bad_prefs_read_as_default() {
    let empty = UserSettings::from(json!({}));
    assert_eq!(
        empty.synced_prefs().expect("absent is default"),
        SyncedPreferences::default()
    );
    assert!(!empty.sanitize_urls());
    let null = UserSettings::from(json!({"synced_preferences": null}));
    assert_eq!(
        null.synced_prefs().expect("null is default"),
        SyncedPreferences::default()
    );
    let bad = UserSettings::from(json!({"synced_preferences": "%%%"}));
    assert!(bad.synced_prefs().is_err());
    assert!(!bad.sanitize_urls());
}

#[test]
fn gif_featured_and_search_parse() {
    let featured: GifFeatured = rest("gifs_featured.json");
    assert_eq!(featured.gifs.len(), 2);
    let cat = &featured.gifs[0];
    assert_eq!(cat.provider, "klipy");
    assert_eq!(cat.slug, "cat-wave");
    assert_eq!((cat.width, cat.height), (498, 280));
    assert_eq!(cat.media["tinywebp"].width, 220);
    assert!(cat.placeholder.is_some());
    assert!(featured.gifs[1].placeholder.is_none());
    assert_eq!(featured.categories.len(), 2);
    assert_eq!(featured.categories[0].name, "happy");
    assert_eq!(
        featured.categories[0].gif.as_ref().map(|g| g.slug.as_str()),
        Some("happy-dance")
    );
    assert!(featured.categories[1].gif.is_none());

    let results: Vec<Gif> = rest("gifs_search.json");
    assert_eq!(results.len(), 2);
    assert_eq!(results[1].title, "Cat Jump");

    // A GIF that does not parse costs that GIF, not the page.
    let page: GifFeatured = serde_json::from_value(json!({
        "gifs": [{"id": "1"}, results[0].clone()],
        "categories": [{"name": "x", "src": "s", "proxy_src": "p", "gif": null}, 3]
    }))
    .expect("lenient page");
    assert_eq!(page.gifs.len(), 1);
    assert_eq!(page.categories.len(), 1);
}

#[test]
fn well_known_gif_config() {
    let known: WellKnown = rest("well_known.json");
    let gif = known.gif.as_ref().expect("gif config");
    assert_eq!(gif.provider, "klipy");
    assert_eq!(gif.display_name, "Klipy");
    assert!(!gif.attribution_required);

    // An instance without it, or with something unreadable, still parses.
    let mut doc: Value = serde_json::from_str(&read("rest", "well_known.json")).expect("json");
    doc.as_object_mut().expect("object").remove("gif");
    let without: WellKnown = serde_json::from_value(doc.clone()).expect("no gif");
    assert!(without.gif.is_none());
    doc["gif"] = json!("klipy");
    let odd: WellKnown = serde_json::from_value(doc).expect("odd gif");
    assert!(odd.gif.is_none());
}

#[test]
fn meme_parses() {
    let memes: Vec<FavoriteMeme> = rest("memes.json");
    assert_eq!(memes.len(), 2);
    let gif = &memes[0];
    assert_eq!(gif.id, sf("1300000000000000002"));
    assert_eq!(gif.attachment_id, sf("1300000000000000010"));
    assert!(gif.is_gifv);
    assert_eq!(gif.gif_provider.as_deref(), Some("klipy"));
    assert_eq!(gif.duration, Some(3.2));
    assert_eq!(gif.tags, ["cat", "wave"]);
    let media = gif.media.as_ref().expect("media");
    assert_eq!(media["mp4"].height, 280);

    let image = &memes[1];
    assert_eq!(image.alt_text.as_deref(), Some("A screenshot"));
    assert!(!image.is_gifv);
    assert!(image.media.is_none() && image.gif_slug.is_none() && image.placeholder.is_none());
    assert_eq!(image.size, 20480);
}
