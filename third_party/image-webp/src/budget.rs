//! fluxer-native patch (PATCHES.md): the allocation budget of one decode.
//!
//! Every buffer the decoder sizes from a field of the file is charged here before it is
//! allocated, and allocated fallibly: the pixel buffers to one budget, the prefix codes,
//! transforms and colour cache (everything the lossless decoder allocates itself) to another. A decode (`WebPDecoder::read_image`, or one
//! `WebPDecoder::read_frame`) may allocate at most `BYTES_PER_CANVAS_PIXEL` bytes per canvas
//! pixel and `FIXED_BYTES` more, or the decoder's memory limit if that is lower; past it, the
//! decode fails with `DecodingError::MemoryLimitExceeded` instead of allocating. The budget
//! counts the bytes a decode holds: a charge always comes before its allocation, and a buffer
//! the decode really frees before it allocates more may be given back (`refund`) once it is
//! gone, so a file can never hold more than the budget at once (cosmetics re-check 3,
//! finding 2: the lossless alpha's decode buffer, freed once the alpha plane is out of it, was
//! still counted, and honest lossy-with-alpha animations were refused).

use crate::decoder::DecodingError;

/// Bytes a decode may hold per canvas pixel. An honest one holds at most about 8.4 (measured
/// by cosmetics re-check 3); what this counts for the costliest, an animation frame the size of
/// the canvas with a lossy bitstream and a lossless alpha, is the canvas (4), the frame (4),
/// the alpha plane (1), the VP8 planes and macroblocks (about 1.6) and the token partition
/// (about 1.1 at q100), the alpha's own 4-byte decode buffer being refunded once freed.
pub(crate) const BYTES_PER_CANVAS_PIXEL: usize = 16;

/// Bytes a decode may allocate whatever the canvas: prefix-code tables (at most about 20 KiB
/// for one group of a real encoder's), the colour cache (8 KiB at most) and small images.
pub(crate) const FIXED_BYTES: usize = 4 << 20;

/// Bytes the prefix codes, transforms and colour cache of a decode may hold per canvas pixel,
/// on top of [`CODE_FIXED_BYTES`], in a budget of their own ([`Budget::for_codes`]) apart from
/// the pixel buffers' (cosmetics re-check 3, finding 1: on one budget, a file of a few MB could
/// fill the whole 16 bytes per pixel with prefix-code groups). An honest file held at most 0.5.
pub(crate) const CODE_BYTES_PER_CANVAS_PIXEL: usize = 1;

/// Bytes the prefix codes, transforms and colour cache of a decode may hold whatever the
/// canvas: a real encoder's group is at most about 20 KiB, the colour cache 8 KiB.
pub(crate) const CODE_FIXED_BYTES: usize = 4 << 20;

/// What is left of one decode's allocation budget.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Budget {
    remaining: usize,
}

impl Budget {
    /// The budget of a decode of a `width` x `height` canvas, at most `limit`.
    pub(crate) fn for_canvas(width: u32, height: u32, limit: usize) -> Self {
        let pixels = (width as usize).saturating_mul(height as usize);
        let bytes = pixels
            .saturating_mul(BYTES_PER_CANVAS_PIXEL)
            .saturating_add(FIXED_BYTES);
        Self {
            remaining: bytes.min(limit),
        }
    }

    /// The budget of the prefix codes, transforms and colour cache of a decode of a `width` x
    /// `height` canvas: [`CODE_BYTES_PER_CANVAS_PIXEL`] per pixel plus [`CODE_FIXED_BYTES`],
    /// whatever the pixel buffers' budget is.
    pub(crate) fn for_codes(width: u32, height: u32) -> Self {
        let pixels = (width as usize).saturating_mul(height as usize);
        Self {
            remaining: pixels
                .saturating_mul(CODE_BYTES_PER_CANVAS_PIXEL)
                .saturating_add(CODE_FIXED_BYTES),
        }
    }

    /// No budget: for the public `vp8::Vp8Decoder::decode_frame`, which has no canvas, and for
    /// scratch codes that are dropped as soon as they are read.
    pub(crate) const fn unlimited() -> Self {
        Self {
            remaining: usize::MAX,
        }
    }

    /// Takes `bytes` from the budget.
    pub(crate) fn charge(&mut self, bytes: usize) -> Result<(), DecodingError> {
        match self.remaining.checked_sub(bytes) {
            Some(remaining) => {
                self.remaining = remaining;
                Ok(())
            }
            None => Err(DecodingError::MemoryLimitExceeded),
        }
    }

    /// Gives back `bytes` a decode charged and has freed: call it only once the buffer is
    /// dropped, never for one still held.
    pub(crate) fn refund(&mut self, bytes: usize) {
        self.remaining = self.remaining.saturating_add(bytes);
    }

    /// Takes `count` values of `T` from the budget.
    pub(crate) fn charge_for<T>(&mut self, count: usize) -> Result<(), DecodingError> {
        let bytes = count
            .checked_mul(std::mem::size_of::<T>())
            .ok_or(DecodingError::MemoryLimitExceeded)?;
        self.charge(bytes)
    }

    /// An empty vector with room for `count` values of `T`, charged and allocated fallibly.
    pub(crate) fn with_capacity<T>(&mut self, count: usize) -> Result<Vec<T>, DecodingError> {
        self.charge_for::<T>(count)?;
        let mut vec = Vec::new();
        vec.try_reserve_exact(count)
            .map_err(|_| DecodingError::MemoryLimitExceeded)?;
        Ok(vec)
    }

    /// `count` copies of `value`, charged and allocated fallibly.
    pub(crate) fn vec<T: Clone>(
        &mut self,
        count: usize,
        value: T,
    ) -> Result<Vec<T>, DecodingError> {
        let mut vec = self.with_capacity(count)?;
        vec.resize(count, value);
        Ok(vec)
    }
}
