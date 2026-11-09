//! What a run measures, declared: the terminal counts, the workload, every duration and bound.
//! Each field has a default; a `--spec` file overrides any of them, and a field it does not know
//! is refused rather than ignored.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Spec {
    /// Workload terminals per step, in order; each step opens its own and closes them after.
    pub counts: Vec<u32>,
    /// Terminals opened beside each step's workload terminals and never written to.
    pub idle_controls: u32,
    /// The app alone, before any step, with only the terminals it opened itself.
    pub baseline_seconds: f64,
    /// After a step's terminals open and before its idle window starts.
    pub settle_seconds: f64,
    /// Every terminal open, none running anything.
    pub idle_seconds: f64,
    /// The longest a busy window may last; a workload still running then is an error.
    pub busy_max_seconds: f64,
    /// How often RSS and the workloads are read during a window.
    pub sample_ms: u64,
    pub open_timeout_seconds: f64,
    pub close_timeout_seconds: f64,
    pub launch_timeout_seconds: f64,
    /// Every WebDriver request is bounded by this.
    pub request_timeout_seconds: f64,
    pub workload: Workload,
    /// The key the page is sent to open a terminal: the app's own `tab.new` shortcut.
    pub open_key: KeyChord,
    /// A gap between two drawn frames longer than this counts as a long frame.
    pub long_frame_ms: f64,
    /// Frames are counted with a `requestAnimationFrame` loop, which wakes the page and the app
    /// every frame; counting them in an idle window would add the very wakeups it measures.
    pub frames_in_idle_windows: bool,
    pub observe_mutations: bool,
    /// IPC commands sent by the WebDriver plugin rather than the app, by prefix.
    pub driver_command_prefixes: Vec<String>,
    /// Observe focus beside each step through the external lifecycle tools.
    pub focus_watch: bool,
    /// Added to a step's measured windows for the focus watch, to cover opening its terminals.
    pub focus_open_allowance_seconds: f64,
    /// The external launcher's backend selection: `auto`, `main` or `lane`.
    pub backend: String,
    /// The terminal-sessions daemon's program, found beside the app's own executable.
    pub daemon_program: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Workload {
    /// One shell line. `{ticks}`, `{lines_per_tick}`, `{line_bytes}` and `{tick_seconds}` are
    /// filled in. It must run as a child of the shell (a subshell), since a workload counts as
    /// finished once it has run its ticks and its shell has no child left.
    pub command: String,
    pub lines_per_tick: u32,
    /// Characters per line, before its newline.
    pub line_bytes: u32,
    pub tick_seconds: f64,
    pub ticks: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct KeyChord {
    pub key: String,
    pub code: String,
    pub key_code: u32,
    pub meta: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

impl Default for Spec {
    fn default() -> Self {
        Self {
            counts: vec![1, 10, 20],
            idle_controls: 1,
            baseline_seconds: 10.0,
            settle_seconds: 3.0,
            idle_seconds: 10.0,
            busy_max_seconds: 60.0,
            sample_ms: 250,
            open_timeout_seconds: 30.0,
            close_timeout_seconds: 30.0,
            launch_timeout_seconds: 1800.0,
            request_timeout_seconds: 30.0,
            workload: Workload::default(),
            open_key: KeyChord::default(),
            long_frame_ms: 50.0,
            frames_in_idle_windows: false,
            observe_mutations: true,
            driver_command_prefixes: vec!["plugin:wdio".into()],
            focus_watch: true,
            focus_open_allowance_seconds: 30.0,
            backend: "auto".into(),
            daemon_program: "hylla-sessions".into(),
        }
    }
}

impl Default for Workload {
    fn default() -> Self {
        Self {
            command: "( i=0; while [ $i -lt {ticks} ]; do j=0; while [ $j -lt {lines_per_tick} ]; \
                      do printf '%0{line_bytes}d\\n' $j; j=$((j+1)); done; i=$((i+1)); \
                      sleep {tick_seconds}; done )"
                .into(),
            lines_per_tick: 20,
            line_bytes: 100,
            tick_seconds: 0.05,
            ticks: 200,
        }
    }
}

impl Default for KeyChord {
    fn default() -> Self {
        Self {
            key: "t".into(),
            code: "KeyT".into(),
            key_code: 84,
            meta: true,
            ctrl: false,
            alt: false,
            shift: false,
        }
    }
}

const PLACEHOLDERS: [&str; 4] = [
    "{ticks}",
    "{lines_per_tick}",
    "{line_bytes}",
    "{tick_seconds}",
];

impl Workload {
    /// The line typed into each workload terminal, its Enter excluded.
    pub fn line(&self) -> String {
        self.command
            .replace("{ticks}", &self.ticks.to_string())
            .replace("{lines_per_tick}", &self.lines_per_tick.to_string())
            .replace("{line_bytes}", &self.line_bytes.to_string())
            .replace("{tick_seconds}", &self.tick_seconds.to_string())
    }

    /// What one terminal's workload prints, newlines included.
    pub fn bytes_per_terminal(&self) -> u64 {
        u64::from(self.ticks) * u64::from(self.lines_per_tick) * (u64::from(self.line_bytes) + 1)
    }

    /// The least time the workload takes: its sleeps alone.
    pub fn least_seconds(&self) -> f64 {
        f64::from(self.ticks) * self.tick_seconds
    }
}

impl Spec {
    /// Refuses a spec that cannot run as declared, naming every reason at once.
    pub fn validate(&self) -> Result<()> {
        let mut why = Vec::new();
        if self.counts.is_empty() {
            why.push("counts is empty: there is no step to run".to_owned());
        }
        if self.counts.contains(&0) {
            why.push("counts holds 0: a step needs at least one workload terminal".to_owned());
        }
        let durations = [
            ("baseline_seconds", self.baseline_seconds),
            ("settle_seconds", self.settle_seconds),
            ("idle_seconds", self.idle_seconds),
            ("busy_max_seconds", self.busy_max_seconds),
            ("open_timeout_seconds", self.open_timeout_seconds),
            ("close_timeout_seconds", self.close_timeout_seconds),
            ("launch_timeout_seconds", self.launch_timeout_seconds),
            ("request_timeout_seconds", self.request_timeout_seconds),
            ("long_frame_ms", self.long_frame_ms),
            ("workload.tick_seconds", self.workload.tick_seconds),
        ];
        for (name, v) in durations {
            if !(v.is_finite() && v > 0.0) {
                why.push(format!("{name} is {v}: it must be a positive number"));
            }
        }
        if !(self.focus_open_allowance_seconds.is_finite()
            && self.focus_open_allowance_seconds >= 0.0)
        {
            why.push(format!(
                "focus_open_allowance_seconds is {}: it must be 0 or more",
                self.focus_open_allowance_seconds
            ));
        }
        if self.sample_ms == 0 {
            why.push("sample_ms is 0: a window must be read at an interval".to_owned());
        }
        let w = &self.workload;
        for (name, v) in [
            ("workload.ticks", w.ticks),
            ("workload.lines_per_tick", w.lines_per_tick),
            ("workload.line_bytes", w.line_bytes),
        ] {
            if v == 0 {
                why.push(format!("{name} is 0: the workload would print nothing"));
            }
        }
        if w.least_seconds() >= self.busy_max_seconds {
            why.push(format!(
                "the workload sleeps {} s at least, which busy_max_seconds ({}) does not leave \
                 room for",
                w.least_seconds(),
                self.busy_max_seconds
            ));
        }
        for p in PLACEHOLDERS {
            if !w.command.contains(p) {
                why.push(format!(
                    "workload.command never uses {p}: the declared workload would not be the one run"
                ));
            }
        }
        if w.line().contains(['\r', '\n']) {
            why.push("workload.command holds a line break: it is typed as one line".to_owned());
        }
        if !["auto", "main", "lane"].contains(&self.backend.as_str()) {
            why.push(format!(
                "backend is {:?}: expected auto, main or lane",
                self.backend
            ));
        }
        if self.open_key.key.is_empty() {
            why.push("open_key.key is empty".to_owned());
        }
        if self.daemon_program.is_empty() || self.daemon_program.contains('/') {
            why.push(format!(
                "daemon_program is {:?}: it names one program beside the app's executable",
                self.daemon_program
            ));
        }
        if why.is_empty() {
            Ok(())
        } else {
            bail!("the declared spec cannot run:\n  {}", why.join("\n  "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_run() {
        Spec::default().validate().unwrap();
    }

    #[test]
    fn a_partial_spec_keeps_every_other_default() {
        let s: Spec = serde_json::from_str(r#"{"counts":[2],"workload":{"ticks":5}}"#).unwrap();
        assert_eq!(s.counts, vec![2]);
        assert_eq!(s.workload.ticks, 5);
        assert_eq!(s.workload.line_bytes, Workload::default().line_bytes);
        assert_eq!(s.idle_seconds, Spec::default().idle_seconds);
    }

    #[test]
    fn an_unknown_field_is_refused() {
        assert!(serde_json::from_str::<Spec>(r#"{"count":[2]}"#).is_err());
        assert!(serde_json::from_str::<Spec>(r#"{"workload":{"tick":1}}"#).is_err());
    }

    #[test]
    fn the_line_is_the_declared_workload() {
        let w = Workload {
            lines_per_tick: 3,
            line_bytes: 7,
            tick_seconds: 0.25,
            ticks: 6,
            ..Workload::default()
        };
        let line = w.line();
        assert!(line.contains("$i -lt 6"), "{line}");
        assert!(line.contains("$j -lt 3"), "{line}");
        assert!(line.contains("'%07d\\n'"), "{line}");
        assert!(line.contains("sleep 0.25"), "{line}");
        assert_eq!(w.bytes_per_terminal(), 6 * 3 * 8);
        assert_eq!(w.least_seconds(), 1.5);
    }

    fn refusal(s: Spec) -> String {
        format!("{:#}", s.validate().unwrap_err())
    }

    #[test]
    fn a_negative_or_endless_focus_allowance_is_refused() {
        for v in [-1.0, f64::INFINITY, f64::NAN] {
            let err = refusal(Spec {
                focus_open_allowance_seconds: v,
                ..Spec::default()
            });
            assert!(err.contains("focus_open_allowance_seconds"), "{v}: {err}");
        }
        Spec {
            focus_open_allowance_seconds: 0.0,
            ..Spec::default()
        }
        .validate()
        .unwrap();
    }

    #[test]
    fn a_daemon_program_must_be_one_bare_name() {
        for name in ["", "bin/hylla-sessions"] {
            let err = refusal(Spec {
                daemon_program: name.into(),
                ..Spec::default()
            });
            assert!(err.contains("daemon_program"), "{name:?}: {err}");
        }
    }

    #[test]
    fn every_reason_a_spec_cannot_run_is_named() {
        let s = Spec {
            counts: vec![0],
            idle_seconds: 0.0,
            sample_ms: 0,
            busy_max_seconds: 1.0,
            backend: "other".into(),
            workload: Workload {
                command: "yes".into(),
                ..Workload::default()
            },
            ..Spec::default()
        };
        let err = format!("{:#}", s.validate().unwrap_err());
        for want in [
            "counts holds 0",
            "idle_seconds is 0",
            "sample_ms is 0",
            "busy_max_seconds (1)",
            "never uses {ticks}",
            "backend is \"other\"",
        ] {
            assert!(err.contains(want), "missing {want:?} in {err}");
        }
    }
}
