//! The original's hand-written search keywords (#1280): what its settings search index gives
//! each entry besides its label and description
//! (`fork:fluxer_app/src/features/user/components/settings_utils/search_index/*Index.ts`),
//! for the rows this client draws, by the row's label here ([`for_label`]). An entry of the
//! original whose row has another label here is under this client's label (its `id` is in
//! the comment above it); keywords that name a value (`{appName}`, `{count, plural …}`) are
//! left out, and so are the entries of pages this client does not draw (Plutonium,
//! applications' editors, gift inventory's purchases, the web app's own switches). A few
//! entries are this client's own, where the original's index has none; their comment says so.
//!
//! `crates/flaxative-ui/tests/settings_search.rs` checks that every label here is a row of the
//! index, so a renamed row cannot silently lose its keywords.
//!
//! The labels are the rows' English labels, keys that are never shown (i18n plan Decision 7);
//! the keywords are messages, which the index translates and, outside English, keeps in
//! English too (i18n spec D14).

use flaxative_i18n::msg;

/// The keywords of a row, in English, by its English label.
#[must_use]
pub fn for_label(label: &str) -> &'static [&'static str] {
    KEYWORDS
        .iter()
        .find(|(row, _)| *row == label)
        .map_or(&[], |(_, keywords)| keywords)
}

