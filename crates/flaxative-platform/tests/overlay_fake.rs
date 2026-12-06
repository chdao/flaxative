//! The surface trait's contract on [`FakeOverlay`] (Overlay spec §5.2, §13 "Platform, fake"):
//! what the runtime's tests (Overlay 10) and the acceptance test (Overlay 14) rely on.

use flaxative_core::overlay::{CaptureExclusion, OverlayBackend, OverlayCorner, OverlayOutput};
use flaxative_platform::overlay::fake::{FakeCall, FakeOverlay};
use flaxative_platform::overlay::{
    OverlayBitmap, OverlayError, OverlaySurface, Placement, SurfaceEvent,
};

fn bitmap(width: u32, height: u32, value: u8) -> OverlayBitmap {
    OverlayBitmap::new(
        width,
        height,
        1.0,
        vec![value; (width * height * 4) as usize],
    )
    .expect("a valid bitmap")
}

#[test]
fn fake_records_presents_and_hides() {
    let (mut surface, control) = FakeOverlay::new();
    assert_eq!(control.presented(), 0);
    assert_eq!(control.last_bitmap(), None);

    let first = bitmap(2, 1, 10);
    let placement = Placement::new(OverlayCorner::BottomRight);
    surface.present(&first, &placement).expect("present");
    let second = bitmap(3, 2, 20);
    let on_dp2 = Placement {
        output: Some("DP-2".into()),
        ..Placement::new(OverlayCorner::TopLeft)
    };
    surface.present(&second, &on_dp2).expect("present");
    surface.hide().expect("hide");

    assert_eq!(control.presented(), 2);
    assert_eq!(control.hidden(), 1);
    assert_eq!(control.last_bitmap(), Some(second.clone()));
    assert_eq!(control.last_placement(), Some(on_dp2.clone()));
    assert_eq!(
        control.calls(),
        vec![
            FakeCall::Present {
                bitmap: first,
                placement,
            },
            FakeCall::Present {
                bitmap: second,
                placement: on_dp2,
            },
            FakeCall::Hide,
        ]
    );
}

#[test]
fn fake_counts_mapped() {
    let (mut first, control) = FakeOverlay::new();
    let placement = Placement::new(OverlayCorner::TopLeft);
    assert_eq!(control.mapped(), 0, "nothing is mapped before a present");

    first
        .present(&bitmap(1, 1, 1), &placement)
        .expect("present");
    first
        .present(&bitmap(1, 1, 2), &placement)
        .expect("present");
    assert_eq!(control.mapped(), 1, "presenting again maps nothing new");

    let mut second = control.surface();
    second
        .present(&bitmap(1, 1, 3), &placement)
        .expect("present");
    assert_eq!(control.mapped(), 2);
    assert_eq!(control.surfaces(), 2);

    first.hide().expect("hide");
    first.hide().expect("hiding twice is harmless");
    assert_eq!(control.mapped(), 1);

    // A surface that goes away takes its window with it.
    drop(second);
    assert_eq!(control.mapped(), 0);
    drop(first);
    assert_eq!(control.mapped(), 0);
}

#[test]
fn fake_reports_scripted_events_once() {
    let (mut surface, control) = FakeOverlay::new();
    assert!(surface.events().is_empty());
    let outputs = vec![OverlayOutput {
        name: "DP-1".into(),
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    }];
    control.set_scale(2.0);
    control.send(SurfaceEvent::Outputs(outputs.clone()));
    control.send(SurfaceEvent::Locked(true));
    assert_eq!(
        surface.events(),
        vec![
            SurfaceEvent::Scale(2.0),
            SurfaceEvent::Outputs(outputs),
            SurfaceEvent::Locked(true),
        ]
    );
    assert!(surface.events().is_empty(), "each event is reported once");
}

