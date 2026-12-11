//! The screenshot suite itself (Voice plan, Task 24; Screen share plan, Task 29; Text chat plan,
//! Task 34; Daily use plan, Task 40; Server administration plan, Task 34): every golden image
//! has its test, every test has its golden, the voice and screen-share screens of their plans'
//! Phase 4, the text-chat screens (its Phases 0, 3 and 5), the daily-use screens (its Tasks 8,
//! 10 and 29 to 39) and the server-administration screens (its Tasks 6 to 8 and 23 to 33) are
//! all in the one suite of `tests/screenshots.rs`, `docs/screenshots/` documents each of them,
//! and the screen-share, text-chat, daily-use, server-administration and desktop-shell parity
//! tables name each of their screens; the desktop-shell screens are those of its Tasks 36 to 40,
//! the camera screens those of the Camera plan's Tasks 13 to 16 (`docs/parity/camera.md`),
//! the overlay screens those of the Overlay plan's Tasks 6 and 11 (`docs/parity/overlay.md`):
//! the settings section in this suite, and the overlay's own content, drawn by the software
//! renderer into `fixtures/golden/overlay/` by `tests/overlay_content.rs`, the profile screens
//! those of the Profile plan's Tasks 7, 9 and 10 (`docs/parity/profile.md`), the game
//! activity screens those of the Game activity plan's Tasks 12, 13 and 16
//! (`docs/parity/activity.md`).
//!
//! These tests only read files: no GPU, no renderer.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// The screens of the Voice plan's Phase 4 (Tasks 16 to 22), by golden name.
const VOICE_SCREENS: [&str; 9] = [
    "sidebar_voice",
    "voice_panel_connected",
    "voice_panel_failed",
    "call_view_4",
    "call_view_compact",
    "soundboard_popout",
    "participant_menu",
    "settings_voice",
    "incoming_call",
];

/// The screens of the Screen share plan's Phase 4 (Tasks 22 to 28) and of the Capture card
/// plan's Task 6, by golden name.
const SCREENSHARE_SCREENS: [&str; 22] = [
    "sidebar_live",
    "stream_hover_card",
    "stream_tile_not_watching",
    "stream_tile_watching",
    "stream_tile_ended",
    "stream_focus",
    "stream_pip",
    "control_bar_sharing",
    "stream_settings_menu",
    "picker_windows",
    "picker_wayland",
    "stream_menu",
    "settings_screenshare",
    "settings_advanced_media",
    // Capture card 6: the Devices tab, the Wayland row's picker, the "Audio device" submenu
    // and the own stream tile without a picture.
    "picker_devices",
    "picker_devices_selected",
    "picker_devices_empty",
    "picker_devices_in_use_as_camera",
    "picker_devices_no_picture",
    "picker_devices_only_modal",
    "stream_menu_audio_device",
    "stream_tile_no_picture",
];

/// The screens of the Text chat plan's Phase 3 (Tasks 22 to 33) and the two of its Phase 0 UI
/// spikes (Tasks 8 and 9), by golden name.
const TEXTCHAT_SCREENS: [&str; 51] = [
    // Text chat 8, 9: inline emoji and code highlighting.
    "rich_text_emoji",
    "rich_text_jumbo",
    "code_block_highlighted",
    // 22: attachments and the lightbox.
    "attachments_mosaic_4",
    "attachments_mosaic_7",
    "attachment_file_card",
    "attachment_spoiler",
    "media_viewer",
    // 23: embeds.
    "embed_rich_fields",
    "embed_article",
    "embed_youtube",
    "embed_gifv",
    // 24: the message row.
    "message_forwarded",
    "message_reply",
    "message_system_pin",
    "message_reactions",
    "reactors_modal",
    // 25: the composer.
    "composer_reply",
    "composer_autocomplete_mentions",
    "composer_autocomplete_emoji",
    "composer_edit_inline",
    "composer_counter",
    // 26: uploads.
    "upload_tray",
    "upload_drop_overlay",
    "attachment_edit_modal",
    "upload_progress",
    // 27, 28: the expression picker.
    "emoji_picker",
    "emoji_picker_search",
    "sticker_picker",
    "gif_picker_categories",
    "gif_picker_results",
    // 29: message actions.
    "message_hover_bar",
    "message_context_menu",
    // Read aloud 14: the menu while speech plays.
    "message_menu_stop_speaking",
    "delete_confirm",
    "forward_modal",
    // 30: search, pins, inbox.
    "search_results",
    "search_indexing",
    "pins_popout",
    "inbox_bookmarks",
    // 31: threads.
    "thread_chip",
    "thread_panel",
    // 32: DMs.
    "dm_list",
    "dm_list_typing",
    "friend_picker",
    "group_dm_welcome",
    "group_settings",
    // 33: the message list and the chat settings.
    "message_list_new_divider",
    "jump_to_present",
    "settings_chat",
    "settings_advanced_chat",
];

/// The screens of the Text chat plan's Phase 5, channel types (Tasks 43 to 48), by golden name
/// ("Changes to Tasks 34 and 35").
const CHANNEL_TYPE_SCREENS: [&str; 22] = [
    "sidebar_channel_types",
    "external_link_warning",
    "personal_notes_welcome",
    "thread_full_view",
    "thread_starter_message",
    "thread_browser",
    "thread_settings",
    "thread_locked_notice",
    "forum_list",
    "forum_gallery",
    "forum_sort_popout",
    "forum_empty",
    "forum_post_panel",
    "forum_composer",
    "forum_composer_tags",
    "media_composer",
    "media_channel",
    "media_post_no_downloads",
    "announcement_publish",
    "announcement_nudge",
    "follow_modal",
    "crosspost_copy",
];

/// The screens of the Daily use plan: its two UI spikes of Phase 0 (Tasks 8 and 10) and its
/// Phase 3 (Tasks 29 to 39), by golden name. `stream_menu` (redrawn by Task 8) and
/// `settings_advanced_chat` (redrawn by Task 37c) are also in the lists above.
const DAILYUSE_SCREENS: [&str; 60] = [
    // 8: the context menu widget.
    "context_menu_long_labels",
    "context_menu_hint_row",
    "stream_menu",
    // 10: the ten languages.
    "code_block_typescript",
    // 29: channel, category and guild menus.
    "channel_menu",
    "channel_menu_mute_submenu",
    "category_menu",
    "guild_menu",
    // 30: notification settings and the muted look.
    "notification_settings_modal",
    "sidebar_muted_channels",
    // 31: user, member and DM menus.
    "member_menu",
    "member_menu_moderator",
    "dm_menu",
    "group_dm_menu",
    "block_confirm",
    // 32: status and custom status.
    "status_popout",
    "custom_status_modal",
    "member_list_custom_status",
    // 33: friends, blocked users, the leave confirm.
    "friends_online",
    "friends_pending",
    "friends_add",
    "friends_empty",
    "blocked_users",
    "leave_group_confirm",
    // 34a: invite cards and the accept modal.
    "invite_card_guild",
    "invite_card_unknown",
    "invite_accept_modal",
    // 34b: adding a community and the invite modal.
    "add_guild_landing",
    "add_guild_create",
    // #1533: importing a Discord template.
    "add_guild_template_link",
    "add_guild_template_paste",
    "add_guild_template_preview",
    "add_guild_template_roles",
    "add_guild_template_left_out",
    "add_guild_template_partial",
    "add_guild_template_powers",
    "invite_modal",
    "invite_settings",
    // 35: the quick switcher.
    "quick_switcher_default",
    "quick_switcher_query",
    "quick_switcher_empty",
    // 36: voice limit, refusal, single tile.
    "voice_user_limit_badge",
    "voice_channel_full",
    "call_view_single",
    // 37a: attachment actions and the audio player.
    "media_viewer_toolbar",
    "attachment_hover_toolbar",
    "audio_player_playing",
    // 37b: composer barriers and blocked-message groups.
    "composer_blocked_barrier",
    "composer_no_permission",
    "message_list_blocked_group",
    // 37c: "Trust all external links".
    "settings_advanced_chat",
    // 38: the full profile and the popout.
    "profile_modal_overview",
    "profile_modal_mutuals",
    "profile_popout_full",
    // 39: the report modal.
    "report_root",
    "report_checklist",
    "report_review",
    "report_done",
    // #663: creating channels and categories.
    "channel_create",
    "category_create",
];

