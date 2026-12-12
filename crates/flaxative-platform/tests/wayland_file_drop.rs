//! Files dropped on the window under Wayland, end to end (#1588): `file_drop::install` and the
//! patched smithay-clipboard (`third_party/smithay-clipboard`) against a real compositor.
//!
//! Opt-in (`FLUXER_DESKTOP_TESTS=1` and a `WAYLAND_DISPLAY`), Linux only. Run it only inside a
//! private compositor, never on the desktop in use: the drag is made with a virtual pointer
//! (`zwlr_virtual_pointer_v1`, wlroots compositors). The crate README ("File drop") says how;
//! it passes in a headless sway 1.12.
//!
//! Two clients of the compositor, in this process: a drag source with its own window, which
//! the virtual pointer presses on to start a drag offering `text/uri-list`, and the "client":
//! a window, iced's clipboard (smithay-clipboard over the window's display, as `window_clipboard`
//! creates it) and the drop target of `file_drop::install` set to that window's surface. The
//! drag is moved onto the client's window and released there.
//!
//! What it checks: the client hovers then gets both files of the list, in order and
//! percent-decoded; the source hears the copy action, the drop and `dnd_finished` (so the
//! offer was accepted with the copy action and finished). Then, with the target's window
//! unset (a drag on another surface), a second drag gets no event, is not dropped, and the
//! source hears `cancelled`.

#[cfg(target_os = "linux")]
#[test]
fn files_dropped_on_the_window_arrive_in_order() {
    if std::env::var_os("FLUXER_DESKTOP_TESTS").is_none()
        || std::env::var_os("WAYLAND_DISPLAY").is_none_or(|display| display.is_empty())
    {
        eprintln!("skipped: needs FLUXER_DESKTOP_TESTS=1 and a (private) Wayland compositor");
        return;
    }
    wayland::files_dropped_on_the_window_arrive_in_order();
}

#[cfg(target_os = "linux")]
mod wayland {
    use std::io::Write;
    use std::os::fd::AsFd;
    use std::path::PathBuf;
    use std::ptr::NonNull;
    use std::time::{Duration, Instant};

    use flaxative_platform::file_drop;
    use flaxative_ui::shell::{FileDrop, WindowRef};
    use iced::window::raw_window_handle::{
        RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle,
    };
    use tokio::sync::mpsc;
    use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
    use wayland_client::protocol::wl_buffer::WlBuffer;
    use wayland_client::protocol::wl_compositor::WlCompositor;
    use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
    use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
    use wayland_client::protocol::wl_data_offer::WlDataOffer;
    use wayland_client::protocol::wl_data_source::{self, WlDataSource};
    use wayland_client::protocol::wl_pointer::{self, WlPointer};
    use wayland_client::protocol::wl_registry::WlRegistry;
    use wayland_client::protocol::wl_seat::{self, WlSeat};
    use wayland_client::protocol::wl_shm::{Format, WlShm};
    use wayland_client::protocol::wl_shm_pool::WlShmPool;
    use wayland_client::protocol::wl_surface::WlSurface;
    use wayland_client::{
        Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
        event_created_child,
    };
    use wayland_protocols::xdg::shell::client::xdg_surface::{self, XdgSurface};
    use wayland_protocols::xdg::shell::client::xdg_toplevel::{self, XdgToplevel};
    use wayland_protocols::xdg::shell::client::xdg_wm_base::{self, XdgWmBase};
    use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
    use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;
    use wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1;
    use wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1;

    const BTN_LEFT: u32 = 0x110;
    /// The virtual pointer's coordinates: a square over the whole layout, pixels on the
    /// 1000 x 1000 output the README's sway configuration sets.
    const EXTENT: u32 = 1000;
    const LIST: &[u8] =
        b"# two files\r\nfile:///tmp/flaxative%20drop/a.png\r\nfile:///tmp/b.txt\r\n";
    const WAIT: Duration = Duration::from_secs(5);

    /// One client's state; the source's and the client's are both this.
    #[derive(Default)]
    struct Client {
        size: (i32, i32),
        configured: bool,
        pointer_on: Option<wayland_client::backend::ObjectId>,
        press: Option<u32>,
        action: Option<DndAction>,
        performed: bool,
        finished: bool,
        cancelled: bool,
        /// The seat has a pointer (the virtual one).
        pointer_capable: bool,
    }

    /// A mapped toplevel and what keeps its buffer alive.
    struct Window {
        surface: WlSurface,
        _xdg: (XdgSurface, XdgToplevel, WlBuffer, WlShmPool, std::fs::File),
    }

