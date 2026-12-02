//! The reasoning-effort domain is ONE domain, and this is what says so.
//!
//! [`ReasoningEffort::ALL`] is generated beside the enum, so Rust cannot hold a
//! second copy. What Rust cannot reach still can: the settings panel compiles
//! its own list of what an operator may PICK, the e2e spec compiles a third to
//! range over, and five doc surfaces spell the domain out in prose. A token the
//! panel offers and the enum refuses is a 400 the operator meets after choosing
//! it; a tier added to the enum that the panel never offers is unreachable from
//! the only screen that sets it; and a prose list one tier short tells someone
//! their token is invalid when it is not. None of the three is visible to
//! `tsc`, to `biome`, or to a spec whose range is its own copy.
//!
//! A DISAGREEMENT IS RED HERE, in both directions, in the ordinary workspace
//! suite. The FE files are read as bytes because no wire surface serves this
//! domain — that derivation is `docs/DEFERRED.md` AF61, and until it exists a
//! ratchet is the honest instrument.

use hylla_config::ReasoningEffort;
use std::path::{Path, PathBuf};

/// The panel's pickable tiers.
const PANEL: &str = "app/src/settings/sections/AlgoModelsPanel.tsx";
/// The spec's range over them.
const SPEC: &str = "app/tests/e2e/settings-algo-models.spec.ts";

/// The surfaces that SPELL the domain out for a reader, each in its own words.
///
/// The operator's refusal is not here: it interpolates
/// [`ReasoningEffort::domain`], so it cannot go stale and has nothing to check.
const PROSE: &[&str] = &[
    "README.md",
    "crates/hylla-config/src/models.rs",
    "crates/hylla-config/src/lib.rs",
    "crates/hylla-mcp/src/tools/settings.rs",
    "app/src/lib/hylla/types.ts",
];

fn tokens() -> Vec<&'static str> {
    ReasoningEffort::ALL.iter().map(|e| e.as_str()).collect()
}

fn repo_file(relative: &str) -> PathBuf {
    Path::new(hylla_config::source_root::test_package_dir_str())
        .join("../..")
        .join(relative)
}

fn read_repo_file(relative: &str) -> String {
    let path = repo_file(relative);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: unreadable ({e})", path.display()))
}

/// The string literals of a `const <NAME> = [ … ]` declaration, in source order.
///
/// Panics on anything it cannot read as that declaration. A parse that returns
/// nothing would agree with every list there is, so an unreadable source is a
/// FAILURE rather than a pass — undecidable denies.
fn listed(source: &str, name: &str, whose: &str) -> Vec<String> {
    let opener = format!("const {name} = [");
    let Some(start) = source.find(&opener) else {
        panic!("{whose}: no `{opener}` to range over");
    };
    let body_at = start + opener.len();
    let Some(len) = source[body_at..].find(']') else {
        panic!("{whose}: `{opener}` never closes");
    };
    let tokens: Vec<String> = source[body_at..body_at + len]
        .split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect();
    assert!(
        !tokens.is_empty(),
        "{whose}: an empty `{name}` is a read that found nothing, not a domain"
    );
    tokens
}

fn listed_in_file(relative: &str, name: &str) -> Vec<String> {
    listed(&read_repo_file(relative), name, relative)
}

/// Is `token` a WORD here, rather than a run inside a longer one?
///
/// `low` sits inside `follow` and `allow`, and `high` inside `xhigh` — a naive
/// `contains` would call a sentence about following an enumeration of the
/// domain and force every other tier into it.
fn names(line: &str, token: &str) -> bool {
    let bounded = |c: Option<char>| !c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-');
    let mut from = 0;
    while let Some(at) = line[from..].find(token) {
        let start = from + at;
        let end = start + token.len();
        if bounded(line[..start].chars().next_back()) && bounded(line[end..].chars().next()) {
            return true;
        }
        from = start + 1;
    }
    false
}

