//! Read one snapshot from the runtime checkout. Never use a partial table or fall back to
//! another checkout: a proof may allow landing without running the gate.
use std::sync::LazyLock;

use anyhow::{Result, ensure};
use serde::{Deserialize, Deserializer};

use super::{Effect, Pat, Reads, Rule};

const FILE: &str = ".github/gate-map.json";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Map<'a> {
    #[serde(borrow)]
    rules: Vec<Rule<'a>>,
    // Test-only package reads select the reader, not its dependents. Compiled-in reads
    // belong in rules. Vitest reads are the files the import graph cannot see.
    reads: Vec<(&'a str, &'a str)>,
    vitest_reads: Vec<(&'a str, &'a str)>,
    pr_both: Vec<&'a str>,
    pub(super) hosted_commands: Vec<(&'a str, &'a str, &'a str)>,
    pub(super) local_tool_modules: Vec<&'a str>,
    pub(super) run_service_items: Vec<(&'a str, &'a str)>,
}

fn parse(text: &str) -> Result<Map<'_>> {
    let data: Map<'_> = serde_json::from_str(text)?;
    ensure!(
        !data.reads.is_empty()
            && !data.vitest_reads.is_empty()
            && !data.pr_both.is_empty()
            && !data.hosted_commands.is_empty()
            && !data.local_tool_modules.is_empty()
            && !data.run_service_items.is_empty(),
        "empty section"
    );
    let word = |s: &str| !s.is_empty() && !s.chars().any(char::is_control);
    ensure!(
        data.reads
            .iter()
            .chain(&data.vitest_reads)
            .chain(&data.run_service_items)
            .all(|(a, b)| word(a) && word(b))
            && data
                .hosted_commands
                .iter()
                .all(|(a, b, c)| word(a) && word(b) && word(c))
            && data
                .local_tool_modules
                .iter()
                .chain(&data.pr_both)
                .all(|s| word(s)),
        "invalid map row"
    );
    for rule in &data.rules {
        ensure!(!rule.effects.is_empty() && word(&rule.why), "empty rule");
        ensure!(
            rule.effects
                .iter()
                .all(|effect| !matches!(effect, Effect::PackageAt(dir) if !dir.ends_with('/'))),
            "invalid package path"
        );
        ensure!(
            matches!(rule.pr, super::PrScope::Default) || matches!(rule.pat, Pat::File(_)),
            "PR exception must name a file"
        );
        let valid = match rule.pat {
            Pat::File(f) => word(f),
            Pat::Under(d) => d.ends_with('/'),
            Pat::InExt(d, e) | Pat::UnderExt(d, e) | Pat::UnderNotExt(d, e) => {
                d.ends_with('/') && e.starts_with('.')
            }
        };
        ensure!(valid, "invalid path pattern");
    }
    ensure!(
        data.rules
            .iter()
            .find(|r| r.pat.matches(FILE))
            .is_some_and(|r| matches!(r.effects.as_slice(), [Effect::Everything])),
        "map must select every job for itself"
    );
    Ok(data)
}

// Keep the bytes alongside the decoded table for the lifetime of this command.
static SOURCE: LazyLock<Result<String>> = LazyLock::new(|| {
    Ok(std::fs::read_to_string(
        crate::workspace_root()?.join(FILE),
    )?)
});
static MAP: LazyLock<Option<Map<'static>>> = LazyLock::new(|| {
    let result = SOURCE
        .as_ref()
        .map_err(|e| anyhow::anyhow!("{e}"))
        .and_then(|text| parse(text));
    match result {
        Ok(map) => Some(map),
        Err(err) => {
            eprintln!("gate-map: {FILE}: {err}; every job required");
            None
        }
    }
});

pub(crate) fn map_valid() -> bool {
    MAP.is_some()
}

#[cfg(test)]
pub(super) fn map() -> &'static Map<'static> {
    MAP.as_ref().expect("invalid checked-in gate map")
}

pub(crate) fn rules() -> &'static [Rule<'static>] {
    MAP.as_ref().map_or(&[], |m| &m.rules)
}
pub(crate) fn reads() -> &'static Reads {
    MAP.as_ref().map_or(&[], |m| &m.reads)
}
pub(super) fn vitest_reads() -> &'static Reads {
    MAP.as_ref().map_or(&[], |m| &m.vitest_reads)
}

/// The walkers stay with the scans that check them. Rules name a group, not its members.
pub(super) fn tests_for<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<&'static [&'static str], D::Error> {
    use super::{
        APP_SRC_WALKERS, APP_TESTS_WALKERS, E2E_WALKERS, OWNED_PROCESS_TEST, PHONE_VITE_TEST,
        WORK_WRITES_TEST,
    };
    Ok(match <&str>::deserialize(d)? {
        "AppSrc" => APP_SRC_WALKERS,
        "AppTests" => APP_TESTS_WALKERS,
        "E2e" => E2E_WALKERS,
        "OwnedProcess" => &[OWNED_PROCESS_TEST],
        "OwnedProcessAndPhone" => &[OWNED_PROCESS_TEST, PHONE_VITE_TEST],
        "WorkWrites" => &[WORK_WRITES_TEST],
        "PackageManager" => &["app/src/packageManager.test.ts"],
        _ => return Err(serde::de::Error::custom("unknown vitest group")),
    })
}
