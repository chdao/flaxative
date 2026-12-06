//! The upload tray shows the picture of an image file (#782: "if you have an image on the
//! clipboard and you Ctrl+v on the text chat, you see a small box with the delete/edit
//! buttons before you submit but you do not see a thumbnail or preview"), as the original's
//! `ChannelAttachmentArea` draws its `previewURL`: for a pasted image, a dropped or a picked
//! file, in the channel's composer and in the side panel's. The tiles are drawn through
//! iced's widget protocol with the software renderer: no window, no GPU.

use std::collections::BTreeSet;
use std::path::PathBuf;

use flaxative_core::chat::{FileRef, FileSource};
use flaxative_core::{App, UserAction};
use flaxative_ui::Local;
use flaxative_ui::screens::main::composer::attachments::{self, PREVIEW_MAX_BYTES, Previews};
use flaxative_ui::screens::main::{self, threads};
use fluxer_proto::Snowflake;
use image::{Rgba, RgbaImage};

mod common;
use common::{GENERAL, GUILD, textchat_app, user};

mod headless;
use headless::{Harness, pixel};

/// "Release checklist", a thread of #general the user joined.
const THREAD: Snowflake = Snowflake(1_554_256_794_769_948_672);

const MIB: u64 = 1024 * 1024;
const RED: [u8; 4] = [220, 20, 20, 255];

/// A pasted image, as `LocalFiles::keep_pasted` names it.
fn pasted(id: u64) -> FileRef {
    FileRef {
        id,
        source: FileSource::Clipboard(id),
        name: "image.png".to_owned(),
        size: 48_000,
        content_type: "image/png".to_owned(),
    }
}

/// A dropped or picked file, as `LocalFiles::describe` and the dialog name it.
fn on_disk(id: u64, name: &str, size: u64, content_type: &str) -> FileRef {
    FileRef {
        id,
        source: FileSource::Path(PathBuf::from(format!("/tmp/{name}"))),
        name: name.to_owned(),
        size,
        content_type: content_type.to_owned(),
    }
}

/// #general open, "Release checklist" in the side panel.
fn thread_app() -> App {
    let mut app = textchat_app(None);
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    user(&mut app, UserAction::OpenThread(THREAD));
    app
}

fn add(app: &mut App, channel_id: Snowflake, files: Vec<FileRef>) {
    user(app, UserAction::AddFiles { channel_id, files });
}

fn local_for(app: &App) -> Local {
    // What the view measures while it is built needs the bundled fonts (#1511).
    flaxative_ui::testing::load_fonts();
    let mut local = Local::default();
    local.account.messages.sync(app);
    local.account.threads.sync(app, &local.account.messages);
    local
}

/// Every image file of at most 10 MiB, by its type or its extension, in the channel's tray
/// and in the panel's, is asked for once; the others keep their icon.
#[test]
fn image_files_of_every_tray_are_previewed_once() {
    let mut app = thread_app();
    add(
        &mut app,
        GENERAL,
        vec![
            pasted(1),
            on_disk(2, "photo.jpg", 3 * MIB, "image/jpeg"),
            on_disk(3, "party.gif", 2 * MIB, "image/gif"),
            // The type was not recognised; the extension says.
            on_disk(4, "sticker.webp", 90_000, "application/octet-stream"),
            on_disk(5, "notes.txt", 1_000, "text/plain"),
            on_disk(6, "huge.png", PREVIEW_MAX_BYTES + 1, "image/png"),
            on_disk(7, "clip.mp4", MIB, "video/mp4"),
        ],
    );
    add(
        &mut app,
        THREAD,
        vec![pasted(8), on_disk(9, "scan.jpeg", 5 * MIB, "image/jpeg")],
    );
    let mut previews = Previews::default();
    let wanted: BTreeSet<u64> = previews.wanted(&app).iter().map(|file| file.id).collect();
    assert_eq!(wanted, BTreeSet::from([1, 2, 3, 4, 8, 9]));
    assert!(previews.wanted(&app).is_empty(), "each is asked for once");

    // Answers: a picture, or none (not an image that decodes).
    previews.loaded(1, Some(RgbaImage::from_pixel(4, 3, Rgba(RED))));
    previews.loaded(2, None);
    assert!(previews.get(1).is_some());
    assert!(previews.get(2).is_none(), "the icon stays");
    assert!(
        previews.wanted(&app).is_empty(),
        "a failed one is not asked again"
    );

    // A file that leaves the tray is forgotten, and its late answer ignored.
    user(
        &mut app,
        UserAction::RemoveAttachment {
            channel_id: GENERAL,
            index: 0,
        },
    );
    assert!(previews.wanted(&app).is_empty());
    assert!(previews.get(1).is_none());
    previews.loaded(1, Some(RgbaImage::from_pixel(4, 3, Rgba(RED))));
    assert!(previews.get(1).is_none());

    // Text made a file has no picture whatever its name.
    let text = FileRef {
        id: 10,
        source: FileSource::Text("hello".to_owned()),
        name: "message.png".to_owned(),
        size: 5,
        content_type: "text/plain".to_owned(),
    };
    assert!(!attachments::previewable(&text));
}

/// The colour drawn in the middle of the media box of the tile named `name`: its box is
/// above the name, 136 px high.
fn media_colour(app: &App, local: &Local, name: &str) -> [u8; 4] {
    let mut harness = Harness::new();
    let model = main::model(app);
    let mut frame = harness.frame(main::view(&model, &main::RailModel::solo(app), local, app));
    let (_, label) = harness
        .placed(&mut frame)
        .into_iter()
        .find(|(text, _)| text == name)
        .unwrap_or_else(|| panic!("the tile {name} is drawn"));
    let pixels = harness.draw(&frame, iced::Point::ORIGIN, "upload_preview");
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a point of the small frame"
    )]
    let (x, y) = ((label.x + 60.0) as usize, (label.y - 8.0 - 68.0) as usize);
    pixel(&pixels, x, y)
}

fn is_red(colour: [u8; 4]) -> bool {
    colour[0] > 180 && colour[1] < 60 && colour[2] < 60
}

/// The pasted image's tile shows its picture over the media box, in the channel's composer
/// and in the side panel's; without a picture (not decoded yet) the tile shows its icon.
#[test]
fn pasted_image_tile_shows_its_picture() {
    let mut app = textchat_app(None);
    user(&mut app, UserAction::SelectGuild(Some(GUILD)));
    user(&mut app, UserAction::SelectChannel(GENERAL));
    add(&mut app, GENERAL, vec![pasted(1)]);
    let mut local = local_for(&app);
    assert!(
        !is_red(media_colour(&app, &local, "image.png")),
        "no picture yet: the icon"
    );
    local
        .media
        .previews
        .insert(1, RgbaImage::from_pixel(400, 300, Rgba(RED)));
    let colour = media_colour(&app, &local, "image.png");
    assert!(
        is_red(colour),
        "the channel's tray shows the picture: {colour:?}"
    );

    // The panel's composer.
    let mut app = thread_app();
    add(&mut app, THREAD, vec![pasted(2)]);
    let mut local = local_for(&app);
    assert!(threads::panel::model(&app).is_some(), "the panel is open");
    assert!(
        !is_red(media_colour(&app, &local, "image.png")),
        "no picture yet: the icon"
    );
    local
        .media
        .previews
        .insert(2, RgbaImage::from_pixel(300, 400, Rgba(RED)));
    let colour = media_colour(&app, &local, "image.png");
    assert!(
        is_red(colour),
        "the panel's tray shows the picture: {colour:?}"
    );
}
