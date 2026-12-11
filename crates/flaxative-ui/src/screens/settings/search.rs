//! The settings search (#1252), as the original's (`fork:fluxer_app/src/features/app/
//! components/dialogs/components/{SettingsSearch,AllSettingsRenderer,DesktopSettingsView}.tsx`):
//!
//! - A field at the top of the navigation, "Search settings…" (`SettingsSearch.tsx:111`,
//!   `CommonMessageDescriptors.ts:135-138`), with its glass and, while it holds text, the
//!   "Clear search" button (`SettingsSearch.tsx:86-98`). Ctrl+F in the settings puts the
//!   keyboard in it (`SettingsSearch.tsx:50-60`); Escape leaves it (`:71-75`). Enter opens
//!   the best row found (a Flaxative addition: the original's results are reached with Tab,
//!   which this client's buttons do not take).
//! - While it holds a query, the navigation lists only the tabs with a match, "No settings
//!   found" when none has (`DesktopSettingsView.tsx:612-616`, `SettingsTabFilters.ts`); a
//!   click on a tab opens it and empties the field (`handleTabSelect`, `:383-387`). The page
//!   is "Search results" (`:116-119, 437-438`): "Found N results in M categories", then a
//!   card per tab with its match count and its first three matches, open at first, a click
//!   folding it (`AllSettingsRenderer.tsx:105-202, 263-296`); with no match, "No settings
//!   found" and its hint (`:249-261`).
//!
//! What a card holds when open differs: the original draws the tab's whole page in it, the
//! query highlighted; here it lists the rows found, each with its section under it, and a
//! click opens the tab scrolled to the row ([`locate`]), the row marked for two seconds
//! ([`MARK_SECONDS`]). The pages of this client load what they show when they open, and its
//! text cannot highlight part of a line. The original also waits 300 ms after the last key
//! before it searches; the rows here are found as they are typed.
//!
//! The rows ([`index`]) are the panels the pages are drawn from (`super::panels`), so a
//! section folded away, a row a mask or a permission hides and a tab not listed are not
//! found either; the account pages are not searched while streaming privacy hides them
//! ([`super::streamer::gated`]). Matching is `flaxative_core::settings_search`. A row is found by
//! the original's hand-written keywords too ([`super::search_keywords`], #1280).

use std::time::Duration;

use flaxative_core::settings_search::{self, SearchItem, TabMatches};
use flaxative_core::settings_tabs::TABS;
use flaxative_core::{App, Dir, SettingsTab};
use flaxative_i18n::{Part, msg, t, t_rich, tc, tf};
use iced::advanced::widget::operation::scrollable::AbsoluteOffset;
use iced::advanced::widget::operation::{Operation, Outcome as OperationOutcome, Scrollable};
use iced::widget::text::Wrapping;
use iced::widget::{
    Column, Row, button, column, container, pin, row, space, stack, svg, text, text_input,
};
use iced::{Border, Center, Fill, Padding, Pixels, Rectangle, Task, Vector, border};

use super::{
    Panel, accessibility, account, accounts, advanced, advanced_chat, advanced_media, appearance,
    chat, companion_apps, devices, game_activity, keybinds, language, notifications, privacy,
    profile, security, spellcheck, streamer, themes, voice_video,
};
use crate::Element;
use crate::theme::fonts::{FONT_SANS_MEDIUM, FONT_SANS_SEMIBOLD};
use crate::theme::icons::{self, IconName};
use crate::theme::{DARK, Theme, palette};

/// The field's widget id: Ctrl+F focuses it.
pub const INPUT_ID: &str = "settings-search";
/// The page's scrollable, which a found row is scrolled into.
pub const PAGE_ID: &str = "settings-page";

/// `SEARCH_SETTINGS_PLACEHOLDER_DESCRIPTOR` (`CommonMessageDescriptors.ts:135-138`).
pub const PLACEHOLDER: &str = msg!("Search settings…");
/// `CLEAR_SEARCH_DESCRIPTOR` (`CommonMessageDescriptors.ts:527-530`): the clear button's
/// name.
pub const CLEAR_SEARCH: &str = msg!("Clear search");
/// `SEARCH_RESULTS_DESCRIPTOR` (`DesktopSettingsView.tsx:116-119`): the page's title.
pub const SEARCH_RESULTS: &str = msg!("Search results");
/// `DesktopSettingsView.tsx:614`, `AllSettingsRenderer.tsx:254`.
pub const NO_SETTINGS_FOUND: &str = msg!("No settings found");
/// `AllSettingsRenderer.tsx:257`.
pub const TRY_SEARCHING: &str =
    msg!("Try searching for something like \"theme\", \"notifications\", or \"privacy\"");

/// How long a row opened from the results stays marked (a Flaxative addition).
pub const MARK_SECONDS: u64 = 2;

/// `AllSettingsRenderer.tsx:272-282`.
const FOUND: &str = msg!(
    "Found {resultCount, plural, one {# result} other {# results}} in {categoryCount, plural, one {# category} other {# categories}}"
);
/// `AllSettingsRenderer.tsx:147-152`.
const MATCHES: &str = msg!("{matchCount, plural, one {# match} other {# matches}}");

/// `AllSettingsRenderer.tsx:272-282`: "Found {n} result(s) in {m} categor(y|ies)".
#[must_use]
pub fn found_line(results: usize, categories: usize) -> String {
    tf!(FOUND, resultCount = results, categoryCount = categories)
}

/// `AllSettingsRenderer.tsx:147-152`: "# match", "# matches".
#[must_use]
pub fn match_count(count: usize) -> String {
    tf!(MATCHES, matchCount = count)
}

// ---------------------------------------------------------------------------------------
// The rows

/// Every row the search can find in `app`: for each tab the navigation lists, the tab, then
/// the headings and rows of its panels, in page order. Nothing of a tab that is the
/// streaming privacy gate.
///
/// A row's label, section and description are the page's text in the interface language, so
/// that the results show them and [`locate`] finds them; its keywords are its choices' names
/// and the original's keywords ([`super::search_keywords`], keyed by the row's English label),
/// translated. Outside English a row is found by its English label and keywords too (i18n
/// spec D14, §5.6): the rows are built a second time in English, and each row takes the
/// English label and keywords of its twin that it does not hold already.
#[must_use]
pub fn index(app: &App) -> Vec<SearchItem> {
    let mut items = rows(app);
    let english = (flaxative_i18n::language() != flaxative_i18n::SOURCE)
        .then(|| flaxative_i18n::with_language(flaxative_i18n::SOURCE, || rows(app)))
        // The same rows in the same order, whatever the language; never pair other rows.
        .filter(|english| english.len() == items.len());
    match english {
        None => {
            // The original's own keywords for the rows it has too (#1280).
            for item in &mut items {
                let keywords = super::search_keywords::for_label(&item.label);
                item.keywords
                    .extend(keywords.iter().map(|keyword| t(keyword).to_owned()));
            }
        }
        Some(english) => {
            for (item, source) in items.iter_mut().zip(english) {
                let keywords = super::search_keywords::for_label(&source.label);
                item.keywords
                    .extend(keywords.iter().map(|keyword| t(keyword).to_owned()));
                let sources = std::iter::once(source.label)
                    .chain(source.keywords)
                    .chain(keywords.iter().map(|keyword| (*keyword).to_owned()));
                for text in sources {
                    if text != item.label && !item.keywords.contains(&text) {
                        item.keywords.push(text);
                    }
                }
            }
        }
    }
    items
}

/// The rows of [`index`] in the current language, without the original's keywords.
fn rows(app: &App) -> Vec<SearchItem> {
    let mut items = Vec::new();
    for tab in TABS {
        if !tab.listed(app) || streamer::gated(app, tab) {
            continue;
        }
        items.push(SearchItem::new(tab, None, tab.label()));
        for panel in super::panels(tab, app) {
            panel_items(
                &mut Rows {
                    tab,
                    items: &mut items,
                },
                &panel,
            );
        }
    }
    items
}