/// The screens of the Server administration plan: its UI primitives (Tasks 6 to 8) and its
/// Phase 3 (Tasks 23 to 33), by golden name.
const SERVERADMIN_SCREENS: [&str; 65] = [
    // 6: the reorder widget.
    "reorder_dragging_gap",
    "reorder_dragging_onto",
    // 7: the settings shell and the unsaved-changes bar.
    "entity_settings_shell",
    "entity_settings_bar",
    "entity_settings_bar_error",
    // 8: form widgets.
    "color_field",
    "tri_state_buttons",
    "stop_slider",
    "form_rows",
    // 23: community settings and the Overview tab.
    "guild_settings_overview",
    "guild_settings_overview_dirty",
    "guild_settings_overview_moderator",
    // 24: the Moderation, Invites and Bans tabs.
    "guild_settings_moderation",
    "guild_settings_invites",
    "guild_settings_invites_paused",
    "guild_settings_bans",
    "ban_details_modal",
    // 25: the Roles tab.
    "roles_tab",
    "roles_tab_everyone",
    "roles_tab_moderator_locked",
    "roles_tab_dragging",
    "role_context_menu",
    // 26: the role permission list.
    "role_permissions",
    "role_permissions_search",
    "role_permissions_moderator_disabled",
    // 27: administration menus and the moderation modals.
    "member_menu_moderation",
    "member_menu_roles_checkboxes",
    "guild_menu_settings_submenu",
    "channel_menu_admin",
    "category_menu_admin",
    "nickname_modal",
    "timeout_modal",
    "ban_modal",
    "kick_confirm",
    "delete_channel_confirm",
    "delete_category_confirm",
    // 28: the members page.
    "members_page",
    "members_page_filtered",
    "members_page_indexing",
    "members_page_empty",
    "members_date_range_modal",
    // 29: channel and category settings.
    "channel_settings_overview_text",
    "channel_settings_overview_category",
    "channel_settings_overview_link",
    "channel_settings_overview_forum",
    "channel_settings_overview_media",
    "channel_settings_tag_editor",
    "duplicate_channel_modal",
    "announcement_off_confirm",
    // 30: voice channel Overview and the channel Invites tab.
    "channel_settings_overview_voice",
    "channel_settings_voice_region_only",
    "channel_settings_invites",
    // 31: the channel Permissions tab.
    "channel_permissions",
    "channel_permissions_add_override",
    "channel_permissions_synced",
    "channel_permissions_not_synced",
    "channel_permissions_moderator_disabled",
    "channel_permissions_voice",
    // 32: drag to reorder in the sidebar.
    "sidebar_dragging_channel",
    "sidebar_dragging_category",
    // 33: identity check, delete community, transfer ownership.
    "sudo_modal_password",
    "sudo_modal_totp",
    "sudo_modal_error",
    "delete_community_modal",
    "transfer_ownership_modal",
];

/// The screens of the Desktop shell plan's Phase 3 (Tasks 36 to 40), by golden name.
const SHELL_SCREENS: [&str; 16] = [
    // 36: Settings → Keybinds.
    "settings_keybinds",
    "settings_keybinds_recording",
    "settings_keybinds_conflict",
    // 37: "System-wide shortcuts" and the push-to-talk notice.
    "system_shortcuts_not_set_up",
    "system_shortcuts_bound_kde",
    "system_shortcuts_hyprland",
    "system_shortcuts_direct_input",
    "system_shortcuts_unsupported",
    "voice_ptt_notice",
    // 38: Settings → Desktop.
    "settings_desktop",
    "settings_desktop_no_tray",
    "settings_desktop_windows",
    // 39: Settings → Notifications.
    "settings_notifications",
    "settings_notifications_sounds_disabled",
    // 40: Companion apps.
    "settings_companion_control",
    "settings_companion_port_in_use",
];

/// The screens of the Camera plan's Phase 3 (Tasks 13 to 16), by golden name. Every picture
/// in them is the camera test pattern, never a camera.
const CAMERA_SCREENS: [&str; 24] = [
    // 13: mirrored video and camera tiles.
    "camera_tile_video",
    "camera_tile_own_mirrored",
    "camera_tile_loading",
    "camera_tile_hidden",
    "camera_tile_disabled_locally",
    "call_grid_cameras",
    // 14: camera buttons, camera menu, "Camera preview".
    "control_bar_camera_off",
    "control_bar_camera_on",
    "control_bar_camera_disabled",
    "camera_menu",
    "camera_preview",
    "camera_preview_initializing",
    "camera_preview_error",
    "voice_panel_camera_on",
    "camera_permission_modal",
    // 15: Settings → Voice & video, the camera group.
    "settings_video_camera",
    "settings_video_no_camera",
    "settings_camera_test",
    // 16: layout with cameras, More options, participant menu.
    "call_focus_camera",
    "call_focus_camera_fullscreen",
    "call_grid_video_only",
    "more_options_camera",
    "hide_own_camera_modal",
    "participant_menu_camera",
];

/// The screens of the Overlay plan's Task 11 (Settings → Voice & video → Overlay), by golden
/// name. (Overlay 3 redrew the `system_shortcuts_*` goldens of [`SHELL_SCREENS`] with the new
/// "Toggle voice overlay" row; they stay listed there.)
const OVERLAY_SCREENS: [&str; 4] = [
    "settings_overlay_off",
    "settings_overlay_on",
    "settings_overlay_unavailable",
    "settings_overlay_experimental",
];

/// The overlay's content of the Overlay plan's Task 6, by golden name under
/// `fixtures/golden/overlay/` (`tests/overlay_content.rs`; premultiplied RGBA, outside this
/// suite's directory). The users are made up.
const OVERLAY_CONTENT_SCREENS: [&str; 21] = [
    "one_row",
    "speaking",
    "mark_muted",
    "mark_server_muted",
    "mark_deafened",
    "mark_server_deafened",
    "mark_live",
    "mark_camera",
    "long_name_ellipsis",
    "rtl_name",
    "ten_rows_plus_three",
    "notes",
    "banner",
    "size_small",
    "size_medium",
    "size_large",
    "opacity_30",
    "opacity_100",
    "opaque",
    "scale_two",
    "corner_right",
];

/// The screens of the Profile plan (Tasks 7, 9 and 10), by golden name. Every picture in
/// them is a generated pattern.
const PROFILE_SCREENS: [&str; 14] = [
    // 7: the user settings screen's unsaved-changes bar.
    "settings_unsaved_bar",
    "settings_unsaved_flash",
    "settings_unsaved_error",
    // 9: Settings → Profile, the page and the preview.
    "settings_profile",
    "settings_profile_dirty",
    "settings_profile_narrow",
    "settings_profile_no_banner",
    "settings_profile_image_refused",
    "settings_profile_flash",
    "profile_avatar_crop",
    "profile_banner_crop",
    "profile_avatar_source",
    // 10: the username modal.
    "username_modal",
    "username_modal_error",
];

/// The screens of the Game activity plan (Tasks 12, 13 and 16), by golden name. The games in
/// them are made up ("Example Quest"). (Game activity 5 redrew the `system_shortcuts_*`
/// goldens of [`SHELL_SCREENS`] with the new "Stream the game I'm playing" row; they stay
/// listed there.)
const ACTIVITY_SCREENS: [&str; 27] = [
    // 12: the activity lines and cards.
    "activity_member_row",
    "activity_member_row_with_status",
    "activity_dm_row",
    "activity_friends_row",
    "activity_profile_card",
    "activity_profile_card_with_status",
    "activity_voice_rows",
    "activity_call_tile",
    "activity_own_line",
    "activity_own_line_not_shown",
    "activity_own_line_unsupported",
    // 13: Settings → Privacy & safety → Game activity, "Add a game", the notice.
    "settings_game_activity_off",
    "settings_game_activity_on",
    "settings_game_activity_unavailable",
    "settings_game_activity_server_unsupported",
    "add_game_dialog",
    "game_activity_notice",
    // 16: the stream button.
    "voice_panel_stream_game",
    "call_share_menu_stream_game",
    // #1257: the member list's time played.
    "activity_member_list_play_time",
    "light_activity_member_list_play_time",
    // #1413: the member list's game block (the game's name, the running clock).
    "activity_member_block_under_hour",
    "activity_member_block_over_hour",
    "light_activity_member_block_over_hour",
    "activity_member_block_no_start",
    "activity_member_block_with_status",
    "activity_member_block_long_names",
];

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    let path = workspace().join(path);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The names of `fixtures/golden/*.png`, without the extension.
fn goldens() -> BTreeSet<String> {
    let dir = workspace().join("fixtures/golden");
    fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .filter_map(|entry| {
            let name = entry.expect("a directory entry").file_name();
            name.to_str()?.strip_suffix(".png").map(str::to_owned)
        })
        .collect()
}

/// Every word that follows `marker` in `text`, up to the first character that cannot be in
/// an identifier or a golden name.
fn after(text: &str, marker: &str) -> Vec<String> {
    text.match_indices(marker)
        .map(|(at, _)| {
            text[at + marker.len()..]
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
                .collect::<String>()
        })
        .filter(|word| !word.is_empty())
        .collect()
}

