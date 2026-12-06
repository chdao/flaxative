//! The natural voice's catalogue and voice tables (read aloud plan Task 6).

use flaxative_speech::assets::{BASE_URL, Catalogue, MODEL, VOICE_SIZE, VOICES, hex_string, voice};
use flaxative_speech::kokoro::session::{STYLE_DIM, STYLE_ROWS, VoiceTable};

#[test]
fn catalogue_matches_kc() {
    let ids: Vec<&str> = VOICES.iter().map(|(id, _)| *id).collect();
    assert_eq!(
        ids,
        [
            "af_heart",
            "af_bella",
            "af_nicole",
            "af_sarah",
            "af_kore",
            "am_michael",
            "am_fenrir",
            "am_puck",
            "bf_emma",
            "bf_isabella",
            "bm_george",
            "bm_fable"
        ]
    );
    assert!(VOICES.iter().all(|(_, spec)| spec.size == VOICE_SIZE));
    assert_eq!(VOICE_SIZE, 522_240);
    assert_eq!(MODEL.size, 92_361_116);
    assert_eq!(
        hex_string(&MODEL.sha256),
        "fbae9257e1e05ffc727e951ef9b9c98418e6d79f1c9b6b13bd59f5c9028a1478"
    );
    assert_eq!(
        hex_string(&voice("af_heart").unwrap().sha256),
        "d583ccff3cdca2f7fae535cb998ac07e9fcb90f09737b9a41fa2734ec44a8f0b"
    );
    assert!(voice("zz_nobody").is_none());
    let catalogue = Catalogue::kokoro();
    assert_eq!(catalogue.base.as_str(), BASE_URL);
    let model_url = catalogue.model.url_on(&catalogue.base);
    assert!(model_url.as_str().starts_with(BASE_URL));
    assert!(model_url.as_str().ends_with("/onnx/model_quantized.onnx"));
    for (id, spec) in &catalogue.voices {
        assert!(
            spec.url_on(&catalogue.base)
                .as_str()
                .ends_with(&format!("/voices/{id}.bin"))
        );
        assert_eq!(
            spec.file_name(),
            format!("{}.bin", hex_string(&spec.sha256))
        );
    }
    assert_eq!(
        MODEL.file_name(),
        format!("{}.onnx", hex_string(&MODEL.sha256))
    );
    let local = url::Url::parse("http://127.0.0.1:9/base/").unwrap();
    assert_eq!(
        MODEL.url_on(&local).as_str(),
        "http://127.0.0.1:9/base/onnx/model_quantized.onnx"
    );
}

fn synthetic_table() -> Vec<u8> {
    let mut bytes = Vec::with_capacity(STYLE_ROWS * STYLE_DIM * 4);
    for row in 0..STYLE_ROWS {
        for _ in 0..STYLE_DIM {
            bytes.extend_from_slice(&(row as f32).to_le_bytes());
        }
    }
    bytes
}

#[test]
fn voice_table_rejects_wrong_size() {
    let mut bytes = synthetic_table();
    assert_eq!(bytes.len() as u64, VOICE_SIZE);
    bytes.pop();
    assert!(VoiceTable::from_bytes(&bytes).is_err());
    assert!(VoiceTable::from_bytes(&[]).is_err());
}

#[test]
fn style_row_is_clamped() {
    let table = VoiceTable::from_bytes(&synthetic_table()).unwrap();
    assert!(table.style(0).iter().all(|v| *v == 0.0));
    assert!(table.style(42).iter().all(|v| *v == 42.0));
    assert!(table.style(509).iter().all(|v| *v == 509.0));
    assert!(table.style(5000).iter().all(|v| *v == 509.0));
}

#[test]
fn a_missing_runtime_library_is_an_error_not_a_panic() {
    use flaxative_speech::kokoro::session::{SessionError, init_runtime};
    let missing = std::path::Path::new("/nonexistent/libonnxruntime.so.1");
    assert!(matches!(
        init_runtime(Some(missing)),
        Err(SessionError::Runtime(_))
    ));
    // An existing file that is no library: ort panics inside, caught.
    let not_a_library = std::env::current_exe().unwrap().with_extension("not-a-lib");
    std::fs::write(&not_a_library, b"not a shared library").unwrap();
    let result = init_runtime(Some(&not_a_library));
    let _ = std::fs::remove_file(&not_a_library);
    assert!(
        matches!(result, Err(SessionError::Runtime(_))),
        "{result:?}"
    );
}
