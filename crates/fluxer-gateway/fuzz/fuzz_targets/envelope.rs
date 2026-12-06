//! Whatever bytes the server sends as a frame, parsing them and running the state machine on
//! the result must not panic.
//!
//! The input is split on newlines into messages; each one that parses as an `Envelope` is fed
//! to a `GatewayMachine` after a socket-open, so sequences such as HELLO, READY, garbage
//! dispatch are reachable.
#![no_main]

use std::time::{Duration, Instant};

use fluxer_gateway::{GatewayMachine, Input};
use fluxer_proto::Envelope;
use fluxer_proto::gateway::ClientProperties;
use libfuzzer_sys::fuzz_target;
use secrecy::SecretString;

fuzz_target!(|data: &[u8]| {
    let mut machine =
        GatewayMachine::new(SecretString::from("flx_fuzz"), ClientProperties::default())
            .with_seed(1);
    let start = Instant::now();
    machine.handle(Input::SocketOpen);
    for (index, message) in data.split(|byte| *byte == b'\n').enumerate() {
        let Ok(frame) = serde_json::from_slice::<Envelope>(message) else {
            continue;
        };
        // Frames survive a round trip through their own serialization.
        let json = serde_json::to_vec(&frame).expect("an envelope always serializes");
        let again: Envelope = serde_json::from_slice(&json).expect("and parses back");
        assert_eq!(again.op, frame.op);
        assert_eq!(again.s, frame.s);
        assert_eq!(again.t, frame.t);

        machine.handle(Input::Frame(frame));
        machine.handle(Input::Tick(start + Duration::from_secs(index as u64 * 20)));
    }
});