/// The texts of `sources` in the interface language: keywords written in English.
fn translated(sources: &[&'static str]) -> impl Iterator<Item = &'static str> {
    sources.iter().map(|source| t(source))
}

/// The rows of one tab as they are added. Every text given is the page's, in the interface
/// language.
struct Rows<'i> {
    tab: SettingsTab,
    items: &'i mut Vec<SearchItem>,
}

impl<'i> Rows<'i> {
    /// A heading that is its own row, found by `keywords` too (its choices).
    fn heading_with<S: AsRef<str>>(&mut self, title: &str, keywords: impl IntoIterator<Item = S>) {
        self.items
            .push(SearchItem::new(self.tab, Some(title), title).with_keywords(keywords));
    }

    /// A section heading, and its description.
    fn heading(&mut self, title: &str, description: Option<&str>) -> Heading<'_, 'i> {
        let mut item = SearchItem::new(self.tab, Some(title), title);
        if let Some(description) = description {
            item = item.described(description);
        }
        self.items.push(item);
        Heading {
            rows: self,
            title: title.to_owned(),
        }
    }
}

/// The rows under a heading.
struct Heading<'r, 'i> {
    rows: &'r mut Rows<'i>,
    title: String,
}

impl<'i> Heading<'_, 'i> {
    /// A row under the heading.
    fn row(&mut self, label: &str, description: Option<&str>) -> &mut Self {
        self.with(label, description, std::iter::empty::<&str>())
    }

    /// A row with its choices' names (and descriptions) as keywords.
    fn with<S: AsRef<str>>(
        &mut self,
        label: &str,
        description: Option<&str>,
        keywords: impl IntoIterator<Item = S>,
    ) -> &mut Self {
        let mut item = SearchItem::new(self.rows.tab, Some(&self.title), label);
        if let Some(description) = description {
            item = item.described(description);
        }
        self.rows.items.push(item.with_keywords(keywords));
        self
    }

    /// A row only when `shown`.
    fn row_if(&mut self, shown: bool, label: &str, description: Option<&str>) -> &mut Self {
        if shown {
            self.row(label, description);
        }
        self
    }

    /// A heading under this one: its rows are under it.
    fn sub(&mut self, title: &str, description: Option<&str>) -> Heading<'_, 'i> {
        self.rows.heading(title, description)
    }
}

