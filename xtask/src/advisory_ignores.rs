//! `deny.toml` ↔ `osv-scanner.toml` advisory-ignore parity.
//!
//! Both scanners read the same three lockfiles in `deps-security`, so an advisory silenced in one and
//! not the other is silenced by whichever runs — and cargo-deny's `IgnoreId` carries `id` and `reason`
//! only, with no expiry field, so a deny-side `until <date>` is prose no program reads. The expiry
//! that IS machine-read lives in osv-scanner's `ignoreUntil`; requiring every deny id to have one, and
//! requiring it to be in the future, is what makes an ignore a dated decision rather than a permanent
//! silence.

use std::path::Path;

use anyhow::{Context, Result, bail};

/// A civil date, compared as days since the epoch so no ordering depends on field-by-field logic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date(i64);

impl Date {
    /// Days from 1970-01-01 (Hinnant's `days_from_civil`), so any two dates compare as integers.
    pub fn new(y: i64, m: i64, d: i64) -> Self {
        let y = y - i64::from(m <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        Date(era * 146_097 + doe - 719_468)
    }

    fn today() -> Result<Self> {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .context("the system clock is before the epoch")?
            .as_secs();
        Ok(Date(
            i64::try_from(secs / 86_400).context("clock overflow")?,
        ))
    }
}

/// One side's ignores: the advisory id, and its reason when it carries one.
fn deny_ignores(src: &str) -> Result<Vec<(String, Option<String>)>> {
    let doc: toml::Table = src.parse().context("parsing deny.toml")?;
    let Some(list) = doc
        .get("advisories")
        .and_then(|a| a.get("ignore"))
        .and_then(toml::Value::as_array)
    else {
        return Ok(Vec::new());
    };
    list.iter()
        .map(|v| match v {
            // cargo-deny takes a bare id too, and that form can carry no reason at all.
            toml::Value::String(id) => Ok((id.clone(), None)),
            toml::Value::Table(t) => {
                let id = t
                    .get("id")
                    .and_then(toml::Value::as_str)
                    .context("deny.toml: an [advisories] ignore entry has no `id`")?;
                Ok((
                    id.to_owned(),
                    t.get("reason")
                        .and_then(toml::Value::as_str)
                        .map(str::to_owned),
                ))
            }
            other => bail!("deny.toml: an [advisories] ignore entry is {other}"),
        })
        .collect()
}

/// One osv-scanner ignore. A missing expiry is `None`, never today.
struct Osv {
    id: String,
    until: Option<Date>,
    reason: Option<String>,
}

fn osv_ignores(src: &str) -> Result<Vec<Osv>> {
    let doc: toml::Table = src.parse().context("parsing osv-scanner.toml")?;
    let Some(list) = doc.get("IgnoredVulns").and_then(toml::Value::as_array) else {
        return Ok(Vec::new());
    };
    list.iter()
        .map(|v| {
            let t = v
                .as_table()
                .context("osv-scanner.toml: an [[IgnoredVulns]] entry is not a table")?;
            let id = t
                .get("id")
                .and_then(toml::Value::as_str)
                .context("osv-scanner.toml: an [[IgnoredVulns]] entry has no `id`")?;
            let until = t
                .get("ignoreUntil")
                .and_then(toml::Value::as_datetime)
                .and_then(|d| d.date)
                .map(|d| Date::new(d.year.into(), d.month.into(), d.day.into()));
            Ok(Osv {
                id: id.to_owned(),
                until,
                reason: t
                    .get("reason")
                    .and_then(toml::Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect()
}

/// deny.toml's top-level tables. A differently spelt one is refused rather than read as absent.
const DENY_TABLES: [&str; 5] = ["graph", "advisories", "licenses", "bans", "sources"];

/// `[graph]` keys that cannot drop a crate from the graph. `exclude` removes a crate and everything
/// only it reaches (Context7 `/websites/embarkstudios_github_io_cargo-deny`, cfg `[graph]`), and
/// `exclude-dev`, `exclude-unpublished` and `targets` narrow it the same way: each silences every
/// advisory on what it drops, with no id, reason or date.
const GRAPH_KEYS: [&str; 3] = ["all-features", "features", "no-default-features"];

/// `[advisories]` keys this check reasons about, and the one value each severity key may hold.
/// A lower severity silences a whole class the way an ignore silences one id.
const ADVISORY_KEYS: [(&str, Option<&str>); 6] = [
    ("version", None),
    ("ignore", None),
    ("unused-ignored-advisory", None),
    ("yanked", Some("deny")),
    ("unmaintained", Some("all")),
    ("unsound", Some("all")),
];

/// deny.toml's ignore surfaces other than `[advisories] ignore`.
fn deny_surfaces(src: &str) -> Result<Vec<String>> {
    let doc: toml::Table = src.parse().context("parsing deny.toml")?;
    let mut out = Vec::new();
    for (k, v) in &doc {
        if !DENY_TABLES.contains(&k.as_str()) {
            out.push(format!(
                "deny.toml: top-level `{k}` is not one of {DENY_TABLES:?}; a misspelt table is \
                 one cargo-deny may not apply, and this check cannot say what it silences"
            ));
            continue;
        }
        let Some(t) = v.as_table() else {
            out.push(format!("deny.toml: `{k}` is not a table"));
            continue;
        };
        match k.as_str() {
            "graph" => {
                for (gk, gv) in t {
                    let narrows = !GRAPH_KEYS.contains(&gk.as_str())
                        || (gk == "no-default-features" && gv.as_bool() != Some(false));
                    if narrows {
                        out.push(format!(
                            "deny.toml: `[graph] {gk}` can drop crates from the graph cargo-deny \
                             judges, silencing their advisories with no id, reason or date; ignore \
                             by advisory id in `[advisories] ignore` instead"
                        ));
                    }
                }
            }
            "advisories" => {
                for (ak, av) in t {
                    match ADVISORY_KEYS.iter().find(|(n, _)| n == ak) {
                        None => out.push(format!(
                            "deny.toml: `[advisories] {ak}` is a key this check does not reason \
                             about, so it may silence advisories unseen"
                        )),
                        Some((_, Some(want))) if av.as_str() != Some(want) => out.push(format!(
                            "deny.toml: `[advisories] {ak} = {av}` lowers what cargo-deny reports; \
                             it must be \"{want}\""
                        )),
                        Some(_) => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// osv-scanner.toml's ignore surfaces other than a well-formed `[[IgnoredVulns]]` entry:
/// `[[PackageOverrides]]` silences a whole package with no date (Context7 `/google/osv.dev`,
/// `vulnerability.ignore = true`), and a differently cased table is one osv-scanner may not read.
fn osv_surfaces(src: &str) -> Result<Vec<String>> {
    let doc: toml::Table = src.parse().context("parsing osv-scanner.toml")?;
    let mut out = Vec::new();
    for (k, v) in &doc {
        if k != "IgnoredVulns" {
            out.push(format!(
                "osv-scanner.toml: top-level `{k}` is an ignore surface this check does not reason \
                 about; ignore by advisory id in `[[IgnoredVulns]]`, dated"
            ));
            continue;
        }
        for e in v
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(toml::Value::as_table)
        {
            for key in e.keys() {
                if !["id", "ignoreUntil", "reason"].contains(&key.as_str()) {
                    out.push(format!(
                        "osv-scanner.toml: an [[IgnoredVulns]] entry carries `{key}`, which this \
                         check does not reason about"
                    ));
                }
            }
        }
    }
    Ok(out)
}

/// Ids listed more than once. A second copy is read by nobody here, and may carry a different date
/// or none.
fn duplicates<'a>(file: &str, ids: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut dup = std::collections::BTreeSet::new();
    for id in ids {
        if !seen.insert(id) {
            dup.insert(id);
        }
    }
    dup.into_iter()
        .map(|id| format!("{file} ignores {id} more than once; keep one entry"))
        .collect()
}

/// The `reason` prefix that declares an osv ignore as an npm advisory. cargo-deny reads only Cargo
/// graphs, so such an ignore can have no meaningful deny.toml twin. It is a prefix rather than its
/// own key because osv-scanner 2.6.0 refuses the whole config on an unknown `[[IgnoredVulns]]` key
/// ("unknown keys in config file: IgnoredVulns.ecosystem", exit 127, probed).
const NPM_MARK: &str = "npm: ";

/// Every parity problem between the two policies, as of `today`.
pub fn problems(deny_src: &str, osv_src: &str, today: Date) -> Result<Vec<String>> {
    let deny = deny_ignores(deny_src)?;
    let osv = osv_ignores(osv_src)?;
    let mut out = deny_surfaces(deny_src)?;
    out.extend(osv_surfaces(osv_src)?);
    out.extend(duplicates(
        "deny.toml",
        deny.iter().map(|(id, _)| id.as_str()),
    ));
    out.extend(duplicates(
        "osv-scanner.toml",
        osv.iter().map(|o| o.id.as_str()),
    ));
    for (id, reason) in &deny {
        if !osv.iter().any(|o| &o.id == id) {
            out.push(format!(
                "deny.toml ignores {id} with no osv-scanner.toml entry: cargo-deny's ignore carries \
                 no expiry field, so this is a permanent silence with no date to re-read"
            ));
        }
        if reason.as_deref().is_none_or(str::is_empty) {
            out.push(format!(
                "deny.toml ignores {id} with no `reason`: name why it cannot be fixed here"
            ));
        }
    }
    for o in &osv {
        match o.until {
            None => out.push(format!(
                "osv-scanner.toml ignores {} with no `ignoreUntil`: an ignore is a dated decision",
                o.id
            )),
            Some(until) if until <= today => out.push(format!(
                "osv-scanner.toml's `ignoreUntil` for {} has lapsed: re-decide the advisory, or \
                 record a new date and why",
                o.id
            )),
            Some(_) => {}
        }
        let npm = o.reason.as_deref().is_some_and(|r| r.starts_with(NPM_MARK));
        if npm && o.id.starts_with("RUSTSEC-") {
            out.push(format!(
                "osv-scanner.toml marks {} as `{NPM_MARK}`, but a RustSec advisory is a crate's, \
                 and cargo-deny must ignore it too",
                o.id
            ));
        }
        if !npm && !deny.iter().any(|(d, _)| *d == o.id) {
            out.push(format!(
                "osv-scanner.toml ignores {} with no deny.toml entry: cargo-deny then reports it \
                 and the tier fails on an advisory somebody already decided",
                o.id
            ));
        }
        if o.reason.as_deref().is_none_or(str::is_empty) {
            out.push(format!(
                "osv-scanner.toml ignores {} with no `reason`: name why it cannot be fixed here",
                o.id
            ));
        }
    }
    Ok(out)
}

pub fn check(root: &Path) -> Result<()> {
    let read = |name: &str| {
        std::fs::read_to_string(root.join(name)).with_context(|| format!("reading {name}"))
    };
    let all = problems(
        &read("deny.toml")?,
        &read("osv-scanner.toml")?,
        Date::today()?,
    )?;
    if all.is_empty() {
        println!(
            "advisory ignores: deny.toml and osv-scanner.toml agree, every expiry in the future"
        );
        return Ok(());
    }
    eprintln!("\x1b[31madvisory ignores: {} problem(s):\x1b[0m", all.len());
    for p in &all {
        eprintln!("  {p}");
    }
    bail!("{} advisory ignore problem(s), listed above", all.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn today() -> Date {
        Date::new(2024, 10, 4)
    }

    fn deny(entries: &str) -> String {
        format!("[advisories]\nversion = 2\nignore = [\n{entries}]\n")
    }

    fn of(d: &str, o: &str) -> Vec<String> {
        problems(d, o, today()).unwrap()
    }

    const ONE_DENY: &str =
        "    { id = \"RUSTSEC-2025-0075\", reason = \"until 2026-10-22: no fix upstream\" },\n";
    const ONE_OSV: &str = "[[IgnoredVulns]]\nid = \"RUSTSEC-2025-0075\"\nignoreUntil = \
                           2026-10-22\nreason = \"no fix upstream\"\n";

    #[test]
    fn the_real_policies_agree_and_every_expiry_is_still_ahead() {
        check(&crate::workspace_root().unwrap()).unwrap();
    }

    #[test]
    fn the_epoch_day_ordering_matches_the_calendar() {
        assert_eq!(Date::new(1970, 1, 1), Date(0));
        assert!(Date::new(2026, 10, 22) > Date::new(2026, 9, 25));
        assert!(Date::new(2026, 3, 1) > Date::new(2026, 2, 28));
        assert!(Date::new(2024, 2, 29) < Date::new(2024, 3, 1));
        assert_eq!(Date::new(2000, 3, 1).0 - Date::new(2000, 2, 28).0, 2);
    }

    #[test]
    fn an_id_in_one_file_only_is_red_in_both_directions() {
        let p = of(&deny(ONE_DENY), "");
        assert!(
            p.iter()
                .any(|m| m.contains("RUSTSEC-2025-0075") && m.contains("no osv-scanner.toml entry")),
            "{p:?}"
        );
        let p = of(&deny(""), ONE_OSV);
        assert!(
            p.iter()
                .any(|m| m.contains("RUSTSEC-2025-0075") && m.contains("no deny.toml entry")),
            "{p:?}"
        );
        assert!(of(&deny(ONE_DENY), ONE_OSV).is_empty());
    }

    const NPM_OSV: &str = "[[IgnoredVulns]]\nid = \"GHSA-vfj7-8cjw-p6xm\"\nignoreUntil = \
                           2026-10-22\nreason = \"npm: braces 3.0.3, dev-only\"\n";

    /// cargo-deny reads only Cargo graphs, so an npm advisory can have no meaningful twin there; a
    /// RustSec one still must, and the npm mark cannot be put on a RustSec id to dodge that.
    #[test]
    fn an_npm_ignore_needs_no_deny_twin_and_a_rust_one_still_does() {
        let d = deny(ONE_DENY);
        let npm = format!("{ONE_OSV}{NPM_OSV}");
        assert!(of(&d, &npm).is_empty(), "{:?}", of(&d, &npm));
        let unmarked = npm.replace("reason = \"npm: ", "reason = \"");
        red(&d, &unmarked, "GHSA-vfj7-8cjw-p6xm with no deny.toml entry");
        let rust_marked = ONE_OSV.replace("reason = \"", "reason = \"npm: ");
        red(&deny(""), &rust_marked, "RUSTSEC-2025-0075");
        // The npm mark exempts the twin only, never the date.
        let lapsed = NPM_OSV.replace("2026-10-22", "2024-10-04");
        red(&d, &format!("{ONE_OSV}{lapsed}"), "has lapsed");
        let undated = NPM_OSV.replace("ignoreUntil = 2026-10-22\n", "");
        red(&d, &format!("{ONE_OSV}{undated}"), "no `ignoreUntil`");
    }

    #[test]
    fn a_lapsed_or_absent_expiry_is_red() {
        let lapsed = ONE_OSV.replace("2026-10-22", "2024-10-04");
        let p = of(&deny(ONE_DENY), &lapsed);
        assert!(p.iter().any(|m| m.contains("has lapsed")), "{p:?}");
        let absent = "[[IgnoredVulns]]\nid = \"RUSTSEC-2025-0075\"\nreason = \"no fix\"\n";
        let p = of(&deny(ONE_DENY), absent);
        assert!(p.iter().any(|m| m.contains("no `ignoreUntil`")), "{p:?}");
        // The day after is still a decision; the day itself is not.
        let same = ONE_OSV.replace("2026-10-22", "2024-10-05");
        assert!(of(&deny(ONE_DENY), &same).is_empty());
    }

    /// cargo-deny takes a bare id, and that form carries no reason at all — a silence with nothing
    /// naming why.
    #[test]
    fn an_ignore_with_no_reason_is_red_on_either_side() {
        let p = of(&deny("    \"RUSTSEC-2025-0075\",\n"), ONE_OSV);
        assert!(
            p.iter()
                .any(|m| m.starts_with("deny.toml") && m.contains("no `reason`")),
            "{p:?}"
        );
        let bare = "[[IgnoredVulns]]\nid = \"RUSTSEC-2025-0075\"\nignoreUntil = 2026-10-22\n";
        let p = of(&deny(ONE_DENY), bare);
        assert!(
            p.iter()
                .any(|m| m.starts_with("osv-scanner.toml") && m.contains("no `reason`")),
            "{p:?}"
        );
    }

    fn red(d: &str, o: &str, needle: &str) {
        let p = of(d, o);
        assert!(
            p.iter().any(|m| m.contains(needle)),
            "{needle}\n{d}\n{o}\n{p:?}"
        );
    }

    /// Every osv-scanner surface that silences without a dated id is refused; the dated id is not.
    #[test]
    fn an_osv_ignore_surface_other_than_a_dated_id_is_red() {
        let d = deny(ONE_DENY);
        for extra in [
            "[[PackageOverrides]]\nname = \"x\"\necosystem = \"crates.io\"\nvulnerability.ignore = true\nreason = \"r\"\n",
            "[[PackageOverrides]]\nname = \"x\"\nignore = true\nreason = \"r\"\n",
            "[[ignoredVulns]]\nid = \"RUSTSEC-2025-0075\"\nignoreUntil = 2026-10-22\nreason = \"r\"\n",
        ] {
            red(
                &d,
                &format!("{ONE_OSV}{extra}"),
                "ignore surface this check does not reason about",
            );
        }
        red(
            &d,
            &format!("{ONE_OSV}effectiveUntil = 2026-10-22\n"),
            "carries `effectiveUntil`",
        );
        assert!(of(&d, ONE_OSV).is_empty());
    }

    /// The property the old sorted-vector compare gave: a second copy, undated, used to pass.
    #[test]
    fn a_duplicate_id_is_red_on_either_side() {
        let undated = "[[IgnoredVulns]]\nid = \"RUSTSEC-2025-0075\"\nreason = \"again\"\n";
        red(
            &deny(ONE_DENY),
            &format!("{ONE_OSV}{undated}"),
            "osv-scanner.toml ignores RUSTSEC-2025-0075 more than once",
        );
        red(
            &deny(&format!("{ONE_DENY}{ONE_DENY}")),
            ONE_OSV,
            "deny.toml ignores RUSTSEC-2025-0075 more than once",
        );
    }

    #[test]
    fn a_deny_surface_that_narrows_the_graph_or_a_severity_is_red() {
        let d = deny(ONE_DENY);
        for graph in [
            "exclude = [\"some-crate@0.1.0\"]",
            "exclude-dev = true",
            "exclude-unpublished = true",
            "targets = [\"x86_64-unknown-linux-gnu\"]",
            "no-default-features = true",
        ] {
            red(
                &format!("[graph]\n{graph}\n{d}"),
                ONE_OSV,
                "can drop crates from the graph",
            );
        }
        for (adv, needle) in [
            ("yanked = \"allow\"", "must be \"deny\""),
            ("unmaintained = \"none\"", "must be \"all\""),
            ("unsound = \"workspace\"", "must be \"all\""),
            (
                "db-urls = [\"https://example.com/db\"]",
                "does not reason about",
            ),
        ] {
            red(
                &d.replace("version = 2\n", &format!("version = 2\n{adv}\n")),
                ONE_OSV,
                needle,
            );
        }
        red(
            &format!("{d}[Advisories]\nignore = []\n"),
            ONE_OSV,
            "top-level `Advisories`",
        );
        // Every form the real deny.toml uses stays accepted.
        let ok = format!(
            "[graph]\nall-features = true\n{}",
            d.replace(
                "version = 2\n",
                "version = 2\nyanked = \"deny\"\nunmaintained = \"all\"\nunused-ignored-advisory = \"allow\"\n"
            )
        );
        assert!(of(&ok, ONE_OSV).is_empty(), "{:?}", of(&ok, ONE_OSV));
    }

    #[test]
    fn a_policy_this_check_cannot_read_fails_loud() {
        assert!(problems("[advisories\n", "", today()).is_err());
        assert!(problems(&deny("    42,\n"), "", today()).is_err());
        assert!(problems(&deny("    { reason = \"x\" },\n"), "", today()).is_err());
        assert!(problems("", "[[IgnoredVulns]]\nreason = \"x\"\n", today()).is_err());
    }
}
