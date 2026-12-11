//! Member cosmetics as the views show them (Member cosmetics plan, Task 22; spec §5.8, §5.9):
//! what a member-list row draws ([`RowCosmetics`], filled by
//! [`member_list`](super::members::member_list)), the banner and font pickers
//! ([`picker_banners`], [`picker_fonts`]), the community "Banners" tab ([`banners_tab`]) and
//! the community's blocked banners ([`blocked_banners`]).
//!
//! Everything waits for the capability: while
//! [`App::cosmetics_supported`](crate::App::cosmetics_supported) is `false` a row carries no
//! cosmetics and the pickers and the tab are empty, so nothing here can make a view fetch a
//! banner or a font from a server that does not advertise them. Every URL is built from the
//! account's own media endpoint ([`media_urls`](crate::media_urls)); a part whose URL cannot be
//! built is left out.
//!
//! No payload names the community a member's banner comes from, and these models do not
//! either: a row knows only the banner's pictures, the picker names a community only for the
//! user's own communities, and a banner's `worn_by` count is shown only in the tab of a
//! community the user is in.

use flaxative_i18n::{msg, t};
use fluxer_proto::models::{
    CatalogueLimits, CosmeticFont, FlagCode, FontFormat, MemberCosmetics, NameFontRef, Nameplate,
    NameplateRef, Patch, PersonalLimits, PersonalNameplate, PresetCode,
};
use fluxer_proto::{Endpoints, Snowflake};
use url::Url;

use crate::app::App;
use crate::cosmetics::CosmeticsError;
use crate::media_urls::{
    NAMEPLATE_STORED_WIDTH, cosmetic_font, nameplate_animated, nameplate_still,
};
use crate::session::Auth;

/// The size a banner is asked for above a scale factor of 1, in physical pixels: the stored
/// width (spec §5.2; the media proxy never serves more), so the budget of spec §7 (≤ 40
/// stills, ≤ 13 MB) holds at 2x. [`RowBanner::still`] and [`RowBanner::animated`] are at
/// this size.
pub const BANNER_REQUEST_SIZE: u32 = NAMEPLATE_STORED_WIDTH as u32;
/// The size a banner is asked for at a scale factor of 1 (spec §7: decode at display size,
/// 320×64, and the hover animation at 1x height): [`RowBanner::still_1x`] and
/// [`RowBanner::animated_1x`].
pub const BANNER_REQUEST_SIZE_1X: u32 = BANNER_REQUEST_SIZE / 2;

/// The name of the font choice that removes the member's font, and of the "None" banner
/// section and item (spec §5.8; the plan's strings).
pub const DEFAULT_FONT_NAME: &str = msg!("Default");
/// See [`DEFAULT_FONT_NAME`].
pub const NO_BANNER_NAME: &str = msg!("None");

/// What a member-list row draws for a member's cosmetics (spec §5.9). `None` on the row when
/// the member wears nothing usable, when "Show member name styles" is off, or when the
/// account's server has no member cosmetics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowCosmetics {
    /// The banner behind the row.
    pub banner: Option<RowBanner>,
    /// The font of the member's name.
    pub font: Option<RowFont>,
    /// The flag the member wears (flag banners, #1528): drawn behind the row **instead of**
    /// [`banner`](Self::banner) when the view has art for it; the banner stays as the
    /// fallback for a code without art. `None` unless the account shows flag banners
    /// ([`App::flag_banners_shown`]).
    pub flag: Option<FlagCode>,
    /// The built-in banner the member wears (preset banners spec §7.1): drawn behind the row
    /// when there is no flag to draw and the view has a recipe for the code; the banner
    /// stays as the fallback for a code without one. `None` unless the account shows preset
    /// banners ([`App::preset_banners_shown`]).
    pub preset: Option<PresetCode>,
}

impl RowCosmetics {
    /// What the row draws first, by the precedence of preset banners spec §7.1: the flag,
    /// else the preset, else ([`FirstChoice::None`]) the picture banner. Each part is here
    /// only while its feature is shown, so a flag not shown yields to the preset. The server
    /// never sends both; this only settles a payload that does. Whether the view has the
    /// flag's art or the preset's recipe is the view's to check: without them it draws the
    /// picture banner.
    #[must_use]
    pub fn first_choice(&self) -> FirstChoice {
        match (self.flag, self.preset) {
            (Some(flag), _) => FirstChoice::Flag(flag),
            (None, Some(preset)) => FirstChoice::Preset(preset),
            (None, None) => FirstChoice::None,
        }
    }
}

/// The one first choice a member wears (preset banners spec §7.2): a flag, a built-in banner,
/// their own banner, or none of them (the community slot's picture banner shows, if any).
/// Its `Debug` names the kind only.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum FirstChoice {
    #[default]
    None,
    Flag(FlagCode),
    Preset(PresetCode),
    OwnBanner,
}

impl std::fmt::Debug for FirstChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::None => "None",
            Self::Flag(_) => "Flag(..)",
            Self::Preset(_) => "Preset(..)",
            Self::OwnBanner => "OwnBanner",
        })
    }
}