    fn window(globals: &GlobalList, queue: &mut EventQueue<Client>, client: &mut Client) -> Window {
        let qh = queue.handle();
        let compositor: WlCompositor = globals.bind(&qh, 4..=6, ()).expect("wl_compositor");
        let shm: WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
        let wm: XdgWmBase = globals.bind(&qh, 1..=5, ()).expect("xdg_wm_base");
        let surface = compositor.create_surface(&qh, ());
        let xdg = wm.get_xdg_surface(&surface, &qh, ());
        let toplevel = xdg.get_toplevel(&qh, ());
        toplevel.set_title("flaxative drop test".to_owned());
        surface.commit();
        while !client.configured {
            queue.blocking_dispatch(client).expect("dispatch");
        }
        let (width, height) = match client.size {
            (0, _) | (_, 0) => (300, 300),
            size => size,
        };
        let bytes = width * height * 4;
        let file = tempfile::tempfile().expect("shm file");
        file.set_len(u64::try_from(bytes).expect("size"))
            .expect("shm size");
        let pool = shm.create_pool(file.as_fd(), bytes, &qh, ());
        let buffer = pool.create_buffer(0, width, height, width * 4, Format::Argb8888, &qh, ());
        surface.attach(Some(&buffer), 0, 0);
        surface.damage(0, 0, width, height);
        surface.commit();
        queue.roundtrip(client).expect("roundtrip");
        Window {
            surface,
            _xdg: (xdg, toplevel, buffer, pool, file),
        }
    }

