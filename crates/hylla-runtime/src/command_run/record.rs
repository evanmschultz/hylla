//! One command run's record: what was asked, how it ran, and where its output lies.
//!
//! The record is JSON through serde derives, in a shape fixed by its schema version. A reader
//! checks the version first and refuses one it does not know, so a newer record is never read as
//! an older one. A record that carries the folder's hold or its switch is written with version
//! 3, whatever version it was read as, so a reader that does not know the hold refuses it instead
//! of reading it without its hold. A refused record is held, never ignored: this code's owner holds
//! the folder the record's bytes name, and refuses every ask while a refused record names no folder
//! that can be read, until a person sets it aside or it reads again. A build whose owner does not
//! hold what it refuses frees such a folder. Every field must be present; an optional one is
//! written and read as `null`. Two fields are the exception, the folder's hold and the switch that
//! keeps it held until released: a record written before them lacks both, so each reads as its
//! safe default, and each is left out of the JSON while it holds that default. Extra fields are
//! ignored. No read error quotes the record, since serde's own messages may.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// The schema version written for new runs. Version 1 records have no request key. Any record
/// may lack the folder's hold and its switch; each then reads as its safe default.
pub const COMMAND_RUN_SCHEMA_VERSION: u64 = 3;

/// Where a command run stands. It is stored as an object: its name, and for Failed its code
/// (`null` for a signal or a process that never started).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "name", rename_all = "snake_case")]
pub enum CommandRunState {
    /// Asked for; no process has started.
    Asked,
    /// Its process has started and has not ended.
    Running,
    /// It ended with exit code 0. Final.
    Passed,
    /// It ended with a code other than 0, a signal ended it, or its process never started
    /// (`code` is `None` for the last two). Final.
    Failed {
        /// The exit code, or `None` when a signal ended the process or it never started.
        #[serde(deserialize_with = "present_or_null")]
        code: Option<i32>,
    },
    /// It ran past its timeout and was ended. Final.
    TimedOut,
    /// Someone stopped it. Final.
    Stopped,
    /// It was Asked or Running when the core started: its process died with the host that
    /// owned it. Final.
    Lost,
}

/// The line the record of a freed or released folder carries: freeing a folder proves nothing
/// about it.
pub const FOLDER_FREED_NOTE: &str =
    "Hylla does not prove that no process of this run still uses this folder.";

/// Whether a run holds its folder, so that no other run may be asked there, and why.
///
/// A run holds its folder while it is live. When it ends cleanly it frees the folder at once,
/// and the record says so. When it ends in a way that may leave a process of it working in the
/// folder, or its asker asked to keep the folder, the folder stays held, across every restart,
/// until a person or orch releases it. A release is the only way a held folder is freed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "name", rename_all = "snake_case")]
pub enum FolderHold {
    /// The run holds its folder.
    Held {
        /// Why it holds it.
        why: HeldWhy,
    },
    /// The run ended cleanly and freed its folder at once.
    Freed {
        /// How it ended cleanly.
        why: FreedWhy,
        /// The plain line that freeing proves nothing: [`FOLDER_FREED_NOTE`] when the owner
        /// wrote it.
        note: String,
    },
    /// The folder was held after the run ended, and someone released it. The run's state does
    /// not change.
    Released {
        /// Why the folder was held.
        was: HeldWhy,
        /// Who released it.
        by: String,
        /// When, in milliseconds since the Unix epoch.
        at_ms: u64,
        /// The plain line that releasing proves nothing: [`FOLDER_FREED_NOTE`] when the owner
        /// wrote it.
        note: String,
    },
}

/// Why a run holds its folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeldWhy {
    /// The run is Asked or Running.
    Live,
    /// The run ended in a way that may leave a process of it working in the folder: it was
    /// marked Lost, it timed out, it was stopped, or it failed with no exit code.
    MayStillRun,
    /// The run ended cleanly, and its asker asked that the folder stay held until released.
    UntilReleased,
    /// The record was written before records stored their hold, so it is held: the safe side.
    NotRecorded,
}