/// A banner's pictures on the account's media host, at the two sizes a view decodes (spec
/// §7): [`BANNER_REQUEST_SIZE_1X`] for a scale factor of 1, [`BANNER_REQUEST_SIZE`] above it.
/// A view picks with [`RowBanner::still_at`] and [`RowBanner::animated_at`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowBanner {
    /// The still frame, drawn by default, at [`BANNER_REQUEST_SIZE`].
    pub still: Url,
    /// The animation, played only while the row is hovered, at [`BANNER_REQUEST_SIZE`];
    /// `None` for a still banner.
    pub animated: Option<Url>,
    /// [`still`](Self::still) at [`BANNER_REQUEST_SIZE_1X`].
    pub still_1x: Url,
    /// [`animated`](Self::animated) at [`BANNER_REQUEST_SIZE_1X`].
    pub animated_1x: Option<Url>,
}

impl RowBanner {
    /// Whether a window at `scale_factor` takes the 1x pictures: at 1 (or below) the row is
    /// 320 physical pixels wide at most; any larger factor takes the stored width.
    fn one_x(scale_factor: f32) -> bool {
        scale_factor <= 1.0
    }

    /// The still frame to decode at `scale_factor`.
    #[must_use]
    pub fn still_at(&self, scale_factor: f32) -> &Url {
        if Self::one_x(scale_factor) {
            &self.still_1x
        } else {
            &self.still
        }
    }

    /// The animation to decode at `scale_factor`; `None` for a still banner.
    #[must_use]
    pub fn animated_at(&self, scale_factor: f32) -> Option<&Url> {
        if Self::one_x(scale_factor) {
            self.animated_1x.as_ref()
        } else {
            self.animated.as_ref()
        }
    }
}

/// A member's name font: the file to fetch and the family to register it under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowFont {
    /// The family name the server read from the file.
    pub family: String,
    /// `{media}/cosmetic-fonts/{id}/{hash}.{ttf|otf}`.
    pub url: Url,
    /// The file's asset hash, as the server sent it.
    pub hash: String,
    pub format: FontFormat,
}

/// One section of the banner picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerSection {
    pub title: PickerTitle,
    pub items: Vec<PickerItem>,
}

/// The heading of a [`PickerSection`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PickerTitle {
    /// "None": the one item that removes the banner.
    None,
    /// "Instance": the instance catalogue's banners.
    Instance,
    /// One of the user's communities, by its name.
    Community { guild: Snowflake, name: String },
}

/// One choice of the banner picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerItem {
    /// The banner; `None` for the "None" item.
    pub id: Option<Snowflake>,
    /// The banner's name, or "None".
    pub name: String,
    /// Its pictures; `None` for the "None" item, or when they cannot be built.
    pub banner: Option<RowBanner>,
    /// Whether the user wears it in the community the picker opened for ("None" when they
    /// wear no banner there).
    pub selected: bool,
}

/// One choice of the font picker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontOption {
    /// The font; `None` for "Default".
    pub id: Option<Snowflake>,
    /// The name shown in the picker, or "Default".
    pub display_name: String,
    /// The licence and attribution ("OFL-1.1 · The authors"); empty for "Default".
    pub licence_line: String,
    /// The font to draw the option in (the user's name in that font, spec §5.8); `None` for
    /// "Default", or when its URL cannot be built.
    pub font: Option<RowFont>,
}

/// The community settings "Banners" tab (spec §5.8).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BannersTab {
    /// The community's banners, in the server's order.
    pub rows: Vec<BannerRow>,
    /// How many banners the community has.
    pub count: u32,
    /// How many it may have, as far as the client knows: `max_guild_nameplates`, the instance
    /// default of the catalogue. Advisory only: the server works the catalogue's limit out
    /// without the community's features, while the upload route applies the community's own
    /// (a limit rule tied to a community feature can raise it), and the client cannot work
    /// that guild-scoped limit out itself. The server answers `MAX_GUILD_NAMEPLATES` when full.
    pub limit: u32,
    /// Whether the user may upload one: `CREATE_EXPRESSIONS`, the server's own check. Not
    /// tied to [`limit`](Self::limit) (see there).
    pub can_upload: bool,
}

/// One banner of the [`BannersTab`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BannerRow {
    pub id: Snowflake,
    pub name: String,
    /// Its pictures; `None` when they cannot be built.
    pub banner: Option<RowBanner>,
    /// Who uploaded it, by user id, when the server said.
    pub creator: Option<Snowflake>,
    /// What to call the uploader: their name in this community, else their own.
    pub creator_name: Option<String>,
    /// How many memberships wear it. Only for a community the user is in (the server sends
    /// it to its members and admins only).
    pub worn_by: Option<u32>,
}

/// The account's media endpoints while logged in.
fn endpoints(app: &App) -> Option<&Endpoints> {
    match &app.session.auth {
        Auth::LoggedIn { endpoints, .. } => Some(endpoints),
        _ => None,
    }
}

/// "Show member name styles" (Accessibility; plan Task 23): on until the settings arrive.
fn name_styles_shown(app: &App) -> bool {
    app.machine
        .settings
        .as_ref()
        .is_none_or(|settings| settings.accessibility.show_member_name_styles)
}

