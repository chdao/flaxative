//! Browser sign-in (#1534): the hand-off code's shape and the answers' redaction.

use fluxer_proto::models::{
    HandoffInitiateResponse, HandoffStatusRequest, HandoffStatusResponse, format_handoff_code,
    parse_handoff_code,
};

const INITIATE: &str = include_str!("../../../fixtures/rest/handoff_initiate.json");
const COMPLETED: &str = include_str!("../../../fixtures/rest/handoff_status_completed.json");

#[test]
fn a_code_is_read_as_the_server_reads_it() {
    assert_eq!(
        parse_handoff_code("ABCDEF-GHJKMN").as_deref(),
        Some("ABCDEFGHJKMN")
    );
    assert_eq!(
        parse_handoff_code("abcdef ghjkmn").as_deref(),
        Some("ABCDEFGHJKMN")
    );
    assert_eq!(format_handoff_code("ABCDEFGHJKMN"), "ABCDEF-GHJKMN");
}

#[test]
fn anything_else_is_not_a_code() {
    for text in [
        "",
        "ABCDEF-GHJKM",
        "ABCDEF-GHJKMNP",
        // `I`, `L`, `O`, `0` and `1` are not in the alphabet.
        "ABCDEF-GHJKMI",
        "ABCDEF-GHJKM0",
        "ABCDEF/../../x",
        "ABCDEF%2FGHJKMN",
        "ÀBCDEF-GHJKMN",
    ] {
        assert_eq!(parse_handoff_code(text), None, "{text:?}");
    }
    assert_eq!(parse_handoff_code(&"A".repeat(4096)), None);
}

#[test]
fn debug_never_prints_the_secrets() {
    let initiate: HandoffInitiateResponse = serde_json::from_str(INITIATE).expect("initiate");
    let printed = format!("{initiate:?}");
    assert!(!printed.contains(initiate.poll_secret.as_deref().expect("a secret")));
    assert!(printed.contains("<redacted>"));

    let completed: HandoffStatusResponse = serde_json::from_str(COMPLETED).expect("completed");
    let printed = format!("{completed:?}");
    assert!(!printed.contains(completed.token.as_deref().expect("a token")));

    let request = HandoffStatusRequest {
        poll_secret: "hunter2-secret".to_owned(),
        grant: Some("a-grant".to_owned()),
    };
    let printed = format!("{request:?}");
    assert!(!printed.contains("hunter2-secret") && !printed.contains("a-grant"));
}

#[test]
fn a_status_request_without_a_grant_sends_only_the_secret() {
    let request = HandoffStatusRequest {
        poll_secret: "s".to_owned(),
        grant: None,
    };
    assert_eq!(
        serde_json::to_value(&request).expect("json"),
        serde_json::json!({"poll_secret": "s"})
    );
}
