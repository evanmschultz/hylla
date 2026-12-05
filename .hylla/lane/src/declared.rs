//! The declared agent type of a board name, read through the hylla program.
//!
//! The name given with `--as` is the caller's claim and only the key of this read: the grant
//! comes from the agent type the board declares for the session that holds that name now. The
//! read is `hylla --json board agents`, the hylla program's own list of who runs now, each name
//! with the agent record that holds it and that record's type. The tool never opens a Hylla
//! store itself, takes no type from its caller, and removes the caller's HYLLA_ variables before
//! it runs the program. Every doubt refuses: a read that fails or does not answer within its
//! bound, a name absent from a list that may miss it, a name no running session holds, a session with no agent record,
//! and a name listed twice.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::machine::{HYLLA, HYLLA_VAR_PREFIX, hylla_wait};

/// The hylla program's arguments for the list of who runs now, as JSON.
pub const AGENTS_ARGS: [&str; 3] = ["--json", "board", "agents"];

/// What a declared agent type allows here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentKind {
    /// The type `orch`: manages lanes.
    Orch,
    /// The type `builder`: commits in the lane recorded as its own.
    Builder,
    /// Any other type, by its stored name: reads only.
    Other(String),
}

impl AgentKind {
    /// The kind for a stored type name. Only the exact names `orch` and `builder` grant
    /// anything.
    pub fn of(type_name: &str) -> Self {
        match type_name {
            "orch" => Self::Orch,
            "builder" => Self::Builder,
            other => Self::Other(other.to_owned()),
        }
    }

    /// The type's name, as a refusal names it.
    pub fn word(&self) -> &str {
        match self {
            Self::Orch => "orch",
            Self::Builder => "builder",
            Self::Other(name) => name,
        }
    }
}

/// Why the declared type of a name is not known.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TypeFault {
    /// The hylla program could not be run, failed, did not answer in time, or printed no agents
    /// list.
    #[error("{0}")]
    Unreadable(String),
    /// The list says a name's lock could not be read, and this name is not on it.
    #[error("hylla board agents could not read every name's lock, so its list may miss this one")]
    Unread,
    /// No running session holds the name.
    #[error("no running session holds this name in hylla board agents")]
    Absent,
    /// A running session holds the name, but no agent record does, so it has no declared type.
    #[error("no agent record holds this name, so it has no declared type")]
    NoRecord,
    /// The record that holds the name is in a state that holds no name.
    #[error("its agent record is {0}, which holds no name")]
    NotHeld(String),
    /// The list names it more than once.
    #[error("hylla board agents lists it {0} times")]
    Ambiguous(usize),
}

/// The declared agent type of a board name.
pub trait DeclaredTypes {
    /// The kind of the type declared for the session that holds `name` now.
    ///
    /// # Errors
    /// A [`TypeFault`] whenever the type is not known for certain.
    fn type_of(&self, name: &str) -> Result<AgentKind, TypeFault>;
}

/// The real read: the hylla program found on PATH, as git, gh and wt are.
pub struct HyllaProgram;

impl DeclaredTypes for HyllaProgram {
    fn type_of(&self, name: &str) -> Result<AgentKind, TypeFault> {
        let shown = format!("{HYLLA} {}", AGENTS_ARGS.join(" "));
        let mut cmd = Command::new(HYLLA);
        cmd.args(AGENTS_ARGS)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // The hylla program takes its store from HYLLA_ variables; none of the caller's reaches
        // it, so no caller points the read at another store.
        for (key, _) in std::env::vars_os() {
            if key.to_string_lossy().starts_with(HYLLA_VAR_PREFIX) {
                cmd.env_remove(key);
            }
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| TypeFault::Unreadable(format!("could not start {shown}: {e}")))?;
        let stdout = drain(child.stdout.take());
        let stderr = drain(child.stderr.take());
        let bound = hylla_wait();
        let status = wait_within(&mut child, bound)
            .map_err(|e| TypeFault::Unreadable(format!("could not wait for {shown}: {e}")))?
            .ok_or_else(|| {
                TypeFault::Unreadable(format!(
                    "{shown} did not answer in time, within {} ms, and was stopped",
                    bound.as_millis()
                ))
            })?;
        let (stdout, stderr) = (joined(stdout), joined(stderr));
        if !status.success() {
            let code = status
                .code()
                .map_or_else(|| "signal".to_owned(), |c| c.to_string());
            let stderr = String::from_utf8_lossy(&stderr);
            let tail: Vec<&str> = stderr.trim().lines().rev().take(3).collect();
            let detail = tail.into_iter().rev().collect::<Vec<_>>().join(" | ");
            return Err(TypeFault::Unreadable(format!(
                "{shown} failed (exit {code}): {detail}"
            )));
        }
        kind_in(&String::from_utf8_lossy(&stdout), name)
    }
}