/// The pictures a row (or the picker's sample rows) asks for of `plate`, on `endpoints`.
#[must_use]
pub fn row_banner(endpoints: &Endpoints, plate: &NameplateRef) -> Option<RowBanner> {
    Some(RowBanner {
        still: nameplate_still(endpoints, plate, BANNER_REQUEST_SIZE)?,
        animated: nameplate_animated(endpoints, plate, BANNER_REQUEST_SIZE),
        still_1x: nameplate_still(endpoints, plate, BANNER_REQUEST_SIZE_1X)?,
        animated_1x: nameplate_animated(endpoints, plate, BANNER_REQUEST_SIZE_1X),
    })
}

fn row_font(endpoints: &Endpoints, font: &NameFontRef) -> Option<RowFont> {
    Some(RowFont {
        family: font.family.as_str().to_owned(),
        url: cosmetic_font(endpoints, font)?,
        hash: font.asset.as_str().to_owned(),
        format: font.format,
    })
}

/// What a member-list row draws for a member wearing `cosmetics`. `None` when they wear
/// nothing usable, when "Show member name styles" is off, or when the account's server has
/// no member cosmetics. A flag is kept only while the account shows flag banners
/// ([`App::flag_banners_shown`]), a preset only while it shows preset banners
/// ([`App::preset_banners_shown`]): a payload's flag or preset is otherwise ignored, as on
/// today's client.
#[must_use]
pub fn row_cosmetics(app: &App, cosmetics: Option<&MemberCosmetics>) -> Option<RowCosmetics> {
    if !app.cosmetics_supported() || !name_styles_shown(app) {
        return None;
    }
    let cosmetics = cosmetics?;
    let endpoints = endpoints(app)?;
    let row = RowCosmetics {
        banner: cosmetics
            .nameplate
            .as_ref()
            .and_then(|plate| row_banner(endpoints, plate)),
        font: cosmetics
            .name_font
            .as_ref()
            .and_then(|font| row_font(endpoints, font)),
        flag: cosmetics.flag.filter(|_| app.flag_banners_shown()),
        preset: cosmetics.preset.filter(|_| app.preset_banners_shown()),
    };
    (row.banner.is_some() || row.font.is_some() || row.flag.is_some() || row.preset.is_some())
        .then_some(row)
}

/// The community or instance banner the user chose in `guild` (the community slot):
/// `Some(None)` for none, `None` when not known. A personal banner is never a tile: where the
/// member object shows one, the store's `GET …/members/@me/cosmetics` answer says which tile
/// is the fallback (personal name banners client plan, Task 4).
fn worn_banner(app: &App, guild: Snowflake) -> Option<Option<Snowflake>> {
    community_choice(app, guild)
}

/// New string (cosmetics re-check, finding 7): the name of a banner whose own name has
/// nothing printable, or that no list names (the Moderation page's blocked list).
pub const UNKNOWN_BANNER: &str = msg!("Unknown banner");

/// `plate`'s name as shown: [`UNKNOWN_BANNER`] when it is blank (the server's text has already
/// been through `server_text`, so a name of only unprintable characters is empty here).
fn shown_name(plate: &Nameplate) -> String {
    if plate.name.trim().is_empty() {
        t(UNKNOWN_BANNER).to_owned()
    } else {
        plate.name.clone()
    }
}

fn picker_item(
    endpoints: &Endpoints,
    plate: &Nameplate,
    worn: Option<Option<Snowflake>>,
) -> PickerItem {
    PickerItem {
        id: Some(plate.id),
        name: shown_name(plate),
        banner: row_banner(endpoints, &NameplateRef::from(plate)),
        selected: worn == Some(Some(plate.id)),
    }
}

/// The banner picker of `guild` (spec §5.8): "None", then "Instance" (when the catalogue has
/// banners), then one section per community of the user that has banners, in rail order,
/// like the external emoji picker. Only the user's own communities get a section, whatever
/// lists the store holds. Empty while the account's server has no member cosmetics.
#[must_use]
pub fn picker_banners(app: &App, guild: Snowflake) -> Vec<PickerSection> {
    if !app.cosmetics_supported() {
        return Vec::new();
    }
    let Some(endpoints) = endpoints(app) else {
        return Vec::new();
    };
    let worn = worn_banner(app, guild);
    let mut sections = vec![PickerSection {
        title: PickerTitle::None,
        items: vec![PickerItem {
            id: None,
            name: t(NO_BANNER_NAME).to_owned(),
            banner: None,
            selected: worn == Some(None),
        }],
    }];
    if let Some(catalogue) = app.cosmetics.catalogue.loaded() {
        let items: Vec<PickerItem> = catalogue
            .nameplates
            .iter()
            .map(|plate| picker_item(endpoints, plate, worn))
            .collect();
        if !items.is_empty() {
            sections.push(PickerSection {
                title: PickerTitle::Instance,
                items,
            });
        }
    }
    for community in super::sidebar::guild_order(app) {
        let Some(record) = app.guilds.by_id.get(&community) else {
            continue;
        };
        if record.unavailable {
            continue;
        }
        let Some(list) = app
            .cosmetics
            .guild_lists
            .get(&community)
            .and_then(crate::cosmetics::GuildNameplates::nameplates)
        else {
            continue;
        };
        if list.is_empty() {
            continue;
        }
        sections.push(PickerSection {
            title: PickerTitle::Community {
                guild: community,
                name: record.guild.name.clone(),
            },
            items: list
                .iter()
                .map(|plate| picker_item(endpoints, plate, worn))
                .collect(),
        });
    }
    sections
}

