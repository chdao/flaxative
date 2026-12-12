# Changes against `smithay-clipboard` 0.7.3

The published package (`smithay-clipboard-0.7.3.crate`, sha256
`71704c03f739f7745053bde45fa203a46c58d25bc5c4efba1d9a60e9dba81226`, the checksum `Cargo.lock`
pinned; upstream [Smithay/smithay-clipboard](https://github.com/smithay/smithay-clipboard)
commit `26c2f53f`) with the changes below. Line numbers name the published files. See
`../README.md` for how to upgrade.

## Why

Files dropped on the window do nothing under Wayland (#1588): winit 0.30 (iced 0.14) binds no
`wl_data_device_manager`, so iced never reports `FileHovered`/`FileDropped`. A listener of the
client's own cannot simply add a second data device: this crate, iced's Wayland clipboard
(`window_clipboard` → `clipboard_wayland`), already creates one for each seat on the window's
display, and Mutter keeps one per client. Its `get_data_device` unlinks the client's older
device while the client is unfocused, so the clipboard's device would get no selection and
paste would break. `meta_wayland_drag_grab_set_focus` offers a drag to one device only, and the
order of the client's devices flips with every focus change (`src/wayland/meta-wayland-data-device.c`,
GNOME/mutter `main`, read 2026-12-12). So drops are taken here, on the one device. KWin and
wlroots send to every device of the client; this works there too.

The clipboard is not touched: storing, loading, the primary selection, the seats, the keyboard
and pointer handling are as published. Until the application sets a drop target, a drag gets
no request from this crate, as with the published empty handlers.

Every change is marked `fluxer-native patch (PATCHES.md)` in the source.

## a. `src/dnd.rs` (new): the drop target and the drag's states

- `pub trait DropTarget: Send + Sync`: `entered(surface: *mut c_void) -> bool` (a drag offering
  `text/uri-list` entered that `wl_surface`; take it or not), `left()` (a taken drag left
  without a drop), `dropped(io::Result<Vec<u8>>)` (the list, or why it could not be read).
  They run on the clipboard's thread and must not block.
- `pub fn set_drop_target(Arc<dyn DropTarget>) -> bool`: one target for every clipboard of the
  process (a `OnceLock`), set once.
- `pub const URI_LIST`, `pub const MAX_URI_LIST` (1 MiB: a longer list is an error).
- `Drag` (`None`, `Taken`, `Dropped`) and `Step`: what the device does on enter, leave and
  drop. The leave a compositor sends after a drop is not a cancel; a list read after the next
  drag entered leaves that drag alone. `ListReader` collects the pipe's pieces, capped.
- Unit tests (`cargo xtask ci`'s `vendored-tests`): the states and the cap.

## b. `src/state.rs`: the drag and drop handlers

- `:9`: imports `DataDeviceData`; `:40`: imports `dnd`.
- `impl DataDeviceHandler for State` (`:391-411`; `enter`, `leave` and `drop_performed` were
  empty):
  - `enter`: finds the seat through the device's `DataDeviceData`. With a target and an offer
    listing `text/uri-list`, asks `entered` with the surface's proxy pointer
    (`surface.id().as_ptr()`, what the window's raw handle carries). Taken: `accept(serial,
    "text/uri-list")` and `set_actions(copy, copy)` (Mutter and KWin drop nothing without an
    action). Not taken: `accept(serial, None)` and no action. No target, or no URI list:
    nothing, as published. A taken drag that enters again without a leave is left first.
  - `leave`: a taken drag tells the target `left`.
  - `drop_performed`: a taken drag receives `text/uri-list` (`State::receive_drop`, new): the
    pipe is made non-blocking and read on this thread's calloop loop, as `load_selection`
    (`:145`) reads the clipboard. At the end of the pipe the offer is finished (only when the
    negotiated action is copy: `finish` without one is a protocol error) and destroyed, and the
    target gets the list. On any error (receive, the pipe, the cap) the offer is destroyed
    unfinished and the target gets the error. sctk keeps a dropped offer after `leave`
    (`DataOfferData::leave`); destroying it here leaves sctk's later `destroy` of it (at the
    next `enter`) a no-op on a dead proxy.
- `ClipboardSeatState` (`:552-562`): new field `drag: Drag`.

## c. `src/lib.rs`

- `:15`: `pub mod dnd;`.

## d. `Cargo.toml`

So the unit tests build on their own (`../README.md`): the `[[example]] clipboard` target and
the `[dev-dependencies]` (only the example used them: `sctk` with `xkbcommon`) are removed, and
`[lib] doctest = false`. Dependencies and features are as published.
