//! Where and on what a run happened. `sysinfo` is not in the lockfile and acquiring an
//! external dependency is not a builder's call, so hardware comes from the OS's own
//! reporting surface, and `source` names exactly which one.

use std::path::Path;
use std::process::Command;

use crate::{BenchError, GitRecord, Hardware};

fn provenance(what: &str, reason: impl Into<String>) -> BenchError {
    BenchError::Provenance {
        what: what.to_string(),
        reason: reason.into(),
    }
}

fn command_stdout(what: &str, program: &str, args: &[&str]) -> Result<String, BenchError> {
    let out = Command::new(program)
        .args(args)
        .output()
        .map_err(|e| provenance(what, format!("spawn `{program}`: {e}")))?;
    if !out.status.success() {
        return Err(provenance(
            what,
            format!(
                "`{program} {}` exited {}: {}",
                args.join(" "),
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        ));
    }
    String::from_utf8(out.stdout)
        .map_err(|e| provenance(what, format!("`{program}` output is not UTF-8: {e}")))
}

fn parse_u64(what: &str, field: &str, s: &str) -> Result<u64, BenchError> {
    s.trim()
        .parse()
        .map_err(|_| provenance(what, format!("{field} is not an integer: {s:?}")))
}

pub(crate) fn hardware() -> Result<Hardware, BenchError> {
    if cfg!(target_os = "macos") {
        macos_hardware()
    } else if cfg!(target_os = "linux") {
        linux_hardware()
    } else {
        Err(provenance(
            "hardware",
            format!("no hardware source for target os {}", std::env::consts::OS),
        ))
    }
}

fn macos_hardware() -> Result<Hardware, BenchError> {
    const ARGS: [&str; 4] = [
        "-n",
        "machdep.cpu.brand_string",
        "hw.logicalcpu",
        "hw.memsize",
    ];
    let out = command_stdout("hardware", "sysctl", &ARGS)?;
    let lines: Vec<&str> = out.lines().collect();
    let [cpu, cores, mem] = lines[..] else {
        return Err(provenance(
            "hardware",
            format!("sysctl printed {} lines, expected 3: {out:?}", lines.len()),
        ));
    };
    Ok(Hardware {
        source: format!("os-command: sysctl {}", ARGS.join(" ")),
        cpu_model: nonempty("cpu model", cpu)?,
        logical_cores: parse_u64("hardware", "hw.logicalcpu", cores)?,
        memory_bytes: parse_u64("hardware", "hw.memsize", mem)?,
    })
}

fn linux_hardware() -> Result<Hardware, BenchError> {
    let read = |p: &str| {
        std::fs::read_to_string(p).map_err(|e| provenance("hardware", format!("read {p}: {e}")))
    };
    let cpuinfo = read("/proc/cpuinfo")?;
    let meminfo = read("/proc/meminfo")?;
    let cpu = cpu_identity(&cpuinfo)?;
    let cores = cpuinfo
        .lines()
        .filter(|l| {
            l.split_once(':')
                .is_some_and(|(k, _)| k.trim() == "processor")
        })
        .count() as u64;
    let mem_kb = field(&meminfo, "MemTotal")
        .and_then(|v| v.strip_suffix(" kB").map(str::to_string))
        .ok_or_else(|| provenance("hardware", "/proc/meminfo has no `MemTotal: <n> kB`"))?;
    Ok(Hardware {
        source: format!(
            "os-file: /proc/cpuinfo ({}, processor count), /proc/meminfo (MemTotal)",
            cpu.fields
        ),
        cpu_model: cpu.model,
        logical_cores: cores,
        memory_bytes: parse_u64("hardware", "MemTotal", &mem_kb)? * 1024,
    })
}

fn field(text: &str, key: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim().to_string())
}

#[derive(Debug, PartialEq, Eq)]
struct CpuIdentity {
    /// The cpuinfo keys `model` was built from, recorded so a reader knows what was measured.
    fields: &'static str,
    model: String,
}