/// "OFL-1.1 · The authors": the parts the server gave, in that order.
fn licence_line(font: &CosmeticFont) -> String {
    [font.licence.trim(), font.attribution.trim()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The font picker (spec §5.8): "Default" first, then the instance fonts in the catalogue's
/// order, each with its licence line. Empty while the account's server has no member
/// cosmetics.
#[must_use]
pub fn picker_fonts(app: &App) -> Vec<FontOption> {
    if !app.cosmetics_supported() {
        return Vec::new();
    }
    let mut options = vec![FontOption {
        id: None,
        display_name: t(DEFAULT_FONT_NAME).to_owned(),
        licence_line: String::new(),
        font: None,
    }];
    let endpoints = endpoints(app);
    if let Some(catalogue) = app.cosmetics.catalogue.loaded() {
        options.extend(catalogue.fonts.iter().map(|font| {
            let reference = NameFontRef {
                id: font.id,
                asset: font.asset.clone(),
                format: font.format,
                family: font.family.clone(),
            };
            FontOption {
                id: Some(font.id),
                display_name: font.display_name.clone(),
                licence_line: licence_line(font),
                font: endpoints.and_then(|endpoints| row_font(endpoints, &reference)),
            }
        }));
    }
    options
}

/// The uploader of a community banner, as the tab names them.
fn creator_name(app: &App, guild: Snowflake, plate: &Nameplate) -> Option<String> {
    let user = plate.user.as_ref()?;
    let known = app.users.get(user.id).is_some()
        || app
            .guilds
            .by_id
            .get(&guild)
            .is_some_and(|record| record.members.contains_key(&user.id));
    if known {
        return Some(super::members::display_name(app, user.id, Some(guild)));
    }
    [user.global_name.as_deref(), Some(user.username.as_str())]
        .into_iter()
        .flatten()
        .find(|name| !name.is_empty())
        .map(str::to_owned)
}

/// The community settings "Banners" tab of `guild` (spec §5.8): its banners as the store
/// last heard them, the count against the limit, and whether the user may upload. Empty
/// for a community the user is not in, and while the account's server has no member
/// cosmetics.
#[must_use]
pub fn banners_tab(app: &App, guild: Snowflake) -> BannersTab {
    let limit = app
        .cosmetics
        .catalogue
        .loaded()
        .map_or(CatalogueLimits::DEFAULT_MAX_GUILD_NAMEPLATES, |catalogue| {
            catalogue.limits.max_guild_nameplates
        });
    let empty = BannersTab {
        limit,
        ..BannersTab::default()
    };
    if !app.cosmetics_supported() || !app.guilds.by_id.contains_key(&guild) {
        return empty;
    }
    if app.session.user().is_none() {
        return empty;
    }
    let endpoints = endpoints(app);
    let rows: Vec<BannerRow> = app
        .cosmetics
        .guild_lists
        .get(&guild)
        .and_then(crate::cosmetics::GuildNameplates::nameplates)
        .unwrap_or_default()
        .iter()
        .map(|plate| BannerRow {
            id: plate.id,
            name: shown_name(plate),
            banner: endpoints
                .and_then(|endpoints| row_banner(endpoints, &NameplateRef::from(plate))),
            creator: plate.user.as_ref().map(|user| user.id),
            creator_name: creator_name(app, guild, plate),
            // A count is the source community's own business: only for its banners.
            worn_by: plate.worn_by.filter(|_| plate.guild_id == Some(guild)),
        })
        .collect();
    let count = u32::try_from(rows.len()).unwrap_or(u32::MAX);
    // The one rule for uploading, shared with the action that sends it (Task 21).
    let may_create = crate::cosmetics::permissions::can_upload(app, guild);
    BannersTab {
        rows,
        count,
        limit,
        can_upload: may_create,
    }
}

/// The banners from other communities that `guild` blocks ("Banners from other communities"
/// under Moderation, spec §5.8), sorted, as the store last heard them. Empty for a community
/// the user is not in, and while the account's server has no member cosmetics.
#[must_use]
pub fn blocked_banners(app: &App, guild: Snowflake) -> Vec<Snowflake> {
    if !app.cosmetics_supported() || !app.guilds.by_id.contains_key(&guild) {
        return Vec::new();
    }
    let mut ids = app
        .cosmetics
        .blocklists
        .get(&guild)
        .cloned()
        .unwrap_or_default();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// The title of the banner tiles while the user wears their own banner here (spec §8.1, word
/// for word): the tiles then choose the fallback.
pub const NAME_BANNER_FALLBACK: &str = msg!("Name banner — shown here when your own banner isn't");

/// The picker's draft as the selectors read it: what was clicked and not yet saved. `None`
/// is untouched (what the user chose shows).
///
/// The first choice is one of a flag, a built-in banner and the user's own banner (preset
/// banners spec §7.2): [`pick_flag`](Self::pick_flag), [`pick_preset`](Self::pick_preset) and
/// [`wear_here`](Self::wear_here) keep it so, and [`first_choice_patches`] says what a save
/// of the draft sends for the first two.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PickerDraft {
    /// The community slot's tile; `Some(None)` is "None".
    pub banner: Option<Option<Snowflake>>,
    /// "Wear it here".
    pub personal: Option<bool>,
    /// The "Flag" choice; `Some(None)` is "Remove flag" (or a flag taken off by another first
    /// choice).
    pub flag: Option<Option<FlagCode>>,
    /// The "Built-in banners" choice; `Some(None)` is "Remove built-in banner" (or a preset
    /// taken off by another first choice).
    pub preset: Option<Option<PresetCode>>,
}

impl PickerDraft {
    /// The first choice the draft picked: a flag, a preset, the user's own banner ("Wear it
    /// here" on), or [`FirstChoice::None`] when it picked none of them (untouched, or every
    /// one taken off). What the user wears shows where the draft is untouched.
    #[must_use]
    pub fn first_choice(&self) -> FirstChoice {
        if let Some(Some(flag)) = self.flag {
            FirstChoice::Flag(flag)
        } else if let Some(Some(preset)) = self.preset {
            FirstChoice::Preset(preset)
        } else if self.personal == Some(true) {
            FirstChoice::OwnBanner
        } else {
            FirstChoice::None
        }
    }

    /// A built-in banner, or `None` for "Remove built-in banner". Picking one takes the flag
    /// off and turns "Wear it here" off (preset banners spec §7.2).
    pub fn pick_preset(&mut self, code: Option<PresetCode>) {
        self.preset = Some(code);
        if code.is_some() {
            self.flag = Some(None);
            self.personal = Some(false);
        }
    }

    /// A flag, or `None` for "Remove flag". Picking one takes the built-in banner off and
    /// turns "Wear it here" off.
    pub fn pick_flag(&mut self, code: Option<FlagCode>) {
        self.flag = Some(code);
        if code.is_some() {
            self.preset = Some(None);
            self.personal = Some(false);
        }
    }

    /// "Wear it here". Turning it on takes the flag and the built-in banner off.
    pub fn wear_here(&mut self, on: bool) {
        self.personal = Some(on);
        if on {
            self.flag = Some(None);
            self.preset = Some(None);
        }
    }
}

/// The built-in banner the user wears in `guild` (preset banners spec §7.2), as the store
/// knows it: their own choice there when the store has heard it (`GET …/members/@me/cosmetics`,
/// which also knows a preset that is not displayed), else what their member object shows.
/// `None` without the capability ([`App::preset_banners_shown`]), on the Profile card
/// (`guild` `None`), or when none.
#[must_use]
pub fn worn_preset(app: &App, guild: Option<Snowflake>) -> Option<PresetCode> {
    let guild = guild?;
    if !app.preset_banners_shown() {
        return None;
    }
    if let Some(mine) = app.cosmetics.my_guild.get(&guild)
        && mine.preset_displayed.is_some()
    {
        return mine.preset;
    }
    own_cosmetics(app, guild)?.preset
}

/// The flag the user wears in `guild`, by the rule of [`worn_preset`] for flag banners
/// ([`App::flag_banners_shown`], `flag_displayed`).
#[must_use]
pub fn worn_flag(app: &App, guild: Option<Snowflake>) -> Option<FlagCode> {
    let guild = guild?;
    if !app.flag_banners_shown() {
        return None;
    }
    if let Some(mine) = app.cosmetics.my_guild.get(&guild)
        && mine.flag_displayed.is_some()
    {
        return mine.flag;
    }
    own_cosmetics(app, guild)?.flag
}

/// The cosmetics of the user's own member object in `guild`.
fn own_cosmetics(app: &App, guild: Snowflake) -> Option<&MemberCosmetics> {
    let me = app.session.user()?.id;
    app.guilds
        .by_id
        .get(&guild)?
        .members
        .get(&me)?
        .cosmetics
        .as_ref()
}

/// The picker's "Built-in banners" section (preset banners spec §7.2): [`picker_presets`].
#[derive(Clone, PartialEq, Eq)]
pub struct PresetSection {
    /// The section shows: [`App::preset_banners_shown`]. Without it the picker has no
    /// section and sends no preset.
    pub shown: bool,
    /// [`App::preset_banners_live`]: without it a preset part waits (buttons off, the draft
    /// kept).
    pub live: bool,
    /// The preset worn here ([`worn_preset`]), displayed or not.
    pub worn: Option<PresetCode>,
    /// Members see a preset here: the capability is shown and the server did not say
    /// `preset_displayed: false`. When `false` the section says "Built-in banners aren't shown
    /// right now…" and the samples preview the picture banner.
    pub displayed: bool,
    /// The personal presets the user may wear ([`own_personal_presets`]): the picker offers a
    /// personal recipe only when its code is here.
    pub personal: Vec<PresetCode>,
}

impl std::fmt::Debug for PresetSection {
    /// Names no code.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PresetSection")
            .field("shown", &self.shown)
            .field("live", &self.live)
            .field("worn", &self.worn.is_some())
            .field("displayed", &self.displayed)
            .field("personal", &self.personal.len())
            .finish()
    }
}

impl PresetSection {
    /// The user may wear the personal preset `code` ([`PresetSection::personal`]).
    #[must_use]
    pub fn owns(&self, code: &str) -> bool {
        self.personal.iter().any(|owned| owned.as_str() == code)
    }

    /// What the footer's "Remove" sends for the preset: `null` when one is worn here, else
    /// nothing (a server without the capability, or nothing to take off, sees today's body).
    #[must_use]
    pub fn remove(&self) -> Patch<PresetCode> {
        if self.shown && self.worn.is_some() {
            Patch::Clear
        } else {
            Patch::Keep
        }
    }
}

/// The "Built-in banners" section of the sheet of `guild` (`None`: the Profile card's "Name
/// style").
#[must_use]
pub fn picker_presets(app: &App, guild: Option<Snowflake>) -> PresetSection {
    let shown = app.preset_banners_shown();
    let refused_here = guild.is_some_and(|guild| {
        app.cosmetics
            .my_guild
            .get(&guild)
            .is_some_and(|mine| mine.preset_displayed == Some(false))
    });
    PresetSection {
        shown,
        live: app.preset_banners_live(),
        worn: worn_preset(app, guild),
        displayed: shown && !refused_here,
        personal: own_personal_presets(app),
    }
}

/// The personal presets the user may wear (personal presets spec 2026-12-09), as the loaded
/// cosmetics name them: the instance catalogue (`GET /cosmetics/catalogue`, fetched at every
/// `READY`) and the user's own choices in any community (each answer lists the requester's own,
/// whatever the community, so any one is enough). Sorted, each once; empty until one of them
/// is loaded.
#[must_use]
pub fn own_personal_presets(app: &App) -> Vec<PresetCode> {
    let mut codes: Vec<PresetCode> = app
        .cosmetics
        .my_guild
        .values()
        .flat_map(|mine| mine.personal_presets.iter().copied())
        .collect();
    if let Some(catalogue) = app.cosmetics.catalogue.loaded() {
        codes.extend(catalogue.personal_presets.iter().copied());
    }
    codes.sort_unstable();
    codes.dedup();
    codes
}

/// The `flag` and `preset` parts of a save of `draft` in `guild` (`None`: "Use in all my
/// communities" of the Profile card), by the one first choice rule (preset banners spec
/// §7.2):
///
/// - a part the draft did not touch, or whose feature is not shown, is kept (absent);
/// - a picked flag or preset is set;
/// - a part taken off is cleared, except beside the other one's pick: there it is cleared
///   only when one is worn here and its feature is live (the server's one-of rule would
///   clear it anyway), so a preset save on a server without flag banners carries no flag and
///   a flag save carries no preset unless one is worn;
/// - a preset taken off otherwise ("Remove built-in banner", "Wear it here") is cleared only
///   when one is worn here (on the Profile card, where nothing is known worn, always), so
///   that a save of someone who never wore a preset is as before.
#[must_use]
pub fn first_choice_patches(
    app: &App,
    guild: Option<Snowflake>,
    draft: &PickerDraft,
) -> (Patch<FlagCode>, Patch<PresetCode>) {
    let preset_picked = matches!(draft.preset, Some(Some(_)));
    let flag_picked = matches!(draft.flag, Some(Some(_)));
    let flag = match draft.flag {
        Some(_) if !app.flag_banners_shown() => Patch::Keep,
        None => Patch::Keep,
        Some(Some(code)) => Patch::Set(code),
        Some(None) if preset_picked => {
            if worn_flag(app, guild).is_some() && app.flag_banners_live() {
                Patch::Clear
            } else {
                Patch::Keep
            }
        }
        Some(None) => Patch::Clear,
    };
    let preset = match draft.preset {
        Some(_) if !app.preset_banners_shown() => Patch::Keep,
        None => Patch::Keep,
        Some(Some(code)) => Patch::Set(code),
        Some(None) if flag_picked => {
            if worn_preset(app, guild).is_some() && app.preset_banners_live() {
                Patch::Clear
            } else {
                Patch::Keep
            }
        }
        Some(None) => {
            if guild.is_none() || worn_preset(app, guild).is_some() {
                Patch::Clear
            } else {
                Patch::Keep
            }
        }
    };
    (flag, preset)
}

/// Where the user's own banner list stands, for the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersonalListState {
    /// Not known yet: on its way, or to be asked for.
    Loading,
    Loaded,
    /// The last request failed: asked again when the card next shows.
    Failed,
}