/// The lines of `source` that ENUMERATE the domain: two or more tiers named on
/// one line is a list, whatever punctuation joins them.
///
/// Scoping on shape rather than on spelling is what lets one check cover a
/// pipe-joined docstring, a Markdown table cell and a TSDoc comment at once —
/// none of which can be matched by a single rendered string.
fn enumerating_lines(source: &str) -> Vec<(usize, &str)> {
    source
        .lines()
        .enumerate()
        .filter(|(_, line)| tokens().iter().filter(|t| names(line, t)).count() >= 2)
        .map(|(i, line)| (i + 1, line))
        .collect()
}

#[test]
fn the_panel_offers_exactly_the_tiers_this_crate_accepts() {
    let accepted = tokens();
    let offered = listed_in_file(PANEL, "EFFORTS");
    assert_eq!(
        offered, accepted,
        "{PANEL} offers {offered:?}; `ReasoningEffort` accepts {accepted:?}. \
         A token only one side knows is either a refused save or an unreachable tier — \
         and the scale reads low→max, so the ORDER is the panel's too"
    );
    for token in &offered {
        assert!(
            ReasoningEffort::from_normalized(token).is_some(),
            "{PANEL} offers `{token}`, which `from_normalized` refuses"
        );
    }
}

#[test]
fn the_spec_ranges_over_the_same_tiers_rather_than_its_own_copy() {
    let accepted = tokens();
    let ranged = listed_in_file(SPEC, "EFFORTS");
    assert_eq!(
        ranged, accepted,
        "{SPEC} ranges over {ranged:?}; the domain is {accepted:?}. \
         A spec ranging over a stale copy reports coverage it does not have"
    );
}

/// Every prose list of the tiers is the WHOLE list.
///
/// A doc naming four of five is how a tier ships unreachable: the operator reads
/// the four, and the agent reading the MCP docstring never offers the fifth.
#[test]
fn every_prose_list_of_the_tiers_names_all_of_them() {
    let all = tokens();
    let mut checked = 0usize;
    for relative in PROSE {
        let source = read_repo_file(relative);
        for (line, text) in enumerating_lines(&source) {
            checked += 1;
            let missing: Vec<&str> = all.iter().copied().filter(|t| !names(text, t)).collect();
            assert!(
                missing.is_empty(),
                "{relative}:{line} lists the tiers but omits {missing:?}: {}",
                text.trim()
            );
        }
    }
    assert!(
        checked >= PROSE.len(),
        "found only {checked} enumerating line(s) across {} file(s) — \
         a scope that found nothing agrees with every list there is",
        PROSE.len()
    );
}

/// The instruments, each pointed at input they must REJECT.
///
/// Without these the tests above pass equally well when the readers return the
/// expected answer for reasons of their own; this is the run where a wrong list
/// has to read as wrong.
#[test]
fn the_readers_report_what_is_actually_there() {
    let sample = "const POLICIES = [\"x\"] as const;\n\
                  const EFFORTS = [\"low\", \"minimal\", \"max\"] as const;\n\
                  const AFTER = [\"y\"] as const;\n";
    assert_eq!(
        listed(sample, "EFFORTS", "sample"),
        vec!["low", "minimal", "max"],
        "the reader must take the named list, whole, and stop at its bracket"
    );
    assert_ne!(
        listed(sample, "EFFORTS", "sample"),
        tokens(),
        "a list carrying a tier this crate refuses must not compare equal"
    );

    let all = tokens();
    let stale = all[..all.len() - 1].join("|");
    let short_list = format!("nothing here\nreasoning_effort = {stale}\n");
    let found = enumerating_lines(&short_list);
    assert_eq!(found.len(), 1, "a list one tier short must be IN scope");
    assert!(
        !names(found[0].1, all[all.len() - 1]),
        "and must read as missing the tier it dropped"
    );
    assert!(
        enumerating_lines("we follow the flow below, allowing a higher one\n").is_empty(),
        "prose that merely CONTAINS the letters of a tier is not an enumeration"
    );
}

#[test]
#[should_panic(expected = "no `const EFFORTS = [` to range over")]
fn a_list_that_moved_is_a_failure_rather_than_an_empty_agreement() {
    listed("const OTHER = [\"low\"] as const;", "EFFORTS", "sample");
}
