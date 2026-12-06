//! The mutator of the fuzz loop (cosmetics re-check 3).
#![allow(dead_code, clippy::all)]

pub struct Rng(pub u64);
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

pub fn mutate(rng: &mut Rng, src: &[u8]) -> Vec<u8> {
    let mut b = src.to_vec();
    let rounds = 1 + rng.below(4);
    for _ in 0..rounds {
        if b.is_empty() {
            break;
        }
        match rng.below(8) {
            0 => {
                let i = rng.below(b.len());
                b[i] ^= 1 << rng.below(8);
            }
            1 => {
                let i = rng.below(b.len());
                b[i] = rng.next() as u8;
            }
            2 => {
                // a 32-bit field (chunk sizes) to an interesting value
                let i = rng.below(b.len().saturating_sub(4).max(1));
                let vals = [
                    0u32,
                    1,
                    0x7fff_ffff,
                    0xffff_ffff,
                    0x0100_0000,
                    0x3fff,
                    0xffffff,
                    (b.len() as u32).wrapping_mul(2),
                ];
                let v = vals[rng.below(vals.len())].to_le_bytes();
                for k in 0..4 {
                    if i + k < b.len() {
                        b[i + k] = v[k];
                    }
                }
            }
            3 => {
                let i = rng.below(b.len());
                let n = rng.below(64).min(b.len() - i);
                b.drain(i..i + n);
            }
            4 => {
                let i = rng.below(b.len());
                let n = rng.below(64);
                let fill = rng.next() as u8;
                b.splice(i..i, std::iter::repeat(fill).take(n));
            }
            5 => {
                // duplicate a region (chunks)
                let i = rng.below(b.len());
                let n = rng.below(256).min(b.len() - i);
                let piece = b[i..i + n].to_vec();
                let j = rng.below(b.len());
                b.splice(j..j, piece);
            }
            6 => {
                // 24-bit field to max (frame sizes, canvas)
                let i = rng.below(b.len().saturating_sub(3).max(1));
                for k in 0..3 {
                    if i + k < b.len() {
                        b[i + k] = 0xff;
                    }
                }
            }
            _ => {
                let n = rng.below(b.len());
                b.truncate(n.max(12));
            }
        }
    }
    b
}
