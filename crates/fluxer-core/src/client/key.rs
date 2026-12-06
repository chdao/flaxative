//! [`AccountKey`]: the name of one account of the client (spec §5.1, plan decision 10).

use std::fmt;

/// One account of the client: a number that is never reused, shown as `a<N>`.
///
/// It names the account's folders (`accounts/<N>/`) and is how logs name an account
/// (`account = %key`), never by username, user id or token. The first account is
/// [`AccountKey::FIRST`]; `settings.toml` stores the next number to hand out. `0` is never
/// a key, so a stored `0` reads as no key ([`AccountKey::from_stored`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccountKey(u32);

impl AccountKey {
    /// The first account's key: `1`, `a1`.
    pub const FIRST: AccountKey = AccountKey(1);

    /// The number, as stored and as the folder is named.
    #[must_use]
    pub fn get(self) -> u32 {
        self.0
    }

    /// The key a stored number names; `None` for `0`, which is never a key.
    #[must_use]
    pub fn from_stored(n: u32) -> Option<AccountKey> {
        (n != 0).then_some(AccountKey(n))
    }
}

impl fmt::Display for AccountKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_key_display_is_a_number_with_a() {
        assert_eq!(AccountKey::FIRST.to_string(), "a1");
        assert_eq!(AccountKey::FIRST.get(), 1);
        let key = AccountKey::from_stored(42).expect("42 is a key");
        assert_eq!(key.to_string(), "a42");
        assert_eq!(format!("{key}"), "a42");
        assert_eq!(key.get(), 42);
        assert_eq!(
            AccountKey::from_stored(u32::MAX).map(|key| key.to_string()),
            Some(format!("a{}", u32::MAX))
        );
    }

    #[test]
    fn account_key_zero_is_not_stored() {
        assert_eq!(AccountKey::from_stored(0), None);
        assert_eq!(AccountKey::from_stored(1), Some(AccountKey::FIRST));
        for n in [1, 2, 7, u32::MAX] {
            assert_eq!(AccountKey::from_stored(n).map(AccountKey::get), Some(n));
        }
    }
}
