//! Flag banners (#1528): the `dailyuse` READY of [`super::cosmetics`] on a server that also
//! advertises `flag_banners` (and personal name banners, as the devserver's `cosmetics_flags`
//! scenario does), members of Forked wearing flags, and their rasters made as the shell's
//! request pass makes them, from the client's bundled art. Nothing here sends a request.

use flaxative_core::App;
use flaxative_ui::Local;
use flaxative_ui::screens::main;
use fluxer_proto::Snowflake;
use serde_json::{Value, json};

use super::personal::{SESSION, app_from};
use super::{ADA, BOB, CHARLIE, GRACE, GUILD, LINUS, MALLORY};

/// Who wears which flag in the flag scenes (Forked's six members): four countries and the
/// two subdivisions, the user wearing Maryland's.
pub const WEARING: [(u64, &str); 6] = [
    (ADA, "CA"),
    (BOB, "US"),
    (GRACE, "JP"),
    (LINUS, "FR"),
    (MALLORY, "CA-QC"),
    (CHARLIE, "US-MD"),
];

/// A code without bundled art (unassigned: a later server's addition this build does not
/// know).
pub const NO_ART: &str = "ZZ";

/// The READY of `super::personal::personal_ready` (personal banners on, Forked's flags at
/// `forked_flags`), `flag_banners` in its `gateway_features` when `capable`, each of `flags`'
/// members of Forked wearing that flag, and each of `banners`' that banner.
#[must_use]
pub fn flags_ready(
    capable: bool,
    forked_flags: u32,
    flags: &[(u64, &str)],
    banners: &[(u64, (u64, &str))],
) -> Value {
    let mut frame = super::personal::personal_ready(true, forked_flags, banners);
    let d = &mut frame["d"];
    d["session_id"] = json!(SESSION);
    if capable {
        d["gateway_features"]
            .as_array_mut()
            .expect("gateway_features")
            .push(json!("flag_banners"));
    }
    let guild = d["guilds"]
        .as_array_mut()
        .expect("guilds")
        .iter_mut()
        .find(|guild| guild["id"].as_str().and_then(|id| id.parse::<u64>().ok()) == Some(GUILD.0))
        .expect("Forked");
    for member in guild["members"].as_array_mut().expect("members") {
        let id = member["user"]["id"].as_str().unwrap_or_default().to_owned();
        if let Some((_, code)) = flags.iter().find(|(user, _)| user.to_string() == id) {
            if !member["cosmetics"].is_object() {
                member["cosmetics"] = json!({"nameplate": null, "name_font": null});
            }
            member["cosmetics"]["flag"] = json!(code);
        }
    }
    frame
}

/// Logged in on a live connection with [`flags_ready`].
#[must_use]
pub fn flags_app(
    capable: bool,
    forked_flags: u32,
    flags: &[(u64, &str)],
    banners: &[(u64, (u64, &str))],
) -> App {
    let app = app_from(&flags_ready(capable, forked_flags, flags, banners));
    assert_eq!(app.flag_banners_live(), capable);
    app
}

/// Makes the rasters the screen draws (`media::prepare_flags`, every job run here), as the
/// shell's request pass does, for the view's theme and its opposite (a scene may be drawn in
/// either; the shell's next pass after a theme change makes them likewise).
pub fn load_flags(app: &App, local: &mut Local) {
    use flaxative_ui::theme::palette;
    let model = main::model(app);
    let theme = palette::view_theme();
    for pass in [palette::opposite(&theme), theme] {
        palette::set_view_theme(pass);
        main::media::prepare_flags_now(&model, app, local);
    }
}

/// `user`'s row of the member list's model.
#[must_use]
pub fn row(app: &App, user: u64) -> main::MemberModel {
    main::model(app)
        .members
        .as_deref()
        .expect("the member list")
        .iter()
        .flat_map(|group| &group.members)
        .find(|member| member.user_id == Snowflake(user))
        .cloned()
        .expect("the member's row")
}