/// The rows of `panel`, as its view draws them.
#[allow(
    clippy::too_many_lines,
    reason = "one arm per panel, each the list of its rows"
)]
fn panel_items(rows: &mut Rows<'_>, panel: &Panel) {
    match panel {
        Panel::Account(model) => {
            let page = &model.page;
            let mut section = rows.heading(t(account::SIGN_IN_DETAILS), None);
            section
                .row_if(!page.username_sign_in, t(account::EMAIL_ADDRESS), None)
                .row(t(account::PASSWORD), page.password_sentence.map(t))
                .row_if(
                    page.kit.is_some(),
                    t(account::RECOVERY_KIT),
                    Some(t(account::KIT_PURPOSE)),
                )
                .row(t(account::LOG_OUT), None);
        }
        Panel::Security(model) => {
            let mut section = rows.heading(t(security::SECURITY), None);
            section
                .row(
                    t(security::TWO_FACTOR_AUTHENTICATION),
                    Some(t(security::TWO_FACTOR_DESCRIPTION)),
                )
                .row(
                    t(security::AUTHENTICATOR_APP),
                    Some(t(if model.totp_on {
                        security::AUTHENTICATOR_ON
                    } else {
                        security::AUTHENTICATOR_OFF
                    })),
                )
                .row_if(
                    model.backup_codes,
                    t(security::BACKUP_CODES),
                    Some(t(security::BACKUP_CODES_DESCRIPTION)),
                )
                .row(
                    t(security::PASSKEYS),
                    Some(t(security::PASSKEYS_DESCRIPTION)),
                )
                .row(
                    t(security::APPS_AND_DEVICES),
                    Some(t(security::APPS_AND_DEVICES_DESCRIPTION)),
                )
                .row(
                    t(security::AUTHORIZED_APPS),
                    Some(t(security::AUTHORIZED_APPS_DESCRIPTION)),
                )
                .row(t(security::DEVICES), Some(t(security::DEVICES_DESCRIPTION)));
        }
        Panel::DangerZone => {
            rows.heading(t(account::DANGER_ZONE), None)
                .row(
                    t(account::DISABLE_ACCOUNT),
                    Some(t(account::DISABLE_DESCRIPTION)),
                )
                .row(
                    t(account::DELETE_ACCOUNT),
                    Some(t(account::DELETE_DESCRIPTION)),
                );
        }
        Panel::BlockedUsers(model) => {
            rows.heading(model.title, None);
        }
        Panel::Devices(model) => {
            if model.current.is_some() {
                rows.heading(t(devices::CURRENT_DEVICE), None);
            }
            if !model.others.is_empty() {
                rows.heading(t(devices::OTHER_DEVICES), None).row_if(
                    model.sign_out_all,
                    t(devices::SIGN_OUT_ALL_OTHER_DEVICES),
                    None,
                );
            }
        }
        // The page is its list of apps.
        Panel::AuthorizedApps(_) | Panel::StreamerGate | Panel::SystemShortcuts(_) => {}
        // The list of accounts, then "Add an account", which is found (multi-instance plan
        // Task 22); the rows are the accounts, not settings.
        Panel::Accounts(_) => {
            rows.heading_with(t(accounts::ADD_AN_ACCOUNT), std::iter::empty::<&str>());
        }
        Panel::Profile(_) => {
            // "Community nickname" is the community form's (Community profiles 10, #1092;
            // `MyProfileIndex.ts:208-233`): found in either scope, as in the original.
            rows.heading(
                t(profile::PROFILE_CUSTOMIZATION),
                Some(t(profile::DESCRIPTION)),
            )
            .row(
                t(profile::PROFILE_TYPE),
                Some(t(profile::PROFILE_TYPE_DESCRIPTION)),
            )
            .row(t(profile::USERNAME), None)
            .row(t(profile::DISPLAY_NAME), None)
            .row(
                t(profile::COMMUNITY_NICKNAME),
                Some(t(profile::COMMUNITY_NICKNAME_DESCRIPTION)),
            )
            .row(t(profile::PRONOUNS), None)
            .row(
                t(profile::PROFILE_LOCAL_TIME),
                Some(t(profile::LOCAL_TIME_SUMMARY)),
            )
            .row(t(profile::AVATAR), None)
            .row(t(profile::BANNER), None)
            .row(
                t(profile::ACCENT_COLOR),
                Some(t(profile::ACCENT_COLOR_DESCRIPTION)),
            )
            .row(t(profile::ABOUT_ME), Some(t(profile::BIO_DESCRIPTION)));
        }
        // The switches are the badges held, not settings of their own.
        Panel::ProfileBadges(_) => {
            use flaxative_core::selectors::profile_edit;
            rows.heading(
                t(profile_edit::BADGES),
                Some(t(profile_edit::BADGES_DESCRIPTION)),
            );
        }
        Panel::Appearance(panel) => appearance_items(rows, panel),
        Panel::StreamingPrivacy(_) => {
            rows.heading(t(streamer::SECTION), None)
                .row(t(streamer::ENABLE), Some(t(streamer::ENABLE_DESCRIPTION)))
                .row(
                    t(streamer::AUTO_ENABLE),
                    Some(t(streamer::AUTO_ENABLE_DESCRIPTION)),
                )
                .sub(t(streamer::WHEN_ON), None)
                .row(t(streamer::HIDE_PERSONAL_INFORMATION), None)
                .row(t(streamer::HIDE_INVITE_LINKS), None)
                .row(t(streamer::DISABLE_SOUNDS), None)
                .row(t(streamer::DISABLE_NOTIFICATIONS), None);
        }
        Panel::Themes(_) => {
            rows.heading(t(themes::BASE_THEME), None).row(
                t(themes::SYNC_THEME),
                Some(t(themes::SYNC_THEME_DESCRIPTION)),
            );
        }
        // Each heading is its row; the languages are found by their names (i18n plan Task 10).
        Panel::LanguagePickers(model) => {
            if let Some(interface) = &model.interface_language {
                rows.heading_with(
                    t(language::INTERFACE_LANGUAGE),
                    interface
                        .options
                        .iter()
                        .flat_map(|option| [option.native_name, option.name]),
                );
            }
            // The formats' names and samples, as the time formats' (the field shows one).
            rows.items.push(
                SearchItem::new(
                    rows.tab,
                    Some(t(language::REGIONAL_FORMAT)),
                    t(language::REGIONAL_FORMAT),
                )
                .described(t(language::REGIONAL_FORMAT_HELP))
                .with_keywords(
                    model
                        .regional_options
                        .iter()
                        .flat_map(|option| [option.name.as_str(), option.sample.as_str()]),
                ),
            );
        }
        // i18n plan Task 34: the rows drawn; the grid's languages found by their native names
        // and tags.
        Panel::Spellcheck(model) => {
            rows.heading(t(spellcheck::SPELLCHECK), None)
                .row(t(spellcheck::ENABLE_SPELLCHECK), None);
            if model.enabled {
                let grid = if model.auto_detect {
                    Vec::new()
                } else {
                    spellcheck::grid(model, &[])
                };
                rows.heading_with(
                    t(spellcheck::LANGUAGES),
                    grid.iter().flat_map(|row| [row.native_name, row.tag]),
                );
                let mut detect = SearchItem::new(
                    rows.tab,
                    Some(t(spellcheck::LANGUAGES)),
                    t(spellcheck::DETECT_WHILE_TYPING),
                );
                if !model.auto_detect {
                    detect = detect.described(t(spellcheck::PICK_DICTIONARIES));
                }
                rows.items.push(detect);
                // The field and its button, the empty line or the words.
                let empty = model
                    .words
                    .is_empty()
                    .then_some(spellcheck::NO_PERSONAL_WORDS);
                rows.heading_with(
                    t(spellcheck::PERSONAL_DICTIONARY),
                    [t(spellcheck::ADD_A_WORD), t(spellcheck::ADD)]
                        .into_iter()
                        .chain(empty.map(t))
                        .chain(model.words.iter().map(String::as_str)),
                );
            }
        }
        // The two headings are their rows: their choices are found with them.
        Panel::Language(model) => {
            let names =
                |label: &'static str, sample: &str| [t(label).to_owned(), sample.to_owned()];
            rows.heading_with(
                t(language::TIME_FORMAT),
                model
                    .time_choices
                    .iter()
                    .flat_map(|choice| names(choice.label, &choice.sample)),
            );
            rows.heading_with(
                t(language::DATE_FORMAT),
                model
                    .date_choices
                    .iter()
                    .flat_map(|choice| names(choice.label, &choice.sample)),
            );
        }
        Panel::Notifications(model) => notification_items(rows, model),
        Panel::CompanionApps(model) => {
            rows.heading(
                t(companion_apps::TITLE),
                Some(t(companion_apps::DESCRIPTION)),
            )
            .row(t(companion_apps::ENABLE), None)
            .row_if(
                model.enabled,
                t(flaxative_core::shell::companion::CONTROL_SWITCH),
                None,
            )
            .row_if(model.enabled, t(companion_apps::CONNECTION_URL), None);
        }
        Panel::Desktop(model) => {
            for section in &model.sections {
                // The model's texts come translated (as the page draws them).
                let mut heading = rows.heading(section.title, None);
                for desktop_row in &section.rows {
                    heading.with(desktop_row.label, desktop_row.description, desktop_row.note);
                }
            }
        }
        Panel::VoiceVideo(model) => voice_items(rows, model),
        Panel::ScreenShare(model) => {
            use voice_video::{camera, screenshare};
            let mut section = rows.heading(t(screenshare::TITLE), None);
            section
                .row_if(
                    model.camera.devices.is_some(),
                    t(camera::CAMERA_LABEL),
                    None,
                )
                .row_if(model.camera.devices.is_some(), t(camera::TEST_LABEL), None)
                .row(t(camera::MIRROR_LABEL), None)
                .row(t(camera::QUALITY_LABEL), None)
                .row(t(screenshare::QUALITY_LABEL), None)
                .row(t(screenshare::FRAME_RATE_LABEL), None)
                .row_if(
                    model.bitrates.is_some(),
                    t(screenshare::BITRATE_LABEL),
                    Some(t(screenshare::BITRATE_DESCRIPTION)),
                )
                .row(t(screenshare::ADVANCED_LABEL), None)
                .row(t(screenshare::OPEN_ADVANCED), None);
        }
        Panel::Overlay(model) => {
            use voice_video::overlay as o;
            let mut section = rows.heading(t(o::TITLE), None);
            section
                .row(t(o::ENABLE_LABEL), Some(t(o::ENABLE_DESCRIPTION)))
                .row(t(o::POSITION_LABEL), None)
                .row(t(o::SIZE_LABEL), None)
                .row(t(o::OPACITY_LABEL), None)
                .row(t(o::OFFSET_X_LABEL), None)
                .row(t(o::OFFSET_Y_LABEL), None)
                .row_if(
                    model.displays.is_some(),
                    tc(o::DISPLAY_CONTEXT, o::DISPLAY_LABEL),
                    None,
                )
                .row(t(o::LIST_LABEL), None)
                .row(t(o::WHEN_LABEL), None)
                .row(t(o::SHOW_SELF_LABEL), None)
                .row(t(o::MEDIA_MARKS_LABEL), None)
                .row(t(o::NOTES_LABEL), None)
                .row(t(o::CAPTURES_LABEL), Some(t(model.capture_description)))
                .row(t(o::PREVIEW_LABEL), None);
        }
        Panel::Experimental(_) => {
            rows.heading(
                t(advanced::EXPERIMENTAL),
                Some(t(advanced::EXPERIMENTAL_DESCRIPTION)),
            )
            .row(t(advanced::E2EE_LABEL), Some(t(advanced::E2EE_DESCRIPTION)));
        }
        Panel::AdvancedRows(advanced::RowsSection::Appearance(_)) => {
            rows.heading(t(advanced::APPEARANCE), None)
                .row(
                    t(advanced::KEYBOARD_HINTS),
                    Some(t(advanced::KEYBOARD_HINTS_DESCRIPTION)),
                )
                .row(
                    t(advanced::VOICE_JOIN_BEHAVIOR),
                    Some(t(advanced::VOICE_JOIN_BEHAVIOR_DESCRIPTION)),
                )
                .row(t(advanced::REQUIRE_DOUBLE_CLICK), None)
                .row(t(advanced::CONFIRM_BEFORE_JOINING), None);
        }
        Panel::AdvancedRows(advanced::RowsSection::Developer { .. }) => {
            rows.heading(t(advanced::DEVELOPER), None).row(
                t(advanced::DEVELOPER_MODE),
                Some(t(advanced::DEVELOPER_MODE_DESCRIPTION)),
            );
        }
        Panel::AdvancedMedia(_) => {
            use advanced_media as m;
            rows.heading(t(m::TITLE), None)
                .row(t(m::CODEC_LABEL), Some(t(m::CODEC_DESCRIPTION)))
                .row(t(m::AV1_LABEL), Some(t(m::AV1_DESCRIPTION)))
                .row(t(m::HEVC_LABEL), Some(t(m::OPT_IN_DESCRIPTION)))
                .row(t(m::PREVIEW_LABEL), Some(t(m::PREVIEW_DESCRIPTION)))
                .row(t(m::PAUSE_PREVIEW_LABEL), None)
                .row(t(m::DISABLE_POPOUT_LABEL), None)
                .row(t(m::HIDE_PREVIEW_LABEL), None)
                .row(t(m::ENCODER_LABEL), Some(t(m::ENCODER_DESCRIPTION)));
        }
        Panel::AdvancedChat(model) => {
            let mut section = rows.heading(t(advanced_chat::TITLE), None);
            for chat_row in &model.rows {
                match chat_row {
                    advanced_chat::Row::Switch {
                        switch,
                        description,
                    } => section.row(t(switch.label), Some(t(description))),
                    advanced_chat::Row::Configure(group) => {
                        section.row(t(group.label()), Some(t(group.description())))
                    }
                    advanced_chat::Row::Setting { row, .. } => {
                        section.row(t(row.label()), Some(t(row.description())))
                    }
                };
            }
        }
        Panel::Updates(model) => {
            let mut section = rows.heading(t(advanced::UPDATES), None);
            if !model.development_build {
                section
                    .with(
                        t(advanced::UPDATE_CHANNEL),
                        None,
                        translated(&[advanced::NIGHTLY_DESCRIPTION, advanced::STABLE_DESCRIPTION]),
                    )
                    .row(t(advanced::INSTALL_ON_QUIT), None)
                    .row(t(advanced::CHECK_FOR_UPDATES), None);
            }
            section.row_if(
                model.install_location.is_some(),
                t(advanced::INSTALL_LOCATION),
                None,
            );
        }
        Panel::ChatDisplay(_) => {
            rows.heading(tc(chat::SECTION_CONTEXT, chat::DISPLAY), None)
                .sub(t(chat::MEDIA_DISPLAY), None)
                .row(t(chat::INLINE_EMBED_MEDIA), None)
                .row(
                    &tf!(chat::UPLOADED_DIRECTLY_TO, productName = chat::PRODUCT_NAME),
                    None,
                )
                .sub(t(chat::LINK_PREVIEWS), None)
                .row(t(chat::RENDER_EMBEDS), None)
                .sub(t(chat::REACTIONS), None)
                .row(t(chat::RENDER_REACTIONS), None);
            rows.heading_with(
                t(chat::SPOILER_CONTENT),
                chat::SPOILER_OPTIONS
                    .iter()
                    .flat_map(|(value, name, description)| {
                        [
                            t(name).to_owned(),
                            chat::spoiler_description(*value, description),
                        ]
                    }),
            );
        }
        Panel::ChatInput(_) => {
            rows.heading(tc(chat::SECTION_CONTEXT, chat::INPUT), None)
                .row(t(chat::CONVERT_EMOTICONS), None);
        }
        Panel::Keybinds(model) => {
            let mut section = rows.heading(
                t(keybinds::CUSTOM_TITLE),
                Some(t(keybinds::CUSTOM_SUBTITLE)),
            );
            for keybind in &model.rows {
                section.row(t(keybind.label), None);
            }
        }
        Panel::DefaultShortcuts(model) => {
            for defaults in &model.sections {
                let mut section = rows.heading(t(defaults.title), None);
                for default_row in &defaults.rows {
                    section.row(t(default_row.label), None);
                }
            }
        }
        Panel::GameActivity(model) => {
            use game_activity as g;
            rows.heading(t(model.title), None)
                .row(t(g::DETECT_LABEL), Some(t(g::DETECT_DESCRIPTION)))
                .row(t(g::SHARE_LABEL), Some(t(model.share_description)))
                .row(t(g::ELAPSED_LABEL), None)
                .row_if(model.now.is_some(), t(g::NOW_LABEL), None)
                .row(t(g::GAMES_LABEL), None)
                .row(t(g::ADD_GAME), None)
                .row(
                    t(g::STREAM_BUTTON_LABEL),
                    Some(t(g::STREAM_BUTTON_DESCRIPTION)),
                )
                .row(t(g::STREAM_WITH_LABEL), None);
        }
        Panel::Privacy(panel) => privacy_items(rows, panel),
        Panel::Accessibility(panel) => accessibility_items(rows, *panel),
        // Its heading only: the sentence under it is the same everywhere.
        Panel::Placeholder { section, .. } => {
            if let Some(section) = section {
                rows.heading(t(section), None);
            }
        }
    }
}