/// How a run that freed its folder ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FreedWhy {
    /// Its process ended by itself with an exit code: it passed or failed with a code.
    ExitCode,
    /// Its process never started.
    NeverStarted,
}

impl Default for FolderHold {
    /// A record written before records stored their hold: held.
    fn default() -> Self {
        Self::Held {
            why: HeldWhy::NotRecorded,
        }
    }
}

impl FolderHold {
    /// The hold of a run in `state`, reached by a start or an end of its process, or by the
    /// start-up pass. `hold_until_released` is the run's own switch.
    ///
    /// A clean end is an end with an exit code (Passed, Failed with a code): it frees the folder
    /// unless the switch is on. Every other final state keeps the folder held, since a process of
    /// the run may still work there: Lost, TimedOut, Stopped, and Failed with no code, which is
    /// also how an engine error ends a run. A run whose process never started takes
    /// [`Self::never_started`] instead.
    #[must_use]
    pub fn for_state(state: CommandRunState, hold_until_released: bool) -> Self {
        let held = |why| Self::Held { why };
        match state {
            CommandRunState::Asked | CommandRunState::Running => held(HeldWhy::Live),
            CommandRunState::Passed | CommandRunState::Failed { code: Some(_) } => {
                if hold_until_released {
                    held(HeldWhy::UntilReleased)
                } else {
                    Self::freed(FreedWhy::ExitCode)
                }
            }
            CommandRunState::Failed { code: None }
            | CommandRunState::TimedOut
            | CommandRunState::Stopped
            | CommandRunState::Lost => held(HeldWhy::MayStillRun),
        }
    }

    /// The hold of a run whose process never started: freed, unless the switch is on.
    #[must_use]
    pub fn never_started(hold_until_released: bool) -> Self {
        if hold_until_released {
            Self::Held {
                why: HeldWhy::UntilReleased,
            }
        } else {
            Self::freed(FreedWhy::NeverStarted)
        }
    }

    /// Whether the run holds its folder.
    #[must_use]
    pub const fn is_held(&self) -> bool {
        matches!(self, Self::Held { .. })
    }

    fn freed(why: FreedWhy) -> Self {
        Self::Freed {
            why,
            note: FOLDER_FREED_NOTE.to_owned(),
        }
    }

    /// Whether this is the default an old record reads as, so the JSON leaves it out.
    fn is_not_recorded(&self) -> bool {
        *self == Self::default()
    }
}

impl CommandRunState {
    /// Whether the state never changes again: every state but Asked and Running.
    #[must_use]
    pub const fn is_final(self) -> bool {
        !matches!(self, Self::Asked | Self::Running)
    }

    /// The name the state is stored under.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Asked => "asked",
            Self::Running => "running",
            Self::Passed => "passed",
            Self::Failed { .. } => "failed",
            Self::TimedOut => "timed_out",
            Self::Stopped => "stopped",
            Self::Lost => "lost",
        }
    }
}

