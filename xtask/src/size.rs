//! `cargo xtask size`: report the full `hylla` CLI's size and what grew. Never fails on size
//! (DL-401).
//!
//! Size is information, not a veto: a gate that fails on bytes alone pushes people to cut
//! capability for a number. What fails instead is unused and duplicate dependencies
//! (`dep_hygiene`), the causes of bloat rather than its symptom.
//!
//! The last measurement lives under the target dir, at [`LAST_FILE`], never in the tree: a
//! tracked file would dirty every checkout that runs the gate. The standing gate dir is reused
//! across runs, so "previous" means the previous run against that dir; a fresh dir has none and
//! says so.
//!
//! Per-crate sizes come from cargo-bloat, which reads symbols, so it measures the same release
//! profile with stripping off; the shipped size is the stripped build. Both artifact sets coexist
//! in one target dir, so once warm, alternating costs no rebuild. cargo-bloat attributes `.text`
//! only: static data such as the tree-sitter parse tables counts toward the file size and toward
//! no crate. Without cargo-bloat the size is still reported and the per-crate part is a named SKIP.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::{have_cargo_subcommand, run};

/// Bytes per mebibyte.
const MIB: u64 = 1024 * 1024;

/// Where the last measurement is kept, relative to the target dir.
pub const LAST_FILE: &str = "xtask-size/last.toml";

/// How many growing crates the report names. The rest are counted, never dropped silently.
const TOP_GROWTH: usize = 10;

/// Growth below this is counted, not listed. cargo-bloat attributes a few shared symbols to a
/// different crate from run to run: measured, two runs over one unchanged binary moved 1.2 KiB
/// between crates each time.
const JITTER_BYTES: u64 = 4 * 1024;

/// One run's numbers. `crates` is empty when cargo-bloat did not run.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Measurement {
    pub file_bytes: u64,
    pub crates: BTreeMap<String, u64>,
}

impl Measurement {
    fn to_toml(&self) -> String {
        let mut t = toml::Table::new();
        t.insert(
            "file_bytes".into(),
            toml::Value::Integer(i64::try_from(self.file_bytes).unwrap_or(i64::MAX)),
        );
        let crates: toml::Table = self
            .crates
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    toml::Value::Integer(i64::try_from(*v).unwrap_or(i64::MAX)),
                )
            })
            .collect();
        t.insert("crates".into(), toml::Value::Table(crates));
        t.to_string()
    }

    fn from_toml(src: &str) -> Result<Self> {
        let t: toml::Table = src.parse().context("parsing the last size measurement")?;
        let int = |v: &toml::Value, what: &str| -> Result<u64> {
            v.as_integer()
                .and_then(|i| u64::try_from(i).ok())
                .with_context(|| format!("`{what}` is not a byte count"))
        };
        let file_bytes = int(
            t.get("file_bytes").context("no `file_bytes`")?,
            "file_bytes",
        )?;
        let mut crates = BTreeMap::new();
        if let Some(c) = t.get("crates") {
            for (k, v) in c.as_table().context("`crates` is not a table")? {
                crates.insert(k.clone(), int(v, k)?);
            }
        }
        Ok(Self { file_bytes, crates })
    }
}

/// `+1.50 MiB` / `-0.25 MiB`.
fn signed_mib(delta: i128) -> String {
    let sign = if delta < 0 { '-' } else { '+' };
    format!("{sign}{:.2} MiB", delta.unsigned_abs() as f64 / MIB as f64)
}

/// `+40.1 KiB`.
fn signed_kib(delta: i128) -> String {
    let sign = if delta < 0 { '-' } else { '+' };
    format!("{sign}{:.1} KiB", delta.unsigned_abs() as f64 / 1024.0)
}

/// `33.14 MiB`.
fn mib(bytes: u64) -> String {
    format!("{:.2} MiB", bytes as f64 / MIB as f64)
}