/// `(test function, golden name)` of each screenshot test, in file order. Each test compares
/// exactly one frame.
fn screenshot_tests() -> Vec<(String, String)> {
    let source = read("crates/flaxative-ui/tests/screenshots.rs");
    let tests: Vec<String> = after(&source, "\nfn ")
        .into_iter()
        .filter(|name| name.ends_with("_matches_golden"))
        .collect();
    // rustfmt puts a long golden name on the line after the call's parenthesis.
    let source = source
        .split("assert_matches_golden(")
        .enumerate()
        .map(|(index, part)| if index == 0 { part } else { part.trim_start() })
        .collect::<Vec<_>>()
        .join("assert_matches_golden(");
    let goldens = after(&source, "assert_matches_golden(\"");
    assert_eq!(
        tests.len(),
        goldens.len(),
        "each `*_matches_golden` test compares one golden: {tests:?} / {goldens:?}"
    );
    tests.into_iter().zip(goldens).collect()
}

#[test]
fn every_golden_has_a_test() {
    let used: BTreeSet<String> = screenshot_tests().into_iter().map(|(_, g)| g).collect();
    let unused: Vec<String> = goldens().difference(&used).cloned().collect();
    assert!(unused.is_empty(), "goldens no test compares: {unused:?}");
}

#[test]
fn every_screenshot_test_has_a_golden() {
    let goldens = goldens();
    let missing: Vec<String> = screenshot_tests()
        .into_iter()
        .filter(|(_, golden)| !goldens.contains(golden))
        .map(|(test, golden)| format!("{test} -> {golden}.png"))
        .collect();
    assert!(missing.is_empty(), "tests without a golden: {missing:?}");
}

