//! The pixel conversion every back end does (spec §5.2, spikes §1.3): the renderer hands over
//! premultiplied RGBA8; `wl_shm` `ARGB8888`, the X11 32-bit ARGB visual and Windows'
//! `UpdateLayeredWindow` with `AC_SRC_ALPHA` all take premultiplied B, G, R, A in memory.
//! Pure, tested on every OS.

/// Premultiplied RGBA8 → premultiplied BGRA8: red and blue swap, nothing else changes (no
/// alpha arithmetic). Trailing bytes short of a pixel are dropped.
#[must_use]
pub fn to_premultiplied_bgra(premultiplied_rgba: &[u8]) -> Vec<u8> {
    let mut out = vec![0; premultiplied_rgba.len() / 4 * 4];
    to_premultiplied_bgra_into(premultiplied_rgba, &mut out);
    out
}

/// [`to_premultiplied_bgra`] into `out` (a shared-memory buffer, a DIB section), pixel by
/// pixel as far as the shorter of the two goes.
pub fn to_premultiplied_bgra_into(premultiplied_rgba: &[u8], out: &mut [u8]) {
    for (from, to) in premultiplied_rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<4>().0)
    {
        *to = [from[2], from[1], from[0], from[3]];
    }
}

/// Straight-alpha RGBA8 → premultiplied RGBA8, each colour times alpha / 255, rounded to
/// nearest. Trailing bytes short of a pixel are dropped.
#[must_use]
pub fn premultiply(straight_rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(straight_rgba.len() / 4 * 4);
    for pixel in straight_rgba.as_chunks::<4>().0 {
        let alpha = u16::from(pixel[3]);
        for &channel in &pixel[..3] {
            out.push(scale(channel, alpha));
        }
        out.push(pixel[3]);
    }
    out
}

/// `channel × alpha / 255`, rounded to nearest.
fn scale(channel: u8, alpha: u16) -> u8 {
    let product = u16::from(channel) * alpha;
    // (x + 128 + ((x + 128) >> 8)) >> 8 is x / 255 rounded, exactly, for x ≤ 255 × 255.
    let rounded = (product + 128 + ((product + 128) >> 8)) >> 8;
    u8::try_from(rounded).unwrap_or(u8::MAX)
}
