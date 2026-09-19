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
    let field = |text: &str, key: &str| {
        text.lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim().to_string())
    };
    let cpu = field(&cpuinfo, "model name")
        .ok_or_else(|| provenance("hardware", "/proc/cpuinfo has no `model name`"))?;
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
        source: "os-file: /proc/cpuinfo (model name, processor count), /proc/meminfo (MemTotal)"
            .to_string(),
        cpu_model: nonempty("cpu model", &cpu)?,
        logical_cores: cores,
        memory_bytes: parse_u64("hardware", "MemTotal", &mem_kb)? * 1024,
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
