// Test support (the text ledger's pseudo mode): may set the process language, and its literals
// are not counted by the ratchet.
pub fn pseudo() {
    flaxative_i18n::set_language("x-pseudo");
    let _ = "Fixture scene text";
}