/// The card's switch: "Wear it here" in the sheet (a draft over [`on`](Self::Here::on), what
/// the user chose here), "Use in all my communities" on the Profile card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WearToggle {
    Here { on: bool },
    Everywhere,
}

/// Why the user's own banner is not shown in the sheet's community ([`PersonalCard::hidden_here`]),
/// so the card says the real reason.
#[derive(Clone, PartialEq, Eq)]
pub enum HiddenHere {
    /// The community does not show members' own banners (its flag, bit 0): "{Community}
    /// doesn't show members' own banners. Members here see the banner below instead."
    Hidden { community: String },
    /// The flag is clear but the server does not display it there (`personal_displayed:
    /// false`): most often a block ("This community blocks your banner."), else a delete on
    /// its way. Never the "doesn't show" sentence.
    NotShown { community: String },
}

impl std::fmt::Debug for HiddenHere {
    /// Names the reason only.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Hidden { .. } => "Hidden",
            Self::NotShown { .. } => "NotShown",
        })
    }
}

/// The "Your banner" card (spec §8.1): [`personal_card`].
#[derive(Clone, PartialEq, Eq)]
pub struct PersonalCard {
    pub list: PersonalListState,
    /// The user's banner: the one in the lowest slot.
    pub banner: Option<PersonalNameplate>,
    /// Its pictures, at the sizes a row asks for.
    pub pictures: Option<RowBanner>,
    /// "1 / 1": banners held, and the limit.
    pub count: (u8, u8),
    pub can_upload: bool,
    pub can_replace: bool,
    pub can_delete: bool,
    /// An upload, replace or delete is on its way.
    pub busy: bool,
    pub wear: WearToggle,
    /// The community's name and why, when it does not show the user's own banner (its flag,
    /// or `personal_displayed: false`).
    pub hidden_here: Option<HiddenHere>,
    /// The user holds a banner their limit no longer allows (0, or below its slot): it is
    /// shown nowhere, and only "Delete" stays.
    pub limit_zero_with_banner: bool,
    pub error: Option<CosmeticsError>,
    /// [`App::personal_nameplates_live`]: without it every button is off.
    pub live: bool,
    /// The largest upload, in bytes.
    pub upload_max_bytes: u64,
    /// The upload or replace on its way: bytes of the picked file sent, and its size (#1546).
    pub progress: Option<(u64, u64)>,
}

