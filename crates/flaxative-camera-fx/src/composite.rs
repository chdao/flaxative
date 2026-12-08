//! The person over the background (spec §9.5).
//!
//! For each luma pixel the alpha is the refined mask ([`crate::mask::refined_alpha`]); then
//! `out = bg + alpha × (frame − bg)` on Y, U and V in 8-bit fixed point, chroma with the alpha
//! at the chroma sample's position (the even luma pixel). What keeps it inside the budget
//! (camera backgrounds spike §3: 1.6 ms at 720p): rows whose two mask rows are all 0 or all
//! 255 take that alpha without a sample; inside a row, pixels whose four coarse texels are
//! all 0 or all 255 take it without the bilinear sample or the band test; output rows whose
//! alphas are all 0 or all 255 copy the background or the frame, and chroma rows follow their
//! luma row; the blend divides by 255 with `(t + (t >> 8)) >> 8`, in `u16`, so it vectorises.

use std::sync::Arc;

use flaxative_video::VideoFrame;

use crate::mask::{Axis, axis, range_weights, refine, texel_centre};
use crate::{EDGE, I420Ref, MASK_LEN, PixelError, Planes, writable, zeroed};

/// How the texels of a mask row (or the four of a pixel) stand.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Zero,
    Full,
    Mixed,
}

fn class_of(values: &[u8]) -> Class {
    if values.iter().all(|&v| v == 0) {
        Class::Zero
    } else if values.iter().all(|&v| v == 255) {
        Class::Full
    } else {
        Class::Mixed
    }
}

/// The compositor's scratch, kept from frame to frame: nothing is allocated for a frame of
/// the size of the previous one, except the output planes while the previous output is still
/// held elsewhere.
pub struct Compositor {
    size: (usize, usize),
    xs: Vec<Axis>,
    ys: Vec<Axis>,
    range: [f32; 256],
    /// The last frame's alpha, `w × h`.
    alpha: Vec<u8>,
    /// Per luma row, the class of its alphas (all 0, all 255, mixed).
    kinds: Vec<Class>,
    /// The guide's luma under each mask texel's centre.
    texel_guide: Box<[u8]>,
    /// Per mask row, its class; per mask column of the current pair of rows, the class of
    /// the column and the next one in both rows.
    mask_rows: [Class; EDGE],
    pair_columns: [Class; EDGE],
    chroma_alpha: Vec<u8>,
    out: [Arc<[u8]>; 3],
}

impl std::fmt::Debug for Compositor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Compositor")
            .field("width", &self.size.0)
            .field("height", &self.size.1)
            .finish_non_exhaustive()
    }
}

impl Default for Compositor {
    fn default() -> Self {
        Self::new()
    }
}

impl Compositor {
    pub fn new() -> Self {
        Compositor {
            size: (0, 0),
            xs: Vec::new(),
            ys: Vec::new(),
            range: range_weights(),
            alpha: Vec::new(),
            kinds: Vec::new(),
            texel_guide: vec![0; MASK_LEN].into_boxed_slice(),
            mask_rows: [Class::Zero; EDGE],
            pair_columns: [Class::Zero; EDGE],
            chroma_alpha: Vec::new(),
            out: [zeroed(0), zeroed(0), zeroed(0)],
        }
    }

    /// The alpha of every luma pixel of the last composited frame (`w × h`, 0..=255).
    pub fn alpha(&self) -> &[u8] {
        &self.alpha
    }

    fn prepare(&mut self, w: usize, h: usize) {
        if self.size == (w, h) {
            return;
        }
        self.size = (w, h);
        self.xs = (0..w).map(|x| axis(x, w)).collect();
        self.ys = (0..h).map(|y| axis(y, h)).collect();
        self.alpha = vec![0; w * h];
        self.kinds = vec![Class::Mixed; h];
        self.chroma_alpha = vec![0; w.div_ceil(2)];
    }

    /// `frame` (I420, any strides) over `background` (its size) through `mask` (the shaped
    /// mask, [`MASK_LEN`] bytes). The result has the frame's timestamp and tight planes.
    pub fn composite(
        &mut self,
        frame: &VideoFrame,
        background: &Planes,
        mask: &[u8],
    ) -> Result<VideoFrame, PixelError> {
        let src = I420Ref::of(frame)?;
        if (background.width, background.height) != (frame.width, frame.height) {
            return Err(PixelError::SizeMismatch {
                width: frame.width,
                height: frame.height,
                background_width: background.width,
                background_height: background.height,
            });
        }
        let mask: &[u8; MASK_LEN] = mask
            .try_into()
            .map_err(|_| PixelError::MaskLength { len: mask.len() })?;
        self.prepare(src.w, src.h);
        self.alphas(&src, mask);
        let planes = self.blend(&src, background);
        Ok(planes.to_frame(frame.timestamp_us))
    }