/// One command run, as stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandRunRecord {
    /// The schema version of the record. A record this code makes holds
    /// [`COMMAND_RUN_SCHEMA_VERSION`].
    pub schema_version: u64,
    /// The id Hylla made when the run was asked. It never changes.
    pub run_id: Uuid,
    /// The caller's retry key, absent for unkeyed asks and records from version 1.
    #[serde(deserialize_with = "present_or_null")]
    pub request_key: Option<Uuid>,
    /// The id of the declared run this run is one run of.
    pub declared_run_id: String,
    /// The declared run's name when this run was asked.
    pub declared_run_name: String,
    /// The program, then its arguments, as it runs. Never split or joined by a shell.
    pub argv: Vec<String>,
    /// The absolute folder the run works in.
    pub folder: PathBuf,
    /// The name of the agent or person who asked.
    pub asker: String,
    /// The card the run was asked for, if one was named.
    #[serde(deserialize_with = "present_or_null")]
    pub card: Option<String>,
    /// How long the run may take, in milliseconds.
    pub timeout_ms: u64,
    /// The names of the environment keys passed to the run. Names only, never a value.
    pub env_key_names: Vec<String>,
    /// When the run was asked, in milliseconds since the Unix epoch.
    pub asked_at_ms: u64,
    /// When its process started, in milliseconds since the Unix epoch.
    #[serde(deserialize_with = "present_or_null")]
    pub started_at_ms: Option<u64>,
    /// When it reached a final state, in milliseconds since the Unix epoch.
    #[serde(deserialize_with = "present_or_null")]
    pub ended_at_ms: Option<u64>,
    /// Where the run stands.
    pub state: CommandRunState,
    /// The file the run's output is written to, when its store gives it a place.
    #[serde(deserialize_with = "present_or_null")]
    pub output_path: Option<PathBuf>,
    /// How many output bytes were kept.
    pub output_bytes: u64,
    /// How many output bytes were cut and not kept.
    pub output_bytes_cut: u64,
    /// The key that says which inputs this result stands for. `None` means this result never
    /// stands in for a new run.
    #[serde(deserialize_with = "present_or_null")]
    pub depends_on: Option<String>,
    /// Whether the run holds its folder, and why. A record written before this field reads as
    /// held ([`HeldWhy::NotRecorded`]): the safe side, since nothing then says how it ended.
    #[serde(default, skip_serializing_if = "FolderHold::is_not_recorded")]
    pub folder_hold: FolderHold,
    /// Whether the asker asked that the folder stay held after any end, a clean one too, until
    /// released. A record written before this field reads as `false`, which frees nothing: its
    /// hold reads as held, and a live one is marked Lost, which holds.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold_until_released: bool,
}

/// Why a record could not be written.
#[derive(Debug, thiserror::Error)]
pub enum RecordEncodeError {
    /// A path field is not valid UTF-8, so JSON cannot hold it.
    #[error("the record's `{field}` path is not valid UTF-8")]
    PathNotText {
        /// The field that holds the path.
        field: &'static str,
    },
    /// The record could not be turned into JSON for another reason.
    #[error("the record cannot be turned into JSON: {0}")]
    Json(#[source] serde_json::Error),
}

/// Why a stored record could not be read. No reason quotes the record's contents.
#[derive(Debug, thiserror::Error)]
pub enum RecordReadError {
    /// The run's folder holds no record file.
    #[error("the record file is missing")]
    Missing,
    /// The record file exists but could not be read.
    #[error("the record file cannot be read: {0}")]
    Io(#[source] std::io::Error),
    /// The record file is not JSON.
    #[error("the record is not JSON (line {line}, column {column})")]
    NotJson {
        /// The line the parser stopped on.
        line: usize,
        /// The column the parser stopped on.
        column: usize,
    },
    /// The record is JSON but not an object.
    #[error("the record is not a JSON object")]
    NotAnObject,
    /// The record's schema version is one this code does not read.
    #[error(
        "the record has schema version {found}, and this reader knows versions 1 to {}",
        COMMAND_RUN_SCHEMA_VERSION
    )]
    UnknownSchemaVersion {
        /// The version the record names.
        found: u64,
    },
    /// The record does not have its declared shape: a field is missing, or it holds a type or
    /// a value this reader does not know. No field is named, since only serde's message names
    /// it and that message may quote the record.
    #[error("the record does not have its declared shape: a field is missing or wrong")]
    Shape,
    /// The record names a run other than the one its folder is named for.
    #[error("the record names run {found}, not the run its folder is named for")]
    RunIdMismatch {
        /// The run id inside the record.
        found: Uuid,
    },
    /// A folder under the store's root is not named for a run id.
    #[error("the folder's name is not a run id")]
    FolderNameNotRunId,
}

/// The version alone, read before the rest so a newer record reports its version, not a shape
/// error.
#[derive(Deserialize)]
struct SchemaVersion {
    schema_version: u64,
}