/// arm64 kernels print no `model name`: they expose only the MIDR fields, so those ARE the
/// identity there. Raw ids, never a vendor-name table — a table is a compiled guess that rots,
/// while the ids are what the kernel actually said. Heterogeneous cores list every distinct
/// core type, because naming one would misdescribe the machine.
fn cpu_identity(cpuinfo: &str) -> Result<CpuIdentity, BenchError> {
    if let Some(m) = field(cpuinfo, "model name") {
        return Ok(CpuIdentity {
            fields: "model name",
            model: nonempty("cpu model", &m)?,
        });
    }
    const MIDR: [&str; 4] = ["CPU implementer", "CPU part", "CPU variant", "CPU revision"];
    let mut kinds: Vec<String> = Vec::new();
    for block in cpuinfo.split("\n\n") {
        let vals: Vec<Option<String>> = MIDR
            .iter()
            .map(|k| field(block, k).filter(|v| !v.is_empty()))
            .collect();
        if vals.iter().all(Option::is_none) {
            continue;
        }
        let [Some(imp), Some(part), Some(var), Some(rev)] = &vals[..] else {
            return Err(provenance(
                "hardware",
                format!("/proc/cpuinfo core entry carries only some of {MIDR:?}: {block:?}"),
            ));
        };
        let kind = format!("arm64 implementer {imp} part {part} variant {var} revision {rev}");
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    if kinds.is_empty() {
        return Err(provenance(
            "hardware",
            format!("/proc/cpuinfo has neither `model name` nor the arm64 {MIDR:?} fields"),
        ));
    }
    Ok(CpuIdentity {
        fields: "CPU implementer, CPU part, CPU variant, CPU revision",
        model: kinds.join(", "),
    })
}

fn nonempty(what: &str, s: &str) -> Result<String, BenchError> {
    let s = s.trim();
    if s.is_empty() {
        return Err(provenance("hardware", format!("{what} is empty")));
    }
    Ok(s.to_string())
}

pub(crate) fn git(repo: &Path) -> Result<GitRecord, BenchError> {
    let repo_arg = repo
        .to_str()
        .ok_or_else(|| provenance("git", format!("repo path is not UTF-8: {}", repo.display())))?;
    let commit = command_stdout("git", "git", &["-C", repo_arg, "rev-parse", "HEAD"])?
        .trim()
        .to_string();
    if commit.len() < 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(provenance("git", format!("rev-parse printed {commit:?}")));
    }
    let status = command_stdout("git", "git", &["-C", repo_arg, "status", "--porcelain"])?;
    Ok(GitRecord {
        source: format!("git -C {repo_arg} rev-parse HEAD; git -C {repo_arg} status --porcelain"),
        commit,
        dirty: !status.trim().is_empty(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Captured from a real arm64 Linux kernel (Docker Desktop's VM on Apple silicon).
    const AARCH64: &str = include_str!("../tests/fixtures/cpuinfo/aarch64-linux.txt");

    #[test]
    fn aarch64_cpuinfo_is_identified_by_its_midr_fields() {
        assert!(
            !AARCH64.contains("model name"),
            "the sample must be the hard case"
        );
        let id = cpu_identity(AARCH64).expect("arm64 cpuinfo identifies the cpu");
        assert_eq!(
            id.model,
            "arm64 implementer 0x61 part 0x000 variant 0x0 revision 0"
        );
        assert!(id.fields.contains("CPU implementer"), "{id:?}");
    }

    #[test]
    fn model_name_wins_where_the_kernel_prints_one() {
        let x86 = "processor\t: 0\nvendor_id\t: GenuineIntel\nmodel name\t: Intel(R) Xeon(R) \
                   Platinum 8370C CPU @ 2.80GHz\n\nprocessor\t: 1\nmodel name\t: Intel(R) Xeon(R) \
                   Platinum 8370C CPU @ 2.80GHz\n";
        let id = cpu_identity(x86).unwrap();
        assert_eq!(id.model, "Intel(R) Xeon(R) Platinum 8370C CPU @ 2.80GHz");
        assert_eq!(id.fields, "model name");
    }

    #[test]
    fn heterogeneous_cores_name_every_core_type() {
        let big_little = AARCH64.replacen("CPU part\t: 0x000", "CPU part\t: 0xd0b", 1);
        let id = cpu_identity(&big_little).unwrap();
        assert_eq!(
            id.model,
            "arm64 implementer 0x61 part 0xd0b variant 0x0 revision 0, \
             arm64 implementer 0x61 part 0x000 variant 0x0 revision 0"
        );
    }

    /// Whole entries around it must not launder a torn one into a clean identity.
    #[test]
    fn a_core_entry_missing_some_midr_fields_fails_loud() {
        let torn = format!(
            "{}\n\nprocessor\t: 99\nCPU implementer\t: 0x61\nCPU variant\t: 0x0\nCPU revision\t: 0\n",
            AARCH64.trim_end()
        );
        let e = cpu_identity(&torn).expect_err("a torn core entry is refused");
        assert!(
            matches!(&e, BenchError::Provenance { what, .. } if what == "hardware"),
            "{e:?}"
        );
        assert!(e.to_string().contains("only some of"), "{e}");
    }

    #[test]
    fn nothing_identifying_the_cpu_fails_loud() {
        for text in [
            "processor\t: 0\nBogoMIPS\t: 48.00\n",
            "",
            "processor\t: 0\nmodel name\t:   \n",
            "processor\t: 0\nCPU implementer\t: 0x61\nCPU part\t: 0x000\n",
        ] {
            let e = cpu_identity(text).expect_err(text);
            assert!(
                matches!(&e, BenchError::Provenance { what, .. } if what == "hardware"),
                "{e:?}"
            );
        }
    }
}
