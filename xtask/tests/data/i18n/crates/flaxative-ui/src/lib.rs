use flaxative_i18n::{msg, t, tf};

pub const TITLE: &str = msg!("Time format");
pub const KEY: &str = msg!(ctx: "keyboard-key-name", "Delete");
pub const DELETE: &str = msg!("Delete");

// "A commented out label" and msg!("Line comment mark")
/* msg!("Block comment mark") */
/// A doc comment: `msg!("Doc comment mark")`.
pub fn greeting(name: &str) -> String {
    tf!("Welcome back, {name}!", name = name)
}

pub fn label() -> &'static str {
    "Unmarked label"
}

pub fn other() -> &'static str {
    "Another unmarked label"
}

pub fn key() -> &'static str {
    "user_id"
}

pub fn font() -> &'static str {
    "Fira Code"
}

pub fn shown() -> &'static str {
    t(TITLE)
}

mod helper;

#[cfg(test)]
mod more_tests;

#[cfg(test)]
mod tests {
    const ONLY: &str = msg!("Only in a test");

    #[test]
    fn f() {
        let _ = "Test text here";
    }
}