impl CommandRunRecord {
    /// The record as stored JSON. A record that carries the folder's hold or its switch is
    /// written with [`COMMAND_RUN_SCHEMA_VERSION`], so a reader that does not know the hold
    /// refuses it rather than read it without its hold. A refused record is held, not ignored:
    /// this code's owner holds the folder it names (see [`crate::command_run::owner`]).
    ///
    /// # Errors
    /// [`RecordEncodeError::PathNotText`] when the folder or the output path is not UTF-8.
    pub fn to_json(&self) -> Result<Value, RecordEncodeError> {
        // Checked here, since serde's own path error does not say which field failed.
        path_text(&self.folder, "folder")?;
        if let Some(path) = &self.output_path {
            path_text(path, "output_path")?;
        }
        let mut value = serde_json::to_value(self).map_err(RecordEncodeError::Json)?;
        let carries_hold = !self.folder_hold.is_not_recorded() || self.hold_until_released;
        if let Value::Object(fields) = &mut value {
            if carries_hold {
                fields.insert("schema_version".into(), COMMAND_RUN_SCHEMA_VERSION.into());
            } else if self.schema_version == 1 {
                fields.remove("request_key");
            }
        }
        Ok(value)
    }

    /// Reads a stored record. Every field must be present but the folder's hold and its switch,
    /// which read as their safe defaults; an optional one may be `null`.
    ///
    /// # Errors
    /// [`RecordReadError::NotAnObject`]; [`RecordReadError::UnknownSchemaVersion`] for version 0
    /// or any version above [`COMMAND_RUN_SCHEMA_VERSION`]; [`RecordReadError::Shape`] for a
    /// missing version or any other missing, mistyped or unknown value.
    pub fn from_json(value: &Value) -> Result<Self, RecordReadError> {
        if !value.is_object() {
            return Err(RecordReadError::NotAnObject);
        }
        let found = SchemaVersion::deserialize(value)
            .map_err(|_| RecordReadError::Shape)?
            .schema_version;
        if found == 1 {
            let mut legacy = value.clone();
            legacy["request_key"] = Value::Null;
            if !legacy.get("state").is_some_and(Value::is_object) {
                return Err(RecordReadError::Shape);
            }
            return Self::deserialize(legacy).map_err(|_| RecordReadError::Shape);
        }
        // Version 2 reads as version 3 does: a missing hold and switch read as their defaults.
        if !(2..=COMMAND_RUN_SCHEMA_VERSION).contains(&found) {
            return Err(RecordReadError::UnknownSchemaVersion { found });
        }
        // Serde's tagged enum also reads a list such as `["passed"]`; only an object is a state.
        if !value.get("state").is_some_and(Value::is_object) {
            return Err(RecordReadError::Shape);
        }
        Self::deserialize(value).map_err(|_| RecordReadError::Shape)
    }
}

fn path_text<'a>(path: &'a Path, field: &'static str) -> Result<&'a str, RecordEncodeError> {
    path.to_str()
        .ok_or(RecordEncodeError::PathNotText { field })
}