/// The screens of `screens` that no test of the suite compares.
fn not_in_suite(screens: &[&'static str]) -> Vec<&'static str> {
    let compared: BTreeSet<String> = screenshot_tests().into_iter().map(|(_, g)| g).collect();
    screens
        .iter()
        .copied()
        .filter(|screen| !compared.contains(*screen))
        .collect()
}

/// The reference images `docs/screenshots/<screen>.png` (underscores as dashes) of `screens`
/// that are missing.
fn missing_references(screens: &[&str]) -> Vec<String> {
    screens
        .iter()
        .map(|screen| format!("docs/screenshots/{}.png", screen.replace('_', "-")))
        .filter(|path| !workspace().join(path).is_file())
        .collect()
}

#[test]
fn voice_screens_are_in_the_suite() {
    let missing = not_in_suite(&VOICE_SCREENS);
    assert!(
        missing.is_empty(),
        "voice screens with no screenshot test: {missing:?}"
    );
}

#[test]
fn screenshare_screens_are_in_the_suite() {
    let missing = not_in_suite(&SCREENSHARE_SCREENS);
    assert!(
        missing.is_empty(),
        "screen-share screens with no screenshot test: {missing:?}"
    );
}

#[test]
fn readme_table_lists_every_screenshot_test() {
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<String> = screenshot_tests()
        .into_iter()
        .filter(|(test, golden)| !readme.contains(&format!("| `{test}` | `{golden}.png` |")))
        .map(|(test, _)| test)
        .collect();
    assert!(
        missing.is_empty(),
        "docs/screenshots/README.md has no table row for: {missing:?}"
    );
}

#[test]
fn voice_screens_have_a_reference_in_docs() {
    let missing = missing_references(&VOICE_SCREENS);
    assert!(missing.is_empty(), "missing references: {missing:?}");
}

#[test]
fn screenshare_screens_have_a_reference_in_docs() {
    let missing = missing_references(&SCREENSHARE_SCREENS);
    assert!(missing.is_empty(), "missing references: {missing:?}");
}

/// Each screen-share screen is named (as "screenshot `<name>`") by a row of the parity
/// table, so the table says which screenshot shows each item.
#[test]
fn screenshare_parity_table_names_every_screen() {
    let table = read("docs/parity/screenshare.md");
    let missing: Vec<&str> = SCREENSHARE_SCREENS
        .into_iter()
        .filter(|screen| !table.contains(&format!("`{screen}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/parity/screenshare.md names no row for: {missing:?}"
    );
}

#[test]
fn textchat_screens_are_in_the_suite() {
    let mut missing = not_in_suite(&TEXTCHAT_SCREENS);
    missing.extend(not_in_suite(&CHANNEL_TYPE_SCREENS));
    assert!(
        missing.is_empty(),
        "text-chat screens with no screenshot test: {missing:?}"
    );
}

#[test]
fn textchat_screens_have_a_reference_in_docs() {
    let mut missing = missing_references(&TEXTCHAT_SCREENS);
    missing.extend(missing_references(&CHANNEL_TYPE_SCREENS));
    assert!(missing.is_empty(), "missing references: {missing:?}");
}

/// Each text-chat screen is named (as `` `<name>` ``) by a row of the text-chat parity table,
/// so the table says which screenshot shows each item.
#[test]
fn textchat_parity_table_names_every_screen() {
    let table = read("docs/parity/textchat.md");
    let missing: Vec<&str> = TEXTCHAT_SCREENS
        .into_iter()
        .chain(CHANNEL_TYPE_SCREENS)
        .filter(|screen| !table.contains(&format!("`{screen}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/parity/textchat.md names no row for: {missing:?}"
    );
}

#[test]
fn dailyuse_screens_are_in_the_suite() {
    let missing = not_in_suite(&DAILYUSE_SCREENS);
    assert!(
        missing.is_empty(),
        "daily-use screens with no screenshot test: {missing:?}"
    );
}

#[test]
fn dailyuse_screens_have_a_reference_in_docs() {
    let missing = missing_references(&DAILYUSE_SCREENS);
    assert!(missing.is_empty(), "missing references: {missing:?}");
}

/// Each daily-use screen is named (as `` `<name>` ``) by a row of the daily-use parity table,
/// so the table says which screenshot shows each item.
#[test]
fn dailyuse_parity_table_names_every_screen() {
    let table = read("docs/parity/dailyuse.md");
    let missing: Vec<&str> = DAILYUSE_SCREENS
        .into_iter()
        .filter(|screen| !table.contains(&format!("`{screen}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/parity/dailyuse.md names no row for: {missing:?}"
    );
}

#[test]
fn serveradmin_screens_are_in_the_suite() {
    let missing = not_in_suite(&SERVERADMIN_SCREENS);
    assert!(
        missing.is_empty(),
        "server-administration screens with no screenshot test: {missing:?}"
    );
}

#[test]
fn serveradmin_screens_have_a_reference_in_docs() {
    let missing = missing_references(&SERVERADMIN_SCREENS);
    assert!(missing.is_empty(), "missing references: {missing:?}");
}

/// Each server-administration screen is named (as `` `<name>` ``) by a row of the server
/// administration parity table, so the table says which screenshot shows each item.
#[test]
fn serveradmin_parity_table_names_every_screen() {
    let table = read("docs/parity/serveradmin.md");
    let missing: Vec<&str> = SERVERADMIN_SCREENS
        .into_iter()
        .filter(|screen| !table.contains(&format!("`{screen}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/parity/serveradmin.md names no row for: {missing:?}"
    );
}

#[test]
fn shell_screens_are_in_the_suite() {
    let missing = not_in_suite(&SHELL_SCREENS);
    assert!(
        missing.is_empty(),
        "desktop-shell screens with no screenshot test: {missing:?}"
    );
}

#[test]
fn shell_screens_have_a_reference_in_docs() {
    let missing = missing_references(&SHELL_SCREENS);
    assert!(missing.is_empty(), "missing references: {missing:?}");
}

/// Each desktop-shell screen is named (as `` `<name>` ``) by a row of the desktop shell parity
/// table, so the table says which screenshot shows each item.
#[test]
fn shell_parity_table_names_every_screen() {
    let table = read("docs/parity/shell.md");
    let missing: Vec<&str> = SHELL_SCREENS
        .into_iter()
        .filter(|screen| !table.contains(&format!("`{screen}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/parity/shell.md names no row for: {missing:?}"
    );
}

#[test]
fn camera_screens_are_in_the_suite() {
    let missing = not_in_suite(&CAMERA_SCREENS);
    assert!(
        missing.is_empty(),
        "camera screens with no screenshot test: {missing:?}"
    );
}

#[test]
fn camera_screens_have_a_reference_in_docs() {
    let missing = missing_references(&CAMERA_SCREENS);
    assert!(missing.is_empty(), "missing references: {missing:?}");
}

/// Each camera screen is named (as `` `<name>` ``) by a row of the camera parity table, so
/// the table says which screenshot shows each item.
#[test]
fn camera_parity_table_names_every_screen() {
    let table = read("docs/parity/camera.md");
    let missing: Vec<&str> = CAMERA_SCREENS
        .into_iter()
        .filter(|screen| !table.contains(&format!("`{screen}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/parity/camera.md names no row for: {missing:?}"
    );
}

#[test]
fn overlay_screens_are_in_the_suite() {
    let missing = not_in_suite(&OVERLAY_SCREENS);
    assert!(
        missing.is_empty(),
        "overlay screens with no screenshot test: {missing:?}"
    );
}

#[test]
fn profile_screens_are_in_the_suite() {
    let missing = not_in_suite(&PROFILE_SCREENS);
    assert!(
        missing.is_empty(),
        "profile screens with no screenshot test: {missing:?}"
    );
}

#[test]
fn overlay_screens_have_a_reference_in_docs() {
    let missing = missing_references(&OVERLAY_SCREENS);
    assert!(missing.is_empty(), "missing references: {missing:?}");
}

/// Every golden of `fixtures/golden/overlay/` is listed in [`OVERLAY_CONTENT_SCREENS`] and
/// compared by `tests/overlay_content.rs`, and every listed one exists.
#[test]
fn overlay_content_goldens_are_listed() {
    let dir = workspace().join("fixtures/golden/overlay");
    let on_disk: BTreeSet<String> = fs::read_dir(&dir)
        .unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
        .filter_map(|entry| {
            let name = entry.expect("a directory entry").file_name();
            name.to_str()?.strip_suffix(".png").map(str::to_owned)
        })
        .collect();
    let listed: BTreeSet<String> = OVERLAY_CONTENT_SCREENS
        .iter()
        .map(|screen| (*screen).to_owned())
        .collect();
    assert_eq!(
        on_disk, listed,
        "fixtures/golden/overlay/ and the list differ"
    );
    let source = read("crates/flaxative-ui/tests/overlay_content.rs");
    let unused: Vec<&str> = OVERLAY_CONTENT_SCREENS
        .into_iter()
        .filter(|screen| !source.contains(&format!("\"{screen}\"")))
        .collect();
    assert!(
        unused.is_empty(),
        "overlay goldens overlay_content.rs does not compare: {unused:?}"
    );
}

/// Each overlay content golden has its reference copy `docs/screenshots/overlay-<name>.png`
/// (underscores as dashes).
#[test]
fn overlay_content_screens_have_a_reference_in_docs() {
    let missing: Vec<String> = OVERLAY_CONTENT_SCREENS
        .iter()
        .map(|screen| format!("docs/screenshots/overlay-{}.png", screen.replace('_', "-")))
        .filter(|path| !workspace().join(path).is_file())
        .collect();
    assert!(missing.is_empty(), "missing references: {missing:?}");
}

/// Each overlay screen is named by a row of the overlay feature list: the settings screens as
/// `` `<name>` ``, the content as `` `overlay/<name>` ``.
#[test]
fn overlay_feature_list_names_every_screen() {
    let table = read("docs/parity/overlay.md");
    let mut missing: Vec<String> = OVERLAY_SCREENS
        .into_iter()
        .filter(|screen| !table.contains(&format!("`{screen}`")))
        .map(str::to_owned)
        .collect();
    missing.extend(
        OVERLAY_CONTENT_SCREENS
            .into_iter()
            .filter(|screen| !table.contains(&format!("`overlay/{screen}`")))
            .map(|screen| format!("overlay/{screen}")),
    );
    assert!(
        missing.is_empty(),
        "docs/parity/overlay.md names no row for: {missing:?}"
    );
}

#[test]
fn profile_screens_have_a_reference_in_docs() {
    let missing = missing_references(&PROFILE_SCREENS);
    assert!(missing.is_empty(), "missing references: {missing:?}");
}

/// Each profile screen is named (as `` `<name>` ``) by a row of the profile parity table, so
/// the table says which screenshot shows each item.
#[test]
fn profile_parity_table_names_every_screen() {
    let table = read("docs/parity/profile.md");
    let missing: Vec<&str> = PROFILE_SCREENS
        .into_iter()
        .filter(|screen| !table.contains(&format!("`{screen}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/parity/profile.md names no row for: {missing:?}"
    );
}

#[test]
fn activity_screens_are_in_the_suite() {
    let missing = not_in_suite(&ACTIVITY_SCREENS);
    assert!(
        missing.is_empty(),
        "game activity screens with no screenshot test: {missing:?}"
    );
}

#[test]
fn activity_screens_have_a_reference_in_docs() {
    let missing = missing_references(&ACTIVITY_SCREENS);
    assert!(missing.is_empty(), "missing references: {missing:?}");
}

/// Each game activity screen is named (as `` `<name>` ``) by a row of the game activity
/// feature list, so the list says which screenshot shows each item.
#[test]
fn activity_feature_list_names_every_screen() {
    let table = read("docs/parity/activity.md");
    let missing: Vec<&str> = ACTIVITY_SCREENS
        .into_iter()
        .filter(|screen| !table.contains(&format!("`{screen}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/parity/activity.md names no row for: {missing:?}"
    );
}

/// The screens of the Settings plan's Task 15 (Account → Sign-in details, Danger zone and
/// their modals), by golden name.
const ACCOUNT_SCREENS: [&str; 9] = [
    "settings_account",
    "settings_account_no_kit",
    "settings_account_email_identity",
    "password_modal",
    "password_modal_mismatch",
    "recovery_kit_modal",
    "delete_account_modal",
    "delete_account_owner_warning",
    "disable_account_modal",
];

#[test]
fn account_screens_are_in_the_suite() {
    let missing = not_in_suite(&ACCOUNT_SCREENS);
    assert!(
        missing.is_empty(),
        "account screens with no screenshot test: {missing:?}"
    );
}

/// Each account screen has its row in `docs/screenshots/README.md`.
#[test]
fn account_screens_are_described() {
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = ACCOUNT_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of the Settings plan's Task 16 (Security, Devices, Authorized apps), by golden
/// name.
const SECURITY_SCREENS: [&str; 9] = [
    "settings_security_off",
    "settings_security_on",
    "totp_modal",
    "backup_codes_modal",
    "settings_devices",
    "device_details",
    "settings_devices_selected",
    "settings_authorized_apps",
    "authorized_app_permissions",
];

#[test]
fn security_screens_are_in_the_suite() {
    let missing = not_in_suite(&SECURITY_SCREENS);
    assert!(
        missing.is_empty(),
        "security screens with no screenshot test: {missing:?}"
    );
}

/// The screens of the Settings plan's Task 20 (the Advanced rows), by golden name.
const ADVANCED_ROWS_SCREENS: [&str; 3] = [
    "settings_advanced_developer",
    "settings_nav_developer_mode",
    "voice_join_confirm",
];

#[test]
fn advanced_rows_screens_are_in_the_suite() {
    let missing = not_in_suite(&ADVANCED_ROWS_SCREENS);
    assert!(
        missing.is_empty(),
        "advanced-rows screens with no screenshot test: {missing:?}"
    );
}

/// The screens of the Settings plan's Task 18 (Settings → Privacy, its modals and the
/// data-request wizard), by golden name.
const PRIVACY_SCREENS: [&str; 11] = [
    "settings_privacy",
    "settings_privacy_calls_custom",
    "dm_apply_to_all_modal",
    "voice_activity_confirm",
    "settings_privacy_export_processing",
    "settings_privacy_export_ready",
    "data_request_scope",
    "data_request_kinds",
    "data_request_communities",
    "data_request_when",
    "data_request_confirm_delete",
];

#[test]
fn privacy_screens_are_in_the_suite() {
    let missing = not_in_suite(&PRIVACY_SCREENS);
    assert!(
        missing.is_empty(),
        "privacy screens with no screenshot test: {missing:?}"
    );
}

/// Each privacy screen has its row in `docs/screenshots/README.md`.
#[test]
fn privacy_screens_are_described() {
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = PRIVACY_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of the Settings plan's Task 19 (Accessibility and what it changes), by golden
/// name.
/// Read aloud's settings scenes (read aloud plan Task 15).
const READ_ALOUD_SCREENS: [&str; 5] = [
    "settings_accessibility_tts",
    "settings_accessibility_tts_downloading",
    "settings_accessibility_tts_other_language",
    "settings_notifications_tts",
    "message_menu_stop_speaking",
];

#[test]
fn read_aloud_screens_are_in_the_suite() {
    let missing = not_in_suite(&READ_ALOUD_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&READ_ALOUD_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
}

const ACCESSIBILITY_SCREENS: [&str; 7] = [
    "settings_accessibility",
    "chat_links_underlined",
    "chat_strikethrough_not_dimmed",
    "chat_saturation_0",
    "dm_list_previews",
    "dm_list_previews_unread_only",
    "call_confirm_modal",
];

#[test]
fn accessibility_screens_are_in_the_suite() {
    let missing = not_in_suite(&ACCESSIBILITY_SCREENS);
    assert!(
        missing.is_empty(),
        "accessibility screens with no screenshot test: {missing:?}"
    );
}

/// Each accessibility screen has its row in `docs/screenshots/README.md`.
#[test]
fn accessibility_screens_are_described() {
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = ACCESSIBILITY_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of the Settings plan's Task 22 (streaming privacy), by golden name.
const STREAMER_SCREENS: [&str; 6] = [
    "settings_streaming_privacy",
    "settings_account_gated",
    "chat_invite_masked",
    "invite_modal_masked",
    "streamer_bar",
    "profile_note_hidden",
];

#[test]
fn streamer_screens_are_in_the_suite() {
    let missing = not_in_suite(&STREAMER_SCREENS);
    assert!(
        missing.is_empty(),
        "streamer screens with no screenshot test: {missing:?}"
    );
}

/// Each streamer screen has its row in `docs/screenshots/README.md`.
#[test]
fn streamer_screens_are_described() {
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = STREAMER_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of #1244 (what streaming privacy masks beyond Settings 22's table).
const STREAMER_FOLLOW_UP_SCREENS: [&str; 4] = [
    "profile_popout_connections_hidden",
    "search_filters_masked",
    "dm_preview_invite_masked",
    "inbox_invite_masked",
];

#[test]
fn streamer_follow_up_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&STREAMER_FOLLOW_UP_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = STREAMER_FOLLOW_UP_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of the user settings follow-ups (#1231, #1226), by golden name.
const SETTINGS_FOLLOWUP_A_SCREENS: [&str; 2] = ["passkey_delete_last", "status_popout_developer"];

#[test]
fn settings_followup_a_screens_are_in_the_suite() {
    let missing = not_in_suite(&SETTINGS_FOLLOWUP_A_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
}

#[test]
fn settings_followup_a_screens_are_described() {
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = SETTINGS_FOLLOWUP_A_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of the settings search (#1252), by golden name.
const SETTINGS_SEARCH_SCREENS: [&str; 6] = [
    "settings_search_empty",
    "settings_search_empty_light",
    "settings_search_results",
    "settings_search_results_light",
    "settings_search_no_match",
    "settings_search_no_match_light",
];

#[test]
fn settings_search_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&SETTINGS_SEARCH_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = SETTINGS_SEARCH_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of the Multiple instances and accounts plan (Task 20: the rail grouped by
/// account; #1576: a collapsed group), each in Dark and Light, by golden name.
const MULTI_INSTANCE_SCREENS: [&str; 14] = [
    // 20: the grouped rail.
    "rail_two_accounts",
    "light_rail_two_accounts",
    "rail_three_accounts",
    "light_rail_three_accounts",
    "rail_same_instance_usernames",
    "light_rail_same_instance_usernames",
    "rail_rejected_token",
    "light_rail_rejected_token",
    "rail_unread_mention_not_front",
    "light_rail_unread_mention_not_front",
    "rail_unreachable",
    "light_rail_unreachable",
    // #1576: a collapsed group.
    "rail_collapsed_group",
    "light_rail_collapsed_group",
];

#[test]
fn multi_instance_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&MULTI_INSTANCE_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&MULTI_INSTANCE_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = MULTI_INSTANCE_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of the multi-instance plan's Task 23 (Settings → Themes, "This account";
/// plan decision 11), by golden name, each in Dark and Light.
const THEMES_THIS_ACCOUNT_SCREENS: [&str; 4] = [
    "settings_themes_this_account_first",
    "light_settings_themes_this_account_first",
    "settings_themes_this_account_other",
    "light_settings_themes_this_account_other",
];

#[test]
fn themes_this_account_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&THEMES_THIS_ACCOUNT_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&THEMES_THIS_ACCOUNT_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = THEMES_THIS_ACCOUNT_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of the multi-instance plan's Task 21 (adding an account, an account that is
/// not fine; spec §6.3, §6.4), by golden name, each in Dark and Light. (Task 20's grouped rail
/// is in `MULTI_INSTANCE_SCREENS`.)
const ADD_ACCOUNT_SCREENS: [&str; 8] = [
    "add_account_screen",
    "light_add_account_screen",
    "account_unreachable_banner",
    "light_account_unreachable_banner",
    "account_rejected_login",
    "light_account_rejected_login",
    "account_rejected_remove_confirm",
    "light_account_rejected_remove_confirm",
];

#[test]
fn add_account_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&ADD_ACCOUNT_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = ADD_ACCOUNT_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

#[test]
fn add_account_screens_have_a_reference_in_docs() {
    let missing = missing_references(&ADD_ACCOUNT_SCREENS);
    assert!(missing.is_empty(), "missing references: {missing:?}");
}

/// The screens of the multi-instance plan's Task 22 (Settings → Accounts and the status
/// popout's "Switch accounts"; spec §6.3, §6.5), by golden name, each in Dark and Light.
const ACCOUNTS_TAB_SCREENS: [&str; 10] = [
    "settings_accounts_one",
    "light_settings_accounts_one",
    "settings_accounts_three",
    "light_settings_accounts_three",
    "settings_accounts_rejected",
    "light_settings_accounts_rejected",
    "settings_accounts_remove_confirm",
    "light_settings_accounts_remove_confirm",
    "status_popout_switch_accounts",
    "light_status_popout_switch_accounts",
];

#[test]
fn accounts_tab_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&ACCOUNTS_TAB_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&ACCOUNTS_TAB_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = ACCOUNTS_TAB_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of the i18n plan's Task 10 (Settings → Language's "Interface language" and
/// "Regional format", spec §5.6, §11), by golden name.
const LANGUAGE_PAGE_SCREENS: [&str; 4] = [
    "settings_language_full",
    "light_settings_language_full",
    "settings_language_picker_open",
    "settings_regional_format_open",
];

#[test]
fn language_page_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&LANGUAGE_PAGE_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = LANGUAGE_PAGE_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of the i18n plan's Task 34 (Settings → Language → Spellcheck, spec §8.7,
/// §11), by golden name.
const SPELLCHECK_SETTINGS_SCREENS: [&str; 2] = [
    "settings_spellcheck_manual",
    "light_settings_spellcheck_manual",
];

#[test]
fn spellcheck_settings_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&SPELLCHECK_SETTINGS_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = SPELLCHECK_SETTINGS_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The goldens of the one-account screens that the multi-instance plan's Task 22 changes, and
/// only these (spec §1, §3 A1: the Accounts tab in the settings sidebar, "Switch accounts" in
/// the status popout): the user settings, whose navigation gains "Accounts"...
const ACCOUNTS_ROW_GOLDENS: [&str; 62] = [
    "light_settings_profile",
    "light_settings_voice",
    "settings_accessibility",
    "settings_account",
    "settings_account_email_identity",
    "settings_account_gated",
    "settings_account_no_kit",
    "settings_advanced_chat",
    "settings_advanced_developer",
    "settings_advanced_media",
    "settings_appearance_dense",
    "settings_authorized_apps",
    "settings_camera_test",
    "settings_chat",
    "settings_client_info_footer",
    "settings_companion_control",
    "settings_companion_port_in_use",
    "settings_desktop",
    "settings_desktop_no_tray",
    "settings_desktop_windows",
    "settings_devices",
    "settings_devices_selected",
    "settings_encoder_controls_gpus",
    "settings_entrance_sound",
    "settings_game_activity_off",
    "settings_game_activity_on",
    "settings_game_activity_server_unsupported",
    "settings_game_activity_unavailable",
    "settings_keybinds",
    "settings_keybinds_conflict",
    "settings_keybinds_recording",
    "settings_language",
    "settings_nav_developer_mode",
    "settings_notifications",
    "settings_notifications_sounds_disabled",
    "settings_overlay_experimental",
    "settings_overlay_off",
    "settings_overlay_on",
    "settings_overlay_unavailable",
    "settings_privacy",
    "settings_privacy_calls_custom",
    "settings_privacy_export_processing",
    "settings_privacy_export_ready",
    "settings_profile",
    "settings_profile_dirty",
    "settings_profile_flash",
    "settings_profile_image_refused",
    "settings_profile_narrow",
    "settings_profile_no_banner",
    "settings_screenshare",
    "settings_security_off",
    "settings_security_on",
    "settings_streaming_privacy",
    "settings_themes",
    "settings_themes_light",
    "settings_unsaved_bar",
    "settings_unsaved_error",
    "settings_unsaved_flash",
    "settings_updates_section",
    "settings_video_camera",
    "settings_video_no_camera",
    "settings_voice",
];

/// ...and the status popout, which gains "Switch accounts".
const SWITCH_ACCOUNTS_GOLDENS: [&str; 2] = ["status_popout", "status_popout_developer"];

/// The other screens that show the same two changes, which the plan's lists left out
/// (a recorded deviation of Task 22): the settings screen under one of its dialogs, or on a
/// tab the plan did not name, whose navigation gains "Accounts" (only the navigation column
/// under "Account" differs); and the status popout with the game activity notice, which
/// gains "Switch accounts" (only the popout's card differs).
const SAME_CHANGE_GOLDENS: [&str; 34] = [
    "add_game_dialog",
    "authorized_app_permissions",
    "backup_codes_modal",
    "blocked_users",
    "data_request_communities",
    "data_request_confirm_delete",
    "data_request_kinds",
    "data_request_scope",
    "data_request_when",
    "delete_account_modal",
    "delete_account_owner_warning",
    "device_details",
    "disable_account_modal",
    "dm_apply_to_all_modal",
    "passkey_delete_last",
    "password_modal",
    "password_modal_mismatch",
    "profile_avatar_crop",
    "recovery_kit_modal",
    "settings-appearance",
    "settings_search_empty",
    "settings_search_empty_light",
    "system_shortcuts_bound_kde",
    "system_shortcuts_direct_input",
    "system_shortcuts_hyprland",
    "system_shortcuts_not_set_up",
    "system_shortcuts_unsupported",
    "totp_modal",
    "username_modal",
    "username_modal_error",
    "voice_activity_confirm",
    "voice_devices_linux_default",
    "voice_ptt_notice",
    "game_activity_notice",
];

/// Charles's decision of 2026-11-25 ("Log out" keeps an account and its local data; only an
/// explicit removal deletes them): the Accounts tab's rows say what each button does, "Log
/// out" (not on a row signed out already) and "Remove account" (was "Sign out", which
/// removed). Only the rows' buttons change, so only these goldens, against the integration
/// branch; every other golden stays byte-identical.
const LOG_OUT_KEEPS_DATA_GOLDENS: [&str; 6] = [
    "settings_accounts_one",
    "light_settings_accounts_one",
    "settings_accounts_three",
    "light_settings_accounts_three",
    "settings_accounts_rejected",
    "light_settings_accounts_rejected",
];

/// `git` in the workspace: its output, or `None` when git is missing or the command fails.
fn git(args: &[&str]) -> Option<String> {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(workspace())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Multi-instance plan Task 22 (spec §1's anti-goal): against the merge base with the
/// integration branch, no golden of the suite is changed, removed or renamed but the ones of
/// [`ACCOUNTS_ROW_GOLDENS`], [`SWITCH_ACCOUNTS_GOLDENS`], [`SAME_CHANGE_GOLDENS`] and
/// [`LOG_OUT_KEEPS_DATA_GOLDENS`]; new goldens are added files.
///
/// The base is `FLUXER_GOLDEN_BASE` when set, else `origin/multi-instance` on a task branch
/// of the sub-project (`multi-instance-*`). Skipped elsewhere, and where git, the base or
/// the history to the merge base is missing (CI checks out one commit, detached).
#[test]
fn changed_goldens_are_only_the_allowed_ones() {
    let base = match std::env::var("FLUXER_GOLDEN_BASE") {
        Ok(base) if !base.is_empty() => base,
        _ => match git(&["rev-parse", "--abbrev-ref", "HEAD"]) {
            Some(branch) if branch.starts_with("multi-instance-") => {
                "origin/multi-instance".to_owned()
            }
            other => {
                eprintln!("skipped: not on a multi-instance task branch ({other:?})");
                return;
            }
        },
    };
    let Some(merge_base) = git(&["merge-base", "HEAD", &base]) else {
        eprintln!("skipped: no merge base with {base}");
        return;
    };
    let Some(changed) = git(&[
        "diff",
        "--name-only",
        "--diff-filter=DMRT",
        &merge_base,
        "--",
        "fixtures/golden",
    ]) else {
        eprintln!("skipped: git diff failed");
        return;
    };
    let allowed: BTreeSet<String> = ACCOUNTS_ROW_GOLDENS
        .iter()
        .chain(&SWITCH_ACCOUNTS_GOLDENS)
        .chain(&SAME_CHANGE_GOLDENS)
        .chain(&LOG_OUT_KEEPS_DATA_GOLDENS)
        .map(|name| format!("fixtures/golden/{name}.png"))
        .collect();
    let others: Vec<&str> = changed
        .lines()
        .filter(|path| !path.is_empty() && !allowed.contains(*path))
        .collect();
    assert!(
        others.is_empty(),
        "goldens changed that Task 22 may not change (against {base}): {others:?}"
    );
}

/// The screens of the multi-instance plan's Task 30 (labels across accounts; spec §8, §6.2),
/// by golden name, each in Dark and Light.
const LABELS_ACROSS_ACCOUNTS_SCREENS: [&str; 6] = [
    "call_panel_other_owner",
    "light_call_panel_other_owner",
    "incoming_call_other_account",
    "light_incoming_call_other_account",
    "switcher_switch_to_rows",
    "light_switcher_switch_to_rows",
];

#[test]
fn labels_across_accounts_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&LABELS_ACROSS_ACCOUNTS_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&LABELS_ACROSS_ACCOUNTS_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = LABELS_ACROSS_ACCOUNTS_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of the member cosmetics plan (sub-project 21), by golden name, each in Dark
/// and Light: Task 26's banners behind member-list rows (spec §5.9), Task 29's member names
/// in their name fonts and Task 32's moderation (spec §5.8).
const COSMETICS_SCREENS: [&str; 32] = [
    "member_list_banner",
    "light_member_list_banner",
    "member_list_banner_offline",
    "light_member_list_banner_offline",
    "member_list_banner_activity",
    "light_member_list_banner_activity",
    "member_list_banner_long_name",
    "light_member_list_banner_long_name",
    "member_list_name_font",
    "light_member_list_name_font",
    "member_list_name_font_fallback",
    "light_member_list_name_font_fallback",
    "member_list_name_font_refused",
    "light_member_list_name_font_refused",
    "guild_settings_moderation_blocked_banners",
    "light_guild_settings_moderation_blocked_banners",
    "member_menu_cosmetics",
    "light_member_menu_cosmetics",
    "member_list_banner_hover",
    "light_member_list_banner_hover",
    "guild_settings_banners",
    "light_guild_settings_banners",
    "guild_settings_banner_upload_crop",
    "light_guild_settings_banner_upload_crop",
    // Task 30: the picker, "Edit community profile" and the Profile card.
    "community_profile_sheet",
    "light_community_profile_sheet",
    "cosmetics_picker_banners",
    "light_cosmetics_picker_banners",
    "cosmetics_picker_fonts",
    "light_cosmetics_picker_fonts",
    "settings_profile_name_style",
    "light_settings_profile_name_style",
];

#[test]
fn cosmetics_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&COSMETICS_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&COSMETICS_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = COSMETICS_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of the game icons client plan (Tasks 6 to 8), by golden name: the member
/// list's game block with its icon (Task 6), the profile popout's and modal's "Playing" card
/// with it (Task 7), the settings' help sentence (Task 8). They run on a server that
/// advertises game icons; every other screen runs without the capability, so no existing
/// golden changed.
const GAME_ICON_SCREENS: [&str; 13] = [
    "activity_member_block_icon",
    "light_activity_member_block_icon",
    "activity_member_block_icon_glyph",
    "activity_member_block_icon_with_status",
    "activity_member_block_icon_long_name",
    "activity_member_block_icon_banner",
    "light_activity_member_block_icon_banner",
    "activity_member_block_icon_themes",
    // Task 7: the profile card.
    "activity_profile_card_icon",
    "light_activity_profile_card_icon",
    "activity_profile_card_icon_glyph",
    "activity_profile_modal_icon",
    // Task 8: the settings' help sentence.
    "settings_game_activity_icons",
];

#[test]
fn game_icon_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&GAME_ICON_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&GAME_ICON_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = GAME_ICON_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of the larger game picture (#1523), by golden name: the member list's game
/// block with a cover picture (and an icon-only row beside it), with a cover that fails
/// (the icon instead), and the profile card with a cover. The game icon screens above were
/// redrawn with the larger tiles.
const GAME_COVER_SCREENS: [&str; 5] = [
    "activity_member_block_cover",
    "light_activity_member_block_cover",
    "activity_member_block_cover_failed",
    "activity_profile_card_cover",
    "light_activity_profile_card_cover",
];

/// The screens of the member list's Activity section (game icons spec §7.8, Charles
/// 2026-11-29), by golden name: one card with a cover, three cards with a cover, an
/// icon-only game and a glyph, four players collapsed and expanded. The member list scenes of
/// #1413 and #1523 above were redrawn with the section and the rows' one game line. Since
/// #1536 (spec §7.10): one card per game, three players of one game, and nine of one game
/// (the member list alone) collapsed and expanded.
const ACTIVITY_SECTION_SCREENS: [&str; 9] = [
    "activity_section_one_card",
    "activity_section_mixed",
    "light_activity_section_mixed",
    "activity_section_four_collapsed",
    "activity_section_four_expanded",
    // The cards by game (#1536).
    "activity_section_grouped",
    "light_activity_section_grouped",
    "activity_section_nine",
    "activity_section_nine_expanded",
];

#[test]
fn activity_section_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&ACTIVITY_SECTION_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&ACTIVITY_SECTION_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = ACTIVITY_SECTION_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of the voice rows' game tile (game icons spec §7.9, Charles 2026-11-29), by
/// golden name: ada's row ending with the game's icon as an 18 px circle. The
/// `activity_voice_rows`, `activity_call_tile`, `voice_panel_stream_game` and
/// `call_share_menu_stream_game` scenes of [`ACTIVITY_SCREENS`] were redrawn with the row's
/// glyph tile in place of the game's second line.
const VOICE_ROW_GAME_SCREENS: [&str; 1] = ["activity_voice_rows_icon"];

#[test]
fn voice_row_game_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&VOICE_ROW_GAME_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&VOICE_ROW_GAME_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = VOICE_ROW_GAME_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

#[test]
fn game_cover_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&GAME_COVER_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&GAME_COVER_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = GAME_COVER_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The screens of the personal name banners client plan (Tasks 8 and 9), by golden name: the
/// "Your banner" card of the cosmetics picker (Task 8); the Moderation switch, the member menu's
/// wording and a member-list row on a member's own banner (Task 9). They run on a server that
/// advertises `personal_nameplates`; every other screen runs without it, so no existing golden
/// changed.
const PERSONAL_BANNER_SCREENS: [&str; 16] = [
    "cosmetics_picker_personal_empty",
    "light_cosmetics_picker_personal_empty",
    "cosmetics_picker_personal",
    "light_cosmetics_picker_personal",
    "cosmetics_picker_personal_hidden",
    "light_cosmetics_picker_personal_hidden",
    "cosmetics_picker_personal_upload_crop",
    "light_cosmetics_picker_personal_upload_crop",
    "settings_profile_name_style_personal",
    "light_settings_profile_name_style_personal",
    // Task 9.
    "guild_settings_moderation_name_banners",
    "light_guild_settings_moderation_name_banners",
    "member_menu_cosmetics_personal",
    "light_member_menu_cosmetics_personal",
    "member_list_personal_banner",
    "light_member_list_personal_banner",
];

#[test]
fn personal_banner_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&PERSONAL_BANNER_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&PERSONAL_BANNER_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = PERSONAL_BANNER_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The flag banners screens (#1528): the member list with flags (still), the picker's
/// country list, its preview and a community hiding flags, and the Moderation switches. They
/// run on a server that advertises `flag_banners`; every other screen runs without it, so no
/// existing golden changed.
const FLAG_BANNER_SCREENS: [&str; 10] = [
    "member_list_flags",
    "light_member_list_flags",
    "cosmetics_picker_flags_list",
    "light_cosmetics_picker_flags_list",
    "cosmetics_picker_flags_preview",
    "light_cosmetics_picker_flags_preview",
    "cosmetics_picker_flags_hidden",
    "light_cosmetics_picker_flags_hidden",
    "guild_settings_moderation_flag_banners",
    "light_guild_settings_moderation_flag_banners",
];

#[test]
fn flag_banner_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&FLAG_BANNER_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&FLAG_BANNER_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = FLAG_BANNER_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// Message retention (#1589): community settings → Overview and #general's Overview with
/// "Message retention", and the "Delete old messages?" confirm, Dark and Light. They run on an instance whose discovery document has
/// `features.message_retention`; every other screen runs without it, so no existing golden
/// changed.
const RETENTION_SCREENS: [&str; 6] = [
    "guild_settings_overview_retention",
    "light_guild_settings_overview_retention",
    "channel_settings_overview_retention",
    "light_channel_settings_overview_retention",
    "guild_settings_retention_confirm",
    "light_guild_settings_retention_confirm",
];

#[test]
fn retention_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&RETENTION_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&RETENTION_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = RETENTION_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The community banner switches (#1541): community settings → Moderation with "Show banners
/// from other communities" and "Let members wear this community's banners elsewhere". They run
/// on a server whose live READY listed `nameplate_switches_external`; every other screen runs
/// without it, so no existing golden changed.
const BANNER_SWITCH_SCREENS: [&str; 2] = [
    "guild_settings_moderation_banner_switches",
    "light_guild_settings_moderation_banner_switches",
];

#[test]
fn banner_switch_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&BANNER_SWITCH_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&BANNER_SWITCH_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = BANNER_SWITCH_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The community tags screens (#1530), by golden name: the chip in a channel (Dark and Light),
/// compact, under the hide bit, the tag card, community settings → Tag and Settings → My
/// Profile's "Community tag". They run on a server whose live READY listed `guild_tags`; every
/// other screen runs without it, so no existing golden changed.
const GUILD_TAG_SCREENS: [&str; 7] = [
    "guild_tags_channel",
    "light_guild_tags_channel",
    "guild_tags_compact",
    "guild_tags_hidden",
    "guild_tags_card",
    "guild_settings_tag",
    "settings_profile_community_tag",
];

#[test]
fn guild_tag_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&GUILD_TAG_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&GUILD_TAG_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = GUILD_TAG_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// Community profiles (#1092), by golden name: Settings → Profile's "Profile type" selector,
/// closed and open, and a community scope loading and failed (Task 10); the community form
/// clean (Dark and Light), dirty, on "Don't show", without per-community profiles, without
/// the nickname permission, and narrow (Task 11). The selector moved
/// the `settings_profile*` goldens of [`PROFILE_SCREENS`] down by its height. The cosmetics
/// sheet's row "Edit in Profile settings" (Task 12), which moved the sheet's sections of
/// [`COSMETICS_SCREENS`] (and the personal and flag picker scenes) down by its height.
const COMMUNITY_PROFILE_SCREENS: [&str; 12] = [
    "settings_profile_type",
    "settings_profile_type_open",
    "settings_profile_community_loading",
    "settings_profile_community_failed",
    "community_profile_sheet_link",
    "settings_profile_community",
    "light_settings_profile_community",
    "settings_profile_community_dirty",
    "settings_profile_community_unset",
    "settings_profile_community_not_enabled",
    "settings_profile_community_no_nickname",
    "settings_profile_community_narrow",
];

#[test]
fn community_profile_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&COMMUNITY_PROFILE_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&COMMUNITY_PROFILE_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = COMMUNITY_PROFILE_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// Each community profile screen is named (as `` `<name>` ``) by a row of the profile parity
/// table (Community profiles 13), as the Profile plan's are.
#[test]
fn community_profile_parity_names_every_screen() {
    let table = read("docs/parity/profile.md");
    let missing: Vec<&str> = COMMUNITY_PROFILE_SCREENS
        .into_iter()
        .filter(|screen| !table.contains(&format!("`{screen}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/parity/profile.md names no row for: {missing:?}"
    );
}

/// The client's title bar (#1500), by golden name: Dark at rest, maximised (the restore
/// glyph), the close button under the pointer, Light, a community with the back arrow lit,
/// an update available, a DM, the header under the bar with the inbox open, and the
/// Appearance row. Every other screen of the suite is the client without the bar and with the
/// header as under the system's bar, so no existing golden changed with it.
const TITLE_BAR_SCREENS: [&str; 9] = [
    "title_bar",
    "title_bar_maximized",
    "title_bar_close_hovered",
    "light_title_bar",
    "title_bar_community",
    "title_bar_update",
    "title_bar_dm",
    "title_bar_header",
    "settings_appearance_window",
];

#[test]
fn title_bar_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&TITLE_BAR_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&TITLE_BAR_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let parity = read("docs/parity/shell.md");
    let missing: Vec<&str> = TITLE_BAR_SCREENS
        .into_iter()
        .filter(|screen| !parity.contains(&format!("`{screen}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/parity/shell.md does not name: {missing:?}"
    );
}

/// Voice messages (plan Task 11): the plus menu's "Send voice message" and the voice message modal.
const VOICE_MESSAGE_MODAL_SCREENS: [&str; 9] = [
    "plus_menu_voice_message",
    "plus_menu_voice_message_no_attach",
    "voice_message_modal_recording",
    "light_voice_message_modal_recording",
    "voice_message_modal_reviewing",
    "light_voice_message_modal_reviewing",
    "voice_message_modal_too_short",
    "voice_message_modal_permission",
    "voice_message_modal_slowmode",
];

#[test]
fn voice_message_modal_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&VOICE_MESSAGE_MODAL_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&VOICE_MESSAGE_MODAL_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
}

/// Voice messages (plan Task 12): "Muted while recording" in a call.
const VOICE_MESSAGE_CALL_SCREENS: [&str; 2] = [
    "voice_panel_muted_while_recording",
    "light_voice_panel_muted_while_recording",
];

#[test]
fn voice_message_call_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&VOICE_MESSAGE_CALL_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&VOICE_MESSAGE_CALL_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
}

/// Voice messages (plan Task 13, #635): the player's bars and a failed voice message.
const VOICE_MESSAGE_PLAYER_SCREENS: [&str; 3] = [
    "voice_message_player",
    "light_voice_message_player",
    "voice_message_failed",
];

#[test]
fn voice_message_player_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&VOICE_MESSAGE_PLAYER_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&VOICE_MESSAGE_PLAYER_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
}

/// Community settings → Soundboard (#1573): the list (Dark and Light), a community without
/// sounds, and the delete confirmation over the page.
const SOUNDBOARD_TAB_SCREENS: [&str; 4] = [
    "guild_settings_soundboard",
    "light_guild_settings_soundboard",
    "guild_settings_soundboard_empty",
    "guild_settings_soundboard_delete",
];

#[test]
fn soundboard_tab_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&SOUNDBOARD_TAB_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&SOUNDBOARD_TAB_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = SOUNDBOARD_TAB_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
    let table = read("docs/parity/serveradmin.md");
    let missing: Vec<&str> = SOUNDBOARD_TAB_SCREENS
        .into_iter()
        .filter(|screen| !table.contains(&format!("`{screen}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "docs/parity/serveradmin.md names no row for: {missing:?}"
    );
}

/// Member list ranges (#195, spec §11): a community's list in 44 px slots and 32 px headers
/// (Dark and Light), a row with a custom status and a game keeping one line (plan Task 6), and
/// the placeholder rows of a member list (Task 7). Later tasks of the plan append theirs.
const MEMBER_LIST_RANGES_SCREENS: [&str; 12] = [
    "member_list_slots",
    "light_member_list_slots",
    "member_list_row_status_and_game",
    "member_list_placeholders",
    "light_member_list_placeholders",
    "member_list_large_top",
    "light_member_list_large_top",
    "member_list_large_scrolled",
    "member_list_large_loading",
    "member_list_large_boundary",
    "member_list_large_end",
    "member_list_large_offline",
];

#[test]
fn member_list_ranges_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&MEMBER_LIST_RANGES_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&MEMBER_LIST_RANGES_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = MEMBER_LIST_RANGES_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// Camera backgrounds (#993, plan Task 10): the Background row of "Camera preview" with a
/// custom background chosen, with "Blur" and its slider (Dark and Light), and the line of an
/// effect that cannot run; then Task 11's gallery: the limit of one empty (with the upsell)
/// and set, the grid (Dark and Light), the drop target, a tile that failed to load, the
/// replace confirm; and "Camera preview" in the smallest window, its content scrolling
/// between the header and the footer; then Task 14's "Choose a GIF" opened from the
/// gallery's GIF tile. Every picture is the camera test pattern, never a camera.
const CAMERA_BACKGROUND_SCREENS: [&str; 13] = [
    "camera_preview_background",
    "camera_preview_blur",
    "light_camera_preview_blur",
    "camera_preview_effects_unavailable",
    "background_gallery_one",
    "background_gallery_one_set",
    "background_gallery",
    "light_background_gallery",
    "background_gallery_drop",
    "background_gallery_tile_failed",
    "background_replace_confirm",
    "camera_preview_small_window",
    "background_gallery_gif_tile",
];

#[test]
fn camera_background_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&CAMERA_BACKGROUND_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = CAMERA_BACKGROUND_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
    let missing = missing_references(&CAMERA_BACKGROUND_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
}

/// The screens of the unread counts plan (Task 14: the count tab in place of the rail's
/// pill; spec §11), by golden name.
const UNREAD_COUNT_SCREENS: [&str; 4] = [
    "rail_unread_counts",
    "light_rail_unread_counts",
    "rail_unread_counts_voice",
    "rail_unread_counts_accounts",
];

#[test]
fn unread_count_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&UNREAD_COUNT_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&UNREAD_COUNT_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = UNREAD_COUNT_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The bio editor's screens (Bio editor plan Task 10; #1098 spec §11), by golden name:
/// "About me" as the rich field (Dark and Light), its completion popup, the emoji picker over
/// the settings (Dark and Light, and without global expressions), the "too long" alert, the
/// counter near the limit and the server's refusal; a community's "About me" as the same field
/// and its placeholder, the global bio (Task 12).
const BIO_EDITOR_SCREENS: [&str; 11] = [
    "settings_profile_bio",
    "light_settings_profile_bio",
    "settings_profile_bio_autocomplete",
    "settings_profile_bio_picker",
    "light_settings_profile_bio_picker",
    "settings_profile_bio_picker_locked",
    "settings_profile_bio_too_long",
    "settings_profile_bio_near_limit",
    "settings_profile_bio_error",
    "settings_profile_community_bio",
    "settings_profile_community_bio_placeholder",
];

#[test]
fn bio_editor_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&BIO_EDITOR_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&BIO_EDITOR_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = BIO_EDITOR_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The text boxes' context menu (i18n Task 33; spec §8.6, §11), by golden name: on a
/// misspelled word with its corrections, and with the Spellcheck submenu open.
const TEXT_MENU_SCREENS: [&str; 2] = [
    "composer_context_menu_suggestions",
    "composer_context_menu_spellcheck",
];

#[test]
fn text_menu_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&TEXT_MENU_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&TEXT_MENU_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = TEXT_MENU_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The preset banners screens (preset banners plan), by golden name: Task 5's contact sheet of
/// the twenty recipes and Task 9's member list, in Dark and Light. Every other screen runs
/// without the capability, so no existing golden changed.
const PRESET_BANNER_SCREENS: [&str; 8] = [
    "preset_catalogue",
    "light_preset_catalogue",
    "member_list_presets",
    "light_member_list_presets",
    "cosmetics_picker_presets",
    "light_cosmetics_picker_presets",
    "settings_name_style_presets",
    "light_settings_name_style_presets",
];

/// The personal presets screens (personal presets, 2026-12-09): a member list with Space City
/// worn, and the picker of its owner with it picked, with their Light twins.
const PERSONAL_PRESET_SCREENS: [&str; 4] = [
    "member_list_personal_preset",
    "light_member_list_personal_preset",
    "cosmetics_picker_personal_preset",
    "light_cosmetics_picker_personal_preset",
];

#[test]
fn personal_preset_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&PERSONAL_PRESET_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&PERSONAL_PRESET_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = PERSONAL_PRESET_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The spellcheck's squiggles (i18n Task 31; spec §8.5, §11), by golden name: a draft with
/// misspelled words in the composer (Dark and Light) and in the inline edit box.
const SQUIGGLE_SCREENS: [&str; 3] = [
    "composer_misspelled",
    "light_composer_misspelled",
    "edit_box_misspelled",
];

#[test]
fn squiggle_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&SQUIGGLE_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&SQUIGGLE_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = SQUIGGLE_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

#[test]
fn preset_banner_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&PRESET_BANNER_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&PRESET_BANNER_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = PRESET_BANNER_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}

/// The interface in other languages (i18n plan Task 28 step 5; spec §11), by golden name.
const LOCALIZED_SCREENS: [&str; 6] = [
    "fr_chat",
    "fr_settings_language",
    "de_settings_notifications",
    "ar_chat",
    "ar_settings_language",
    "th_settings_language",
];

#[test]
fn localized_screens_are_in_the_suite_and_described() {
    let missing = not_in_suite(&LOCALIZED_SCREENS);
    assert!(missing.is_empty(), "no screenshot test: {missing:?}");
    let missing = missing_references(&LOCALIZED_SCREENS);
    assert!(missing.is_empty(), "no reference in docs: {missing:?}");
    let readme = read("docs/screenshots/README.md");
    let missing: Vec<&str> = LOCALIZED_SCREENS
        .into_iter()
        .filter(|screen| !readme.contains(&format!("`{screen}.png`")))
        .collect();
    assert!(missing.is_empty(), "no README row for: {missing:?}");
}
