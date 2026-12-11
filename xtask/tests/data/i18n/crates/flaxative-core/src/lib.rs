use flaxative_i18n::msg;

pub const NEW: &str = msg!(ctx: "forum-card-footer", "{count, plural, one {# new} other {# new}}");

pub fn hello() -> &'static str {
    "Hello there"
}
