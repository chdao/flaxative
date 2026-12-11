pub fn hello(n: u32) -> String {
    tracing::warn!("Logged text, never shown");
    let _ = x.expect("Never shown either");
    tf!(ctx: "greet", "Hi there {0}", 0 = n)
}
