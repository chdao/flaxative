//! The spool: a recording's samples on disk while it runs and until it is encoded.
//!
//! The format is raw little-endian mono `i16` at [`SAMPLE_RATE`](super::SAMPLE_RATE), with
//! no header. 20 minutes is 115 MB, too much for memory, harmless on disk for the length of
//! one recording (spec §7.1). The file is created new, mode 0600 on Unix; the caller names
//! it (by a random id) and deletes it. `Debug` never shows the path.

use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::ops::Range;
use std::path::Path;

/// Bytes per sample.
const SAMPLE_BYTES: u64 = 2;

/// Writes a spool file.
pub struct SpoolWriter {
    file: BufWriter<File>,
    samples: u64,
}

impl fmt::Debug for SpoolWriter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SpoolWriter({} samples)", self.samples)
    }
}

impl SpoolWriter {
    /// Creates the file at `path`; fails when it exists. Mode 0600 on Unix.
    pub fn create(path: &Path) -> io::Result<Self> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(path)?;
        Ok(Self {
            file: BufWriter::with_capacity(64 * 1024, file),
            samples: 0,
        })
    }

    /// Appends `samples`.
    pub fn write(&mut self, samples: &[i16]) -> io::Result<()> {
        let mut bytes = Vec::with_capacity(samples.len() * 2);
        for s in samples {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        self.file.write_all(&bytes)?;
        self.samples += samples.len() as u64;
        Ok(())
    }

    /// The samples written so far.
    pub fn samples(&self) -> u64 {
        self.samples
    }

    /// Flushes and syncs the file; returns the number of samples it holds.
    pub fn finish(self) -> io::Result<u64> {
        let samples = self.samples;
        let file = self.file.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        Ok(samples)
    }
}

/// Reads a spool file.
pub struct SpoolReader {
    file: File,
    len: u64,
}

impl fmt::Debug for SpoolReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SpoolReader({} samples)", self.len)
    }
}

impl SpoolReader {
    /// Opens the spool at `path`. A torn last sample (an odd byte count, from a write cut
    /// short) is not read.
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let len = file.metadata()?.len() / SAMPLE_BYTES;
        Ok(Self { file, len })
    }

    /// The number of samples.
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Whether the spool holds no sample.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn clamp(&self, range: Range<u64>) -> Range<u64> {
        let end = range.end.min(self.len);
        range.start.min(end)..end
    }

    /// The samples of `range`, clamped to the spool.
    pub fn read_range(&mut self, range: Range<u64>) -> io::Result<Vec<i16>> {
        let range = self.clamp(range);
        let mut out = Vec::with_capacity((range.end - range.start) as usize);
        self.blocks(range, 64 * 1024, &mut |block| {
            out.extend_from_slice(block);
            Ok(())
        })?;
        Ok(out)
    }

    /// Calls `f` with the samples of `range` (clamped) in blocks of at most `block` samples
    /// (at least 1); the last block may be shorter.
    pub fn blocks(
        &mut self,
        range: Range<u64>,
        block: usize,
        f: &mut dyn FnMut(&[i16]) -> io::Result<()>,
    ) -> io::Result<()> {
        let range = self.clamp(range);
        let block = block.max(1);
        self.file
            .seek(SeekFrom::Start(range.start * SAMPLE_BYTES))?;
        let mut left = range.end - range.start;
        let mut bytes = vec![0u8; block * 2];
        let mut samples = Vec::with_capacity(block);
        while left > 0 {
            let n = (left.min(block as u64)) as usize;
            self.file.read_exact(&mut bytes[..n * 2])?;
            samples.clear();
            samples.extend(
                bytes[..n * 2]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&b| i16::from_le_bytes(b)),
            );
            f(&samples)?;
            left -= n as u64;
        }
        Ok(())
    }

    /// The loudest `|s| / 32768` of each of `bins` parts of the spool (at least one), as
    /// [`edit::outline`](crate::edit::outline)'s buckets (`computePeaks`): `floor(len / bins)`
    /// samples per bin (at least one), the last bin also taking the remainder. A spool shorter
    /// than `bins` fills one bin per sample and leaves the rest at 0.
    pub fn peaks(&mut self, bins: usize) -> io::Result<Vec<f32>> {
        let bins = bins.max(1);
        let mut peaks = vec![0.0f32; bins];
        let per_bin = ((self.len / bins as u64).max(1)) as usize;
        let mut index = 0usize;
        self.blocks(0..self.len, 64 * 1024, &mut |block| {
            for &s in block {
                let bin = (index / per_bin).min(bins - 1);
                let peak = (f32::from(s) / 32_768.0).abs().min(1.0);
                if peak > peaks[bin] {
                    peaks[bin] = peak;
                }
                index += 1;
            }
            Ok(())
        })?;
        Ok(peaks)
    }
}