fn appearance_items(rows: &mut Rows<'_>, panel: &appearance::AppearancePanel) {
    use appearance::AppearancePanel;
    match panel {
        AppearancePanel::Theme => {
            rows.heading(
                t(appearance::THEME),
                Some(t(appearance::THEMES_LINK_BEFORE)),
            );
        }
        AppearancePanel::Zoom { .. } => {
            rows.heading(t(appearance::APP_ZOOM_LEVEL), None);
        }
        AppearancePanel::Messages(page) => {
            rows.heading(t(appearance::MESSAGES), None)
                .row(t(appearance::CHAT_FONT_SIZE), None)
                .row(t(appearance::SPACE_BETWEEN_MESSAGE_GROUPS), None)
                .row(t(appearance::COMFY), Some(t(appearance::COMFY_DESCRIPTION)))
                .row(t(appearance::DENSE), Some(t(appearance::DENSE_DESCRIPTION)))
                .row_if(
                    page.hide_avatars.is_some(),
                    t(appearance::HIDE_USER_AVATARS),
                    None,
                );
        }
        AppearancePanel::ChannelList { .. } => {
            rows.heading(t(appearance::CHANNEL_LIST), None)
                .row(t(appearance::SHOW_FADED_UNREAD), None);
        }
        AppearancePanel::Window { .. } => {
            // The keywords are this client's own.
            rows.heading(t(appearance::WINDOW), None).with(
                t(appearance::USE_SYSTEM_TITLE_BAR),
                Some(t(appearance::USE_SYSTEM_TITLE_BAR_DESCRIPTION)),
                translated(&[
                    msg!("title bar"),
                    msg!("decorations"),
                    msg!("window buttons"),
                    msg!("native title bar"),
                ]),
            );
        }
    }
}

fn notification_items(rows: &mut Rows<'_>, model: &notifications::NotificationsModel) {
    use notifications::NotificationsModel;
    match model {
        NotificationsModel::General(general) => {
            let timeout = &general.inactive_timeout;
            rows.heading(general.title, None)
                .row(
                    general.desktop_notifications.label,
                    general.desktop_notifications.description,
                )
                .row(general.unread_badge.label, general.unread_badge.description)
                .row(timeout.label, Some(&timeout.description));
        }
        NotificationsModel::MentionPreference(mention) => {
            let mut section = rows.heading(mention.title, None);
            for option in &mention.options {
                section.row(option.name, Some(option.description));
            }
        }
        NotificationsModel::Sounds(sounds) => {
            let mut section = rows.heading(sounds.title, None);
            section
                .row(sounds.master_label, Some(sounds.master_description))
                .row(sounds.disable_all.label, sounds.disable_all.description);
            // The common sounds; the others are behind "Show more sound effects".
            for sound in sounds.sounds.iter().filter(|sound| sound.common) {
                section.row(sound.label, None);
            }
        }
        // Read aloud (Task 15).
        NotificationsModel::TextToSpeech(_) => {
            use notifications as n;
            let (adjust_speed, accessibility_link) = adjust_speed_callout();
            rows.heading(t(n::TEXT_TO_SPEECH_TITLE), None)
                .row(t(n::ENABLE_TTS), Some(t(n::ENABLE_TTS_DESCRIPTION)))
                .row(&adjust_speed, Some(&accessibility_link))
                .with(
                    t(n::AUTOMATIC_NARRATION),
                    Some(t(n::AUTOMATIC_NARRATION_DESCRIPTION)),
                    translated(&[
                        n::EVERY_CHANNEL,
                        n::EVERY_CHANNEL_DESCRIPTION,
                        n::ACTIVE_CHANNEL_ONLY,
                        n::ACTIVE_CHANNEL_ONLY_DESCRIPTION,
                        n::NEVER_AUTOMATICALLY,
                        n::NEVER_AUTOMATICALLY_DESCRIPTION,
                    ]),
                );
        }
    }
}

/// The callout of the text-to-speech section as it draws it, one message with the link as
/// its tag (`ADJUST_SPEED_SENTENCE`): the words before the link, and the link.
fn adjust_speed_callout() -> (String, String) {
    use notifications as n;
    let mut words = String::new();
    let mut link = String::new();
    for part in t_rich(n::ADJUST_SPEED_SENTENCE, &[]) {
        match part {
            Part::Text(plain) if words.is_empty() => plain.trim().clone_into(&mut words),
            Part::Tag(_, inner) if link.is_empty() => link = notifications::plain_text(&inner),
            Part::Text(_) | Part::Tag(..) => {}
        }
    }
    if words.is_empty() {
        t(n::ADJUST_SPEED).clone_into(&mut words);
    }
    (words, link)
}

fn voice_items(rows: &mut Rows<'_>, model: &voice_video::VoiceVideoModel) {
    use voice_video::{devices, entrance, mic_test, processing, soundboard};
    rows.heading(t(devices::TITLE), None)
        .row(t(devices::INPUT_DEVICE), None)
        .row(t(devices::OUTPUT_DEVICE), None)
        .row(
            t(devices::SOUNDS_OUTPUT_LABEL),
            Some(t(devices::SOUNDS_OUTPUT_HELP)),
        );
    rows.heading(t(voice_video::VOLUME), None)
        .row(t(voice_video::INPUT_VOLUME), None)
        .row(t(voice_video::OUTPUT_VOLUME), None);
    let processing_model = &model.processing;
    let mut section = rows.heading(t(processing::TITLE), None);
    for &mode in flaxative_core::voice::VoiceProcessingMode::ALL {
        let (name, description) = processing::profile_text_shown(mode);
        section.row(name, Some(description));
    }
    if let Some(ptt) = &processing_model.ptt {
        section.row(t(processing::PUSH_TO_TALK), None);
        if ptt.details.is_some() {
            section.row(t(processing::SHORTCUT), None).row(
                t(processing::RELEASE_DELAY),
                Some(t(processing::RELEASE_DELAY_DESCRIPTION)),
            );
        }
    }
    section.row_if(
        processing_model.studio_stereo.is_some(),
        t(processing::STEREO_MICROPHONE),
        Some(t(processing::STEREO_MICROPHONE_DESCRIPTION)),
    );
    if let Some(custom) = &processing_model.custom {
        section.with(
            t(processing::AUTO_THRESHOLD),
            None,
            translated(&processing::THRESHOLD_KEYWORDS),
        );
        if custom.vad_threshold.is_some() {
            section.with(
                t(processing::ACTIVITY_THRESHOLD),
                None,
                translated(&processing::THRESHOLD_KEYWORDS),
            );
        }
        section
            .row(t(processing::NOISE_SUPPRESSION), None)
            .row(t(processing::ECHO_CANCELLATION), None)
            .row(
                t(processing::STEREO_MICROPHONE),
                Some(t(processing::STEREO_MICROPHONE_DESCRIPTION)),
            );
    }
    section.row_if(
        processing_model.auto_gain.is_some(),
        t(processing::AUTO_GAIN),
        Some(t(processing::AUTO_GAIN_DESCRIPTION)),
    );
    rows.heading_with(t(mic_test::TITLE), translated(&mic_test::KEYWORDS));
    rows.heading(t(entrance::TITLE), None);
    // Only on an instance that has the soundboard, as the page (#1407).
    if model.soundboard.is_some() {
        rows.heading(t(soundboard::TITLE), None)
            .row(
                t(soundboard::PLAY_SOUNDS),
                Some(t(soundboard::PLAY_SOUNDS_DESCRIPTION)),
            )
            .row(t(soundboard::VOLUME), None);
    }
    rows.heading(t(soundboard::CHANNELS_TITLE), None).row(
        t(soundboard::CONNECTION_IDS),
        Some(t(soundboard::CONNECTION_IDS_DESCRIPTION)),
    );
}