impl std::fmt::Debug for PersonalCard {
    /// Names neither the banner's id, its hash nor its URLs (lesson b).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PersonalCard")
            .field("list", &self.list)
            .field("banner", &self.banner)
            .field("count", &self.count)
            .field("can_upload", &self.can_upload)
            .field("can_replace", &self.can_replace)
            .field("can_delete", &self.can_delete)
            .field("busy", &self.busy)
            .field("wear", &self.wear)
            .field("hidden_here", &self.hidden_here)
            .field("limit_zero_with_banner", &self.limit_zero_with_banner)
            .field("error", &self.error)
            .field("live", &self.live)
            .field("progress", &self.progress)
            .finish_non_exhaustive()
    }
}

/// The user's own banner as the card shows it: the list's lowest slot, its limits, and
/// whether its slot is past the limit.
fn own_banner(app: &App) -> Option<(Option<&PersonalNameplate>, usize, PersonalLimits)> {
    let (nameplates, limits) = app.cosmetics.personal.loaded()?;
    Some((nameplates.first(), nameplates.len(), limits))
}

/// Whether `banner` is past the user's limit (0, or below its slot): shown nowhere.
fn past_limit(banner: &PersonalNameplate, limits: PersonalLimits) -> bool {
    banner.slot >= limits.max_personal_nameplates
}

