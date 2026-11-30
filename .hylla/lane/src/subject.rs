//! The commit subject rule: one lowercase conventional subject, no body, no trailer.

use crate::rules::Refusal;

/// Types a subject may start with.
pub const TYPES: [&str; 11] = [
    "feat", "fix", "docs", "test", "refactor", "perf", "build", "ci", "chore", "style", "revert",
];

/// Longest subject accepted, in characters.
pub const MAX_LEN: usize = 200;

/// Checks `type(scope): text` or `type: text`. The type and scope are lowercase; the text
/// starts with a lowercase letter or a digit and has no trailing period. One line only: no
/// control character, so no body and no trailer can ride along.
pub fn check_subject(subject: &str) -> Result<(), Refusal> {
    if subject.chars().any(char::is_control) {
        return Err(Refusal::BadSubject(
            "the subject must be one line with no tab",
        ));
    }
    if subject.chars().count() > MAX_LEN {
        return Err(Refusal::BadSubject(
            "the subject is longer than 200 characters",
        ));
    }
    let Some((head, text)) = subject.split_once(": ") else {
        return Err(Refusal::BadSubject(
            "the subject has no \"type: \" at its start",
        ));
    };
    let (kind, scope) = match head.split_once('(') {
        Some((kind, rest)) => match rest.strip_suffix(')') {
            Some(scope) => (kind, Some(scope)),
            None => return Err(Refusal::BadSubject("the scope is not closed")),
        },
        None => (head, None),
    };
    if !TYPES.contains(&kind) {
        return Err(Refusal::BadSubject("the type is not a conventional type"));
    }
    if let Some(scope) = scope {
        let scope_ok = !scope.is_empty()
            && scope
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !scope_ok {
            return Err(Refusal::BadSubject(
                "the scope is not lowercase letters, digits or -",
            ));
        }
    }
    let starts_ok = text
        .chars()
        .next()
        .is_some_and(|c| c.is_lowercase() || c.is_ascii_digit());
    if !starts_ok {
        return Err(Refusal::BadSubject(
            "the text after the colon must start with a lowercase letter or a digit",
        ));
    }
    if text.ends_with('.') || text.ends_with(' ') {
        return Err(Refusal::BadSubject(
            "the subject ends with a period or a space",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn good_subjects() {
        for s in [
            "fix(board): the move keeps its rank",
            "feat: add lane",
            "build(version): the phone app is 0.0.6",
            "docs(skills): the retro skill no longer reads tokeneconomizer",
            "refactor(xtask): remove the dead ci-job pre-push",
            "test(lane): 2 more cases",
            "chore: keep README and API names",
        ] {
            assert_eq!(check_subject(s), Ok(()), "{s}");
        }
    }

    #[test]
    fn bad_subjects() {
        let long = format!("fix: {}", "a".repeat(200));
        for s in [
            "",
            "fix the board",
            "Fix(board): x",
            "fix(Board): x",
            "fix(board): The move",
            "fix(board): the move.",
            "fix(board): the move ",
            "fix(board):the move",
            "fix(board: x",
            "fix(): x",
            "wip: x",
            "fix: x\n\nbody",
            "fix: x\nCo-authored-by: a <a@b>",
            "fix: a\tb",
            "fix: x\r",
            "fix:  x",
            "Merge branch 'main'",
            long.as_str(),
        ] {
            assert!(
                matches!(check_subject(s), Err(Refusal::BadSubject(_))),
                "{s:?}"
            );
        }
    }
}