fn privacy_items(rows: &mut Rows<'_>, panel: &privacy::PrivacyPanel) {
    use privacy as p;
    use privacy::PrivacyPanel;
    match panel {
        PrivacyPanel::Profile { .. } => {
            rows.heading(t(p::PROFILE_PRIVACY), None).with(
                t(p::WHO_CAN_SEE_YOUR_PROFILE),
                None,
                translated(&[
                    p::ALL_COMMUNITIES,
                    p::ALL_COMMUNITIES_DESCRIPTION,
                    p::SMALL_COMMUNITIES,
                    p::SMALL_COMMUNITIES_DESCRIPTION,
                    p::FRIENDS_ONLY,
                    p::FRIENDS_ONLY_DESCRIPTION,
                ]),
            );
        }
        PrivacyPanel::Connections { .. } => {
            rows.heading(t(p::FRIENDS_AND_DIRECT_MESSAGES), None)
                .row(
                    t(p::FRIEND_REQUESTS),
                    Some(t(p::FRIEND_REQUESTS_DESCRIPTION)),
                )
                .row(t(p::EVERYONE), Some(t(p::EVERYONE_DESCRIPTION)))
                .row(
                    t(p::FRIENDS_OF_FRIENDS),
                    Some(t(p::FRIENDS_OF_FRIENDS_DESCRIPTION)),
                )
                .row(
                    t(p::COMMUNITY_MEMBERS),
                    Some(t(p::COMMUNITY_MEMBERS_DESCRIPTION)),
                )
                .row(
                    t(p::DIRECT_MESSAGES),
                    Some(t(p::DIRECT_MESSAGES_DESCRIPTION)),
                )
                .row(
                    t(p::ALLOW_MEMBER_DMS),
                    Some(t(p::ALLOW_MEMBER_DMS_DESCRIPTION)),
                )
                .row(t(p::ALLOW_BOT_DMS), Some(t(p::ALLOW_BOT_DMS_DESCRIPTION)));
        }
        PrivacyPanel::Communication { .. } => {
            rows.heading(t(p::COMMUNICATION), None)
                .row(t(p::INCOMING_CALLS), Some(t(p::INCOMING_CALLS_DESCRIPTION)))
                .row(t(p::ALLOWED_CALLERS), None)
                .row(t(p::CALLS_SILENTLY), Some(t(p::CALLS_SILENTLY_DESCRIPTION)))
                .row(t(p::GROUP_CHATS), Some(t(p::GROUP_CHATS_DESCRIPTION)))
                .row(t(p::ALLOWED_INVITES), None);
        }
        PrivacyPanel::Activity { .. } => {
            rows.heading(t(p::ACTIVITY_SHARING), None).row(
                t(p::SHARE_VOICE_ACTIVITY),
                Some(t(p::SHARE_VOICE_ACTIVITY_DESCRIPTION)),
            );
        }
        PrivacyPanel::Export { downloadable, .. } => {
            rows.heading(t(p::DATA_EXPORT), Some(t(p::EXPORT_DESCRIPTION)))
                .row(t(p::EXPORT_MY_DATA), None)
                .row_if(*downloadable, t(p::DOWNLOAD_EXPORT), None);
        }
        PrivacyPanel::Deletion => {
            rows.heading(t(p::DATA_DELETION), Some(t(p::DELETE_DESCRIPTION)))
                .row(t(p::DELETE_MY_MESSAGES), None);
        }
    }
}

fn accessibility_items(rows: &mut Rows<'_>, panel: accessibility::AccessibilityPanel) {
    use accessibility as a;
    use accessibility::AccessibilityPanel;
    match panel {
        // Read aloud (Task 15).
        AccessibilityPanel::Tts(tts) => {
            rows.heading(t(a::TEXT_TO_SPEECH), None)
                .row(
                    t(a::SPEECH_PLAYBACK_SPEED),
                    Some(t(a::SPEECH_PLAYBACK_SPEED_DESCRIPTION)),
                )
                .row(t(a::NATURAL_VOICE), Some(t(a::NATURAL_VOICE_DESCRIPTION)))
                .row_if(tts.narrator.is_some(), t(a::NARRATOR_VOICE), None)
                .row(
                    t(if tts.sample_playing {
                        a::SILENCE_SAMPLE
                    } else {
                        a::PLAY_SAMPLE
                    }),
                    Some(t(a::SAMPLE_DESCRIPTION)),
                );
        }
        AccessibilityPanel::Visual(visual) => {
            rows.heading(t(a::VISUAL), None)
                .row(t(a::SATURATION), None)
                .row(t(a::ALWAYS_UNDERLINE_LINKS), None)
                .row(t(a::DIM_STRIKETHROUGH_TEXT), None)
                .row(
                    t(a::SHOW_MEMBER_NAME_STYLES),
                    Some(t(a::SHOW_MEMBER_NAME_STYLES_DESCRIPTION)),
                )
                .row_if(
                    visual.show_community_tags.is_some(),
                    t(a::SHOW_COMMUNITY_TAGS),
                    Some(t(a::SHOW_COMMUNITY_TAGS_DESCRIPTION)),
                )
                .with(
                    t(a::DM_MESSAGE_PREVIEWS),
                    None,
                    translated(&[
                        a::ALL_MESSAGES,
                        a::ALL_MESSAGES_DESCRIPTION,
                        a::UNREAD_DMS_ONLY,
                        a::UNREAD_DMS_ONLY_DESCRIPTION,
                        a::NONE,
                        a::NONE_DESCRIPTION,
                    ]),
                );
        }
        AccessibilityPanel::Keyboard(_) => {
            rows.heading(t(a::KEYBOARD), None)
                .row(t(a::SHOW_FOCUS_RING), None)
                .row(t(a::CONFIRM_BEFORE_STARTING_CALLS), None);
        }
        AccessibilityPanel::Animation(model) => {
            rows.heading(t(a::ANIMATION), None)
                .row(t(a::PLAY_ANIMATED_EMOJIS), model.emoji_description.map(t))
                .row(t(a::AUTOPLAY_GIFS), model.gif_description.map(t))
                .row(
                    t(a::PLAY_GIFS_IN_PICKER),
                    Some(t(a::PLAY_GIFS_IN_PICKER_DESCRIPTION)),
                )
                .with(
                    t(a::STICKER_ANIMATIONS),
                    model.sticker_description.map(t),
                    translated(&[
                        a::ALWAYS_ANIMATE,
                        a::ALWAYS_ANIMATE_DESCRIPTION,
                        a::ANIMATE_ON_INTERACTION,
                        a::ANIMATE_ON_INTERACTION_DESCRIPTION,
                        a::NEVER_ANIMATE,
                        a::NEVER_ANIMATE_DESCRIPTION,
                    ]),
                );
        }
        AccessibilityPanel::Motion(model) => {
            rows.heading(t(a::MOTION), None)
                .row(
                    t(a::SYNC_REDUCED_MOTION),
                    Some(t(if model.sync_available {
                        a::SYNC_REDUCED_MOTION_DESCRIPTION
                    } else {
                        a::SYNC_UNAVAILABLE
                    })),
                )
                .row(
                    t(a::REDUCE_MOTION),
                    Some(t(if model.sync {
                        a::REDUCE_MOTION_SYSTEM
                    } else {
                        a::REDUCE_MOTION_MANUAL
                    })),
                )
                .row(
                    t(a::STAY_INTERACTIVE),
                    Some(t(a::STAY_INTERACTIVE_DESCRIPTION)),
                );
        }
    }
}

// ---------------------------------------------------------------------------------------
// The state