/// What the user chose in `guild` for their own banner: the store's
/// `GET …/members/@me/cosmetics` answer, else what their member object shows (a personal
/// banner shown there is chosen; nothing personal shown says nothing).
fn personal_chosen(app: &App, guild: Snowflake, banner: &PersonalNameplate) -> bool {
    if let Some(mine) = app.cosmetics.my_guild.get(&guild) {
        return mine.personal_nameplate_id == Some(banner.id);
    }
    member_nameplate(app, guild).is_some_and(|plate| plate.personal && plate.id == banner.id)
}

/// The banner the user's member object in `guild` shows.
fn member_nameplate(app: &App, guild: Snowflake) -> Option<&NameplateRef> {
    let me = app.session.user()?.id;
    app.guilds
        .by_id
        .get(&guild)?
        .members
        .get(&me)?
        .cosmetics
        .as_ref()?
        .nameplate
        .as_ref()
}

/// The name of `guild` when it does not show the user's own banner there: its flag
/// (`HIDE_PERSONAL_NAMEPLATES`), or `personal_displayed: false` of the user's choices there
/// (a block, say).
fn hidden_in(app: &App, guild: Snowflake) -> Option<HiddenHere> {
    let record = app.guilds.by_id.get(&guild)?;
    let community = record.guild.name.clone();
    if record.guild.nameplate_flags.hide_personal() {
        return Some(HiddenHere::Hidden { community });
    }
    app.cosmetics
        .my_guild
        .get(&guild)
        .is_some_and(|mine| !mine.personal_displayed)
        .then_some(HiddenHere::NotShown { community })
}

