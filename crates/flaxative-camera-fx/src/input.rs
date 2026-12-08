//! A camera frame to the selfie model's input (spec §3.2, §9.1).
//!
//! The original draws the frame stretched onto a 256 × 256 canvas (effects
//! `WebCameraEffectCanvasRenderer.ts:254`) and feeds `R / 255`, `G / 255`, `B / 255` as NCHW
//! planes (`WebSelfieSegmenter.ts:319-324`). Here the Y, U and V planes are sampled
//! bilinearly at the 256 × 256 grid, stretched the same way, and converted from BT.601
//! limited range to full-range RGB in 0..=1.

use flaxative_video::{FrameError, VideoFrame};

use crate::{EDGE, I420Ref, MASK_LEN};

/// Floats of the model's input: three planes of 256 × 256.
pub const MODEL_INPUT_LEN: usize = 3 * MASK_LEN;

/// One output column (or row) of the stretch: the two source samples and the weight of the
/// second.
#[derive(Clone, Copy, Default)]
struct Tap {
    i0: usize,
    i1: usize,
    t: f32,
}

/// The bilinear taps of `EDGE` samples over `src` source samples, centres aligned.
fn taps(src: usize) -> [Tap; EDGE] {
    let mut out = [Tap::default(); EDGE];
    let last = src.saturating_sub(1);
    for (i, tap) in out.iter_mut().enumerate() {
        let s = ((i as f32 + 0.5) * src as f32 / EDGE as f32 - 0.5).max(0.0);
        let i0 = (s as usize).min(last);
        *tap = Tap {
            i0,
            i1: (i0 + 1).min(last),
            t: (s - i0 as f32).clamp(0.0, 1.0),
        };
    }
    out
}

#[inline]
fn bilinear(r0: &[u8], r1: &[u8], x: Tap, ty: f32) -> f32 {
    let (a, b) = (f32::from(r0[x.i0]), f32::from(r0[x.i1]));
    let (c, d) = (f32::from(r1[x.i0]), f32::from(r1[x.i1]));
    let top = a + (b - a) * x.t;
    let bottom = c + (d - c) * x.t;
    top + (bottom - top) * ty
}

/// I420 (any strides) → `[3 × 256 × 256]` RGB in 0..=1, NCHW, stretched, BT.601 limited →
/// full.
///
/// `out` should be [`MODEL_INPUT_LEN`] long; a shorter one is filled as far as it goes (the
/// caller's buffer is fixed, so that never happens in the processor). A frame that is not
/// I420, or whose planes are too small for its size, is an error and `out` is untouched.
pub fn model_input(frame: &VideoFrame, out: &mut [f32]) -> Result<(), FrameError> {
    let src = I420Ref::of(frame)?;
    let (xs, ys) = (taps(src.w), taps(src.h));
    let (cxs, cys) = (taps(src.cw), taps(src.ch));
    let (r_out, rest) = out.split_at_mut(out.len().min(MASK_LEN));
    let (g_out, b_out) = rest.split_at_mut(rest.len().min(MASK_LEN));
    let mut rows = r_out
        .chunks_mut(EDGE)
        .zip(g_out.chunks_mut(EDGE))
        .zip(b_out.chunks_mut(EDGE));
    for j in 0..EDGE {
        let Some(((r_row, g_row), b_row)) = rows.next() else {
            break;
        };
        let (y, cy) = (ys[j], cys[j]);
        let (y0, y1) = (src.y_row(y.i0), src.y_row(y.i1));
        let (u0, u1) = (src.u_row(cy.i0), src.u_row(cy.i1));
        let (v0, v1) = (src.v_row(cy.i0), src.v_row(cy.i1));
        let pixels = r_row.iter_mut().zip(g_row.iter_mut()).zip(b_row.iter_mut());
        for (i, ((r, g), b)) in pixels.enumerate() {
            let luma = (bilinear(y0, y1, xs[i], y.t) - 16.0) * (1.0 / 219.0);
            let cb = (bilinear(u0, u1, cxs[i], cy.t) - 128.0) * (1.0 / 224.0);
            let cr = (bilinear(v0, v1, cxs[i], cy.t) - 128.0) * (1.0 / 224.0);
            *r = (luma + 1.402 * cr).clamp(0.0, 1.0);
            *g = (luma - 0.344_136 * cb - 0.714_136 * cr).clamp(0.0, 1.0);
            *b = (luma + 1.772 * cb).clamp(0.0, 1.0);
        }
    }
    Ok(())
}