    /// The refined alpha of every luma pixel, and each row's class.
    fn alphas(&mut self, src: &I420Ref<'_>, mask: &[u8; MASK_LEN]) {
        let (w, h) = (src.w, src.h);
        for (ty, (class, row)) in self
            .mask_rows
            .iter_mut()
            .zip(mask.as_chunks::<EDGE>().0)
            .enumerate()
        {
            *class = class_of(row);
            let gy = texel_centre(ty, h);
            let guide_row = src.y_row(gy);
            let texels = &mut self.texel_guide[ty * EDGE..(ty + 1) * EDGE];
            for (tx, g) in texels.iter_mut().enumerate() {
                *g = guide_row[texel_centre(tx, w)];
            }
        }
        for (y, (out, kind)) in self
            .alpha
            .chunks_exact_mut(w)
            .zip(self.kinds.iter_mut())
            .enumerate()
        {
            let ay = self.ys[y];
            let (k0, k1) = (self.mask_rows[ay.i0], self.mask_rows[ay.i1]);
            if k0 == k1 && k0 != Class::Mixed {
                out.fill(if k0 == Class::Zero { 0 } else { 255 });
                *kind = k0;
                continue;
            }
            let m0 = &mask[ay.i0 * EDGE..(ay.i0 + 1) * EDGE];
            let m1 = &mask[ay.i1 * EDGE..(ay.i1 + 1) * EDGE];
            for (i, class) in self.pair_columns.iter_mut().enumerate() {
                let j = (i + 1).min(EDGE - 1);
                *class = class_of(&[m0[i], m0[j], m1[i], m1[j]]);
            }
            let guide = src.y_row(y);
            let texel_guide = &self.texel_guide;
            for ((o, ax), &g) in out.iter_mut().zip(&self.xs).zip(guide) {
                *o = match self.pair_columns[ax.i0] {
                    Class::Zero => 0,
                    Class::Full => 255,
                    Class::Mixed => refine(mask, ax, &ay, g, |k| texel_guide[k], &self.range),
                };
            }
            *kind = class_of(out);
        }
    }

    /// The three planes blended through the alpha.
    fn blend(&mut self, src: &I420Ref<'_>, bg: &Planes) -> Planes {
        let (w, h, cw, ch) = (src.w, src.h, src.cw, src.ch);
        let [oy, ou, ov] = &mut self.out;
        let out_y = writable(oy, w * h);
        for (y, ((o, b), a)) in out_y
            .chunks_exact_mut(w)
            .zip(bg.y.chunks_exact(w))
            .zip(self.alpha.chunks_exact(w))
            .enumerate()
        {
            let f = src.y_row(y);
            match self.kinds[y] {
                Class::Zero => o.copy_from_slice(b),
                Class::Full => o.copy_from_slice(f),
                Class::Mixed => blend_row(f, b, a, o),
            }
        }
        let out_u = writable(ou, cw * ch);
        let out_v = writable(ov, cw * ch);
        let rows = out_u
            .chunks_exact_mut(cw)
            .zip(out_v.chunks_exact_mut(cw))
            .zip(bg.u.chunks_exact(cw).zip(bg.v.chunks_exact(cw)));
        for (cy, ((o_u, o_v), (b_u, b_v))) in rows.enumerate() {
            let ly = (2 * cy).min(h - 1);
            let (f_u, f_v) = (src.u_row(cy), src.v_row(cy));
            match self.kinds[ly] {
                Class::Zero => {
                    o_u.copy_from_slice(b_u);
                    o_v.copy_from_slice(b_v);
                }
                Class::Full => {
                    o_u.copy_from_slice(f_u);
                    o_v.copy_from_slice(f_v);
                }
                Class::Mixed => {
                    let luma_alpha = &self.alpha[ly * w..(ly + 1) * w];
                    for (c, a) in self
                        .chroma_alpha
                        .iter_mut()
                        .zip(luma_alpha.iter().step_by(2))
                    {
                        *c = *a;
                    }
                    blend_row(f_u, b_u, &self.chroma_alpha, o_u);
                    blend_row(f_v, b_v, &self.chroma_alpha, o_v);
                }
            }
        }
        Planes {
            width: w as u32,
            height: h as u32,
            y: Arc::clone(oy),
            u: Arc::clone(ou),
            v: Arc::clone(ov),
        }
    }
}

/// `bg + a × (fg − bg)` with `a` in 0..=255: `(bg × (255 − a) + fg × a + 128) / 255`, the
/// division as `(t + (t >> 8)) >> 8`, exact for every `t` this can make.
#[inline]
fn blend_row(fg: &[u8], bg: &[u8], alpha: &[u8], out: &mut [u8]) {
    for (((o, &f), &b), &a) in out.iter_mut().zip(fg).zip(bg).zip(alpha) {
        let (f, b, a) = (u16::from(f), u16::from(b), u16::from(a));
        let t = b * (255 - a) + f * a + 128;
        *o = ((t + (t >> 8)) >> 8) as u8;
    }
}

/// `frame` over `background` through `mask`, with a compositor made for the call. A caller
/// that composites every frame keeps a [`Compositor`] instead, so nothing is allocated per
/// frame.
pub fn composite(
    frame: &VideoFrame,
    background: &Planes,
    mask: &[u8],
) -> Result<VideoFrame, PixelError> {
    Compositor::new().composite(frame, background, mask)
}
