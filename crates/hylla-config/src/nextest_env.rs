//! Which nextest test group runs this process, read here because this crate is the workspace's
//! sole env reader.
//!
//! Neither name carries [`crate::ENV_PREFIX`]: nextest sets both on every test process it starts.

/// Set by nextest on every test process it starts.
pub const NEXTEST_VAR: &str = "NEXTEST";

/// The test group nextest runs this test in, `@global` when in none. A nextest older than 0.9.90
/// sets no group.
pub const NEXTEST_TEST_GROUP_VAR: &str = "NEXTEST_TEST_GROUP";

/// The group nextest runs this test in: `None` when nextest did not start this process or named
/// no group. A group left set outside nextest, as under a plain `cargo test`, is not a group.
#[must_use]
pub fn nextest_test_group() -> Option<String> {
    std::env::var_os(NEXTEST_VAR)?;
    std::env::var(NEXTEST_TEST_GROUP_VAR).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RestoreVar;

    /// A group counts only under nextest, each case named.
    #[test]
    fn a_group_counts_only_under_nextest() {
        let _guard = crate::lock_env();
        let nextest = RestoreVar::unset(NEXTEST_VAR);
        let group = RestoreVar::unset(NEXTEST_TEST_GROUP_VAR);
        let cases = [
            ("plain cargo test", None, None, None),
            (
                "plain cargo test, a group left set",
                None,
                Some("@global"),
                None,
            ),
            ("nextest naming no group", Some("1"), None, None),
            (
                "nextest, in a group",
                Some("1"),
                Some("real-server"),
                Some("real-server"),
            ),
            (
                "nextest, in no group",
                Some("1"),
                Some("@global"),
                Some("@global"),
            ),
        ];
        for (case, marker, declared, expected) in cases {
            match marker {
                Some(value) => nextest.overwrite(value),
                None => nextest.clear(),
            }
            match declared {
                Some(value) => group.overwrite(value),
                None => group.clear(),
            }
            assert_eq!(nextest_test_group().as_deref(), expected, "{case}");
        }
    }

    #[test]
    fn the_names_are_not_in_the_product_namespace() {
        for name in [NEXTEST_VAR, NEXTEST_TEST_GROUP_VAR] {
            assert!(!name.starts_with(crate::ENV_PREFIX), "{name}");
        }
    }
}
