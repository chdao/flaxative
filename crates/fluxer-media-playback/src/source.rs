//! Where a player's bytes come from.

use std::io;
use std::sync::Arc;

/// The bytes of one media file, read at any offset. Blocking: the player calls it only from
/// its demux thread, so an implementation may wait for the network (the app's
/// `HttpRangeSource` does). An error ends playback with [`crate::PlaybackError::Io`], whose text
/// holds only the error's kind, never a URL.
#[allow(clippy::len_without_is_empty)]
pub trait ByteSource: Send + Sync {
    /// The size of the file, when known (it lets the demuxer seek from the end).
    fn len(&self) -> Option<u64>;

    /// Reads up to `buf.len()` bytes at `offset`; `Ok(0)` is the end of the file.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize>;
}

/// A file held in memory (tests, and small files the app already has).
#[derive(Clone, Debug)]
pub struct MemorySource(pub Arc<[u8]>);

impl ByteSource for MemorySource {
    fn len(&self) -> Option<u64> {
        Some(self.0.len() as u64)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let Ok(start) = usize::try_from(offset) else {
            return Ok(0);
        };
        let Some(rest) = self.0.get(start..) else {
            return Ok(0);
        };
        let n = rest.len().min(buf.len());
        buf[..n].copy_from_slice(&rest[..n]);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_source_reads_within_bounds() {
        let source = MemorySource(Arc::from(&b"hello"[..]));
        let mut buf = [0u8; 4];
        assert_eq!(source.read_at(3, &mut buf).unwrap(), 2);
        assert_eq!(&buf[..2], b"lo");
        assert_eq!(source.read_at(5, &mut buf).unwrap(), 0);
        assert_eq!(source.read_at(u64::MAX, &mut buf).unwrap(), 0);
        assert_eq!(source.len(), Some(5));
    }
}