    /// Dispatches the source until `done` or [`WAIT`].
    fn until(
        queue: &mut EventQueue<Client>,
        client: &mut Client,
        mut done: impl FnMut(&Client) -> bool,
    ) -> bool {
        let start = Instant::now();
        while start.elapsed() < WAIT {
            queue.roundtrip(client).expect("roundtrip");
            if done(client) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    /// The drops the client heard within [`WAIT`], until `last` (or all of them).
    fn heard(
        drops: &mut mpsc::UnboundedReceiver<FileDrop>,
        source: (&mut EventQueue<Client>, &mut Client),
        last: impl Fn(&FileDrop) -> bool,
    ) -> Vec<FileDrop> {
        let (queue, client) = source;
        let mut heard = Vec::new();
        let start = Instant::now();
        while start.elapsed() < WAIT {
            queue.roundtrip(client).expect("roundtrip");
            while let Ok(drop) = drops.try_recv() {
                let end = last(&drop);
                heard.push(drop);
                if end {
                    return heard;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        heard
    }

    struct Pointer {
        pointer: ZwlrVirtualPointerV1,
        time: u32,
    }

    impl Pointer {
        fn to(&mut self, x: u32, y: u32) {
            self.time += 16;
            self.pointer
                .motion_absolute(self.time, x, y, EXTENT, EXTENT);
            self.pointer.frame();
        }

        /// From `from` to `to` in steps, as a hand would.
        fn glide(&mut self, from: (u32, u32), to: (u32, u32), connection: &Connection) {
            for step in 0..=10 {
                let x = from.0 + (to.0 - from.0) * step / 10;
                self.to(x, from.1 + (to.1 - from.1) * step / 10);
                connection.flush().expect("flush");
                std::thread::sleep(Duration::from_millis(15));
            }
        }

        fn button(&mut self, pressed: bool) {
            self.time += 16;
            let state = if pressed {
                wl_pointer::ButtonState::Pressed
            } else {
                wl_pointer::ButtonState::Released
            };
            self.pointer.button(self.time, BTN_LEFT, state);
            self.pointer.frame();
        }
    }

    pub(super) fn files_dropped_on_the_window_arrive_in_order() {
        // The source: its window first, so the tiling puts it on the left.
        let source_connection = Connection::connect_to_env().expect("source connection");
        let (source_globals, mut source_queue) =
            registry_queue_init::<Client>(&source_connection).expect("source registry");
        let mut source = Client::default();
        let source_window = window(&source_globals, &mut source_queue, &mut source);
        let qh = source_queue.handle();
        let seat: WlSeat = source_globals.bind(&qh, 1..=7, ()).expect("wl_seat");
        let manager: WlDataDeviceManager = source_globals
            .bind(&qh, 3..=3, ())
            .expect("wl_data_device_manager");
        let device = manager.get_data_device(&seat, &qh, ());
        let virtual_pointers: ZwlrVirtualPointerManagerV1 = source_globals
            .bind(&qh, 1..=2, ())
            .expect("zwlr_virtual_pointer_manager_v1 (a wlroots compositor)");
        let mut pointer = Pointer {
            pointer: virtual_pointers.create_virtual_pointer(Some(&seat), &qh, ()),
            time: 0,
        };
        // The clipboard makes its data device on a seat with a keyboard: a headless
        // compositor has none of its own.
        let virtual_keyboards: ZwpVirtualKeyboardManagerV1 = source_globals
            .bind(&qh, 1..=1, ())
            .expect("zwp_virtual_keyboard_manager_v1");
        let _keyboard = virtual_keyboards.create_virtual_keyboard(&seat, &qh, ());
        // A pointer asked for before the seat has one never hears anything (wlroots).
        assert!(
            until(&mut source_queue, &mut source, |source| source
                .pointer_capable),
            "the virtual pointer gives the seat a pointer"
        );
        let _pointer: WlPointer = seat.get_pointer(&qh, ());
        source_queue.roundtrip(&mut source).expect("roundtrip");

        // The client: a window, iced's clipboard over its display, and the drop target.
        let connection = Connection::connect_to_env().expect("client connection");
        let (globals, mut queue) = registry_queue_init::<Client>(&connection).expect("registry");
        let mut client = Client::default();
        let client_window = window(&globals, &mut queue, &mut client);
        let display = connection.backend().display_ptr();
        // SAFETY: the display lives with `connection`, which outlives the clipboard (dropped
        // first, at the end of this function).
        let clipboard = unsafe { smithay_clipboard::Clipboard::new(display.cast()) };
        let (drop_window, mut drops) = file_drop::install().expect("the first drop target");
        let window_ref = WindowRef::new(
            RawWindowHandle::Wayland(WaylandWindowHandle::new(
                NonNull::new(client_window.surface.id().as_ptr().cast()).expect("surface"),
            )),
            RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
                NonNull::new(display.cast()).expect("display"),
            )),
        );
        drop_window.set(Some(&window_ref));
        // The clipboard's thread binds its seat and data device.
        std::thread::sleep(Duration::from_millis(300));
        queue.roundtrip(&mut client).expect("roundtrip");

        // The source's window is the left tile, the client's the right one; each shows a
        // 300 x 300 buffer at its tile's top left (sway sends no size in the first
        // configure), under a title bar. On a 1000 x 1000 output, the pointer's units are
        // pixels.
        let on_source = (150, 150);
        let on_client = (EXTENT / 2 + 150, 150);
        let source_surface = source_window.surface.id();

        // 1. A drag of two files, dropped on the client's window.
        let press = drag_from(
            &mut pointer,
            on_source,
            &source_surface,
            &mut source_queue,
            &mut source,
            &source_connection,
        );
        let offered = manager.create_data_source(&qh, ());
        offered.offer("text/uri-list".to_owned());
        offered.set_actions(DndAction::Copy | DndAction::Move);
        device.start_drag(Some(&offered), &source_window.surface, None, press);
        source_connection.flush().expect("flush");
        pointer.glide(on_source, on_client, &source_connection);
        let hovered = heard(&mut drops, (&mut source_queue, &mut source), |drop| {
            *drop == FileDrop::Hovered
        });
        assert_eq!(hovered, [FileDrop::Hovered], "the drag over the window");
        pointer.button(false);
        source_connection.flush().expect("flush");
        let dropped = heard(&mut drops, (&mut source_queue, &mut source), |drop| {
            matches!(drop, FileDrop::Dropped(_) | FileDrop::Left)
        });
        assert_eq!(
            dropped,
            [FileDrop::Dropped(vec![
                PathBuf::from("/tmp/flaxative drop/a.png"),
                PathBuf::from("/tmp/b.txt"),
            ])]
        );
        assert!(
            until(&mut source_queue, &mut source, |source| source.finished),
            "the offer is finished"
        );
        assert!(source.performed, "the source heard the drop");
        assert_eq!(source.action, Some(DndAction::Copy), "copied, never moved");
        // (wlroots also sends `cancelled` once the finished source is let go: not checked.)
        offered.destroy();

        // 2. The same drag with the window unset (a drag on another surface): no event, and
        // the source hears it was refused.
        drop_window.set(None);
        source = Client {
            size: source.size,
            configured: true,
            pointer_capable: true,
            ..Client::default()
        };
        let press = drag_from(
            &mut pointer,
            on_source,
            &source_surface,
            &mut source_queue,
            &mut source,
            &source_connection,
        );
        let offered = manager.create_data_source(&qh, ());
        offered.offer("text/uri-list".to_owned());
        offered.set_actions(DndAction::Copy);
        device.start_drag(Some(&offered), &source_window.surface, None, press);
        source_connection.flush().expect("flush");
        pointer.glide(on_source, on_client, &source_connection);
        pointer.button(false);
        source_connection.flush().expect("flush");
        assert!(
            until(&mut source_queue, &mut source, |source| source.cancelled),
            "the refused drag is cancelled"
        );
        let nothing = heard(&mut drops, (&mut source_queue, &mut source), |_| true);
        assert!(nothing.is_empty(), "{nothing:?}");
        assert!(!source.performed, "a refused drag is not dropped");
        assert!(!source.finished);
        offered.destroy();

        drop(clipboard);
        drop(client_window);
    }

    /// Presses on the source's window and returns the press's serial.
    fn drag_from(
        pointer: &mut Pointer,
        at: (u32, u32),
        surface: &wayland_client::backend::ObjectId,
        queue: &mut EventQueue<Client>,
        source: &mut Client,
        connection: &Connection,
    ) -> u32 {
        // Off the window (below its buffer) and back on, so it hears the pointer enter.
        pointer.to(at.0, EXTENT - 10);
        pointer.to(at.0, at.1);
        connection.flush().expect("flush");
        assert!(
            until(queue, source, |source| source.pointer_on.as_ref()
                == Some(surface)),
            "the pointer is on the source's window"
        );
        source.press = None;
        pointer.button(true);
        connection.flush().expect("flush");
        assert!(
            until(queue, source, |source| source.press.is_some()),
            "the press reached the source"
        );
        source.press.expect("press")
    }

    impl Dispatch<WlRegistry, GlobalListContents> for Client {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: <WlRegistry as Proxy>::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<XdgWmBase, ()> for Client {
        fn event(
            _: &mut Self,
            wm: &XdgWmBase,
            event: xdg_wm_base::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_wm_base::Event::Ping { serial } = event {
                wm.pong(serial);
            }
        }
    }

    impl Dispatch<XdgSurface, ()> for Client {
        fn event(
            client: &mut Self,
            surface: &XdgSurface,
            event: xdg_surface::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_surface::Event::Configure { serial } = event {
                surface.ack_configure(serial);
                client.configured = true;
            }
        }
    }

    impl Dispatch<XdgToplevel, ()> for Client {
        fn event(
            client: &mut Self,
            _: &XdgToplevel,
            event: xdg_toplevel::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let xdg_toplevel::Event::Configure { width, height, .. } = event {
                client.size = (width, height);
            }
        }
    }

    impl Dispatch<WlPointer, ()> for Client {
        fn event(
            client: &mut Self,
            _: &WlPointer,
            event: wl_pointer::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                wl_pointer::Event::Enter { surface, .. } => client.pointer_on = Some(surface.id()),
                wl_pointer::Event::Leave { .. } => client.pointer_on = None,
                wl_pointer::Event::Button {
                    serial,
                    state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                    ..
                } => client.press = Some(serial),
                _ => {}
            }
        }
    }

    impl Dispatch<WlSeat, ()> for Client {
        fn event(
            client: &mut Self,
            _: &WlSeat,
            event: wl_seat::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_seat::Event::Capabilities {
                capabilities: WEnum::Value(capabilities),
            } = event
            {
                client.pointer_capable = capabilities.contains(wl_seat::Capability::Pointer);
            }
        }
    }

    impl Dispatch<WlDataSource, ()> for Client {
        fn event(
            client: &mut Self,
            _: &WlDataSource,
            event: wl_data_source::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                wl_data_source::Event::Send { mime_type, fd } => {
                    assert_eq!(mime_type, "text/uri-list");
                    std::fs::File::from(fd)
                        .write_all(LIST)
                        .expect("write the list");
                }
                wl_data_source::Event::Action {
                    dnd_action: WEnum::Value(action),
                } => client.action = Some(action),
                wl_data_source::Event::DndDropPerformed => client.performed = true,
                wl_data_source::Event::DndFinished => client.finished = true,
                wl_data_source::Event::Cancelled => client.cancelled = true,
                _ => {}
            }
        }
    }

    // The source's own data device: offers it gets are not read.
    impl Dispatch<WlDataDevice, ()> for Client {
        fn event(
            _: &mut Self,
            _: &WlDataDevice,
            _: wl_data_device::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }

        event_created_child!(Client, WlDataDevice, [
            wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
        ]);
    }

    delegate_noop!(Client: ignore WlDataOffer);
    delegate_noop!(Client: ignore WlShm);
    delegate_noop!(Client: ignore WlBuffer);
    delegate_noop!(Client: ignore WlSurface);
    delegate_noop!(Client: WlCompositor);
    delegate_noop!(Client: WlShmPool);
    delegate_noop!(Client: WlDataDeviceManager);
    delegate_noop!(Client: ZwlrVirtualPointerManagerV1);
    delegate_noop!(Client: ZwlrVirtualPointerV1);
    delegate_noop!(Client: ZwpVirtualKeyboardManagerV1);
    delegate_noop!(Client: ZwpVirtualKeyboardV1);
}