/// Every row with keywords: its label, its keywords.
#[rustfmt::skip]
pub const KEYWORDS: &[(&str, &[&str])] = &[
    // `accessibility-confirm-calls`
    ("Confirm before starting calls", &[msg!("Call confirmation"), msg!("Confirm calls"), msg!("Start call"), msg!("Video call"), msg!("Ring"), msg!("Silent call"), msg!("Shift")]),
    // `accessibility-underline-links`
    ("Always underline links", &[msg!("Underline"), msg!("Underline links"), msg!("Link underline"), msg!("Hyperlink"), msg!("Link styling")]),
    // `accessibility-dim-strikethrough-text`
    ("Dim strikethrough text", &[msg!("Strikethrough"), msg!("Strike through"), msg!("Deleted text"), msg!("Gray text"), msg!("Markdown")]),
    // `accessibility-dm-message-previews`
    ("DM message previews", &[msg!("Direct message preview"), msg!("Direct message previews"), msg!("Direct message inbox preview"), msg!("Message preview"), msg!("Message previews"), msg!("Inbox preview")]),
    // `accessibility-textarea-focus-ring`
    ("Show focus ring on chat text area", &[msg!("Focus ring"), msg!("Text area"), msg!("Text area focus ring"), msg!("Message input"), msg!("Composer focus")]),
    // `accessibility-stay-interactive-unfocused`
    ("Stay fully interactive when unfocused", &[msg!("Unfocused"), msg!("Window focus"), msg!("Animations while unfocused"), msg!("Animation playback"), msg!("Hover effects"), msg!("Tooltips"), msg!("Power saving")]),
    // `accessibility-sync-reduced-motion`
    ("Sync reduced motion setting with system", &[msg!("Sync motion"), msg!("Sync reduced motion"), msg!("System reduced motion"), msg!("System motion"), msg!("Prefers reduced motion")]),
    // `account-email`
    ("Email address", &[msg!("Email"), msg!("Mail"), msg!("Address"), msg!("Contact")]),
    // `account-password`
    ("Password", &[msg!("Credentials"), msg!("Login"), msg!("Security"), msg!("Change password")]),
    // `account-recovery-kit`
    ("Recovery kit", &[msg!("Recovery"), msg!("Lost password"), msg!("Print"), msg!("Password")]),
    // `account-2fa`
    ("Two-factor authentication", &[msg!("Two-factor"), msg!("Multi-factor"), msg!("Authentication"), msg!("Authenticator"), msg!("One-time password"), msg!("Security")]),
    // `account-backup-codes`
    ("Backup codes", &[msg!("Recovery"), msg!("Codes"), msg!("Two-factor backup")]),
    // `account-passkeys`
    ("Passkeys", &[msg!("Passkey"), msg!("Web authentication"), msg!("Passwordless"), msg!("Face recognition"), msg!("Biometric"), msg!("Biometrics"), msg!("Fingerprint"), msg!("Security key"), msg!("Hardware key"), msg!("Add passkey")]),
    // `account-disable`
    ("Disable account", &[msg!("Turn off"), msg!("Deactivate"), msg!("Suspend")]),
    // `account-delete`
    ("Delete account", &[msg!("Close account"), msg!("Deactivate")]),
    // `advanced-hide-blocked-messages`
    ("Hide messages from blocked users", &[msg!("Blocked users"), msg!("EXPERIMENTAL")]),
    // `appearance-hide-keyboard-hints`
    ("Keyboard hints", &[msg!("Hide keyboard hints"), msg!("Tooltip shortcuts"), msg!("Shortcut badges")]),
    // `appearance-voice-channel-join-behavior`
    ("Voice channel join behavior", &[msg!("Confirm before joining voice channels"), msg!("Voice channel confirmation"), msg!("Confirm voice join"), msg!("Join voice"), msg!("voice channel"), msg!("Community voice"), msg!("Two clicks")]),
    // `applications-dev`
    ("Applications", &[msg!("Bots"), msg!("Developer"), msg!("Interface"), msg!("Authorization"), msg!("Create application"), msg!("Documentation")]),
    // `authorized-apps`
    ("Authorized apps", &[msg!("Applications"), msg!("Authorized"), msg!("Authorization"), msg!("Permissions"), msg!("Third party"), msg!("Integrations")]),
    // `blocked-users`
    ("Blocked users", &[msg!("Blocked"), msg!("Block"), msg!("Users"), msg!("Unblock")]),
    // `chat-settings-auto-send-gifs`
    ("Automatically send GIFs when selected", &[msg!("Animation"), msg!("Animations"), msg!("Automatically send animation"), msg!("Automatically send animations"), msg!("Animation picker"), msg!("Animation behavior"), msg!("Send animation")]),
    // `chat-settings-save-gif-favorites`
    ("Save GIF favorites as saved media", &[msg!("Animation"), msg!("Animations"), msg!("Favorite animation"), msg!("Favorite animations"), msg!("Animation favorites"), msg!("Saved media"), msg!("Star animation"), msg!("Animation behavior"), msg!("Animation saving"), msg!("Save animation")]),
    // `chat-settings-media-buttons`
    ("Media buttons", &[msg!("Media attachment buttons"), msg!("Download button"), msg!("Favorite button"), msg!("GIF indicator")]),
    // `chat-settings-preupload-attachments`
    ("Upload attachments before sending", &[msg!("Pre-upload attachments"), msg!("Early upload"), msg!("Attachment upload"), msg!("file upload"), msg!("Media attachment buttons")]),
    // `chat-settings-strip-tracking`
    ("Strip tracking parameters from URLs", &[msg!("Tracking"), msg!("Tracking parameters"), msg!("Marketing parameters"), msg!("Referral parameters"), msg!("Clean link"), msg!("Sanitize link"), msg!("Strip tracking"), msg!("Strip parameters")]),
    // `chat-settings-trust-domains`
    ("Trust all external links", &[msg!("Trust all"), msg!("Trust all links"), msg!("Trusted domains"), msg!("Trust domain"), msg!("External link warning"), msg!("Link warnings")]),
    // `chat-settings-message-action-bar`
    ("Message action bar", &[msg!("Action bar"), msg!("Message hover"), msg!("Hover buttons"), msg!("Quick reactions"), msg!("Shift expand"), msg!("Expand action bar"), msg!("More button"), msg!("Message buttons")]),
    // `chat-settings-expression-autocomplete`
    ("Expression autocomplete", &[msg!("Colon autocomplete"), msg!("Emoji autocomplete"), msg!("Sticker autocomplete"), msg!("Saved media")]),
    // `chat-settings-input-buttons`
    ("Message input buttons", &[msg!("Composer buttons"), msg!("GIF button"), msg!("Emoji button"), msg!("Send button"), msg!("Saved media")]),
    // `chat-settings-convert-emoticons`
    ("Turn text smileys into emoji", &[msg!("Emoticons"), msg!("Emoticon"), msg!("ASCII smileys"), msg!("Smiley face"), msg!("Text replacement"), msg!("Emoji autocomplete")]),
    // `chat-settings-keep-attachments-on-empty-edit`
    ("Keep attachments when clearing an edit", &[msg!("Empty edit"), msg!("Clear message text"), msg!("Delete prompt"), msg!("Message editing"), msg!("Keep attachments")]),
    // `chat-settings-scroll-to-bottom-on-send`
    ("Scroll to bottom when sending a message", &[msg!("Scroll to bottom"), msg!("Sent messages")]),
    // `chat-settings-skip-mark-all-as-read-confirmation`
    ("Skip \"Mark all as read\" confirmation", &[msg!("Mark all as read"), msg!("Mark as read"), msg!("Inbox"), msg!("Confirmation"), msg!("Confirm"), msg!("Prompt"), msg!("Skip")]),
    // `chat-settings-double-click-message-actions`
    ("Double-click a message to edit or reply", &[msg!("Double-click"), msg!("Quick reply"), msg!("Message editing")]),
    // `chat-settings-hide-muted-channels`
    ("Hide muted channels by default", &[msg!("muted"), msg!("Muted channels"), msg!("Hide muted"), msg!("Hide muted channels"), msg!("New community muted")]),
    // `chat-settings-sequential-file-send`
    ("Send file messages in order", &[msg!("Sequential send"), msg!("File ordering"), msg!("Ordered upload"), msg!("Serial send"), msg!("file upload")]),
    // `client-developer-mode`
    ("Developer mode", &[msg!("Developer"), msg!("Debug"), msg!("Copy identifier")]),
    // `advanced-autostart`
    ("Launch Flaxative at login", &[msg!("Automatic start"), msg!("Launch at login"), msg!("Startup"), msg!("Desktop startup"), msg!("Run at login"), msg!("Start with computer"), msg!("Boot")]),
    // `advanced-start-minimized`
    ("Start minimized", &[msg!("Minimize"), msg!("Startup"), msg!("Launch at login"), msg!("Tray"), msg!("Hide window"), msg!("Background")]),
    // `advanced-remember-window-state`
    ("Remember window size and position", &[msg!("Window"), msg!("Window state"), msg!("Window size"), msg!("Window position"), msg!("Remember window"), msg!("Desktop window"), msg!("Size"), msg!("Position"), msg!("Bounds")]),
    // `advanced-native-title-bar`
    ("Use the system title bar", &[msg!("Title bar"), msg!("Native title bar"), msg!("Window chrome"), msg!("Window decorations"), msg!("Frame"), msg!("Custom title bar"), msg!("Desktop window")]),
    // `advanced-tray-icon`
    ("Show system tray icon", &[msg!("Tray"), msg!("Tray icon"), msg!("System tray"), msg!("Menu bar"), msg!("Status icon"), msg!("Notification area"), msg!("Desktop window")]),
    // `advanced-minimize-to-tray`
    ("Minimize to tray", &[msg!("Minimize"), msg!("Tray"), msg!("Hide window"), msg!("Background"), msg!("Desktop window")]),
    // `advanced-close-to-tray`
    ("Close to tray", &[msg!("Close"), msg!("Tray"), msg!("Background"), msg!("Keep running"), msg!("Exit"), msg!("Desktop window")]),
    // `devices-sessions`
    ("Devices", &[msg!("Sessions"), msg!("Login"), msg!("Active"), msg!("Signed in"), msg!("Current device"), msg!("Other devices"), msg!("Linked devices")]),
    // `embed-debugger`
    ("Embed debugger", &[msg!("Developer"), msg!("embed"), msg!("Unfurl"), msg!("URL")]),
    // `gift-inventory`
    ("Redeem a gift", &[msg!("Gifts"), msg!("Inventory"), msg!("Codes"), msg!("Redeem"), msg!("Gift codes"), msg!("Gift link")]),
    // `keybinds-shortcuts`
    ("Shortcuts", &[msg!("Keyboard shortcuts"), msg!("Hotkeys"), msg!("Keyboard"), msg!("Keys"), msg!("Hotkey"), msg!("Shortcut"), msg!("Bind"), msg!("Bindings"), msg!("Quick switcher"), msg!("Mark read"), msg!("Mark as read"), msg!("Mark channel as read"), msg!("Bookmark"), msg!("Bookmark message"), msg!("Pin"), msg!("Pins popout"), msg!("Inbox"), msg!("Inbox popout"), msg!("Zoom in"), msg!("Zoom out"), msg!("Reload"), msg!("Navigate")]),
    // `keybinds-custom`
    ("Custom shortcuts", &[msg!("Add a shortcut"), msg!("Reset to defaults"), msg!("Disable built-ins"), msg!("Sync shortcuts"), msg!("Shortcut conflicts")]),
    // `keybinds-defaults`
    ("Default shortcuts", &[msg!("Built-in shortcuts"), msg!("Message shortcuts"), msg!("Navigation shortcuts"), msg!("Chat shortcuts"), msg!("Voice and video shortcuts")]),
    // `keybinds-ptt`
    ("Push to talk", &[msg!("Shortcut"), msg!("Key")]),
    // `keybinds-mute`
    ("Toggle mute", &[msg!("Mute"), msg!("Shortcut")]),
    // `keybinds-deafen`
    ("Toggle deafen", &[msg!("Deafen"), msg!("Deafen shortcut")]),
    // `language-locale`
    ("Interface language", &[msg!("Language"), msg!("Locale"), msg!("Translation"), msg!("Localization")]),
    // `language-regional-format`
    ("Regional format", &[msg!("Region"), msg!("Number format"), msg!("Locale"), msg!("System time format"), msg!("Browser time format")]),
    // `language-time-format`
    ("Time format", &[msg!("Time"), msg!("Twelve-hour"), msg!("Twenty-four-hour"), msg!("Morning time"), msg!("Evening time"), msg!("Clock"), msg!("Military time"), msg!("System time format"), msg!("Browser time format"), msg!("Locale time format")]),
    // `language-spellcheck`
    ("Spellcheck", &[msg!("Spelling"), msg!("Dictionary"), msg!("Dictionaries"), msg!("Personal dictionary"), msg!("Automatic language detection"), msg!("Misspelled words")]),
    // `linked-accounts-connections`
    ("Connections", &[msg!("Linked accounts"), msg!("Linked"), msg!("Accounts"), msg!("Bluesky"), msg!("Domain"), msg!("Verify"), msg!("Verification"), msg!("External"), msg!("Social")]),
    // `profile-avatar`
    ("Avatar", &[msg!("Profile picture"), msg!("Photo"), msg!("Image"), msg!("Picture")]),
    // `profile-banner`
    ("Banner", &[msg!("Cover"), msg!("Header"), msg!("Background")]),
    // `profile-username`
    ("Username", &[msg!("Name"), msg!("Display name"), msg!("User"), msg!("Handle"), msg!("Tag")]),
    // `profile-display-name`
    ("Display name", &[msg!("Global name"), msg!("Profile name"), msg!("Name")]),
    // `profile-bio`
    ("About me", &[msg!("Description"), msg!("Biography"), msg!("Bio"), msg!("About")]),
    // `profile-accent-color`
    ("Accent color", &[msg!("Accent"), msg!("Color"), msg!("Theme color"), msg!("Profile color")]),
    // `profile-pronouns`
    ("Pronouns", &[msg!("Identity"), msg!("He"), msg!("She"), msg!("They")]),
    // `profile-type`
    ("Profile type", &[msg!("Global profile"), msg!("Community profile"), msg!("Per-community profile")]),
    // `profile-community-nickname`
    ("Community nickname", &[msg!("Nickname"), msg!("Profile nickname"), msg!("Per-community profile")]),
    // `notifications-unread-badge`
    ("Enable unread message badge", &[msg!("unread"), msg!("Unread badge"), msg!("Unread message badge"), msg!("Application icon badge"), msg!("Message badge"), msg!("Dock badge"), msg!("Taskbar badge")]),
    // `notifications-afk-timeout`
    ("Push notification inactive timeout", &[msg!("Idle"), msg!("Idle timeout"), msg!("Away"), msg!("Inactive"), msg!("Inactive timeout"), msg!("Mobile push timeout"), msg!("Push timeout"), msg!("Desktop away")]),
    // `notifications-master-volume`
    ("Master volume", &[msg!("Volume"), msg!("Output volume"), msg!("Notification volume")]),
    // `voice-video-automatic-gain-control`
    ("Automatic gain control", &[msg!("Gain control"), msg!("Microphone gain"), msg!("Custom voice processing")]),
    // `voice-video-screen-share-codec`
    ("Screen share codec", &[msg!("Screen sharing codec"), msg!("Codec"), msg!("Video codec")]),
    // `voice-video-screen-share-av1-opt-in`
    ("Allow AV1 for screen sharing", &[msg!("AV1"), msg!("Codec"), msg!("Video codec")]),
    // `voice-video-screen-share-hevc-opt-in`
    ("Allow H.265 (HEVC) for screen sharing", &[msg!("HEVC"), msg!("Codec"), msg!("Video codec")]),
    // `voice-video-screen-share-preview-behavior`
    ("Screen share preview behavior", &[msg!("Screen share preview"), msg!("Picture-in-picture"), msg!("PiP"), msg!("Stream preview")]),
    // `voice-video-screen-share-encoder-controls`
    ("Screen share encoder controls", &[msg!("Encoder path"), msg!("Software encoder"), msg!("Hardware encoder"), msg!("SVC")]),
    // This client's own (camera backgrounds spec D11): the original's index has no entry for
    // the button, and Settings has no background row; the button opens "Camera preview",
    // whose Background row chooses the blur or a background.
    ("Start camera test and configure effects", &[msg!("Background"), msg!("Blur"), msg!("Virtual background"), msg!("Camera effects")]),
];
