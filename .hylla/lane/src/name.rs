//! Session names and branch names, checked before any of them reaches git.

use crate::rules::Refusal;

/// A board session name, such as `napier`, `orch2` or `astra5c`: the caller's claim, and the key
/// the declared agent type is read by. Its spelling grants nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionName(String);

impl SessionName {
    /// Accepts a lowercase letter, then up to 39 lowercase letters, digits or `-`.
    pub fn parse(raw: &str) -> Result<Self, Refusal> {
        let mut chars = raw.chars();
        let first_ok = chars.next().is_some_and(|c| c.is_ascii_lowercase());
        let rest_ok = chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if first_ok && rest_ok && raw.len() <= 40 {
            Ok(Self(raw.to_owned()))
        } else {
            Err(Refusal::BadName)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for SessionName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A branch name a new lane may take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchName(String);

impl BranchName {
    /// Accepts lowercase letters, digits, `-` and `/`, starting with a letter or digit; refuses
    /// `main`, `HEAD`, a trailing `/` and `//`. Git's own `check-ref-format` runs after this.
    pub fn parse(raw: &str) -> Result<Self, Refusal> {
        let first_ok = raw
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
        let chars_ok = raw
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '/');
        let shape_ok = !raw.ends_with('/') && !raw.contains("//") && raw.len() <= 120;
        let free = raw != crate::DEFAULT_BRANCH && raw != "HEAD";
        if first_ok && chars_ok && shape_ok && free {
            Ok(Self(raw.to_owned()))
        } else {
            Err(Refusal::BadBranch)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for BranchName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_names() {
        for n in ["orch", "orch2", "astra5c", "a", "b-1"] {
            assert!(SessionName::parse(n).is_ok(), "{n}");
        }
        let long = "a".repeat(41);
        for n in [
            "",
            "Orch",
            "2orch",
            "-x",
            "a b",
            "a_b",
            "a.b",
            long.as_str(),
        ] {
            assert_eq!(SessionName::parse(n), Err(Refusal::BadName), "{n}");
        }
    }

    #[test]
    fn branch_names() {
        for b in ["git-tool", "fix/board-move", "a1", "2026-x"] {
            assert!(BranchName::parse(b).is_ok(), "{b}");
        }
        for b in [
            "", "main", "HEAD", "-x", "/x", "x/", "a//b", "A", "a b", "a..b", "a.lock", "a~1",
            "a:b", "@{1}",
        ] {
            assert_eq!(BranchName::parse(b), Err(Refusal::BadBranch), "{b}");
        }
    }
}