/// What the search keeps: the query, what it found, the cards folded, the row on its way
/// to be shown and the row marked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub query: String,
    /// What the query finds, by tab, best first ([`refresh`]).
    pub results: Vec<TabMatches>,
    /// The cards folded (`expandedTabs`: every card opens when the query changes).
    pub folded: Vec<SettingsTab>,
    /// A row picked in the results, shown once its tab is open ([`take_reveal`]).
    pub pending: Option<Target>,
    /// The row marked, in the page's coordinates.
    pub mark: Option<Mark>,
    /// Counts the marks, so that an old one's end leaves a newer one.
    pub marks: u64,
    /// The row ↑ and ↓ chose, drawn as hovered, which Enter opens: its place among the rows
    /// of the open cards ([`State::rows`], #1279).
    pub selected: Option<usize>,
}

impl State {
    /// A query is typed: the navigation and the page show what it finds.
    #[must_use]
    pub fn active(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// The field holds anything, white space too: it shows "Clear search", and Escape empties
    /// it before it closes the settings.
    #[must_use]
    pub fn clearable(&self) -> bool {
        !self.query.is_empty()
    }

    /// The best row found: the first of the first card, which Enter in the field opens
    /// while no row is [selected](Self::selected).
    #[must_use]
    pub fn best(&self) -> Option<Target> {
        let found = self.results.first()?.found.first()?;
        Some(Target::of(&found.item))
    }

    /// The rows drawn in the results, in order: those of the cards not folded.
    pub fn rows(&self) -> impl Iterator<Item = &SearchItem> {
        self.results
            .iter()
            .filter(|found| !self.folded.contains(&found.tab))
            .flat_map(|found| found.found.iter().map(|matched| &matched.item))
    }

    /// The row Enter in the field opens: the one selected with ↑ and ↓, else the
    /// [best](Self::best).
    #[must_use]
    pub fn chosen(&self) -> Option<Target> {
        self.selected
            .and_then(|at| self.rows().nth(at))
            .map(Target::of)
            .or_else(|| self.best())
    }

    /// Moves the selection one row in `dir` among the rows drawn: ↓ from none is the first
    /// row, and it stops at either end.
    pub fn step(&mut self, dir: Dir) {
        let count = self.rows().count();
        self.selected = match (self.selected, dir) {
            _ if count == 0 => None,
            (None, Dir::Next) => Some(0),
            (None, Dir::Previous) => None,
            (Some(at), Dir::Next) => Some((at + 1).min(count - 1)),
            (Some(at), Dir::Previous) => Some(at.saturating_sub(1).min(count - 1)),
        };
    }
}

/// A row to show: its tab, the heading above it, its label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub tab: SettingsTab,
    pub section: Option<String>,
    pub label: String,
}

impl Target {
    /// The row `item` points at.
    #[must_use]
    pub fn of(item: &SearchItem) -> Self {
        Self {
            tab: item.tab,
            section: item.section.clone(),
            label: item.label.clone(),
        }
    }
}

/// A row found on the page: the scroll that brings it in, its bounds in the page's
/// content.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Located {
    pub tab: SettingsTab,
    pub offset: AbsoluteOffset,
    pub bounds: Rectangle,
}

/// The row marked after it was opened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub tab: SettingsTab,
    /// In the page's content.
    pub bounds: Rectangle,
    pub serial: u64,
}

/// What the user did with the search.
#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    /// The field's text changed.
    Query(String),
    /// "Clear search", or Escape with the field left.
    Clear,
    /// A card's header: fold it, or open it again.
    Toggle(SettingsTab),
    /// A row of the results: open its tab at it.
    Open(Target),
    /// The row is on the page and scrolled in: mark it.
    Located(Located),
    /// The mark's time is up.
    Unmark(u64),
    /// ↑ or ↓ in the field: the selection moves (#1279).
    Move(Dir),
}

/// What `query` finds in `app` now.
pub fn refresh(state: &mut State, app: &App) {
    state.results = if state.active() {
        settings_search::search(index(app), &state.query)
    } else {
        Vec::new()
    };
}

/// Empties the field: the navigation and the page are back.
pub fn clear(state: &mut State) {
    state.query.clear();
    state.results.clear();
    state.folded.clear();
    state.selected = None;
}

/// The tab changes: the field empties, the row waiting for its tab and the mark go (the
/// marks' count stays, so that an old mark's end leaves a newer one).
pub fn leave(state: &mut State) {
    clear(state);
    state.pending = None;
    state.mark = None;
}

/// Takes in a new snapshot: what was found follows the store (a tab listed or hidden, a row
/// shown); closing the settings empties the field (the marks' count stays, so that the end
/// of a mark from before the closing leaves a newer one).
pub fn sync(state: &mut State, app: &App) {
    if app.ui.settings.is_none() {
        *state = State {
            marks: state.marks,
            ..State::default()
        };
    } else if state.active() {
        refresh(state, app);
    }
}

/// The row picked in the results, once its tab is the one open; `None` before.
pub fn take_reveal(state: &mut State, app: &App) -> Option<Target> {
    let tab = state.pending.as_ref()?.tab;
    (app.ui.settings == Some(tab))
        .then(|| state.pending.take())
        .flatten()
}

/// What a message of the search asks the screen to do.
pub fn update(state: &mut State, message: Message, app: &App) -> super::Outcome {
    match message {
        Message::Query(query) => {
            state.query = query;
            state.folded.clear();
            state.selected = None;
            refresh(state, app);
            super::Outcome::None
        }
        Message::Clear => {
            clear(state);
            super::Outcome::None
        }
        Message::Toggle(tab) => {
            // The rows drawn change: the selection starts over.
            state.selected = None;
            if let Some(at) = state.folded.iter().position(|folded| *folded == tab) {
                state.folded.remove(at);
            } else {
                state.folded.push(tab);
            }
            super::Outcome::None
        }
        Message::Open(target) => {
            // A dirty profile form keeps the page and the query: the store's guard answers
            // the tab change (`checkUnsavedChanges` returns before the search empties).
            if flaxative_core::selectors::profile_edit::bar(app).is_some() {
                return super::update(super::Message::SelectTab(target.tab), app);
            }
            leave(state);
            if app.ui.settings == Some(target.tab) {
                return super::Outcome::Reveal(target);
            }
            let tab = target.tab;
            state.pending = Some(target);
            super::update(super::Message::SelectTab(tab), app)
        }
        Message::Located(located) => {
            if app.ui.settings != Some(located.tab) {
                return super::Outcome::None;
            }
            state.marks += 1;
            state.mark = Some(Mark {
                tab: located.tab,
                bounds: located.bounds,
                serial: state.marks,
            });
            super::Outcome::Later(
                Duration::from_secs(MARK_SECONDS),
                super::Message::Search(Message::Unmark(state.marks)),
            )
        }
        Message::Unmark(serial) => {
            if state.mark.is_some_and(|mark| mark.serial == serial) {
                state.mark = None;
            }
            super::Outcome::None
        }
        Message::Move(dir) => {
            state.step(dir);
            super::Outcome::None
        }
    }
}

// ---------------------------------------------------------------------------------------
// Finding the row on the page

/// The task that finds `target` on the page, scrolls it in and marks it.
pub fn reveal(target: Target) -> Task<Message> {
    iced::advanced::widget::operate(locate(target)).then(|located: Located| {
        Task::batch([
            iced::widget::operation::scroll_to(
                PAGE_ID,
                AbsoluteOffset {
                    x: None,
                    y: Some(located.offset.y),
                },
            ),
            Task::done(Message::Located(located)),
        ])
    })
}

/// How far above the row the page stops (`--spacing-6`).
const REVEAL_MARGIN: f32 = 24.0;