/// Crates that grew, largest growth first; a crate new since last time grew from zero. Ties break
/// by name so the report is stable.
pub fn growth(prev: &BTreeMap<String, u64>, cur: &BTreeMap<String, u64>) -> Vec<(String, i128)> {
    let mut out: Vec<(String, i128)> = cur
        .iter()
        .map(|(k, &v)| {
            (
                k.clone(),
                i128::from(v) - i128::from(prev.get(k).copied().unwrap_or(0)),
            )
        })
        .filter(|(_, d)| *d > 0)
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// The report lines. `bloat_skip` names why there is no per-crate part, when there is none.
pub fn report(
    prev: Option<&Measurement>,
    cur: &Measurement,
    last_path: &Path,
    bloat_skip: Option<&str>,
) -> Vec<String> {
    let mut out = Vec::new();
    match prev {
        Some(p) => out.push(format!(
            "full CLI: {} ({} since the last run)",
            mib(cur.file_bytes),
            signed_mib(i128::from(cur.file_bytes) - i128::from(p.file_bytes)),
        )),
        None => out.push(format!(
            "full CLI: {} (first run here: no measurement at {})",
            mib(cur.file_bytes),
            last_path.display()
        )),
    }
    if let Some(why) = bloat_skip {
        out.push(format!("growth by crate: SKIPPED — {why}"));
        return out;
    }
    let Some(p) = prev.filter(|p| !p.crates.is_empty()) else {
        out.push("growth by crate: no previous per-crate measurement to compare".into());
        return out;
    };
    let (g, jitter): (Vec<_>, Vec<_>) = growth(&p.crates, &cur.crates)
        .into_iter()
        .partition(|(_, d)| *d >= i128::from(JITTER_BYTES));
    let jitter_note = match jitter.len() {
        0 => String::new(),
        n => format!(
            "; {n} grew by under {} (cargo-bloat attribution jitter)",
            signed_kib(i128::from(JITTER_BYTES)).trim_start_matches('+')
        ),
    };
    if g.is_empty() {
        out.push(format!(
            "growth by crate (.text): none past {}{jitter_note}",
            signed_kib(i128::from(JITTER_BYTES)).trim_start_matches('+')
        ));
        return out;
    }
    let shown = g.len().min(TOP_GROWTH);
    out.push(format!(
        "growth by crate (.text): top {shown} of {} that grew{jitter_note}",
        g.len()
    ));
    for (name, d) in &g[..shown] {
        out.push(format!(
            "  {name:<28} {:>11}  now {}",
            signed_kib(*d),
            mib(cur.crates[name])
        ));
    }
    out
}

/// Crate sizes out of `cargo bloat --crates --message-format json`: the one flat shape
/// `{"name":"…","size":N}` it prints per crate. Crate names carry no quotes or escapes.
pub fn parse_bloat_crates(json: &str) -> Result<BTreeMap<String, u64>> {
    let list = json
        .split_once("\"crates\":[")
        .context("cargo-bloat output has no `crates` list")?
        .1;
    let mut out = BTreeMap::new();
    for entry in list.split("{\"name\":\"").skip(1) {
        let (name, rest) = entry
            .split_once('"')
            .context("unterminated crate name in cargo-bloat output")?;
        let size = rest
            .split_once("\"size\":")
            .context("crate entry without a size in cargo-bloat output")?
            .1;
        let digits: String = size.chars().take_while(char::is_ascii_digit).collect();
        let bytes: u64 = digits
            .parse()
            .with_context(|| format!("size of `{name}` is not a byte count"))?;
        *out.entry(name.to_owned()).or_insert(0) += bytes;
    }
    if out.is_empty() {
        bail!("cargo-bloat listed no crates");
    }
    Ok(out)
}

/// The active Cargo target dir. Honors `CARGO_TARGET_DIR` (CI and the DL-167
/// gate redirect it); falls back to `<workspace>/target`. xtask is exempt from
/// the env-guard (it never ships), so a direct read is legitimate. Single-sourced
/// here so `size` and `reclaim` can never disagree about which tree they measure.
pub(crate) fn target_dir(workspace_root: &Path) -> PathBuf {
    std::env::var("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| workspace_root.join("target"))
}

/// Per-crate `.text` sizes from an unstripped build of the release profile.
fn bloat_crates(workspace_root: &Path) -> Result<BTreeMap<String, u64>> {
    let args = [
        "bloat",
        "--release",
        "--locked",
        "-p",
        "hylla-cli",
        "--bin",
        "hylla",
        "--crates",
        "-n",
        "0",
        "--message-format",
        "json",
    ];
    let out = Command::new("cargo")
        .args(args)
        .current_dir(workspace_root)
        // cargo-bloat attributes code by symbol, and the release profile strips them.
        .env("CARGO_PROFILE_RELEASE_STRIP", "false")
        .stderr(std::process::Stdio::inherit())
        .output()
        .with_context(|| format!("failed to spawn `cargo {}`", args.join(" ")))?;
    if !out.status.success() {
        bail!("`cargo {}` exited with {}", args.join(" "), out.status);
    }
    parse_bloat_crates(&String::from_utf8_lossy(&out.stdout))
}

/// `cargo xtask size`: build the shipped CLI, report its size and the biggest growth by crate
/// against the last run, record this run. Fails only when the build or a tool it ran fails.
pub fn size(workspace_root: &Path) -> Result<()> {
    // Bloat first: it relinks `release/hylla` unstripped, and the build after it puts the
    // shipped binary back.
    let (crates, bloat_skip) = if have_cargo_subcommand("bloat") {
        (bloat_crates(workspace_root)?, None)
    } else {
        (
            BTreeMap::new(),
            Some("cargo-bloat not installed (cargo install --locked cargo-bloat)"),
        )
    };
    // `hylla-cli` gates nothing behind cargo features, so its default build IS the shipped CLI.
    run(
        "cargo",
        &["build", "--release", "--locked", "-p", "hylla-cli"],
    )?;

    let target = target_dir(workspace_root);
    let bin = target.join("release").join("hylla");
    let file_bytes = std::fs::metadata(&bin)
        .with_context(|| format!("release `hylla` binary not found at {}", bin.display()))?
        .len();
    let cur = Measurement { file_bytes, crates };

    let last = target.join(LAST_FILE);
    let prev = match std::fs::read_to_string(&last) {
        Ok(s) => Some(Measurement::from_toml(&s).with_context(|| last.display().to_string())?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e).with_context(|| format!("reading {}", last.display())),
    };
    println!();
    for line in report(prev.as_ref(), &cur, &last, bloat_skip) {
        println!("{line}");
    }

    // A run without per-crate numbers keeps the last crate map, so the next full run still has
    // something to compare against.
    let keep = match (&prev, cur.crates.is_empty()) {
        (Some(p), true) => Measurement {
            file_bytes: cur.file_bytes,
            crates: p.crates.clone(),
        },
        _ => cur,
    };
    if let Some(dir) = last.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(&last, keep.to_toml()).with_context(|| format!("writing {}", last.display()))?;
    println!("recorded: {}", last.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(file: u64, crates: &[(&str, u64)]) -> Measurement {
        Measurement {
            file_bytes: file,
            crates: crates.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect(),
        }
    }

    fn lines(prev: Option<&Measurement>, cur: &Measurement) -> Vec<String> {
        report(prev, cur, Path::new("/t/xtask-size/last.toml"), None)
    }

    #[test]
    fn mib_formats_two_decimals() {
        assert_eq!(mib(MIB), "1.00 MiB");
        assert_eq!(mib(MIB + MIB / 2), "1.50 MiB");
        assert_eq!(signed_mib(-(MIB as i128) / 4), "-0.25 MiB");
        assert_eq!(signed_kib(2048), "+2.0 KiB");
    }

    /// The whole point of DL-401: however far the binary grew, the report returns and nothing
    /// in it reads as a verdict.
    #[test]
    fn a_huge_growth_is_reported_never_refused() {
        let prev = m(10 * MIB, &[("a", 1)]);
        let cur = m(500 * MIB, &[("a", 400 * MIB)]);
        let l = lines(Some(&prev), &cur);
        assert_eq!(
            l[0],
            "full CLI: 500.00 MiB (+490.00 MiB since the last run)"
        );
        assert!(
            l.iter().all(|x| !x.contains("FAIL") && !x.contains("PASS")),
            "{l:?}"
        );
    }

    #[test]
    fn growth_is_largest_first_counts_new_crates_and_skips_shrinkers() {
        let prev: BTreeMap<_, _> = [("a", 100), ("b", 100), ("c", 100)]
            .map(|(k, v)| (k.to_owned(), v))
            .into();
        let cur: BTreeMap<_, _> = [("a", 150), ("b", 90), ("c", 400), ("new", 20)]
            .map(|(k, v)| (k.to_owned(), v))
            .into();
        assert_eq!(
            growth(&prev, &cur),
            vec![("c".into(), 300), ("a".into(), 50), ("new".into(), 20)]
        );
    }

    #[test]
    fn ties_break_by_name_so_the_report_is_stable() {
        let cur: BTreeMap<_, _> = [("b", 5), ("a", 5)].map(|(k, v)| (k.to_owned(), v)).into();
        let g = growth(&BTreeMap::new(), &cur);
        assert_eq!(g, vec![("a".into(), 5), ("b".into(), 5)]);
    }

    /// A bounded list says what it dropped.
    #[test]
    fn the_report_names_how_many_grew_beyond_the_ones_it_lists() {
        let prev = m(1, &[]);
        let many: Vec<(String, u64)> = (0..15)
            .map(|i| (format!("c{i:02}"), 10_000 + i * 1000))
            .collect();
        let cur = Measurement {
            file_bytes: 2,
            crates: many.into_iter().collect(),
        };
        let prev = Measurement {
            crates: [("c00".to_owned(), 1)].into(),
            ..prev
        };
        let l = lines(Some(&prev), &cur);
        assert_eq!(
            l[1],
            format!("growth by crate (.text): top {TOP_GROWTH} of 15 that grew")
        );
        assert_eq!(l.len(), 2 + TOP_GROWTH);
        assert!(l[2].trim_start().starts_with("c14"), "{l:?}");
    }

    /// An unchanged binary still moves a little between crates; that is counted, not listed as
    /// growth, and a real growth beside it still shows.
    #[test]
    fn attribution_jitter_is_counted_not_listed() {
        let prev = m(9, &[("a", 100_000), ("b", 100_000), ("c", 100_000)]);
        let still = m(9, &[("a", 101_200), ("b", 98_800), ("c", 100_000)]);
        let l = lines(Some(&prev), &still);
        assert_eq!(
            l[1],
            "growth by crate (.text): none past 4.0 KiB; 1 grew by under 4.0 KiB (cargo-bloat \
             attribution jitter)"
        );
        let grew = m(9, &[("a", 101_200), ("b", 98_800), ("c", 150_000)]);
        let l = lines(Some(&prev), &grew);
        assert!(
            l[1].starts_with("growth by crate (.text): top 1 of 1 that grew; 1 grew by under"),
            "{l:?}"
        );
        assert!(l[2].trim_start().starts_with('c'), "{l:?}");
    }

    #[test]
    fn a_first_run_says_where_it_looked() {
        let l = lines(None, &m(3 * MIB, &[("a", 1)]));
        assert_eq!(
            l[0],
            "full CLI: 3.00 MiB (first run here: no measurement at /t/xtask-size/last.toml)"
        );
        assert!(l[1].contains("no previous per-crate measurement"), "{l:?}");
    }

    #[test]
    fn a_missing_cargo_bloat_is_a_named_skip() {
        let l = report(
            Some(&m(1, &[("a", 1)])),
            &m(1, &[]),
            Path::new("x"),
            Some("cargo-bloat not installed"),
        );
        assert_eq!(l[1], "growth by crate: SKIPPED — cargo-bloat not installed");
        assert_eq!(l.len(), 2);
    }

    #[test]
    fn nothing_grew_is_said_rather_than_left_blank() {
        let p = m(5, &[("a", 10)]);
        let l = lines(Some(&p), &m(5, &[("a", 9)]));
        assert_eq!(l[0], "full CLI: 0.00 MiB (+0.00 MiB since the last run)");
        assert_eq!(l[1], "growth by crate (.text): none past 4.0 KiB");
    }

    #[test]
    fn the_measurement_round_trips_through_its_file() {
        let x = m(47_736_672, &[("std", 3_538_960), ("[Unknown]", 3_641_860)]);
        assert_eq!(Measurement::from_toml(&x.to_toml()).unwrap(), x);
    }

    #[test]
    fn a_corrupt_measurement_is_an_error_not_a_first_run() {
        assert!(Measurement::from_toml("file_bytes = -1\n").is_err());
        assert!(Measurement::from_toml("crates = {}\n").is_err());
        assert!(Measurement::from_toml("file_bytes = 1\ncrates = { a = \"x\" }\n").is_err());
    }

    /// The shape cargo-bloat 0.12 prints, captured from a real run.
    #[test]
    fn bloat_json_parses_into_crate_sizes() {
        let json = r#"{"file-size":53336696,"text-section-size":23076028,"crates":[{"name":"[Unknown]","size":3641860},{"name":"std","size":3538960},{"name":"hylla_mcp","size":1740864}]}"#;
        let c = parse_bloat_crates(json).unwrap();
        assert_eq!(c.len(), 3);
        assert_eq!(c["hylla_mcp"], 1_740_864);
        assert_eq!(c["[Unknown]"], 3_641_860);
    }

    #[test]
    fn bloat_output_without_crates_is_an_error() {
        assert!(parse_bloat_crates(r#"{"file-size":1,"functions":[]}"#).is_err());
        assert!(parse_bloat_crates(r#"{"crates":[]}"#).is_err());
        assert!(parse_bloat_crates(r#"{"crates":[{"name":"a","size":x}]}"#).is_err());
    }
}
