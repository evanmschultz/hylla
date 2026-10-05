//! Judging `cargo llvm-cov report`. A profile merge that failed, a report that failed for any
//! other reason, and line coverage under the floor are three different failures, and each is
//! named as itself: the floor is claimed only over a percentage the report actually printed.
//!
//! WHY the floor is judged here and not by `--fail-under-lines`: cargo-llvm-cov exits 1 for a
//! coverage shortfall and for a failed merge alike, so its exit status cannot say which happened.

use std::fmt;

/// A profile `llvm-profdata` refused to merge, as it named it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedProfile {
    pub file: String,
    pub reason: String,
}

/// Why the coverage step failed.
#[derive(Debug, PartialEq)]
pub enum CoverageFailure {
    /// `llvm-profdata` refused these profiles, so no coverage was measured.
    MergeFailed(Vec<RefusedProfile>),
    /// The report failed for a reason other than a refused profile; no coverage was measured.
    ReportFailed { status: String },
    /// The report succeeded but carried no line total to judge.
    Unreadable(String),
    /// Line coverage was measured and is under the floor.
    BelowFloor { percent: f64, floor: u32 },
}

impl fmt::Display for CoverageFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MergeFailed(refused) => {
                for (i, p) in refused.iter().enumerate() {
                    if i > 0 {
                        writeln!(f)?;
                    }
                    write!(f, "profile merge failed: {}: {}", p.file, p.reason)?;
                }
                write!(f, "\nno coverage was measured, so the floor was not judged")
            }
            Self::ReportFailed { status } => write!(
                f,
                "cargo llvm-cov report failed ({status}) before measuring coverage; \
                 its stderr is above, and the floor was not judged"
            ),
            Self::Unreadable(why) => {
                write!(f, "cargo llvm-cov report printed no line total: {why}")
            }
            Self::BelowFloor { percent, floor } => {
                write!(f, "line coverage {percent:.2}% is below the {floor}% floor")
            }
        }
    }
}

impl std::error::Error for CoverageFailure {}

/// Every profile `llvm-profdata` names as refused in `stderr`. Its lines read
/// `warning: <file>.profraw: <reason>` (or `error: ...`), whatever wraps them.
pub fn refused_profiles(stderr: &str) -> Vec<RefusedProfile> {
    const EXT: &str = ".profraw: ";
    stderr
        .lines()
        .filter_map(|line| {
            let at = line.find(EXT)?;
            let head = &line[..at];
            let start = head.rfind(": ").map_or(0, |i| i + 2);
            Some(RefusedProfile {
                file: format!("{}.profraw", &head[start..]),
                reason: line[at + EXT.len()..].trim().to_owned(),
            })
        })
        .collect()
}

/// The line-coverage percentage of a `cargo llvm-cov report --json --summary-only` run, or the
/// failure it amounts to against `floor`.
pub fn judge(
    succeeded: bool,
    status: &str,
    stdout: &str,
    stderr: &str,
    floor: u32,
) -> Result<f64, CoverageFailure> {
    if !succeeded {
        let refused = refused_profiles(stderr);
        return Err(if refused.is_empty() {
            CoverageFailure::ReportFailed {
                status: status.to_owned(),
            }
        } else {
            CoverageFailure::MergeFailed(refused)
        });
    }
    let json: serde_json::Value = serde_json::from_str(stdout)
        .map_err(|e| CoverageFailure::Unreadable(format!("not JSON: {e}")))?;
    let percent = json["data"][0]["totals"]["lines"]["percent"]
        .as_f64()
        .ok_or_else(|| CoverageFailure::Unreadable("no data[0].totals.lines.percent".into()))?;
    if percent < f64::from(floor) {
        return Err(CoverageFailure::BelowFloor { percent, floor });
    }
    Ok(percent)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CORRUPT: &str = "/t/llvm-cov-target/wt-covfix-99999-18187855507084431483_7.profraw";

    /// What `cargo llvm-cov report` 0.9.1 printed over one truncated profile: llvm-profdata's
    /// own lines, then cargo-llvm-cov's, whose `-profraw-list` path must not read as a profile.
    const MERGE_STDERR: &str = "\
warning: /t/llvm-cov-target/wt-covfix-99999-18187855507084431483_7.profraw: invalid instrumentation profile data (file header is corrupt)
error: no profile can be merged
error: failed to merge profile data: process didn't exit successfully: `/r/bin/llvm-profdata merge -sparse -f /t/llvm-cov-target/wt-covfix-profraw-list -o /t/llvm-cov-target/wt-covfix.profdata` (exit status: 1)
";

    /// The shape `cargo llvm-cov report --json --summary-only` prints (llvm-cov export 3.1.0).
    fn report(percent: f64) -> String {
        serde_json::json!({
            "data": [{ "files": [], "totals": { "lines": { "count": 100, "covered": 50, "percent": percent } } }],
            "type": "llvm.coverage.json.export",
            "version": "3.1.0"
        })
        .to_string()
    }

    #[test]
    fn a_refused_profile_is_a_merge_failure_naming_the_file_and_llvms_reason() {
        let got = judge(false, "exit status: 1", "", MERGE_STDERR, 70);
        assert_eq!(
            got,
            Err(CoverageFailure::MergeFailed(vec![RefusedProfile {
                file: CORRUPT.into(),
                reason: "invalid instrumentation profile data (file header is corrupt)".into(),
            }]))
        );
        let text = got.unwrap_err().to_string();
        let want = format!(
            "profile merge failed: {CORRUPT}: \
             invalid instrumentation profile data (file header is corrupt)\n"
        );
        assert!(text.starts_with(&want), "{text}");
    }

    #[test]
    fn every_refused_profile_is_named() {
        let stderr = "\
warning: /t/main-1-a_7.profraw: invalid instrumentation profile data (file header is corrupt)
warning: /t/main-2-a_11.profraw: truncated profile data
error: no profile can be merged
";
        let files: Vec<String> = refused_profiles(stderr)
            .into_iter()
            .map(|p| p.file)
            .collect();
        assert_eq!(files, ["/t/main-1-a_7.profraw", "/t/main-2-a_11.profraw"]);
    }

    /// The defect this module exists for: a failed report was called a coverage shortfall.
    #[test]
    fn a_failure_that_names_no_profile_is_never_called_a_shortfall() {
        let got = judge(
            false,
            "exit status: 1",
            "",
            "error: no object files found\n",
            70,
        );
        assert_eq!(
            got,
            Err(CoverageFailure::ReportFailed {
                status: "exit status: 1".into()
            })
        );
    }

    #[test]
    fn a_measured_shortfall_is_named_with_its_percentage() {
        assert_eq!(
            judge(true, "exit status: 0", &report(69.5), "", 70),
            Err(CoverageFailure::BelowFloor {
                percent: 69.5,
                floor: 70
            })
        );
    }

    #[test]
    fn coverage_at_or_above_the_floor_passes_with_its_percentage() {
        assert_eq!(
            judge(true, "exit status: 0", &report(70.0), "", 70),
            Ok(70.0)
        );
        assert_eq!(
            judge(true, "exit status: 0", &report(81.25), "", 70),
            Ok(81.25)
        );
    }

    #[test]
    fn a_report_with_no_line_total_is_unreadable_never_a_pass() {
        assert!(matches!(
            judge(true, "exit status: 0", "{\"data\":[]}", "", 70),
            Err(CoverageFailure::Unreadable(_))
        ));
        assert!(matches!(
            judge(true, "exit status: 0", "not json", "", 70),
            Err(CoverageFailure::Unreadable(_))
        ));
    }
}
