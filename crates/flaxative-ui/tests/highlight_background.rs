//! Code highlighting off the UI thread (#539): with the worker on, a block the cache does not
//! have is drawn plain while the worker highlights it, then the app is told to draw again and
//! the tokens are in the cache. Its own test binary: the worker is process-wide.

use std::sync::mpsc;
use std::time::Duration;

use flaxative_ui::widgets::rich_text::highlight::{highlight, highlight_cached, in_background};

#[test]
fn blocks_are_highlighted_on_the_worker() {
    let (done, finished) = mpsc::channel();
    assert!(in_background(move || {
        let _ = done.send(());
    }));
    let source = "interface Point { x: number; y: number }\nconst p: Point = { x: 1, y: 2 };\n";
    assert!(
        highlight_cached("ts", source).is_none(),
        "plain until the worker is done"
    );
    // Asked again before it is done: not queued twice.
    let _ = highlight_cached("ts", source);
    finished
        .recv_timeout(Duration::from_secs(30))
        .expect("the worker reports the block");
    let tokens = highlight_cached("ts", source).expect("highlighted now");
    assert_eq!(
        *tokens,
        highlight("ts", source).expect("TypeScript highlights")
    );
    // A block that stays plain is remembered as such, without asking again.
    assert!(highlight_cached("text", "plain").is_none());
    finished
        .recv_timeout(Duration::from_secs(30))
        .expect("the plain block is reported too");
    assert!(highlight_cached("text", "plain").is_none());
    assert!(
        finished.recv_timeout(Duration::from_millis(200)).is_err(),
        "no work for a block the cache has"
    );
}
