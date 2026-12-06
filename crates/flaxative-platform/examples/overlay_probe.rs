//! The overlay's manual tool (Overlay spec §13, §14): the real back end of this desktop
//! (`system_overlay`) showing a built-in test picture, for checking a desktop by hand.
//!
//! ```text
//! cargo run -p flaxative-platform --example overlay_probe -- \
//!     [--corner top-left|top-right|bottom-left|bottom-right] [--seconds N] \
//!     [--exclude-capture] [--output NAME]
//! ```
//!
//! - `--corner`: where the picture goes (default top-left, the overlay's default).
//! - `--seconds N`: how long it stays (default 20).
//! - `--exclude-capture`: asks the OS to keep it out of screen captures, and prints whether
//!   it can.
//! - `--output NAME`: the output to show it on (default: automatic).
//!
//! It prints the back end, its capabilities and every event the surface reports (scale,
//! outputs, transparency, lock, loss); it redraws on a scale or transparency change, opaque
//! without transparency. It exits with 2 on a usage error, 3 when this desktop has no back end
//! (the reason is printed) and 4 when `FLUXER_OVERLAY_FORBID` is set: it refuses before
//! touching any display.
//!
//! **Run by the owner only, on his own desktop**, or by an agent inside a private display
//! that the same command started (`tools/overlay-private-display.sh`). Never by an agent on
//! the session it was started from.

use std::process::ExitCode;
use std::time::{Duration, Instant};

use flaxative_core::overlay::{OverlayCorner, Unavailable};
use flaxative_platform::overlay::{
    FORBID_ENV, OverlayBitmap, OverlayOptions, OverlaySurface, Placement, SurfaceEvent, forbidden,
    system_overlay,
};

/// The test picture's size in logical pixels.
const WIDTH: f32 = 240.0;
const HEIGHT: f32 = 152.0;

/// Why the probe stopped.
#[derive(Debug, PartialEq, Eq)]
pub enum ProbeError {
    /// `FLUXER_OVERLAY_FORBID` is set.
    Forbidden,
    /// The command line is wrong.
    Usage(String),
    /// This desktop has no back end.
    Unavailable(Unavailable),
    /// The back end failed.
    Failed(String),
}

/// What the command line asks for.
#[derive(Debug, PartialEq)]
pub struct Args {
    pub corner: OverlayCorner,
    pub seconds: u64,
    pub exclude_capture: bool,
    pub output: Option<String>,
}

/// Reads the command line (without the program name).
///
/// # Errors
///
/// [`ProbeError::Usage`] for an unknown flag or a bad value.
pub fn parse(args: &[String]) -> Result<Args, ProbeError> {
    let mut parsed = Args {
        corner: OverlayCorner::TopLeft,
        seconds: 20,
        exclude_capture: false,
        output: None,
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .cloned()
                .ok_or_else(|| ProbeError::Usage(format!("{arg} needs a value")))
        };
        match arg.as_str() {
            "--corner" => {
                let name = value()?;
                parsed.corner = OverlayCorner::parse(&name.replace('-', "_"))
                    .ok_or_else(|| ProbeError::Usage(format!("unknown corner {name}")))?;
            }
            "--seconds" => {
                let text = value()?;
                parsed.seconds = text
                    .parse()
                    .map_err(|_| ProbeError::Usage(format!("not a number of seconds: {text}")))?;
            }
            "--exclude-capture" => parsed.exclude_capture = true,
            "--output" => parsed.output = Some(value()?),
            other => return Err(ProbeError::Usage(format!("unknown argument {other}"))),
        }
    }
    Ok(parsed)
}

/// The probe. Checks the forbid switch before anything else.
///
/// # Errors
///
/// See [`ProbeError`].
pub fn run(args: &[String]) -> Result<(), ProbeError> {
    if forbidden() {
        return Err(ProbeError::Forbidden);
    }
    let args = parse(args)?;
    let mut surface =
        system_overlay(&OverlayOptions::default()).map_err(ProbeError::Unavailable)?;
    let capabilities = surface.capabilities();
    println!("back end: {capabilities:?}");
    if args.output.is_none() {
        println!(
            "display: automatic: the panel goes on the output active when it is shown (the one \
             with the active window or the pointer); --output NAME pins it"
        );
    }
    if args.exclude_capture {
        println!("capture exclusion: {:?}", surface.set_capturable(false));
    }
    let placement = Placement {
        output: args.output.clone(),
        ..Placement::new(args.corner)
    };
    let mut scale = 1.0;
    let mut opaque = !capabilities.transparency;
    present(surface.as_mut(), &placement, scale, opaque)?;

    let end = Instant::now() + Duration::from_secs(args.seconds);
    while Instant::now() < end {
        // A manual tool: it looks at the surface's events four times a second. The client's
        // runtime never polls (spec §8.4).
        std::thread::sleep(Duration::from_millis(250));
        let mut redraw = false;
        for event in surface.events() {
            println!("event: {event:?}");
            match event {
                SurfaceEvent::Scale(new) => {
                    scale = new;
                    redraw = true;
                }
                SurfaceEvent::Transparency(shown) => {
                    opaque = !shown;
                    redraw = true;
                }
                SurfaceEvent::Lost => return Err(ProbeError::Failed("surface lost".into())),
                SurfaceEvent::Outputs(_)
                | SurfaceEvent::Locked(_)
                | SurfaceEvent::FrontWindow(_) => {}
            }
        }
        if redraw {
            present(surface.as_mut(), &placement, scale, opaque)?;
        }
    }
    surface
        .hide()
        .map_err(|error| ProbeError::Failed(error.to_string()))
}

