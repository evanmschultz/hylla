//! How a test file declares its modules, line by line: `mod x;` after attributes and a visibility,
//! before a trailing comment. The test-group guards in `xtask/tests/nextest_groups.rs` and the
//! real-app suite checks in `gate_map.rs` both read `tests/it/main.rs` through it, so the two
//! never disagree on which modules cargo compiles.

/// A module name as its file is named: `r#break` is `break.rs`.
pub(crate) fn unraw(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

/// Whether `name` is one plain Rust name, raw or not.
pub(crate) fn plain(name: &str) -> bool {
    let name = unraw(name);
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether `main`, the text of a `tests/it/main.rs`, declares the module `name`.
pub(crate) fn declares(main: &str, name: &str) -> bool {
    main.lines()
        .any(|line| declared_module(line).is_some_and(|m| unraw(m) == unraw(name)))
}

/// The module one line declares, `mod x;`, after its attributes and its visibility and before a
/// trailing comment.
pub(crate) fn declared_module(line: &str) -> Option<&str> {
    module_item(line).and_then(|(_, name, inline)| (!inline).then_some(name))
}

/// One line before its trailing comment: the insides of the attributes it starts with, and what
/// follows them. `None` when an attribute is not closed on the line.
pub(crate) fn attributes(line: &str) -> Option<(Vec<&str>, &str)> {
    let mut line = line.split("//").next()?.trim();
    let mut attrs = Vec::new();
    while let Some(rest) = line.strip_prefix("#[") {
        let mut depth = 1usize;
        let close = rest.char_indices().find_map(|(at, c)| {
            match c {
                '[' => depth += 1,
                ']' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(at)
        })?;
        attrs.push(&rest[..close]);
        line = rest[close + 1..].trim_start();
    }
    Some((attrs, line))
}

/// The module one line declares, with the attributes on that line and whether its body is inline:
/// `mod x;` or `mod x {`, after attributes and a visibility.
pub(crate) fn module_item(line: &str) -> Option<(Vec<&str>, &str, bool)> {
    let (attrs, mut line) = attributes(line)?;
    if let Some(rest) = line.strip_prefix("pub") {
        line = match rest.strip_prefix('(') {
            Some(scoped) => scoped[scoped.find(')')? + 1..].trim_start(),
            None if rest.starts_with(char::is_whitespace) => rest.trim_start(),
            None => line,
        };
    }
    let rest = line.strip_prefix("mod")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim();
    let (name, inline) = match rest.split_once('{') {
        Some((name, _)) => (name.trim_end(), true),
        None => (rest.strip_suffix(';')?.trim_end(), false),
    };
    plain(name).then_some((attrs, name, inline))
}