/// An operation that finds `target`'s label on the page ([`PAGE_ID`]): the first text that
/// is the label after the heading above it (or anywhere, without one, or when the heading
/// is not drawn). Nothing when the page does not draw it.
#[must_use]
pub fn locate(target: Target) -> impl Operation<Located> {
    struct Locate {
        target: Target,
        page: iced::widget::Id,
        /// The page's content bounds, once it is reached.
        content: Option<Rectangle>,
        under_heading: bool,
        found: Option<Rectangle>,
        fallback: Option<Rectangle>,
    }

    impl Operation<Located> for Locate {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<Located>)) {
            operate(self);
        }

        fn scrollable(
            &mut self,
            id: Option<&iced::widget::Id>,
            _bounds: Rectangle,
            content_bounds: Rectangle,
            _translation: Vector,
            _state: &mut dyn Scrollable,
        ) {
            if id == Some(&self.page) {
                self.content = Some(content_bounds);
            }
        }

        fn text(&mut self, _id: Option<&iced::widget::Id>, bounds: Rectangle, text: &str) {
            let Some(content) = self.content else {
                return;
            };
            if self.found.is_some() || !content.contains(bounds.center()) {
                return;
            }
            let is_label = text == self.target.label;
            if is_label && self.fallback.is_none() {
                self.fallback = Some(bounds);
            }
            match self.target.section.as_deref() {
                Some(section) if !self.under_heading => {
                    if text == section {
                        self.under_heading = true;
                        // A heading that is its own row.
                        if is_label {
                            self.found = Some(bounds);
                        }
                    }
                }
                _ if is_label => self.found = Some(bounds),
                _ => {}
            }
        }

        fn finish(&self) -> OperationOutcome<Located> {
            match (self.content, self.found.or(self.fallback)) {
                (Some(content), Some(bounds)) => {
                    let bounds = Rectangle {
                        x: bounds.x - content.x,
                        y: bounds.y - content.y,
                        ..bounds
                    };
                    OperationOutcome::Some(Located {
                        tab: self.target.tab,
                        offset: AbsoluteOffset {
                            x: 0.0,
                            y: (bounds.y - REVEAL_MARGIN).max(0.0),
                        },
                        bounds,
                    })
                }
                _ => OperationOutcome::None,
            }
        }
    }

    Locate {
        target,
        page: iced::widget::Id::new(PAGE_ID),
        content: None,
        under_heading: false,
        found: None,
        fallback: None,
    }
}

// ---------------------------------------------------------------------------------------
// The views

/// `.searchInput { min-height: 2.125rem; padding: 0.4375rem …; font-size: 0.8125rem;
/// line-height: 1.125rem }` (`SettingsSearch.module.css:13-21`), its 1 px border inside.
const FIELD_TEXT_SIZE: f32 = 13.0;
const FIELD_LINE_HEIGHT: f32 = 18.0;
const FIELD_PADDING_Y: f32 = 8.0;
/// `.input.hasLeftIcon { padding-inline-start: 2.25rem }`, `.input.hasRightElement
/// { padding-inline-end: 3rem }`, `.input { padding: … 1rem }` (`FormInput.module.css`).
const FIELD_PADDING_LEFT: f32 = 36.0;
const FIELD_PADDING_RIGHT: f32 = 16.0;
const FIELD_PADDING_RIGHT_CLEAR: f32 = 48.0;
/// `.leftIcon { inset-inline-start: 0.75rem }`, the glass 16 px.
const GLASS: f32 = 16.0;
const GLASS_LEFT: f32 = 12.0;
/// `.clearButton { width: 1.75rem; height: 1.75rem; border-radius: 0.375rem }`, the X 14 px,
/// `.rightElement { inset-inline-end: 0.5rem }`.
const CLEAR_BUTTON: f32 = 28.0;
const CLEAR_GLYPH: f32 = 14.0;
const CLEAR_RIGHT: f32 = 8.0;
/// `.searchContainer { margin-bottom: 0.625rem }` (`DesktopSettingsView.module.css:3-6`).
const FIELD_MARGIN_BOTTOM: f32 = 10.0;
/// `--settings-control-radius`.
const RADIUS: f32 = 8.0;

/// The field at the top of the navigation, as the navigation's header, holding `state`'s
/// query. Enter opens the row ↑ and ↓ selected, else the best row found ([`State::chosen`];
/// a Flaxative addition: the original's results are reached with Tab, which this client's
/// buttons do not take).
pub fn field<'a>(state: &State) -> Element<'a, super::Message> {
    let search = |message| super::Message::Search(message);
    let query = state.query.as_str();
    let clearable = state.clearable();
    let input = text_input(t(PLACEHOLDER), query)
        .id(INPUT_ID)
        .on_input(move |query| search(Message::Query(query)))
        .on_submit_maybe(state.chosen().map(|row| search(Message::Open(row))))
        .size(FIELD_TEXT_SIZE)
        .line_height(Pixels(FIELD_LINE_HEIGHT))
        .padding(Padding {
            top: FIELD_PADDING_Y,
            bottom: FIELD_PADDING_Y,
            left: FIELD_PADDING_LEFT,
            right: if clearable {
                FIELD_PADDING_RIGHT_CLEAR
            } else {
                FIELD_PADDING_RIGHT
            },
        })
        .style(field_style);
    let glass = container(
        svg(icons::svg(IconName::MagnifyingGlass))
            .width(GLASS)
            .height(GLASS)
            .style(|theme: &Theme, _| svg::Style {
                color: Some(theme.colors().text_tertiary),
            }),
    )
    .padding(Padding {
        left: GLASS_LEFT,
        ..Padding::ZERO
    })
    .height(Fill)
    .center_y(Fill);
    let clear = clearable.then(|| {
        container(
            row![
                space().width(Fill),
                button(
                    container(
                        svg(icons::svg(IconName::X))
                            .width(CLEAR_GLYPH)
                            .height(CLEAR_GLYPH)
                            .style(|theme: &Theme, status| svg::Style {
                                color: Some(if status == svg::Status::Hovered {
                                    theme.colors().text_primary
                                } else {
                                    theme.colors().text_tertiary
                                }),
                            }),
                    )
                    .center(Fill),
                )
                .width(CLEAR_BUTTON)
                .height(CLEAR_BUTTON)
                .padding(0)
                .on_press(search(Message::Clear))
                .style(clear_style),
            ]
            .align_y(Center),
        )
        .padding(Padding {
            right: CLEAR_RIGHT,
            ..Padding::ZERO
        })
        .height(Fill)
        .center_y(Fill)
    });
    container(stack![input, glass].push(clear))
        .padding(Padding {
            bottom: FIELD_MARGIN_BOTTOM,
            ..Padding::ZERO
        })
        .into()
}

/// `.searchInput`: `--settings-surface-background` with `--settings-border-color`, the
/// focus colour once it has the keyboard.
fn field_style(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let colors = theme.colors();
    let border_color = match status {
        text_input::Status::Focused { .. } => colors.background_modifier_accent_focus,
        _ => colors.background_modifier_accent,
    };
    text_input::Style {
        background: palette::form_surface(theme).into(),
        border: Border {
            color: border_color,
            width: 1.0,
            radius: RADIUS.into(),
        },
        icon: colors.text_tertiary,
        placeholder: colors.text_tertiary_muted,
        value: colors.text_primary,
        selection: colors.text_selection,
    }
}

/// `.clearButton`, `:hover` with `--settings-hover-background`.
fn clear_style(theme: &Theme, status: button::Status) -> button::Style {
    let colors = theme.colors();
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: hovered.then(|| colors.background_modifier_hover.into()),
        border: Border {
            color: if hovered {
                palette::mix(
                    colors.text_tertiary,
                    colors.background_modifier_accent,
                    72.0,
                )
            } else {
                iced::Color::TRANSPARENT
            },
            width: 1.0,
            radius: 6.0.into(),
        },
        ..button::Style::default()
    }
}

/// The navigation's list while searching: only the tabs with a match, "No settings found"
/// when none has.
#[must_use]
pub fn filter_nav(groups: &[super::NavGroup], state: &State) -> Vec<super::NavGroup> {
    let mut groups = groups.to_vec();
    for group in &mut groups {
        group
            .items
            .retain(|item| state.results.iter().any(|found| found.tab == item.tab));
    }
    groups.retain(|group| !group.items.is_empty());
    groups
}

/// `.noResults { padding: 1rem 0.5rem; text-align: center; font-size: 0.875rem;
/// line-height: 1.25rem; color: var(--text-tertiary) }`.
pub fn nav_no_results<'a>() -> Element<'a, super::Message> {
    container(
        text(t(NO_SETTINGS_FOUND))
            .size(14)
            .line_height(Pixels(20.0))
            .style(palette::text::muted),
    )
    .padding([16, 8])
    .center_x(Fill)
    .into()
}

/// `AllSettingsRenderer.module.css`: the results' metrics.
const CARD_PADDING: Padding = Padding {
    top: 8.0,
    right: 12.0,
    bottom: 8.0,
    left: 12.0,
};
const CARD_TITLE_SIZE: f32 = 16.0;
const CARD_TITLE_LINE_HEIGHT: f32 = 24.0;
const SMALL_SIZE: f32 = 12.0;
const CHIP_PADDING: Padding = Padding {
    top: 4.0,
    right: 8.0,
    bottom: 4.0,
    left: 8.0,
};
const CARET: f32 = 16.0;
/// `.matchedItemsPreview { margin-top: var(--spacing-3); gap: var(--spacing-1-5) }`.
const CHIPS_GAP: f32 = 6.0;
/// How many matches a card names (`matchedItems.slice(0, 3)`).
const CHIPS: usize = 3;
/// `.emptyState { min-height: 8rem }`, its title 1.125rem / 1.75rem.
const EMPTY_MIN_HEIGHT: f32 = 128.0;
const EMPTY_TITLE_SIZE: f32 = 18.0;
const EMPTY_TITLE_LINE_HEIGHT: f32 = 28.0;
/// A row of an open card: its label 14 px, its section 12 px under it.
const ROW_LABEL_SIZE: f32 = 14.0;