fn present(
    surface: &mut dyn OverlaySurface,
    placement: &Placement,
    scale: f32,
    opaque: bool,
) -> Result<(), ProbeError> {
    let bitmap = test_picture(scale, opaque)?;
    surface
        .present(&bitmap, placement)
        .map_err(|error| ProbeError::Failed(error.to_string()))
}

/// A translucent panel with three made-up participants (an avatar circle and a name bar
/// each), the first speaking (green ring); square and opaque when `opaque`.
///
/// # Errors
///
/// [`ProbeError::Failed`] when the scale gives no pixels.
pub fn test_picture(scale: f32, opaque: bool) -> Result<OverlayBitmap, ProbeError> {
    use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

    let failed = || ProbeError::Failed(format!("no test picture at scale {scale}"));
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a positive scale of a small picture"
    )]
    let size = |logical: f32| (logical * scale).ceil().max(1.0) as u32;
    let (width, height) = (size(WIDTH), size(HEIGHT));
    let mut pixmap = Pixmap::new(width, height).ok_or_else(failed)?;
    let transform = Transform::from_scale(scale, scale);
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color(Color::from_rgba8(
        17,
        18,
        20,
        if opaque { 255 } else { 200 },
    ));
    let radius = if opaque { 0.0 } else { 12.0 };
    let panel = rounded_rect(WIDTH, HEIGHT, radius).ok_or_else(failed)?;
    pixmap.fill_path(&panel, &paint, FillRule::Winding, transform, None);
    for row in 0..3u8 {
        let cy = 28.0 + f32::from(row) * 48.0;
        paint.set_color(Color::from_rgba8(88, 101, 242, 255));
        if let Some(avatar) = PathBuilder::from_circle(28.0, cy, 16.0) {
            pixmap.fill_path(&avatar, &paint, FillRule::Winding, transform, None);
            if row == 0 {
                paint.set_color(Color::from_rgba8(35, 165, 90, 255));
                let stroke = Stroke {
                    width: 3.0,
                    ..Stroke::default()
                };
                pixmap.stroke_path(&avatar, &paint, &stroke, transform, None);
            }
        }
        paint.set_color(Color::from_rgba8(242, 243, 245, 230));
        let bar = Rect::from_xywh(56.0, cy - 6.0, 160.0 - f32::from(row) * 30.0, 12.0);
        if let Some(bar) = bar {
            pixmap.fill_rect(bar, &paint, transform, None);
        }
    }
    // tiny-skia's pixmap is premultiplied RGBA, as the overlay's renderer hands over.
    OverlayBitmap::new(width, height, scale, pixmap.take()).map_err(|_| failed())
}

fn rounded_rect(w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    if r <= 0.0 {
        return tiny_skia::Rect::from_xywh(0.0, 0.0, w, h).map(tiny_skia::PathBuilder::from_rect);
    }
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(r, 0.0);
    pb.line_to(w - r, 0.0);
    pb.quad_to(w, 0.0, w, r);
    pb.line_to(w, h - r);
    pb.quad_to(w, h, w - r, h);
    pb.line_to(r, h);
    pb.quad_to(0.0, h, 0.0, h - r);
    pb.line_to(0.0, r);
    pb.quad_to(0.0, 0.0, r, 0.0);
    pb.close();
    pb.finish()
}

fn main() -> ExitCode {
    // The back end's own log lines (the surface made, mapped, the outputs it entered), as in
    // the client's log.
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(tracing::Level::INFO)
        .try_init();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(ProbeError::Usage(message)) => {
            eprintln!("overlay_probe: {message}");
            ExitCode::from(2)
        }
        Err(ProbeError::Unavailable(reason)) => {
            eprintln!("overlay_probe: not available: {}", reason.sentence());
            ExitCode::from(3)
        }
        Err(ProbeError::Forbidden) => {
            eprintln!("overlay_probe: refused: {FORBID_ENV} is set");
            ExitCode::from(4)
        }
        Err(ProbeError::Failed(message)) => {
            eprintln!("overlay_probe: {message}");
            ExitCode::from(1)
        }
    }
}
