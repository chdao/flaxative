//! zstd streaming codec of `compress=zstd-stream`.
//!
//! Each direction of a connection is one continuous zstd stream. Every WebSocket message is
//! the next piece of it, flushed so that the receiver can decode the whole message at once
//! (`GatewayCompression.ts` in the fork's client, `gateway_compress.erl` in its gateway). A
//! codec therefore lives exactly as long as its socket and must see every message in order.
//!
//! Public so that test servers and `fluxer-devserver` speak the same framing.

use std::io;

use zstd::stream::raw::{CParameter, DParameter, Decoder, Encoder, InBuffer, Operation, OutBuffer};

/// Compression level both sides use (`ZSTD_STREAM_LEVEL` / `ZSTD_COMPRESSION_LEVEL`).
pub const ZSTD_LEVEL: i32 = 3;
/// Largest window either side accepts (`ZSTD_DECOMPRESS_WINDOW_LOG_MAX` in the gateway).
pub const ZSTD_WINDOW_LOG_MAX: u32 = 21;
/// Largest decompressed size of one message. Far above any real payload; it bounds what a
/// hostile or broken stream can make the client allocate.
pub const MAX_DECOMPRESSED_MESSAGE: usize = 64 * 1024 * 1024;

const CHUNK: usize = 64 * 1024;

/// The sending half: compresses one message at a time into the stream.
pub struct StreamEncoder {
    encoder: Encoder<'static>,
    chunk: Vec<u8>,
}

impl StreamEncoder {
    /// A fresh stream (level 3, window log 21).
    pub fn new() -> io::Result<Self> {
        let mut encoder = Encoder::new(ZSTD_LEVEL)?;
        encoder.set_parameter(CParameter::WindowLog(ZSTD_WINDOW_LOG_MAX))?;
        Ok(Self {
            encoder,
            chunk: vec![0; CHUNK],
        })
    }

    /// Compresses `message` and flushes: the returned bytes are one binary WebSocket message.
    pub fn compress(&mut self, message: &[u8]) -> io::Result<Vec<u8>> {
        let mut compressed = Vec::with_capacity(message.len() / 2 + 64);
        let mut input = InBuffer::around(message);
        while input.pos() < message.len() {
            let mut output = OutBuffer::around(self.chunk.as_mut_slice());
            self.encoder.run(&mut input, &mut output)?;
            let written = output.pos();
            compressed.extend_from_slice(&self.chunk[..written]);
        }
        loop {
            let mut output = OutBuffer::around(self.chunk.as_mut_slice());
            let pending = self.encoder.flush(&mut output)?;
            let written = output.pos();
            compressed.extend_from_slice(&self.chunk[..written]);
            if pending == 0 {
                return Ok(compressed);
            }
        }
    }
}

/// The receiving half: decompresses one message at a time out of the stream.
pub struct StreamDecoder {
    decoder: Decoder<'static>,
    chunk: Vec<u8>,
}

impl StreamDecoder {
    /// A fresh stream that refuses windows above 2^21 bytes.
    pub fn new() -> io::Result<Self> {
        let mut decoder = Decoder::new()?;
        decoder.set_parameter(DParameter::WindowLogMax(ZSTD_WINDOW_LOG_MAX))?;
        Ok(Self {
            decoder,
            chunk: vec![0; CHUNK],
        })
    }

    /// Decompresses one binary WebSocket message. The result is empty if the message held no
    /// complete data yet. After an error the stream is lost; drop the codec and the socket.
    pub fn decompress(&mut self, message: &[u8]) -> io::Result<Vec<u8>> {
        let mut plain = Vec::new();
        let mut input = InBuffer::around(message);
        loop {
            let consumed_before = input.pos();
            let mut output = OutBuffer::around(self.chunk.as_mut_slice());
            self.decoder.run(&mut input, &mut output)?;
            let written = output.pos();
            plain.extend_from_slice(&self.chunk[..written]);
            if plain.len() > MAX_DECOMPRESSED_MESSAGE {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "decompressed gateway message is too large",
                ));
            }
            let input_done = input.pos() >= message.len();
            if input_done && written < self.chunk.len() {
                return Ok(plain);
            }
            if !input_done && written == 0 && input.pos() == consumed_before {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "zstd decoder made no progress",
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_share_one_stream_and_decode_one_by_one() {
        let mut encoder = StreamEncoder::new().unwrap();
        let mut decoder = StreamDecoder::new().unwrap();
        let first = br#"{"op":10,"d":{"heartbeat_interval":41250}}"#.to_vec();
        let a = encoder.compress(&first).unwrap();
        let b = encoder.compress(&first).unwrap();
        // The second message refers back to the first: one stream, not two frames.
        assert!(b.len() < a.len(), "{} vs {}", b.len(), a.len());
        assert_eq!(decoder.decompress(&a).unwrap(), first);
        assert_eq!(decoder.decompress(&b).unwrap(), first);
    }

    #[test]
    fn messages_larger_than_the_chunk_buffer_roundtrip() {
        let mut encoder = StreamEncoder::new().unwrap();
        let mut decoder = StreamDecoder::new().unwrap();
        // Poorly compressible, several chunks long in both directions.
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let big: Vec<u8> = (0..5 * CHUNK + 123)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect();
        let compressed = encoder.compress(&big).unwrap();
        assert_eq!(decoder.decompress(&compressed).unwrap(), big);
        // Exactly one chunk of output is the loop's edge case.
        let exact = vec![b'x'; CHUNK];
        let compressed = encoder.compress(&exact).unwrap();
        assert_eq!(decoder.decompress(&compressed).unwrap(), exact);
        assert_eq!(
            decoder.decompress(&encoder.compress(b"").unwrap()).unwrap(),
            b""
        );
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        let mut decoder = StreamDecoder::new().unwrap();
        assert!(
            decoder
                .decompress(b"this is not a zstd stream at all")
                .is_err()
        );
    }

    #[test]
    fn a_window_above_the_limit_is_refused() {
        let mut encoder = Encoder::new(ZSTD_LEVEL).unwrap();
        encoder.set_parameter(CParameter::WindowLog(25)).unwrap();
        let data = vec![7u8; 1 << 20];
        let mut compressed = vec![0u8; 1 << 20];
        let mut input = InBuffer::around(&data);
        let mut output = OutBuffer::around(compressed.as_mut_slice());
        encoder.run(&mut input, &mut output).unwrap();
        while encoder.flush(&mut output).unwrap() != 0 {}
        let written = output.pos();
        let mut decoder = StreamDecoder::new().unwrap();
        assert!(decoder.decompress(&compressed[..written]).is_err());
    }
}