#[test]
fn compositor_leaving_takes_transparency_away() {
    let (mut surface, control) = FakeOverlay::new();
    let capabilities = surface.capabilities();
    assert_eq!(capabilities.backend, OverlayBackend::Fake);
    assert!(capabilities.transparency);
    assert!(!capabilities.experimental);

    control.compositor_leaves();
    assert!(!surface.capabilities().transparency);
    assert_eq!(surface.events(), vec![SurfaceEvent::Transparency(false)]);

    control.compositor_returns();
    assert!(surface.capabilities().transparency);
    assert_eq!(surface.events(), vec![SurfaceEvent::Transparency(true)]);
}

#[test]
fn lost_surface_reports_lost_and_refuses_to_present() {
    let (mut surface, control) = FakeOverlay::new();
    let placement = Placement::new(OverlayCorner::TopLeft);
    surface
        .present(&bitmap(1, 1, 1), &placement)
        .expect("present");
    control.lose();
    assert_eq!(control.mapped(), 0, "a lost surface is no longer on screen");
    assert_eq!(surface.events(), vec![SurfaceEvent::Lost]);
    assert_eq!(
        surface.present(&bitmap(1, 1, 1), &placement),
        Err(OverlayError::Lost)
    );
    assert_eq!(control.presented(), 1);

    // The runtime makes a new one at the next frame.
    let mut again = control.surface();
    again
        .present(&bitmap(1, 1, 1), &placement)
        .expect("present");
    assert_eq!(control.mapped(), 1);
}

#[test]
fn scripted_failure_fails_the_next_present_only() {
    let (mut surface, control) = FakeOverlay::new();
    let placement = Placement::new(OverlayCorner::TopLeft);
    control.fail_next_present(OverlayError::Backend("scripted".into()));
    assert_eq!(
        surface.present(&bitmap(1, 1, 1), &placement),
        Err(OverlayError::Backend("scripted".into()))
    );
    assert_eq!(control.mapped(), 0);
    surface
        .present(&bitmap(1, 1, 1), &placement)
        .expect("present");
    assert_eq!(control.presented(), 1);
}

#[test]
fn capture_exclusion_is_what_the_control_says() {
    let (mut surface, control) = FakeOverlay::new();
    assert_eq!(control.capturable(), None);
    assert_eq!(surface.set_capturable(false), CaptureExclusion::Unknown);
    control.set_exclusion(CaptureExclusion::Excluded);
    assert_eq!(surface.set_capturable(false), CaptureExclusion::Excluded);
    assert_eq!(surface.capabilities().exclusion, CaptureExclusion::Excluded);
    assert_eq!(control.capturable(), Some(false));
    surface.set_capturable(true);
    assert_eq!(control.capturable(), Some(true));
}

#[test]
fn a_bitmap_must_match_its_size() {
    assert_eq!(
        OverlayBitmap::new(2, 2, 1.0, vec![0; 15]),
        Err(OverlayError::InvalidBitmap {
            width: 2,
            height: 2,
            len: 15
        })
    );
    // A malformed bitmap built by hand is refused by `present`, not drawn.
    let (mut surface, control) = FakeOverlay::new();
    let bad = OverlayBitmap {
        width: 4,
        height: 4,
        scale: 1.0,
        pixels: vec![0; 4],
    };
    assert!(matches!(
        surface.present(&bad, &Placement::new(OverlayCorner::TopLeft)),
        Err(OverlayError::InvalidBitmap { .. })
    ));
    assert_eq!(control.presented(), 0);
    assert_eq!(control.mapped(), 0);
}

/// The runtime moves the surface to its own thread.
#[test]
fn surfaces_are_send() {
    fn is_send<T: Send>() {}
    is_send::<Box<dyn OverlaySurface>>();
    is_send::<FakeOverlay>();
    let (surface, control) = FakeOverlay::new();
    let handle = std::thread::spawn(move || {
        let mut surface: Box<dyn OverlaySurface> = Box::new(surface);
        surface
            .present(&bitmap(1, 1, 1), &Placement::new(OverlayCorner::TopLeft))
            .expect("present");
    });
    handle.join().expect("thread");
    assert_eq!(control.presented(), 1);
}