/// A thread that reads all of `pipe`, so a child that prints much never blocks on a full pipe.
fn drain(pipe: Option<impl Read + Send + 'static>) -> Option<JoinHandle<Vec<u8>>> {
    pipe.map(|mut pipe| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            // A read that breaks off keeps what it read; the exit status still judges the run.
            let _ = pipe.read_to_end(&mut bytes);
            bytes
        })
    })
}

/// What a [`drain`] thread read.
fn joined(reader: Option<JoinHandle<Vec<u8>>>) -> Vec<u8> {
    reader
        .and_then(|reader| reader.join().ok())
        .unwrap_or_default()
}

/// The child's exit status, or `None` when it has not ended within `bound`: then it is killed
/// and reaped.
fn wait_within(
    child: &mut Child,
    bound: Duration,
) -> std::io::Result<Option<std::process::ExitStatus>> {
    let deadline = Instant::now() + bound;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        let now = Instant::now();
        if now >= deadline {
            // It may end between the look and the kill; the reap below holds either way.
            let _ = child.kill();
            child.wait()?;
            return Ok(None);
        }
        std::thread::sleep((deadline - now).min(Duration::from_millis(10)));
    }
}

/// The kind declared for `name` in the JSON `hylla --json board agents` prints.
///
/// # Errors
/// A [`TypeFault`] for output that is not that list, and a name that is absent (from a list
/// that may miss it, or from a whole list), has no record, has a record in a state that holds no name, or is listed more
/// than once.
pub fn kind_in(json: &str, name: &str) -> Result<AgentKind, TypeFault> {
    let unreadable = |what: &str| {
        TypeFault::Unreadable(format!("{HYLLA} {} printed {what}", AGENTS_ARGS.join(" ")))
    };
    let report: Value = serde_json::from_str(json).map_err(|_| unreadable("no JSON"))?;
    if report.get("kind").and_then(Value::as_str) != Some("Board")
        || report.get("action").and_then(Value::as_str) != Some("agents")
    {
        return Err(unreadable("no agents list"));
    }
    let result = report
        .get("result")
        .ok_or_else(|| unreadable("no result"))?;
    // A lock that could not be read hides at most the name it holds, so only an absent name is
    // in doubt.
    let unread = match result.get("unread") {
        Some(Value::Null) => false,
        Some(_) => true,
        None => return Err(unreadable("no unread field")),
    };
    let running = result
        .get("running")
        .and_then(Value::as_array)
        .ok_or_else(|| unreadable("no running list"))?;
    let mut entries = Vec::new();
    for entry in running {
        let listed = entry
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| unreadable("an entry with no name"))?;
        if listed == name {
            entries.push(entry);
        }
    }
    let entry = match entries.as_slice() {
        [] if unread => return Err(TypeFault::Unread),
        [] => return Err(TypeFault::Absent),
        [one] => *one,
        many => return Err(TypeFault::Ambiguous(many.len())),
    };
    let agent = match entry.get("agent") {
        Some(Value::Null) => return Err(TypeFault::NoRecord),
        Some(agent) => agent,
        None => return Err(unreadable("an entry with no agent field")),
    };
    let state = agent
        .get("state")
        .and_then(Value::as_str)
        .ok_or_else(|| unreadable("an agent with no state"))?;
    // The states in which a record holds its name, as hylla-settings' AgentState words them.
    if !matches!(state, "starting" | "living" | "lost") {
        return Err(TypeFault::NotHeld(state.to_owned()));
    }
    let type_name = agent
        .get("type_name")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| unreadable("an agent with no type"))?;
    Ok(AgentKind::of(type_name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(entries: &str, unread: &str) -> String {
        format!(
            r#"{{"kind":"Board","action":"agents","line":"x","result":{{"running":[{entries}],"unread":{unread},"queue_declared":true}}}}"#
        )
    }

    fn agent(name: &str, type_name: &str, state: &str) -> String {
        format!(
            r#"{{"name":"{name}","agent":{{"short_id":"a1","type_name":"{type_name}","state":"{state}","terminal":null}},"work":null}}"#
        )
    }

    /// A name listed with one record keeps its type also when the list says a lock of another
    /// name could not be read; only a name absent from such a list is in doubt.
    #[test]
    fn the_type_of_the_name_decides_the_kind() {
        let napier = agent("napier", "orch", "living");
        let orch9 = agent("orch9", "builder", "living");
        let ana = agent("ana", "verifier", "starting");
        let lost = agent("rene", "orch", "lost");
        let ended = agent("old", "orch", "ended");
        let odd = agent("odd", "wizard", "living");
        let twin = agent("twin", "orch", "living");
        let bare = r#"{"name":"hand","agent":null,"work":null}"#.to_owned();
        let both = format!("{napier},{orch9},{ana},{lost},{ended},{odd},{twin},{twin},{bare}");
        for unread in ["null", r#""a lock could not be read""#] {
            let full = list(&both, unread);
            let absent = if unread == "null" {
                TypeFault::Absent
            } else {
                TypeFault::Unread
            };
            let cases: [(&str, &str, Result<AgentKind, TypeFault>); 10] = [
                ("a non-numeric orch name", "napier", Ok(AgentKind::Orch)),
                ("an orch-looking builder", "orch9", Ok(AgentKind::Builder)),
                ("a verifier", "ana", Ok(AgentKind::Other("verifier".into()))),
                (
                    "a lost record still holds its name",
                    "rene",
                    Ok(AgentKind::Orch),
                ),
                (
                    "an ended record",
                    "old",
                    Err(TypeFault::NotHeld("ended".into())),
                ),
                ("a session with no record", "hand", Err(TypeFault::NoRecord)),
                (
                    "an unknown type word",
                    "odd",
                    Ok(AgentKind::Other("wizard".into())),
                ),
                (
                    "two records for one name",
                    "twin",
                    Err(TypeFault::Ambiguous(2)),
                ),
                ("a name nobody holds", "orch", Err(absent.clone())),
                ("a near spelling", "napie", Err(absent.clone())),
            ];
            for (case, name, want) in cases {
                assert_eq!(kind_in(&full, name), want, "{case} (unread {unread})");
            }
        }
    }

    /// Whether a fault is the one a case wants.
    type Check = fn(&TypeFault) -> bool;

    #[test]
    fn every_doubt_refuses() {
        let napier = agent("napier", "orch", "living");
        let twice = list(&format!("{napier},{napier}"), "null");
        let unread = list(
            &agent("georg", "orch", "living"),
            r#""a lock could not be read""#,
        );
        let cases: [(&str, String, Check); 8] = [
            ("two records for one name", twice, |f| {
                *f == TypeFault::Ambiguous(2)
            }),
            ("a list that may miss a name and lacks it", unread, |f| {
                *f == TypeFault::Unread
            }),
            ("not JSON", "hylla: no data folder".into(), |f| {
                matches!(f, TypeFault::Unreadable(_))
            }),
            (
                "another report",
                r#"{"kind":"Board","action":"order","result":{}}"#.into(),
                |f| matches!(f, TypeFault::Unreadable(_)),
            ),
            (
                "no unread field",
                r#"{"kind":"Board","action":"agents","result":{"running":[]}}"#.into(),
                |f| matches!(f, TypeFault::Unreadable(_)),
            ),
            (
                "no running list",
                r#"{"kind":"Board","action":"agents","result":{"unread":null}}"#.into(),
                |f| matches!(f, TypeFault::Unreadable(_)),
            ),
            (
                "an agent with no type",
                list(r#"{"name":"napier","agent":{"state":"living"}}"#, "null"),
                |f| matches!(f, TypeFault::Unreadable(_)),
            ),
            (
                "an agent with no state",
                list(r#"{"name":"napier","agent":{"type_name":"orch"}}"#, "null"),
                |f| matches!(f, TypeFault::Unreadable(_)),
            ),
        ];
        for (case, json, want) in cases {
            let got = kind_in(&json, "napier");
            assert!(got.as_ref().is_err_and(want), "{case}: {got:?}");
        }
    }

    #[test]
    fn only_the_exact_type_names_grant() {
        let cases = [
            ("orch", AgentKind::Orch),
            ("builder", AgentKind::Builder),
            ("Orch", AgentKind::Other("Orch".into())),
            ("orch2", AgentKind::Other("orch2".into())),
            ("helper", AgentKind::Other("helper".into())),
            (
                "3f6c2a1e-8d4b-4e7a-9c15-2b7e0d9a4f61",
                AgentKind::Other("3f6c2a1e-8d4b-4e7a-9c15-2b7e0d9a4f61".into()),
            ),
        ];
        for (type_name, want) in cases {
            assert_eq!(AgentKind::of(type_name), want, "{type_name}");
        }
    }
}
