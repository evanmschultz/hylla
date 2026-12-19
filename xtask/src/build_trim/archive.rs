//! The hosted test cache has one consumer: the same all-features workspace archive build.
//! Its reporter sees Cargo prepare fresh units too. File times cannot tell us that.

use super::{hold_cargo_locks, is_real_dir, not_a_build_folder, object_prune, unit_of};
use anyhow::{Context, Result, bail, ensure};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

// First measured on PR 1044. After a verified large workspace reduction, reset both
// the seed and the marker version so an older cache cannot reinstate the old maximum.
const SEED: usize = 861;
const MARKER: &str = ".archive-count-v1";

pub(super) fn trim(target: &Path, file: &Path, delete: bool, limits: &super::Limits) -> Result<()> {
    if let Some(why) = not_a_build_folder(target) {
        bail!("{why}; nothing trimmed");
    }
    let debug = target.join("debug");
    ensure!(is_real_dir(&debug), "expected a real debug folder");
    let locks = hold_cargo_locks(&debug, delete)?;
    let marker = target.join(MARKER);
    // Another profile may depend on host units absent from the archive. In that
    // case let the ordinary trim consider the complete graph across profiles.
    let planned = if super::profile_dirs(target) == [debug.as_path()] {
        plan(&debug, &marker, file)
    } else {
        Err(anyhow::anyhow!("expected only the debug profile"))
    };
    let (units, high) = match planned {
        Ok(plan) => plan,
        Err(error) => {
            drop(locks);
            println!("::error::Archive trim refused: {error:#}; applying ordinary limits");
            for line in super::trim_folder(target, limits, SystemTime::now(), delete, None) {
                println!("{line}");
            }
            return Ok(());
        }
    };
    if !delete {
        println!(
            "archive: would remove {} unused units, {} GiB",
            units.len(),
            super::gib(units.iter().map(|u| u.bytes).sum())
        );
        return Ok(());
    }
    let result = object_prune::delete_units(&units);
    ensure!(result.errors.is_empty(), "{}", result.errors.join("; "));
    fs::write(marker, high.to_string())?;
    println!(
        "archive: removed {} unused units; high-water count {high}",
        result.removed
    );
    Ok(())
}

fn plan(debug: &Path, marker: &Path, file: &Path) -> Result<(Vec<object_prune::Unit>, usize)> {
    let high = match fs::symlink_metadata(marker) {
        Ok(meta) => {
            ensure!(meta.is_file(), "invalid count marker");
            fs::read_to_string(marker)?.trim().parse::<usize>()?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => SEED,
        Err(e) => return Err(e.into()),
    };
    let text = fs::read_to_string(file)
        .with_context(|| format!("missing unit list (0 observed, reference {high})"))?;
    let mut lines = text.lines();
    let footer = lines.next_back().and_then(|s| s.strip_prefix("count="));
    let entries: Vec<_> = lines.collect();
    let count = entries.len();
    println!("archive: {count} unit names, reference {high}");
    ensure!(
        high > 0 && count >= high - high / 5,
        "only {count} observed, reference {high}"
    );
    ensure!(
        footer == Some(count.to_string().as_str()),
        "incomplete unit list ({count} names, reference {high})"
    );
    let mut observed = HashMap::new();
    for entry in entries {
        let (name, hash) = unit_of(entry).context("invalid unit name")?;
        ensure!(
            !entry.contains(['/', '\\', '.']) && observed.insert(hash, name).is_none(),
            "invalid or duplicate unit"
        );
    }
    let scan = object_prune::plan(debug, Duration::MAX, SystemTime::now());
    ensure!(scan.errors.is_empty(), "{}", scan.errors.join("; "));
    // The compiler version is in the cache key: a new save cannot inherit old
    // layout leftovers. Only build/ is common to both layouts.
    ensure!(!scan.missing.contains(&"build"), "missing build folder");
    ensure!(scan.nested_unknown == 0, "incomplete or linked build unit");
    // A link *inside* an output tree is not traversed by the scanner or by
    // remove_dir_all. A linked scan root or unit, on the other hand, hides output.
    for link in &scan.skipped {
        let relative = link.strip_prefix(debug)?;
        ensure!(
            relative.components().count() > 2,
            "linked archive entry: {}",
            link.display()
        );
    }
    let mut remove = Vec::new();
    let mut trimmer = false;
    for unit in scan.units {
        let Some(name) = observed.remove(unit.hash.as_str()) else {
            remove.push(unit);
            continue;
        };
        ensure!(name == unit.name, "wrong package for {}", unit.hash);
        let (fp, unknown) = super::shape(&unit);
        ensure!(unknown.is_none(), "ambiguous observed unit {}", unit.hash);
        let fp = fp.context("missing observed fingerprint")?;
        // nextest builds the normal binary as well as the test harness.
        if name == "xtask" && fp.join("bin-xtask.json").is_file() {
            trimmer = true;
        }
    }
    ensure!(observed.is_empty(), "missing observed units: {observed:?}");
    ensure!(trimmer, "archive did not prepare the xtask binary");
    // Examples place their hashed outputs beside an unhashed alias, outside deps/.
    // Only attach them to a known unit. Keep the alias and any unknown entries.
    let examples = debug.join("examples");
    if is_real_dir(&examples) {
        for entry in fs::read_dir(examples)? {
            let entry = entry?;
            let name = entry.file_name();
            if let Some((_, hash)) = name.to_str().and_then(unit_of)
                && let Some(unit) = remove.iter_mut().find(|u| u.hash == hash)
                && entry.file_type()?.is_file()
            {
                unit.entries.push(entry.path());
            }
        }
    }
    Ok((remove, high.max(count)))
}
