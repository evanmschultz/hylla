//! The one JSON result a run writes, and the check every written result passes.
//!
//! Every counter is a [`Measured`]: `{"value": x}` or `{"unavailable": "<reason>"}`. A counter
//! that could not be read is never written as `0`, because `0` is a reading, and a reader of the
//! result could not tell the two apart.

use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::spec::Spec;

/// Names this result's shape; a reader refuses any other.
pub const SCHEMA: &str = "hylla.perf-terminals/1";

/// A counter's reading, or why there is none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measured<T> {
    Value(T),
    Unavailable(String),
}

impl<T> Measured<T> {
    pub fn unavailable(why: impl Into<String>) -> Self {
        Measured::Unavailable(why.into())
    }

    #[cfg(test)]
    pub fn value(&self) -> Option<&T> {
        match self {
            Measured::Value(v) => Some(v),
            Measured::Unavailable(_) => None,
        }
    }

    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Measured<U> {
        match self {
            Measured::Value(v) => Measured::Value(f(v)),
            Measured::Unavailable(why) => Measured::Unavailable(why),
        }
    }
}

impl<T> From<Result<T, String>> for Measured<T> {
    fn from(r: Result<T, String>) -> Self {
        match r {
            Ok(v) => Measured::Value(v),
            Err(why) => Measured::Unavailable(why),
        }
    }
}