/// The page while searching: "Found …", then a card per tab; the empty state with no
/// match.
pub fn results<'a>(state: &State) -> Element<'a, super::Message> {
    let spacing = DARK.spacing;
    if state.results.is_empty() {
        return container(
            column![
                text(t(NO_SETTINGS_FOUND))
                    .size(EMPTY_TITLE_SIZE)
                    .line_height(Pixels(EMPTY_TITLE_LINE_HEIGHT))
                    .font(FONT_SANS_SEMIBOLD),
                crate::theme::fonts::centre_lines(
                    text(t(TRY_SEARCHING))
                        .size(14)
                        .line_height(1.5)
                        .style(palette::text::secondary)
                ),
            ]
            .spacing(spacing.s2)
            .align_x(Center)
            .max_width(320),
        )
        .center_x(Fill)
        .center_y(EMPTY_MIN_HEIGHT)
        .padding([spacing.s4, 0.0])
        .into();
    }
    let total: usize = state.results.iter().map(|tab| tab.found.len()).sum();
    let header = container(
        text(found_line(total, state.results.len()))
            .size(14)
            .style(palette::text::secondary),
    )
    .padding(Padding {
        top: spacing.s2,
        bottom: spacing.s3,
        ..Padding::ZERO
    })
    .width(Fill);
    let mut list = Column::new()
        .push(column![header, super::border()])
        .spacing(spacing.s4);
    // The selected row's place among the rows drawn, counted down card by card.
    let mut selected = state.selected;
    for found in &state.results {
        let open = !state.folded.contains(&found.tab);
        let here = selected.filter(|at| open && *at < found.found.len());
        list = list.push(card(found, open, here));
        if open {
            selected = selected.and_then(|at| at.checked_sub(found.found.len()));
        }
    }
    container(list)
        .padding(Padding {
            top: spacing.s6,
            bottom: spacing.s6,
            ..Padding::ZERO
        })
        .into()
}

/// `.settingsSection`: the header button (the tab's name, its count, the caret, its first
/// matches), then, open, its rows.
/// `selected`: the row of the card selected with ↑ and ↓, drawn as hovered.
fn card<'a>(
    found: &TabMatches,
    open: bool,
    selected: Option<usize>,
) -> Element<'a, super::Message> {
    let spacing = DARK.spacing;
    let tab = found.tab;
    let count = container(
        text(match_count(found.found.len()))
            .size(SMALL_SIZE)
            .font(FONT_SANS_MEDIUM)
            .style(palette::text::secondary),
    )
    .padding(CHIP_PADDING)
    .style(|theme: &Theme| {
        let colors = theme.colors();
        container::Style {
            background: Some(colors.background_modifier_hover.into()),
            border: Border {
                color: colors.background_modifier_accent,
                width: 1.0,
                radius: 999.0.into(),
            },
            ..container::Style::default()
        }
    });
    let caret = svg(icons::svg(if open {
        IconName::CaretDown
    } else {
        IconName::CaretRight
    }))
    .width(CARET)
    .height(CARET)
    .style(palette::svg::icon_muted);
    let title = row![
        text(tab.label())
            .size(CARD_TITLE_SIZE)
            .line_height(Pixels(CARD_TITLE_LINE_HEIGHT))
            .font(FONT_SANS_SEMIBOLD)
            .width(Fill),
        count,
        caret,
    ]
    .spacing(spacing.s3)
    .align_y(Center);
    let mut chips = Row::new().spacing(CHIPS_GAP).align_y(Center);
    for item in found.found.iter().take(CHIPS) {
        chips = chips.push(
            container(
                text(item.item.label.clone())
                    .size(SMALL_SIZE)
                    .font(FONT_SANS_MEDIUM)
                    .wrapping(Wrapping::None),
            )
            .padding(CHIP_PADDING)
            .style(|theme: &Theme| {
                let colors = theme.colors();
                container::Style {
                    background: Some(colors.background_modifier_selected.into()),
                    border: Border {
                        color: palette::mix(
                            colors.text_tertiary,
                            colors.background_modifier_accent,
                            72.0,
                        ),
                        width: 1.0,
                        radius: 6.0.into(),
                    },
                    ..container::Style::default()
                }
            }),
        );
    }
    if found.found.len() > CHIPS {
        chips = chips.push(
            text(format!("+{}", found.found.len() - CHIPS))
                .size(SMALL_SIZE)
                .style(palette::text::muted),
        );
    }
    let header = button(column![title, chips.wrap()].spacing(spacing.s3))
        .width(Fill)
        .padding(CARD_PADDING)
        .on_press(super::Message::Search(Message::Toggle(tab)))
        .style(card_style);
    let mut content = Column::new().push(header);
    if open {
        let mut rows = Column::new().spacing(spacing.s1);
        for (at, item) in found.found.iter().enumerate() {
            rows = rows.push(result_row(&item.item, selected == Some(at)));
        }
        content = content.push(container(rows).padding([spacing.s4, 0.0]));
    }
    content.into()
}

/// `.sectionHeader`: `--settings-surface-background` in its border, the hover colours.
fn card_style(theme: &Theme, status: button::Status) -> button::Style {
    let colors = theme.colors();
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: Some(if hovered {
            colors.background_modifier_hover.into()
        } else {
            palette::form_surface(theme).into()
        }),
        text_color: colors.text_primary,
        border: Border {
            color: if hovered {
                palette::mix(
                    colors.text_tertiary,
                    colors.background_modifier_accent,
                    72.0,
                )
            } else {
                colors.background_modifier_accent
            },
            width: 1.0,
            radius: RADIUS.into(),
        },
        ..button::Style::default()
    }
}

/// A row found: its label, the heading it is under below it; a click opens it. `selected`
/// (with ↑ and ↓) draws it as hovered.
fn result_row<'a>(item: &SearchItem, selected: bool) -> Element<'a, super::Message> {
    let mut lines = column![
        text(item.label.clone())
            .size(ROW_LABEL_SIZE)
            .line_height(Pixels(20.0))
            .font(FONT_SANS_MEDIUM)
    ]
    .spacing(2);
    // The tab's own row has no heading; a heading that is the row says nothing more.
    if let Some(section) = item
        .section
        .as_deref()
        .filter(|section| *section != item.label)
    {
        lines = lines.push(
            text(section.to_owned())
                .size(SMALL_SIZE)
                .line_height(Pixels(16.0))
                .style(palette::text::secondary),
        );
    }
    button(lines)
        .width(Fill)
        .padding([6, 12])
        .on_press(super::Message::Search(Message::Open(Target::of(item))))
        .style(move |theme: &Theme, status| {
            let colors = theme.colors();
            let hovered =
                selected || matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hovered.then(|| colors.background_modifier_hover.into()),
                text_color: colors.text_primary,
                border: border::rounded(RADIUS),
                ..button::Style::default()
            }
        })
        .into()
}

/// `content` (the page's) with the mark over the row opened from the results, while it
/// lasts. The page is in the same stack with and without a mark (an empty layer then), so
/// that the widget tree keeps its shape and the page's widgets their state (focus, an open
/// menu) when the mark starts and when it ends.
pub fn mark_over<'a>(
    content: Element<'a, super::Message>,
    mark: Option<Mark>,
) -> Element<'a, super::Message> {
    let Some(mark) = mark else {
        let none = container(space()).width(0.0).height(0.0);
        return stack![content, pin(none)].into();
    };
    // Around the label, as far as the page's column reaches.
    let pad = 6.0;
    let bounds = mark.bounds;
    let highlight = container(space())
        .width(bounds.width + 2.0 * pad)
        .height(bounds.height + 2.0 * pad)
        .style(|theme: &Theme| {
            let colors = theme.colors();
            container::Style {
                background: Some(
                    iced::Color {
                        a: 0.16,
                        ..colors.brand_primary
                    }
                    .into(),
                ),
                border: Border {
                    color: colors.brand_primary_light,
                    width: 1.0,
                    radius: RADIUS.into(),
                },
                ..container::Style::default()
            }
        });
    stack![content, pin(highlight).x(bounds.x - pad).y(bounds.y - pad)].into()
}