/// The "Your banner" card of the sheet of `guild`, or (`None`) of the Profile card (spec
/// §8.1). `None` without `Session::personal_nameplates` (or member cosmetics), and at limit 0
/// for a user without a banner. While not live the card stays, its buttons off.
#[must_use]
pub fn personal_card(app: &App, guild: Option<Snowflake>) -> Option<PersonalCard> {
    if !app.session.personal_nameplates || !app.cosmetics_supported() {
        return None;
    }
    let live = app.personal_nameplates_live();
    let busy = app.cosmetics.personal_busy();
    let list = match app.cosmetics.personal {
        crate::cosmetics::PersonalState::Loaded { .. } => PersonalListState::Loaded,
        crate::cosmetics::PersonalState::Failed => PersonalListState::Failed,
        crate::cosmetics::PersonalState::Unknown | crate::cosmetics::PersonalState::Loading => {
            PersonalListState::Loading
        }
    };
    let (banner, held, limits) = own_banner(app).unwrap_or((None, 0, PersonalLimits::default()));
    let max = limits.max_personal_nameplates;
    if list == PersonalListState::Loaded && max == 0 && banner.is_none() {
        return None;
    }
    let held = u8::try_from(held).unwrap_or(u8::MAX);
    let limit_zero_with_banner = banner.is_some_and(|banner| past_limit(banner, limits));
    let ready = live && !busy && list == PersonalListState::Loaded;
    let wear = match guild {
        Some(guild) => WearToggle::Here {
            on: banner.is_some_and(|banner| personal_chosen(app, guild, banner)),
        },
        None => WearToggle::Everywhere,
    };
    let hidden_here = guild
        .filter(|_| !limit_zero_with_banner)
        .and_then(|guild| hidden_in(app, guild));
    Some(PersonalCard {
        list,
        banner: banner.cloned(),
        pictures: banner.and_then(|banner| {
            endpoints(app).and_then(|endpoints| row_banner(endpoints, &banner.nameplate_ref()))
        }),
        count: (held, max),
        can_upload: ready && held < max,
        can_replace: ready && banner.is_some() && !limit_zero_with_banner,
        can_delete: ready && banner.is_some(),
        busy,
        wear,
        hidden_here,
        limit_zero_with_banner,
        error: app.cosmetics.personal_error().cloned(),
        live,
        upload_max_bytes: limits.upload_max_bytes,
        progress: app.cosmetics.personal_progress(),
    })
}

/// Whether the user's own banner shows in `guild` for `draft`: chosen (the draft, else the
/// stored choice), held and allowed, and the community shows members' own banners.
fn personal_shown(app: &App, guild: Snowflake, draft: &PickerDraft) -> Option<NameplateRef> {
    let card = personal_card(app, Some(guild))?;
    let banner = card.banner?;
    let on = draft
        .personal
        .unwrap_or(matches!(card.wear, WearToggle::Here { on: true }));
    (on && !card.limit_zero_with_banner && card.hidden_here.is_none())
        .then(|| banner.nameplate_ref())
}

/// A community or instance banner by id, from the catalogue or a community list the store
/// holds.
fn known_banner(app: &App, id: Snowflake) -> Option<NameplateRef> {
    let catalogue = app
        .cosmetics
        .catalogue
        .loaded()
        .into_iter()
        .flat_map(|catalogue| catalogue.nameplates.iter());
    let lists = app
        .cosmetics
        .guild_lists
        .values()
        .filter_map(crate::cosmetics::GuildNameplates::nameplates)
        .flatten();
    catalogue
        .chain(lists)
        .find(|plate| plate.id == id)
        .map(NameplateRef::from)
}

/// The community slot (the fallback) the user chose in `guild`: `Some(None)` for none,
/// `None` when not known (a personal banner shows and the store has not heard the choices).
fn community_choice(app: &App, guild: Snowflake) -> Option<Option<Snowflake>> {
    if let Some(mine) = app.cosmetics.my_guild.get(&guild) {
        return Some(mine.nameplate_id);
    }
    match member_nameplate(app, guild) {
        Some(plate) if plate.personal => None,
        Some(plate) => Some(Some(plate.id)),
        None => Some(None),
    }
}

/// What the sample rows of the sheet of `guild` show for `draft`, by the server's rule (spec
/// §5.3): the user's own banner where it would show, else the community slot (the draft's
/// tile, else the stored choice), else none.
#[must_use]
pub fn personal_preview(app: &App, guild: Snowflake, draft: &PickerDraft) -> Option<NameplateRef> {
    if let Some(personal) = personal_shown(app, guild, draft) {
        return Some(personal);
    }
    let id = draft
        .banner
        .or_else(|| community_choice(app, guild))
        .flatten()?;
    known_banner(app, id).or_else(|| {
        member_nameplate(app, guild)
            .filter(|plate| plate.id == id && !plate.personal)
            .cloned()
    })
}

/// Whether the banner tiles of the sheet of `guild` choose the fallback for `draft`: the user
/// holds a banner and wears it here (the draft, else the stored choice). Their title is then
/// [`NAME_BANNER_FALLBACK`].
#[must_use]
pub fn tiles_are_fallback(app: &App, guild: Snowflake, draft: &PickerDraft) -> bool {
    personal_card(app, Some(guild)).is_some_and(|card| {
        card.banner.is_some()
            && draft
                .personal
                .unwrap_or(matches!(card.wear, WearToggle::Here { on: true }))
    })
}