/// `count` per second over `seconds`.
pub fn per_second(count: &Measured<u64>, seconds: f64) -> Measured<f64> {
    match count {
        Measured::Value(n) if seconds > 0.0 => Measured::Value(*n as f64 / seconds),
        Measured::Value(_) => Measured::unavailable(format!(
            "the window lasted {seconds} s, so no rate can be taken"
        )),
        Measured::Unavailable(why) => Measured::Unavailable(why.clone()),
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunResult {
    pub schema: String,
    pub job: String,
    pub started_unix_ms: u64,
    pub elapsed_ms: u64,
    pub host: Host,
    pub spec: Spec,
    pub app: Option<AppInfo>,
    pub page_counters: Option<PageCounters>,
    pub baseline: Option<Window>,
    pub steps: Vec<Step>,
    pub focus: Vec<FocusWatch>,
    pub cleanup: Cleanup,
    /// The signal that stopped the run early, by name; the result then holds only what was
    /// measured before it.
    pub killed: Option<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Host {
    pub os: String,
    pub cores: Measured<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppInfo {
    pub pid: u32,
    pub executable: String,
    pub webdriver: String,
    /// What `lanes.py app` said, line by line: the backend, the build, the launch, the focus watch.
    pub launch_output: Vec<String>,
    pub launch_elapsed_ms: u64,
    /// Terminals the app already had before the run opened any; never closed by the run.
    pub preexisting_terminals: Vec<u32>,
}

/// Which page counters could be installed, and why each other one could not.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageCounters {
    pub invokes: Measured<String>,
    pub deliveries: Measured<String>,
    pub frames: Measured<String>,
    pub dom_mutations: Measured<String>,
    pub react_commits: Measured<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub terminals: u32,
    pub idle_controls: u32,
    pub opened: Vec<OpenedTerminal>,
    pub open_elapsed_ms: u64,
    /// The page's counters while the step's terminals opened.
    pub open_page: Option<PageReading>,
    pub idle: Option<Window>,
    pub busy: Option<Window>,
    pub workload: Option<WorkloadOutcome>,
    pub close: Option<CloseOutcome>,
    /// The page's counters while the step's terminals closed.
    pub close_page: Option<PageReading>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenedTerminal {
    pub id: u32,
    pub shell_pid: u32,
    /// False for an idle control: opened and never written to.
    pub workload: bool,
    pub open_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkloadOutcome {
    /// The exact line typed into each workload terminal.
    pub command: String,
    pub declared_bytes_per_terminal: u64,
    pub terminals: u32,
    pub finished: bool,
    pub elapsed_ms: u64,
    /// Terminals whose workload still ran when the declared bound ran out.
    pub unfinished: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloseOutcome {
    pub elapsed_ms: u64,
    pub ended: Vec<u32>,
    pub errors: Vec<String>,
    /// Shell pids still running when the declared close bound ran out.
    pub shells_still_running: Vec<u32>,
}

/// One measured stretch of time: every process's counters over it, and the page's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    pub label: String,
    pub elapsed_ms: u64,
    pub load_before: Measured<[f64; 3]>,
    pub load_after: Measured<[f64; 3]>,
    pub processes: Vec<ProcessReading>,
    pub roles: BTreeMap<String, RoleTotals>,
    pub page: PageReading,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessReading {
    pub role: String,
    pub pid: u32,
    pub path: String,
    /// The terminal a shell serves; absent for every other role.
    pub terminal: Option<u32>,
    pub cpu_user_ms: Measured<f64>,
    pub cpu_system_ms: Measured<f64>,
    pub cpu_percent: Measured<f64>,
    /// CPU of children the process waited for during the window: a shell's workload.
    pub reaped_children_cpu_ms: Measured<f64>,
    pub idle_wakeups: Measured<u64>,
    pub idle_wakeups_per_s: Measured<f64>,
    pub interrupt_wakeups: Measured<u64>,
    pub interrupt_wakeups_per_s: Measured<f64>,
    pub context_switches: Measured<u64>,
    pub context_switches_per_s: Measured<f64>,
    pub mach_messages_sent: Measured<u64>,
    pub mach_messages_received: Measured<u64>,
    pub unix_syscalls: Measured<u64>,
    pub threads_end: Measured<u32>,
    pub resident_bytes_end: Measured<u64>,
    pub resident_bytes_max: Measured<u64>,
    pub footprint_bytes_max: Measured<u64>,
    pub samples: u32,
    /// CPU per thread name over the window, for the threads alive at its end.
    pub threads_by_name: Measured<BTreeMap<String, ThreadGroup>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreadGroup {
    pub threads: u32,
    pub cpu_ms: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleTotals {
    pub processes: u32,
    pub cpu_ms: Measured<f64>,
    pub cpu_percent: Measured<f64>,
    pub idle_wakeups_per_s: Measured<f64>,
    pub interrupt_wakeups_per_s: Measured<f64>,
    pub context_switches_per_s: Measured<f64>,
    pub footprint_bytes_max_sum: Measured<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageReading {
    pub visibility_start: Measured<String>,
    pub visibility_end: Measured<String>,
    pub has_focus_end: Measured<bool>,
    pub frames: Measured<u64>,
    pub frames_per_s: Measured<f64>,
    pub long_frames: Measured<u64>,
    pub max_frame_gap_ms: Measured<f64>,
    /// IPC requests the app's own page sent, the run's own and the driver's left out.
    pub invokes: Measured<u64>,
    pub invokes_per_s: Measured<f64>,
    pub invokes_by_command: Measured<BTreeMap<String, u64>>,
    pub driver_invokes: Measured<u64>,
    pub own_invokes: Measured<u64>,
    /// Messages the core delivered into the page: replies, channel messages and events.
    pub deliveries: Measured<u64>,
    pub deliveries_per_s: Measured<f64>,
    /// Deliveries to a Tauri channel, such as a terminal's output.
    pub channel_messages: Measured<u64>,
    pub channel_binary_bytes: Measured<u64>,
    /// Channel messages whose payload was not binary, so not counted in the bytes.
    pub channel_not_binary: Measured<u64>,
    pub dom_mutations: Measured<u64>,
    pub dom_mutations_per_s: Measured<f64>,
    pub react_commits: Measured<u64>,
    /// React roots whose commits were counted in the window.
    pub react_roots: Measured<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FocusWatch {
    pub step: String,
    pub seconds: f64,
    pub exit: Measured<i32>,
    pub output: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Cleanup {
    pub terminals_ended: Vec<u32>,
    pub errors: Vec<String>,
    pub webdriver_session_closed: bool,
    pub release_ran: bool,
    pub release_exit: Option<Measured<i32>>,
    pub release_output: Vec<String>,
    pub gone: Vec<GoneCheck>,
    pub test_dir: String,
    pub test_dir_gone: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GoneCheck {
    pub role: String,
    pub pid: u32,
    pub gone: bool,
}

/// Parses `text` as a result and checks what the types cannot: the schema name, and that every
/// unavailable counter says why.
pub fn check(text: &str) -> Result<RunResult> {
    let raw: serde_json::Value = serde_json::from_str(text).context("the result is not JSON")?;
    let mut empty = Vec::new();
    empty_reasons(&raw, "$", &mut empty);
    if !empty.is_empty() {
        bail!(
            "unavailable counters must say why; these give no reason: {}",
            empty.join(", ")
        );
    }
    let parsed: RunResult =
        serde_json::from_value(raw).context("the result does not match its schema")?;
    if parsed.schema != SCHEMA {
        bail!(
            "the result names schema {:?}; this reader knows {SCHEMA:?}",
            parsed.schema
        );
    }
    Ok(parsed)
}

fn empty_reasons(v: &serde_json::Value, at: &str, out: &mut Vec<String>) {
    match v {
        serde_json::Value::Object(map) => {
            if map.len() == 1
                && let Some(why) = map.get("unavailable")
                && why.as_str().is_none_or(|s| s.trim().is_empty())
            {
                out.push(at.to_owned());
            }
            for (k, child) in map {
                empty_reasons(child, &format!("{at}.{k}"), out);
            }
        }
        serde_json::Value::Array(items) => {
            for (i, child) in items.iter().enumerate() {
                empty_reasons(child, &format!("{at}[{i}]"), out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minimal() -> RunResult {
        RunResult {
            schema: SCHEMA.into(),
            job: "j".into(),
            started_unix_ms: 1,
            elapsed_ms: 2,
            host: Host {
                os: "macos".into(),
                cores: Measured::Value(12),
            },
            spec: Spec::default(),
            app: None,
            page_counters: None,
            baseline: None,
            steps: vec![],
            focus: vec![],
            cleanup: Cleanup::default(),
            killed: None,
            errors: vec![],
        }
    }

    #[test]
    fn a_written_result_reads_back_whole() {
        let r = minimal();
        let text = serde_json::to_string_pretty(&r).unwrap();
        assert_eq!(check(&text).unwrap(), r);
    }

    #[test]
    fn a_counter_reads_as_value_or_reason_never_bare() {
        let v = serde_json::to_value(Measured::<u64>::Value(0)).unwrap();
        assert_eq!(v, serde_json::json!({"value": 0}));
        let u = serde_json::to_value(Measured::<u64>::unavailable("gone")).unwrap();
        assert_eq!(u, serde_json::json!({"unavailable": "gone"}));
        // A bare number where a counter belongs is refused.
        let mut raw = serde_json::to_value(minimal()).unwrap();
        raw["host"]["cores"] = serde_json::json!(12);
        let err = check(&raw.to_string()).unwrap_err();
        assert!(format!("{err:#}").contains("schema"), "{err:#}");
    }

    #[test]
    fn an_unavailable_counter_without_a_reason_is_refused() {
        let mut raw = serde_json::to_value(minimal()).unwrap();
        raw["host"]["cores"] = serde_json::json!({"unavailable": " "});
        let err = check(&raw.to_string()).unwrap_err();
        assert!(format!("{err:#}").contains("$.host.cores"), "{err:#}");
        // Inside a list too.
        let mut r = minimal();
        r.focus.push(FocusWatch {
            step: "s".into(),
            seconds: 1.0,
            exit: Measured::unavailable(""),
            output: vec![],
        });
        let err = check(&serde_json::to_string(&r).unwrap()).unwrap_err();
        assert!(format!("{err:#}").contains("$.focus[0].exit"), "{err:#}");
    }

    #[test]
    fn another_schema_or_an_unknown_field_is_refused() {
        let mut raw = serde_json::to_value(minimal()).unwrap();
        raw["schema"] = serde_json::json!("hylla.perf-terminals/0");
        assert!(check(&raw.to_string()).is_err());
        let mut raw = serde_json::to_value(minimal()).unwrap();
        raw["surprise"] = serde_json::json!(1);
        assert!(check(&raw.to_string()).is_err());
    }

    #[test]
    fn a_rate_over_no_time_says_why() {
        assert_eq!(per_second(&Measured::Value(10), 2.0), Measured::Value(5.0));
        assert!(matches!(
            per_second(&Measured::Value(10), 0.0),
            Measured::Unavailable(_)
        ));
        assert_eq!(
            per_second(&Measured::unavailable("x"), 2.0),
            Measured::unavailable("x")
        );
    }
}
