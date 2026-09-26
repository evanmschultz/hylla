//! The shipped harness floor, pointed at a probe's stub binary.
//!
//! A probe that drives a workflow end to end substitutes a shell script for `claude`, and the
//! floor's `argv_allow` vouches `claude` and its launch flags (DL-375). Hand-writing a whole asset
//! instead would exercise a policy nobody ships; vouching a program nothing executes would leave
//! every spawn refused at its own program name. So the shipped bytes are taken and exactly one
//! line moves: the stub joins the shipped list, and every shipped flag stays vouched, so a stub
//! profile carrying the shipped flags is judged by the shipped gate.

use std::path::Path;

/// Copies `shipped` to `dest` with `program` added to the front of its `argv_allow` list.
///
/// # Panics
/// If `shipped` cannot be read, `dest` cannot be written, or `shipped` carries no single-line
/// `argv_allow = [...]` — a reshaped asset must fail HERE rather than silently leave the shipped
/// list in place, which would refuse every spawn this asset is written for.
pub fn vouching_the_stub(shipped: &Path, dest: &Path, program: &str) {
    let body = std::fs::read_to_string(shipped)
        .unwrap_or_else(|e| panic!("read the shipped floor {}: {e}", shipped.display()));
    let mut lines: Vec<String> = body.lines().map(str::to_owned).collect();
    let at = lines
        .iter()
        .position(|l| l.starts_with("argv_allow = [") && l.trim_end().ends_with(']'))
        .unwrap_or_else(|| {
            panic!(
                "{} carries no single-line `argv_allow = [...]` to point at the stub",
                shipped.display()
            )
        });
    let rest = &lines[at]["argv_allow = [".len()..];
    let sep = if rest.trim_start().starts_with(']') {
        ""
    } else {
        ", "
    };
    lines[at] = format!("argv_allow = [{program:?}{sep}{rest}");
    std::fs::write(dest, lines.join("\n"))
        .unwrap_or_else(|e| panic!("write the stub floor {}: {e}", dest.display()));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stub joins the shipped list and every shipped entry survives.
    #[test]
    fn the_stub_joins_the_shipped_list() {
        let dir = tempfile::tempdir().expect("tempdir");
        let shipped = dir.path().join("shipped.toml");
        let dest = dir.path().join("dest.toml");
        std::fs::write(
            &shipped,
            "deny = []\nargv_allow = [\"claude\", \"--model\"]\n",
        )
        .expect("write");
        vouching_the_stub(&shipped, &dest, "/tmp/stub.sh");
        let doc: toml::Value =
            toml::from_str(&std::fs::read_to_string(&dest).expect("read")).expect("parse");
        assert_eq!(
            doc["argv_allow"],
            toml::Value::Array(
                ["/tmp/stub.sh", "claude", "--model"]
                    .into_iter()
                    .map(|s| toml::Value::String(s.to_owned()))
                    .collect()
            )
        );
    }
}
