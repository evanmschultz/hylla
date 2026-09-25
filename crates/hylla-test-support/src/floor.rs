//! The shipped harness floor, pointed at a probe's stub binary.
//!
//! A probe that drives a workflow end to end substitutes a shell script for `claude`, and the
//! floor's `argv_allow` vouches `claude` alone (DL-375). Hand-writing a whole asset instead would
//! exercise a policy nobody ships; vouching a program nothing executes would leave every spawn
//! refused at its own program name. So the shipped bytes are taken and exactly one line moves.

use std::path::Path;

/// Copies `shipped` to `dest` with its `argv_allow` line replaced by one vouching `program`.
///
/// # Panics
/// If `shipped` cannot be read, `dest` cannot be written, or `shipped` carries no `argv_allow`
/// line — a rename upstream must fail HERE rather than silently leave the shipped list in place,
/// which would refuse every spawn this asset is written for.
pub fn vouching_the_stub(shipped: &Path, dest: &Path, program: &str) {
    let body = std::fs::read_to_string(shipped)
        .unwrap_or_else(|e| panic!("read the shipped floor {}: {e}", shipped.display()));
    let vouch = format!("argv_allow = [{program:?}]");
    let mut lines: Vec<&str> = body.lines().collect();
    let at = lines
        .iter()
        .position(|l| l.starts_with("argv_allow = "))
        .unwrap_or_else(|| {
            panic!(
                "{} carries no `argv_allow` line to point at the stub",
                shipped.display()
            )
        });
    lines[at] = &vouch;
    std::fs::write(dest, lines.join("\n"))
        .unwrap_or_else(|e| panic!("write the stub floor {}: {e}", dest.display()));
}
