//! The natural voice's assets (read aloud spec §6.1, the fork's `NaturalTtsContract.ts`, `KC`):
//! the Kokoro-82M q8 model and the 12 voice tables, pinned to a Hugging Face revision, each
//! with its size and SHA-256. Downloaded on first use into `natural-voice/` as
//! `<sha256>.onnx` / `<sha256>.bin` (`apps/flaxative`'s speech runtime); never shipped.
//!
//! The ids, names and accents of the voices live in `flaxative-core::read_aloud::voices` (the
//! settings and the rules need them, and the core may not depend on this crate); a test of
//! `apps/flaxative` pins that both list the same ids in the same order (read aloud Decision 3).

use url::Url;

/// The pinned revision of `onnx-community/Kokoro-82M-v1.0-ONNX` (`KC:6-7`).
pub const BASE_URL: &str = "https://huggingface.co/onnx-community/Kokoro-82M-v1.0-ONNX/resolve/1939ad2a8e416c0acfeecc08a694d14ef25f2231";

/// 510 rows × 256 little-endian `f32`.
pub const VOICE_SIZE: u64 = 522_240;

/// One file of the catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssetSpec {
    /// Below the base URL.
    pub path: &'static str,
    pub size: u64,
    pub sha256: [u8; 32],
}

impl AssetSpec {
    /// The file's URL below `base` (the catalogue's, or a test server's).
    #[must_use]
    pub fn url_on(&self, base: &Url) -> Url {
        let mut text = base.as_str().trim_end_matches('/').to_owned();
        text.push('/');
        text.push_str(self.path);
        Url::parse(&text).unwrap_or_else(|_| base.clone())
    }

    /// The cached file's name: its SHA-256 in lower-case hex and its extension
    /// (`NaturalTts.ts:77-115`).
    #[must_use]
    pub fn file_name(&self) -> String {
        let extension = self.path.rsplit('.').next().unwrap_or("bin");
        format!("{}.{extension}", hex_string(&self.sha256))
    }
}

/// `bytes` in lower-case hex.
#[must_use]
pub fn hex_string(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A 64-digit hex SHA-256 as bytes (the constants below; a bad one fails to compile).
const fn hex(text: &str) -> [u8; 32] {
    const fn digit(c: u8) -> u8 {
        match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            _ => panic!("not a lower-case hex digit"),
        }
    }
    let bytes = text.as_bytes();
    assert!(bytes.len() == 64, "a SHA-256 has 64 hex digits");
    let mut out = [0u8; 32];
    let mut i = 0;
    while i < 32 {
        out[i] = (digit(bytes[2 * i]) << 4) | digit(bytes[2 * i + 1]);
        i += 1;
    }
    out
}

/// `onnx/model_quantized.onnx` (`KC:20-24`).
pub const MODEL: AssetSpec = AssetSpec {
    path: "onnx/model_quantized.onnx",
    size: 92_361_116,
    sha256: hex("fbae9257e1e05ffc727e951ef9b9c98418e6d79f1c9b6b13bd59f5c9028a1478"),
};

/// The 12 voices, best first within each accent (`KC:42`), by id.
pub const VOICES: [(&str, AssetSpec); 12] = [
    (
        "af_heart",
        AssetSpec {
            path: "voices/af_heart.bin",
            size: VOICE_SIZE,
            sha256: hex("d583ccff3cdca2f7fae535cb998ac07e9fcb90f09737b9a41fa2734ec44a8f0b"),
        },
    ),
    (
        "af_bella",
        AssetSpec {
            path: "voices/af_bella.bin",
            size: VOICE_SIZE,
            sha256: hex("f69d836209b78eb8c66e75e3cda491e26ea838a3674257e9d4e5703cbaf55c8b"),
        },
    ),
    (
        "af_nicole",
        AssetSpec {
            path: "voices/af_nicole.bin",
            size: VOICE_SIZE,
            sha256: hex("cd2191ab31b914ed7b318416b0e4440fdf392ddad9106a060819aa600a64f59a"),
        },
    ),
    (
        "af_sarah",
        AssetSpec {
            path: "voices/af_sarah.bin",
            size: VOICE_SIZE,
            sha256: hex("4409fbc125afabacc615d94db5398d847006a737b0247d6892b7a9a0007a2f0a"),
        },
    ),
    (
        "af_kore",
        AssetSpec {
            path: "voices/af_kore.bin",
            size: VOICE_SIZE,
            sha256: hex("9be5221b6a941c04b561959b8ff0b06e809444dcc4ab7e75a7b23606f691819e"),
        },
    ),
    (
        "am_michael",
        AssetSpec {
            path: "voices/am_michael.bin",
            size: VOICE_SIZE,
            sha256: hex("1d1f21dd8da39c30705cd4c75d039d265e9bc4a2a93ed09bc9e1b1225eb95ba1"),
        },
    ),
    (
        "am_fenrir",
        AssetSpec {
            path: "voices/am_fenrir.bin",
            size: VOICE_SIZE,
            sha256: hex("c27989f741f7ee34d273a39d8a595cc0837d35f5ced9a29b7cc162614616df43"),
        },
    ),
    (
        "am_puck",
        AssetSpec {
            path: "voices/am_puck.bin",
            size: VOICE_SIZE,
            sha256: hex("fcf73c989033e9233e0b98713eca600c8c74dcc1614b37009d5450ff4a2274a0"),
        },
    ),
    (
        "bf_emma",
        AssetSpec {
            path: "voices/bf_emma.bin",
            size: VOICE_SIZE,
            sha256: hex("669fe0647f9dd04fcab92f1439a40eeb4c8b4ab1f82e4996fe3d918ce4a63b73"),
        },
    ),
    (
        "bf_isabella",
        AssetSpec {
            path: "voices/bf_isabella.bin",
            size: VOICE_SIZE,
            sha256: hex("3754352c4aaa46d17f27654ab7518d65b62ad6163a0f55a5f4330c2da2c4e94f"),
        },
    ),
    (
        "bm_george",
        AssetSpec {
            path: "voices/bm_george.bin",
            size: VOICE_SIZE,
            sha256: hex("c4b235a4c1f2cd3b939fed08b899ce9385638b763f7b73a59616c4fc9bd6c9bc"),
        },
    ),
    (
        "bm_fable",
        AssetSpec {
            path: "voices/bm_fable.bin",
            size: VOICE_SIZE,
            sha256: hex("f889083196807b4adb15e9204252165f503b8d33d3982e681c52443c49d798f1"),
        },
    ),
];

/// The voice table of `id`.
#[must_use]
pub fn voice(id: &str) -> Option<&'static AssetSpec> {
    VOICES
        .iter()
        .find(|(voice, _)| *voice == id)
        .map(|(_, spec)| spec)
}

/// Where the natural voice's files come from: Hugging Face for the app, a local server in
/// tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalogue {
    pub base: Url,
    pub model: AssetSpec,
    pub voices: Vec<(&'static str, AssetSpec)>,
}

impl Catalogue {
    /// The pinned Kokoro catalogue ([`BASE_URL`], [`MODEL`], [`VOICES`]).
    #[must_use]
    pub fn kokoro() -> Catalogue {
        Catalogue {
            base: Url::parse(BASE_URL).unwrap_or_else(|_| unreachable!("BASE_URL is a valid URL")),
            model: MODEL,
            voices: VOICES.to_vec(),
        }
    }

    /// The table of voice `id` in this catalogue.
    #[must_use]
    pub fn voice(&self, id: &str) -> Option<&AssetSpec> {
        self.voices
            .iter()
            .find(|(voice, _)| *voice == id)
            .map(|(_, spec)| spec)
    }
}
