//! Protocol version negotiation (M3 T5, `05_protocol_and_ledger.md` §11): incompatible
//! **major** versions reject; **minor** version differences stay backward compatible.

/// `true` if `remote` and `local` share the same major version component (the part before the
/// first `.`). Malformed version strings compare by their whole value, so an unparseable
/// version is never silently treated as compatible with a different unparseable one.
pub fn is_major_compatible(remote: &str, local: &str) -> bool {
    major_version(remote) == major_version(local)
}

fn major_version(version: &str) -> &str {
    version.split('.').next().unwrap_or(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_major_different_minor_is_compatible() {
        assert!(is_major_compatible("1.3.0", "1.0.0"));
    }

    #[test]
    fn different_major_is_incompatible() {
        assert!(!is_major_compatible("2.0.0", "1.0.0"));
    }
}