/// An optional field that must be present and may be `null`. Serde lets a plain `Option` field
/// be missing; a field read through `deserialize_with` must be there.
fn present_or_null<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A version-1 record exactly as the file store writes it. If this stops reading, a stored
    /// result is lost: change the schema version instead.
    const STORED_V1: &str = r#"{
  "schema_version": 1,
  "run_id": "6f1c2a4e-8b3d-4c5e-9f70-1a2b3c4d5e6f",
  "declared_run_id": "decl-1",
  "declared_run_name": "workspace tests",
  "argv": ["cargo", "nextest", "run", "--profile", "two words"],
  "folder": "/work/tree",
  "asker": "builder-a",
  "card": "card-key",
  "timeout_ms": 600000,
  "env_key_names": ["CARGO_TARGET_DIR"],
  "asked_at_ms": 1000,
  "started_at_ms": 2000,
  "ended_at_ms": 3000,
  "state": { "name": "failed", "code": 101 },
  "output_path": "/runs/6f1c2a4e-8b3d-4c5e-9f70-1a2b3c4d5e6f/output.log",
  "output_bytes": 4096,
  "output_bytes_cut": 12,
  "depends_on": null
}"#;

    fn stored_v1() -> CommandRunRecord {
        CommandRunRecord {
            schema_version: 1,
            request_key: None,
            run_id: Uuid::parse_str("6f1c2a4e-8b3d-4c5e-9f70-1a2b3c4d5e6f").expect("a uuid"),
            declared_run_id: "decl-1".to_owned(),
            declared_run_name: "workspace tests".to_owned(),
            argv: ["cargo", "nextest", "run", "--profile", "two words"]
                .map(str::to_owned)
                .to_vec(),
            folder: PathBuf::from("/work/tree"),
            asker: "builder-a".to_owned(),
            card: Some("card-key".to_owned()),
            timeout_ms: 600_000,
            env_key_names: vec!["CARGO_TARGET_DIR".to_owned()],
            asked_at_ms: 1_000,
            started_at_ms: Some(2_000),
            ended_at_ms: Some(3_000),
            state: CommandRunState::Failed { code: Some(101) },
            output_path: Some(PathBuf::from(
                "/runs/6f1c2a4e-8b3d-4c5e-9f70-1a2b3c4d5e6f/output.log",
            )),
            output_bytes: 4_096,
            output_bytes_cut: 12,
            depends_on: None,
            folder_hold: FolderHold::default(),
            hold_until_released: false,
        }
    }

    fn parse(text: &str) -> Value {
        serde_json::from_str(text).expect("the fixture is JSON")
    }

    #[test]
    fn a_stored_version_1_record_still_reads() {
        let record = CommandRunRecord::from_json(&parse(STORED_V1)).expect("version 1 reads");
        assert_eq!(record, stored_v1());
    }

    #[test]
    fn a_record_is_written_in_the_stored_version_1_shape() {
        let written = stored_v1().to_json().expect("text paths encode");
        assert_eq!(written, parse(STORED_V1));
    }

    #[test]
    fn every_state_reads_back_as_written() {
        let states = [
            CommandRunState::Asked,
            CommandRunState::Running,
            CommandRunState::Passed,
            CommandRunState::Failed { code: Some(2) },
            CommandRunState::Failed { code: None },
            CommandRunState::TimedOut,
            CommandRunState::Stopped,
            CommandRunState::Lost,
        ];
        for state in states {
            let record = CommandRunRecord {
                state,
                ..stored_v1()
            };
            let written = record.to_json().expect("encodes");
            assert_eq!(written["state"]["name"], json!(state.name()));
            let back = CommandRunRecord::from_json(&written).expect("reads back");
            assert_eq!(back.state, state);
        }
    }

    #[test]
    fn a_state_other_than_failed_is_stored_as_its_name_alone() {
        let record = CommandRunRecord {
            state: CommandRunState::TimedOut,
            ..stored_v1()
        };
        let written = record.to_json().expect("encodes");
        assert_eq!(written["state"], json!({ "name": "timed_out" }));
    }

    #[test]
    fn a_signal_ended_failure_is_stored_with_a_null_code() {
        let record = CommandRunRecord {
            state: CommandRunState::Failed { code: None },
            ..stored_v1()
        };
        let written = record.to_json().expect("encodes");
        assert_eq!(written["state"], json!({ "name": "failed", "code": null }));
    }

    #[test]
    fn an_empty_optional_field_is_written_as_null() {
        let record = CommandRunRecord {
            card: None,
            started_at_ms: None,
            ended_at_ms: None,
            output_path: None,
            ..stored_v1()
        };
        let written = record.to_json().expect("encodes");
        let obj = written.as_object().expect("an object");
        for field in [
            "card",
            "started_at_ms",
            "ended_at_ms",
            "output_path",
            "depends_on",
        ] {
            assert_eq!(obj.get(field), Some(&Value::Null), "{field}");
        }
    }

    #[test]
    fn only_asked_and_running_are_not_final() {
        assert!(!CommandRunState::Asked.is_final());
        assert!(!CommandRunState::Running.is_final());
        for state in [
            CommandRunState::Passed,
            CommandRunState::Failed { code: Some(1) },
            CommandRunState::Failed { code: None },
            CommandRunState::TimedOut,
            CommandRunState::Stopped,
            CommandRunState::Lost,
        ] {
            assert!(state.is_final(), "{state:?} is final");
        }
    }

    #[test]
    fn an_unknown_schema_version_is_refused() {
        let mut value = parse(STORED_V1);
        value["schema_version"] = json!(4);
        // A newer record may have other fields; the version is still what is named.
        value.as_object_mut().expect("an object").remove("asker");
        let refused = CommandRunRecord::from_json(&value).expect_err("version 4 is unknown");
        assert!(matches!(
            refused,
            RecordReadError::UnknownSchemaVersion { found: 4 }
        ));
    }

    #[test]
    fn a_record_that_is_not_an_object_is_refused() {
        let refused = CommandRunRecord::from_json(&json!([1, 2])).expect_err("an array");
        assert!(matches!(refused, RecordReadError::NotAnObject));
    }

    #[test]
    fn a_missing_field_is_refused() {
        for field in ["schema_version", "asker", "state", "card", "depends_on"] {
            let mut value = parse(STORED_V1);
            value.as_object_mut().expect("an object").remove(field);
            let refused = CommandRunRecord::from_json(&value).expect_err("every field is required");
            assert!(
                matches!(refused, RecordReadError::Shape),
                "{field}: {refused:?}"
            );
        }
    }

    #[test]
    fn a_failed_state_without_its_code_is_refused() {
        let mut value = parse(STORED_V1);
        value["state"] = json!({ "name": "failed" });
        let refused = CommandRunRecord::from_json(&value).expect_err("the code is required");
        assert!(matches!(refused, RecordReadError::Shape));
    }

    #[test]
    fn an_unknown_state_is_refused() {
        let mut value = parse(STORED_V1);
        value["state"] = json!({ "name": "paused" });
        let refused = CommandRunRecord::from_json(&value).expect_err("paused is unknown");
        assert!(matches!(refused, RecordReadError::Shape));
    }

    #[test]
    fn a_state_stored_as_a_list_is_refused() {
        for state in [json!(["passed"]), json!(["failed", 101])] {
            let mut value = parse(STORED_V1);
            value["state"] = state;
            let refused = CommandRunRecord::from_json(&value).expect_err("a state is an object");
            assert!(matches!(refused, RecordReadError::Shape), "{refused:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_utf8_is_named_and_not_written() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let bad = PathBuf::from(OsStr::from_bytes(b"/work/\xff"));
        let record = CommandRunRecord {
            folder: bad.clone(),
            ..stored_v1()
        };
        let refused = record.to_json().expect_err("the folder is not UTF-8");
        assert!(matches!(
            refused,
            RecordEncodeError::PathNotText { field: "folder" }
        ));
        let record = CommandRunRecord {
            output_path: Some(bad),
            ..stored_v1()
        };
        let refused = record.to_json().expect_err("the output path is not UTF-8");
        assert!(matches!(
            refused,
            RecordEncodeError::PathNotText {
                field: "output_path"
            }
        ));
    }

    #[test]
    fn an_extra_field_is_ignored() {
        let mut value = parse(STORED_V1);
        value["written_by"] = json!("a newer build");
        value["state"]["note"] = json!("extra");
        let record = CommandRunRecord::from_json(&value).expect("extra fields are ignored");
        assert_eq!(record, stored_v1());
    }

    #[test]
    fn a_record_without_a_hold_reads_as_held_and_writes_no_hold() {
        for version in [2, 3] {
            let mut value = parse(STORED_V1);
            value["schema_version"] = json!(version);
            value["request_key"] = Value::Null;
            let record = CommandRunRecord::from_json(&value).expect("a record from before holds");
            assert_eq!(record.schema_version, version);
            assert_eq!(
                record.folder_hold,
                FolderHold::Held {
                    why: HeldWhy::NotRecorded
                }
            );
            assert!(record.folder_hold.is_held());
            assert!(!record.hold_until_released);
            let written = record.to_json().expect("encodes");
            let obj = written.as_object().expect("an object");
            assert!(!obj.contains_key("folder_hold"));
            assert!(!obj.contains_key("hold_until_released"));
        }
    }

    #[test]
    fn every_hold_and_the_switch_read_back_at_the_current_version() {
        let holds = [
            FolderHold::Held { why: HeldWhy::Live },
            FolderHold::Held {
                why: HeldWhy::MayStillRun,
            },
            FolderHold::Held {
                why: HeldWhy::UntilReleased,
            },
            FolderHold::never_started(false),
            FolderHold::for_state(CommandRunState::Passed, false),
            FolderHold::Released {
                was: HeldWhy::MayStillRun,
                by: "orch".to_owned(),
                at_ms: 9_000,
                note: FOLDER_FREED_NOTE.to_owned(),
            },
        ];
        for (version, hold) in [1, 2, COMMAND_RUN_SCHEMA_VERSION]
            .into_iter()
            .flat_map(|version| holds.clone().map(|hold| (version, hold)))
        {
            let record = CommandRunRecord {
                schema_version: version,
                folder_hold: hold.clone(),
                hold_until_released: true,
                ..stored_v1()
            };
            let written = record.to_json().expect("encodes");
            assert_eq!(written["hold_until_released"], json!(true));
            // A record from before that now carries a hold is written at the current version.
            assert_eq!(written["schema_version"], COMMAND_RUN_SCHEMA_VERSION);
            let back = CommandRunRecord::from_json(&written).expect("reads back");
            let current = CommandRunRecord {
                schema_version: COMMAND_RUN_SCHEMA_VERSION,
                ..record
            };
            assert_eq!(back, current, "{version} {hold:?}");
        }
    }

    #[test]
    fn a_hold_alone_or_the_switch_alone_writes_the_current_version() {
        let held = FolderHold::Held {
            why: HeldWhy::MayStillRun,
        };
        for (folder_hold, hold_until_released) in [(held, false), (FolderHold::default(), true)] {
            let record = CommandRunRecord {
                schema_version: 2,
                folder_hold,
                hold_until_released,
                ..stored_v1()
            };
            let written = record.to_json().expect("encodes");
            assert_eq!(written["schema_version"], COMMAND_RUN_SCHEMA_VERSION);
        }
    }

    #[test]
    fn a_freed_hold_carries_the_plain_line() {
        let written = CommandRunRecord {
            folder_hold: FolderHold::for_state(CommandRunState::Failed { code: Some(1) }, false),
            ..stored_v1()
        }
        .to_json()
        .expect("encodes");
        assert_eq!(
            written["folder_hold"],
            json!({ "name": "freed", "why": "exit_code", "note": FOLDER_FREED_NOTE })
        );
    }

    #[test]
    fn a_read_error_quotes_nothing_from_the_record() {
        let secret = "TOKEN-do-not-repeat";
        for field in ["timeout_ms", "run_id", "state", "argv"] {
            let mut value = parse(STORED_V1);
            value[field] = json!(secret);
            let refused = CommandRunRecord::from_json(&value).expect_err("a wrong type");
            assert!(
                matches!(refused, RecordReadError::Shape),
                "{field}: {refused:?}"
            );
            assert!(!refused.to_string().contains(secret), "{field}");
            assert!(!format!("{refused:?}").contains(secret), "{field}");
        }
    }
}
